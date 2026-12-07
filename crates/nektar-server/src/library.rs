//! The models the local FastFlowLM installation has, as its `flm` command reports them.
//!
//! `flm list --json --filter all` says, per catalog model, whether it is installed and ready.
//! That is more reliable than looking at the files (a download in progress leaves some behind),
//! so the chat's model picker uses it whenever the command runs.

use std::collections::{HashMap, HashSet};
use std::ffi::CString;
use std::fs;
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::Arc;
use std::time::{Duration, Instant};

use serde_json::{Map, Value, json};
use tokio::process::Command;
use tokio::sync::Mutex;

use crate::catalog::{Catalog, Entries, FlmPaths};

/// How long an answer from `flm list` is reused.
const LIST_TTL: Duration = Duration::from_secs(5);
/// How long the `flm` command may take to answer.
const CLI_TIMEOUT: Duration = Duration::from_secs(4);

/// The `flm list` rows, by tag.
pub type Inventory = Map<String, Value>;

pub struct ModelLibrary {
    executable: String,
    paths: FlmPaths,
    /// XRT's setup, where this process's environment lacks it (xrt.rs)
    xrt: Vec<(&'static str, std::ffi::OsString)>,
    cache: Mutex<Cache>,
    /// what `flm version` last printed
    version: std::sync::Mutex<Option<String>>,
}

struct Cache {
    expires: Instant,
    inventory: Result<Arc<Inventory>, String>,
}

impl ModelLibrary {
    pub fn new(executable: impl Into<String>, paths: FlmPaths) -> Self {
        let cache = Cache {
            expires: Instant::now(),
            inventory: Err(String::new()),
        };
        Self {
            executable: executable.into(),
            paths,
            xrt: crate::xrt::setup(),
            cache: Mutex::new(cache),
            version: std::sync::Mutex::new(None),
        }
    }

    pub fn executable(&self) -> &str {
        &self.executable
    }

    pub fn paths(&self) -> &FlmPaths {
        &self.paths
    }

    /// The `flm` command with ARGS, seeing the catalog and models nektar sees, and XRT's
    /// libraries.
    pub fn command(&self, args: &[&str]) -> Command {
        // as a shell would find it, the app's PATH being the desktop's (see commands.rs)
        let program = crate::commands::find(&self.executable).map_or_else(
            |_| self.executable.clone().into(),
            |path| path.into_os_string(),
        );
        let mut command = Command::new(program);
        command.args(args).stdin(Stdio::null());
        command.envs(self.xrt.iter().map(|(name, value)| (name, value)));
        if let Some(config) = &self.paths.config {
            command.env("FLM_CONFIG_PATH", config);
        }
        if let Some(root) = &self.paths.model_root {
            command.env("FLM_MODEL_PATH", root);
        }
        command
    }

    /// The models `flm list` reports, or why it couldn't. One answer serves every caller for a
    /// few seconds.
    pub async fn inventory(&self) -> Result<Arc<Inventory>, String> {
        let mut cache = self.cache.lock().await;
        if Instant::now() < cache.expires {
            return cache.inventory.clone();
        }
        let read = async {
            let version = self.run(&["version"]).await?;
            let list = self.run(&["list", "--json", "--filter", "all"]).await?;
            Ok::<_, String>((version, parse_list(&list)?))
        };
        cache.inventory = match read.await {
            Ok((version, inventory)) => {
                *self.version.lock().unwrap() = Some(version);
                Ok(Arc::new(inventory))
            }
            Err(error) => Err(format!(
                "Could not read the FastFlowLM catalog with {}: {error}",
                self.executable
            )),
        };
        cache.expires = Instant::now() + LIST_TTL;
        cache.inventory.clone()
    }

    /// Makes the next [`inventory`](Self::inventory) ask the command again.
    pub async fn invalidate(&self) {
        self.cache.lock().await.expires = Instant::now();
    }

    /// The tags `flm list` reports installed, or None when it can't say.
    pub async fn ready_models(&self) -> Option<HashSet<String>> {
        let inventory = self.inventory().await.ok()?;
        let ready = inventory
            .iter()
            .filter(|(_, row)| is_installed(row))
            .map(|(tag, _)| tag.clone())
            .collect();
        Some(ready)
    }

