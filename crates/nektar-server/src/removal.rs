//! Removing a model with FLM's `remove` command, while no reply can use its files: chat and
//! Responses requests for an affected model are refused during a removal, and a removal waits
//! for none: it is refused while one is in flight.
//!
//! A removal takes more than the model: the models that share its folder, and those built on it
//! (whose own files stay). The page shows them first, and the removal needs them confirmed.

use std::collections::{BTreeSet, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use axum::http::StatusCode;
use parking_lot::Mutex;

use serde::Serialize;
use serde_json::Value;

use crate::App;
use crate::downloads::ModelError;
use crate::library::folder_size;
use crate::pull_progress::strip_ansi;
use crate::pulls::{self, catalog_path, real_path, store_error};

/// How long `flm remove` may take.
const REMOVE_TIMEOUT: Duration = Duration::from_secs(30);

/// Whether a request for `tag` would use one of the `affected` models. FLM answers a request
/// without a model with the one it has loaded, which may be one of them.
pub fn uses(tag: Option<&str>, affected: &HashSet<String>) -> bool {
    let Some(tag) = tag else {
        return !affected.is_empty();
    };
    // FLM takes a bare family, or a tag with a namespace in front.
    let tag = tag.split_once('/').map_or(tag, |(_, rest)| rest);
    affected.iter().any(|model| {
        tag == model
            || tag
                == model
                    .split_once(':')
                    .map_or(model.as_str(), |(family, _)| family)
    })
}

#[derive(Default)]
struct Guard {
    /// the replies in flight, by the model they asked for
    active: HashMap<Option<String>, usize>,
    /// the models a removal in progress takes away
    affected: HashSet<String>,
}

#[derive(Default)]
pub struct Removal {
    guard: Arc<Mutex<Guard>>,
}

/// A reply in flight. Dropped when the reply ends.
pub struct Admission {
    guard: Arc<Mutex<Guard>>,
    tag: Option<String>,
}

impl Drop for Admission {
    fn drop(&mut self) {
        let mut guard = self.guard.lock();
        if let Some(count) = guard.active.get_mut(&self.tag) {
            *count -= 1;
            if *count == 0 {
                guard.active.remove(&self.tag);
            }
        }
    }
}

/// The models a removal takes away while it runs. Dropped when it ends.
pub struct Reservation {
    guard: Arc<Mutex<Guard>>,
}

impl Drop for Reservation {
    fn drop(&mut self) {
        self.guard.lock().affected.clear();
    }
}

/// What removing a model takes.
struct Targets {
    folder: PathBuf,
    /// the model, the models sharing its folder, and those built on either
    affected: HashSet<String>,
    shared: BTreeSet<String>,
    /// models built on it that have files of their own
    dependants: BTreeSet<String>,
}

/// What removing a model would take, for the page to confirm.
#[derive(Debug, Serialize, ts_rs::TS)]
#[ts(rename = "ModelRemoval")]
pub struct Preview {
    pub disk_bytes: Option<u64>,
    /// the models that share its folder
    pub shared: BTreeSet<String>,
    /// models built on it that have files of their own
    pub dependants: BTreeSet<String>,
    /// those of them FLM has loaded; none when it didn't say
    pub loaded: Option<BTreeSet<String>>,
}

/// What FLM is doing: the models it has loaded (None if it didn't say), and whether it is
/// answering a request.
pub struct FlmStatus {
    pub loaded: Option<HashSet<String>>,
    pub active: bool,
}

impl Removal {
    /// How many replies are in flight, for any model.
    pub fn in_flight(&self) -> usize {
        self.guard.lock().active.values().sum()
    }

    /// What removing `tag` would take, for the page to confirm: its size, the models sharing
    /// its folder or built on it, and which of them FLM has loaded.
    pub async fn preview(
        &self,
        app: &App,
        tag: &str,
        loaded: impl AsyncFnOnce() -> Option<HashSet<String>>,
    ) -> Result<Preview, ModelError> {
        if let Some(error) = store_error(app) {
            return Err(ModelError::new(StatusCode::SERVICE_UNAVAILABLE, error));
        }
        let targets = targets(app, tag).await?;
        let loaded = loaded().await.map(|loaded| {
            loaded
                .into_iter()
                .filter(|model| uses(Some(model), &targets.affected))
                .collect::<BTreeSet<_>>()
        });
        Ok(Preview {
            disk_bytes: folder_size(&targets.folder),
            shared: targets.shared,
            dependants: targets.dependants,
            loaded,
        })
    }

    /// Removes `tag`, once the page has confirmed the other models it takes (`confirmed`) and,
    /// when one is loaded, that too (`confirmed_loaded`). Answers the models removed.
    pub async fn remove(
        &self,
        app: &App,
        tag: &str,
        confirmed: &HashSet<String>,
        confirmed_loaded: bool,
        status: impl AsyncFnOnce() -> FlmStatus,
    ) -> Result<Vec<String>, ModelError> {
        let _slot = app.downloads.removal_slot()?;
        if let Some(error) = store_error(app) {
            return Err(ModelError::new(StatusCode::SERVICE_UNAVAILABLE, error));
        }
        let targets = targets(app, tag).await?;
        let missing: Vec<&str> = targets
            .shared
            .iter()
            .chain(&targets.dependants)
            .filter(|model| !confirmed.contains(*model))
            .map(String::as_str)
            .collect();
        if !missing.is_empty() {
            return Err(conflict(format!(
                "Confirm removal after reviewing the affected models: {}",
                missing.join(", ")
            )));
        }

        let _reservation = self.reserve(&targets.affected)?;
        let FlmStatus { loaded, active } = status().await;
        let loaded_affected = loaded.as_ref().is_some_and(|loaded| {
            loaded
                .iter()
                .any(|model| uses(Some(model), &targets.affected))
        });
        if active && (loaded.as_ref().is_none_or(HashSet::is_empty) || loaded_affected) {
            return Err(conflict(
                "FastFlowLM is busy. Wait for the active request to finish.",
            ));
        }
        if loaded_affected && !confirmed_loaded {
            return Err(conflict(
                "A model affected by this removal is loaded. Review the confirmation again.",
            ));
        }
        remove_files(app, tag, &targets.folder).await?;
        pulls::forget(&app.downloads, &targets.affected);
        let mut affected: Vec<String> = targets.affected.into_iter().collect();
        affected.sort();
        Ok(affected)
    }

    /// Refuses new replies from the affected models until the reservation is dropped; refused
    /// itself while one is in flight.
    pub fn reserve(&self, affected: &HashSet<String>) -> Result<Reservation, ModelError> {
        let mut guard = self.guard.lock();
        if guard
            .active
            .keys()
            .any(|tag| uses(tag.as_deref(), affected))
        {
            return Err(conflict(
                "Wait for the reply using this model or its dependants to finish.",
            ));
        }
        guard.affected = affected.clone();
        Ok(Reservation {
            guard: self.guard.clone(),
        })
    }

    /// Admits a reply from `tag`, or refuses it with a 409 when a removal is taking its files
    /// away.
    pub fn admit(&self, tag: Option<&str>) -> Result<Admission, ModelError> {
        let mut guard = self.guard.lock();
        if uses(tag, &guard.affected) {
            return Err(conflict("Wait for this model’s removal to finish."));
        }
        let tag = tag.map(str::to_owned);
        *guard.active.entry(tag.clone()).or_default() += 1;
        Ok(Admission {
            guard: self.guard.clone(),
            tag,
        })
    }
}

fn conflict(message: impl Into<String>) -> ModelError {
    ModelError::new(StatusCode::CONFLICT, message)
}

/// A model's folder can be deleted: it is there, and is the folder itself, not a link to one.
fn is_a_folder_of_its_own(folder: &Path) -> Result<(), ModelError> {
    if folder.is_symlink() {
        return Err(conflict(
            "This model’s folder is a symbolic link. Check its location in FastFlowLM.",
        ));
    }
    if !folder.is_dir() {
        return Err(ModelError::new(
            StatusCode::NOT_FOUND,
            "This model has no files in the local FastFlowLM store.",
        ));
    }
    Ok(())
}

/// The folder removing `tag` deletes, and the models that go with it. The folder must be the
/// one FLM itself would delete: the same in nektar's catalog and in the one FLM reads, not a
/// link, and not one an alternate source names differently.
async fn targets(app: &App, tag: &str) -> Result<Targets, ModelError> {
    app.library.invalidate().await;
    let inventory = app
        .library
        .inventory()
        .await
        .map_err(|e| ModelError::new(StatusCode::SERVICE_UNAVAILABLE, e))?;
    if tag.starts_with('-') || !inventory.contains_key(tag) {
        return Err(ModelError::new(
            StatusCode::NOT_FOUND,
            "This model is absent from the FastFlowLM catalog.",
        ));
    }

    let entries = app.catalog.entries();
    let displayed = app.catalog.model_folders(entries.get(tag));
    let flm_catalog = catalog_path(&app.library)
        .and_then(|path| std::fs::read(path).ok())
        .and_then(|bytes| serde_json::from_slice::<Value>(&bytes).ok())
        .map(|data| data["models"].clone())
        .unwrap_or(Value::Null);
    let flm_entry = |tag: &str| {
        let (family, variant) = tag.split_once(':').unwrap_or((tag, ""));
        flm_catalog
            .get(family)?
            .get(variant)
            .filter(|entry| entry.is_object())
    };
    let Some(entry) = flm_entry(tag) else {
        return Err(conflict(
            "Could not locate this model’s folder in FastFlowLM’s catalog.",
        ));
    };
    let folders = app.catalog.model_folders(Some(entry));
    if displayed.is_empty() || folders.is_empty() || folders[0] != displayed[0] {
        return Err(conflict(
            "The model’s folder differs from the one configured in FastFlowLM.",
        ));
    }
    if let Some(preferred) = entry["preferred_source"].as_object() {
        let name = preferred.get("name").unwrap_or(&entry["name"]);
        if *name != entry["name"] {
            return Err(conflict(
                "The model’s alternate source uses a different folder. Check the folder in FastFlowLM.",
            ));
        }
    }
    let folder = folders[0].clone();
    is_a_folder_of_its_own(&folder)?;

    let own_folder: HashMap<&str, Option<PathBuf>> = inventory
        .keys()
        .map(|candidate| {
            let folder = app
                .catalog
                .model_folders(flm_entry(candidate))
                .into_iter()
                .next();
            (candidate.as_str(), folder)
        })
        .collect();
    let real_folder = real_path(&folder);
    let shared: BTreeSet<String> = own_folder
        .iter()
        .filter(|(candidate, own)| {
            **candidate != tag
                && own
                    .as_deref()
                    .is_some_and(|own| real_path(own) == real_folder)
        })
        .map(|(candidate, _)| (*candidate).to_owned())
        .collect();
    let mut affected: HashSet<String> = shared.iter().cloned().collect();
    affected.insert(tag.to_owned());
    let removed = affected.clone();
    let mut dependants = BTreeSet::new();
    for (candidate, details) in inventory.iter() {
        // FLM lists the models built on a base apart from the base.
        let Some(base) = details["base_model"].as_str() else {
            continue;
        };
        if !uses(Some(base), &removed) {
            continue;
        }
        affected.insert(candidate.clone());
        let has_files = own_folder[candidate.as_str()]
            .as_deref()
            .is_some_and(Path::is_dir);
        if !shared.contains(candidate) && has_files {
            dependants.insert(candidate.clone());
        }
    }
    Ok(Targets {
        folder,
        affected,
        shared,
        dependants,
    })
}

/// Runs `flm remove TAG`, and checks the folder went.
async fn remove_files(app: &App, tag: &str, folder: &Path) -> Result<(), ModelError> {
    let output = app
        .library
        .command(&["remove", tag])
        .kill_on_drop(true)
        .output();
    let output = tokio::time::timeout(REMOVE_TIMEOUT, output).await;
    app.library.invalidate().await;
    let output = match output {
        Ok(Ok(output)) => output,
        Ok(Err(error)) => {
            return Err(ModelError::new(
                StatusCode::BAD_GATEWAY,
                format!("Could not finish removing the model: {error}"),
            ));
        }
        Err(_) => {
            return Err(ModelError::new(
                StatusCode::BAD_GATEWAY,
                format!("Could not finish removing the model: no answer within {REMOVE_TIMEOUT:?}"),
            ));
        }
    };
    if output.status.success() && folder.symlink_metadata().is_err() {
        return Ok(());
    }
    let printed = strip_ansi(
        &(String::from_utf8_lossy(&output.stdout) + String::from_utf8_lossy(&output.stderr)),
    );
    let lines: Vec<&str> = printed.trim().lines().collect();
    let last = lines[lines.len().saturating_sub(4)..].join("\n");
    let mut message = "FastFlowLM could not remove the model folder.".to_owned();
    if !last.is_empty() {
        message += "\n";
        message += crate::library::tail(&last, 800);
    }
    Err(ModelError::new(StatusCode::BAD_GATEWAY, message))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_tag_uses_its_family_and_namespace() {
        let affected = HashSet::from(["qwen3:0.6b".to_owned()]);
        assert!(uses(Some("qwen3:0.6b"), &affected));
        assert!(uses(Some("qwen3"), &affected));
        assert!(uses(Some("library/qwen3:0.6b"), &affected));
        assert!(uses(None, &affected));
        assert!(!uses(Some("qwen3:8b"), &affected));
        assert!(!uses(None, &HashSet::new()));
    }

    #[test]
    fn admissions_count_until_dropped() {
        let removal = Removal::default();
        let first = removal.admit(Some("a")).unwrap();
        let second = removal.admit(Some("a")).unwrap();
        drop(first);
        assert_eq!(removal.guard.lock().active[&Some("a".to_owned())], 1);
        drop(second);
        assert!(removal.guard.lock().active.is_empty());
        removal.guard.lock().affected.insert("a:1b".into());
        assert!(removal.admit(Some("a")).is_err());
        assert!(removal.admit(Some("b")).is_ok());
    }
}