    /// Why FLM won't run a downloaded model: a config (its own, or its base model's) written
    /// for a newer FastFlowLM than this one.
    pub fn unavailable_reason(
        &self,
        tag: &str,
        metadata: &Map<String, Value>,
        entries: &Entries,
        catalog: &Catalog,
    ) -> Option<String> {
        let installed = version(self.version.lock().unwrap().as_deref()?)?;
        let base = metadata.get("base_model").and_then(Value::as_str);
        for subject in std::iter::once(tag).chain(base) {
            let entry = entries.get(subject);
            let folders = catalog.model_folders(entry);
            let info = if subject == tag {
                Some(metadata)
            } else {
                entry.and_then(Value::as_object)
            };
            let has_sources = info.is_some_and(|info| info.contains_key("file_sources"));
            let Some(folder) = folders.first().filter(|_| !has_sources) else {
                continue;
            };
            let Some(config) = fs::read(folder.join("config.json"))
                .ok()
                .and_then(|bytes| serde_json::from_slice::<Value>(&bytes).ok())
            else {
                continue;
            };
            let Some(target) = config["flm_version"].as_str().and_then(version) else {
                continue;
            };
            if target > installed {
                let artifact = if subject == tag {
                    "The downloaded config".to_owned()
                } else {
                    format!("The config for base model {subject}")
                };
                return Some(format!(
                    "{artifact} targets FastFlowLM {}. This installation runs {}.",
                    dotted(target),
                    dotted(installed)
                ));
            }
        }
        None
    }

    /// The Models section's list: each catalog model with its state and size on disk, how much
    /// they take and what is free. `loaded`: the models FLM has loaded, if it said.
    pub async fn listing(&self, loaded: Option<&HashSet<String>>, catalog: &Catalog) -> Value {
        let inventory = self.inventory().await;
        let entries = catalog.entries();
        let tags: Vec<&String> = match &inventory {
            Ok(rows) => rows.keys().collect(),
            Err(_) => entries.keys().collect(),
        };
        let empty = Map::new();
        // Several models directories can lead to the same folder: each is counted once.
        let mut disk_sizes: HashMap<PathBuf, Option<u64>> = HashMap::new();
        let mut models = Vec::new();
        for tag in tags {
            let entry = entries.get(tag.as_str());
            let cli = match &inventory {
                Ok(rows) => rows[tag.as_str()].as_object().unwrap_or(&empty),
                Err(_) => &empty,
            };
            let mut metadata = entry
                .and_then(Value::as_object)
                .cloned()
                .unwrap_or_default();
            metadata.extend(cli.iter().map(|(k, v)| (k.clone(), v.clone())));

            let folders: HashSet<PathBuf> = catalog
                .model_folders(entry)
                .into_iter()
                .filter(|folder| folder.is_dir())
                .filter_map(|folder| fs::canonicalize(folder).ok())
                .collect();
            for folder in &folders {
                disk_sizes
                    .entry(folder.clone())
                    .or_insert_with(|| folder_size(folder));
            }
            let mut summary = model_summary(tag, &metadata, loaded, &folders, &disk_sizes);
            summary["availability_error"] = match cli.get("installed") {
                Some(Value::Bool(false)) => {
                    json!(self.unavailable_reason(tag, &metadata, &entries, catalog))
                }
                _ => Value::Null,
            };
            models.push(summary);
        }
        let sizes: Option<Vec<u64>> = disk_sizes.values().copied().collect();
        json!({
            "models": models,
            "cli_error": inventory.err(),
            "loaded_known": loaded.is_some(),
            "disk_bytes": sizes.map(|s| s.iter().sum::<u64>()),
            "free_bytes": free_space(catalog.models_dir()),
        })
    }

    /// Runs `flm ARGS` and returns what it printed.
    async fn run(&self, args: &[&str]) -> Result<String, String> {
        let output = self.command(args).kill_on_drop(true).output();
        let output = match tokio::time::timeout(CLI_TIMEOUT, output).await {
            Ok(Ok(output)) => output,
            Ok(Err(error)) => return Err(error.to_string()),
            Err(_) => {
                return Err(format!(
                    "{} did not answer within {CLI_TIMEOUT:?}",
                    args.join(" ")
                ));
            }
        };
        let stdout = String::from_utf8_lossy(&output.stdout).trim().to_owned();
        if output.status.success() {
            return Ok(stdout);
        }
        let stderr = String::from_utf8_lossy(&output.stderr).trim().to_owned();
        let detail = if stderr.is_empty() { stdout } else { stderr };
        let detail = tail(&detail, 500);
        let code = output
            .status
            .code()
            .map_or("by a signal".to_owned(), |c| c.to_string());
        let mut message = format!("{} exited {code}", args.join(" "));
        if !detail.is_empty() {
            message += &format!(": {detail}");
        }
        Err(message)
    }
}

/// Whether a `flm list` row says the model is installed.
pub fn is_installed(row: &Value) -> bool {
    row.get("installed") == Some(&Value::Bool(true))
}

/// `flm list --json`'s rows by tag; each must name its tag and say whether it is installed.
fn parse_list(output: &str) -> Result<Inventory, String> {
    let data: Value = serde_json::from_str(output).map_err(|e| e.to_string())?;
    let rows = data
        .get("models")
        .and_then(Value::as_array)
        .ok_or("the CLI did not return a model list")?;
    let mut inventory = Inventory::new();
    for row in rows {
        let tag = row
            .get("model")
            .or_else(|| row.get("name"))
            .and_then(Value::as_str)
            .unwrap_or("");
        if tag.is_empty() || !row.get("installed").is_some_and(Value::is_boolean) {
            return Err("the CLI returned an invalid model entry".into());
        }
        inventory.insert(tag.to_owned(), row.clone());
    }
    Ok(inventory)
}

/// The first `major.minor.patch` in a text.
fn version(text: &str) -> Option<(u64, u64, u64)> {
    let bytes = text.as_bytes();
    let mut start = 0;
    while start < bytes.len() {
        // A version starts at a digit with none before it.
        if !bytes[start].is_ascii_digit() || (start > 0 && bytes[start - 1].is_ascii_digit()) {
            start += 1;
            continue;
        }
        let mut numbers = [0u64; 3];
        let mut at = start;
        let mut parsed = 0;
        while parsed < 3 {
            let digits = bytes[at..]
                .iter()
                .take_while(|b| b.is_ascii_digit())
                .count();
            if digits == 0 {
                break;
            }
            let Ok(number) = text[at..at + digits].parse() else {
                break;
            };
            numbers[parsed] = number;
            parsed += 1;
            at += digits;
            if parsed < 3 {
                if bytes.get(at) != Some(&b'.') {
                    break;
                }
                at += 1;
            }
        }
        if parsed == 3 && !bytes.get(at).is_some_and(u8::is_ascii_digit) {
            return Some((numbers[0], numbers[1], numbers[2]));
        }
        start += 1;
    }
    None
}

fn dotted((major, minor, patch): (u64, u64, u64)) -> String {
    format!("{major}.{minor}.{patch}")
}

/// The bytes of the files in a folder and below, links left out; None when part of it can't be
/// read.
pub fn folder_size(folder: &Path) -> Option<u64> {
    let mut total = 0;
    for entry in fs::read_dir(folder).ok()? {
        let entry = entry.ok()?;
        let kind = entry.file_type().ok()?;
        if kind.is_dir() {
            total += folder_size(&entry.path())?;
        } else if !kind.is_symlink() {
            total += entry.metadata().ok()?.len();
        }
    }
    Some(total)
}

/// The free bytes on the volume a folder is (or will be) on.
fn free_space(folder: &Path) -> Option<u64> {
    // For a fresh install, the volume that will hold the new models directory.
    let existing = folder.ancestors().find(|f| f.exists())?;
    let path = CString::new(existing.as_os_str().as_bytes()).ok()?;
    let mut stats: libc::statvfs = unsafe { std::mem::zeroed() };
    // SAFETY: a valid C string, and a statvfs to fill in.
    if unsafe { libc::statvfs(path.as_ptr(), &mut stats) } != 0 {
        return None;
    }
    #[allow(clippy::unnecessary_cast)]
    Some(stats.f_bavail as u64 * stats.f_frsize as u64)
}

/// One model for the Models section.
fn model_summary(
    tag: &str,
    row: &Map<String, Value>,
    loaded: Option<&HashSet<String>>,
    folders: &HashSet<PathBuf>,
    disk_sizes: &HashMap<PathBuf, Option<u64>>,
) -> Value {
    let field = |name: &str| row.get(name).unwrap_or(&Value::Null);
    let details = field("details");
    let family = details["family"]
        .as_str()
        .filter(|f| !f.is_empty())
        .unwrap_or_else(|| tag.split(':').next().unwrap_or(tag));
    let labels: Vec<&str> = match field("label") {
        Value::String(label) => vec![label.as_str()],
        Value::Array(labels) => labels.iter().filter_map(Value::as_str).collect(),
        _ => Vec::new(),
    };
    let kind = if field("model_kind") == "embedding"
        || family == "embed-gemma"
        || labels.contains(&"embeddings")
    {
        "embedding"
    } else if matches!(family, "whisper-v3" | "r2t2") {
        "transcription"
    } else if family == "d3" || labels.contains(&"decision") {
        "decision"
    } else {
        "chat"
    };
    let sizes: Vec<Option<u64>> = folders.iter().map(|f| disk_sizes[f]).collect();
    let on_disk = sizes.iter().any(|s| s.is_some_and(|s| s > 0))
        || row.get("installed") == Some(&Value::Bool(true));
    let disk_bytes = if sizes.is_empty() {
        None
    } else {
        sizes.iter().copied().sum::<Option<u64>>()
    };
    json!({
        "tag": tag,
        "family": family,
        "parameters": details["parameter_size"],
        "quantization": details["quantization_level"],
        "context": field("default_context_length"),
        "download_bytes": field("size"),
        "memory_gb": field("footprint"),
        "vision": field("vlm") == true,
        "reasoning": details["think"] == true || details["think_toggleable"] == true,
        "audio": field("asr") == true || kind == "transcription",
        "labels": labels,
        "kind": kind,
        "base_model": field("base_model"),
        "installed": field("installed"),
        "on_disk": on_disk,
        "disk_bytes": disk_bytes,
        "loaded": loaded.map(|loaded| loaded.contains(tag)),
    })
}

/// The last `max` characters of `text`.
pub fn tail(text: &str, max: usize) -> &str {
    let skip = text.chars().count().saturating_sub(max);
    text.char_indices()
        .nth(skip)
        .map_or("", |(at, _)| &text[at..])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_list_row_needs_a_tag_and_its_state() {
        let good = r#"{"models": [{"name": "a:1b", "model": "a:1b", "installed": true}]}"#;
        assert!(parse_list(good).unwrap().contains_key("a:1b"));
        assert!(parse_list(r#"{"models": [{"name": "a:1b"}]}"#).is_err());
        assert!(parse_list("not json").is_err());
    }

    #[test]
    fn tail_counts_characters() {
        assert_eq!(tail("héllo", 3), "llo");
        assert_eq!(tail("hi", 5), "hi");
    }

    #[test]
    fn versions_are_three_numbers_on_their_own() {
        assert_eq!(version("FLM v1.0.14"), Some((1, 0, 14)));
        assert_eq!(version("1.0.15"), Some((1, 0, 15)));
        assert_eq!(version("build 21.0.14.3"), Some((21, 0, 14)));
        assert_eq!(version("1.0"), None);
        assert_eq!(version("v1.0 then 2.3.4"), Some((2, 3, 4)));
        assert_eq!(version("none"), None);
    }

    #[test]
    fn a_folder_size_leaves_links_out() {
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join("a"), "12345").unwrap();
        fs::create_dir(dir.path().join("sub")).unwrap();
        fs::write(dir.path().join("sub/b"), "12").unwrap();
        std::os::unix::fs::symlink(dir.path().join("a"), dir.path().join("link")).unwrap();
        assert_eq!(folder_size(dir.path()), Some(7));
        assert_eq!(folder_size(&dir.path().join("missing")), None);
        assert!(free_space(&dir.path().join("not/yet")).is_some_and(|free| free > 0));
    }

    #[test]
    fn a_summary_names_the_kind_and_the_capabilities() {
        let row = json!({"details": {"family": "whisper-v3", "think": true}, "vlm": true,
                         "label": "asr", "installed": false, "size": 100});
        let summary = model_summary(
            "whisper-v3:turbo",
            row.as_object().unwrap(),
            None,
            &HashSet::new(),
            &HashMap::new(),
        );
        assert_eq!(summary["kind"], "transcription");
        assert_eq!(summary["audio"], true);
        assert_eq!(summary["reasoning"], true);
        assert_eq!(summary["labels"], json!(["asr"]));
        assert_eq!(summary["on_disk"], false);
        assert_eq!(summary["disk_bytes"], Value::Null);
        assert_eq!(summary["loaded"], Value::Null);
    }
}
