//! FastFlowLM's model catalog (`model_list.json`) and the folders its models are kept in.
//!
//! The catalog names every model FLM can run, installed or not. A model is installed when its
//! folder holds its files; the `flm` command decides that when it can (see `library`), and the
//! files on disk decide it when it can't.

use std::fs;
use std::path::{Component, Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::SystemTime;

use serde_json::{Map, Value};

use crate::json::is_truthy;

/// The catalog FLM ships with.
pub const BUILTIN_MODEL_LIST: &str = "/opt/fastflowlm/share/flm/model_list.json";

/// Catalog entries by tag (`family:size`).
pub type Entries = Map<String, Value>;

/// The user catalog's usual place, under the home folder: where `flm-add` keeps it.
const USER_MODEL_LIST: &str = ".config/flm/model_list.json";

/// Where the `flm` command looks for its catalog and its models: `FLM_CONFIG_PATH` and
/// `FLM_MODEL_PATH`. nektar reads the same ones, and passes them on to the commands it runs.
#[derive(Clone, Debug, Default)]
pub struct FlmPaths {
    /// the user catalog, which FLM reads in place of its built-in one
    pub config: Option<PathBuf>,
    /// the model root, in place of `~/.config/flm`
    pub model_root: Option<PathBuf>,
}

impl FlmPaths {
    pub fn from_env() -> Self {
        let var = |name: &str| {
            std::env::var_os(name)
                .filter(|p| !p.is_empty())
                .map(PathBuf::from)
        };
        Self::from_vars(
            var("FLM_CONFIG_PATH"),
            var("FLM_MODEL_PATH"),
            var("HOME").as_deref(),
        )
    }

    /// FLM reads a user catalog only when `FLM_CONFIG_PATH` names it, which a shell's startup
    /// files usually do. An app started from the desktop menu reads none of them, and FLM's
    /// built-in catalog doesn't name the models added to the user's. So without the variable,
    /// a catalog in the usual place is the one nektar uses and gives the `flm` commands.
    fn from_vars(
        config: Option<PathBuf>,
        model_root: Option<PathBuf>,
        home: Option<&Path>,
    ) -> Self {
        let usual = || {
            home.map(|home| home.join(USER_MODEL_LIST))
                .filter(|path| is_catalog(path))
        };
        Self {
            config: config.or_else(usual),
            model_root,
        }
    }
}

/// The file is a catalog: JSON with its models by family.
fn is_catalog(path: &Path) -> bool {
    fs::read(path)
        .ok()
        .and_then(|data| serde_json::from_slice::<Value>(&data).ok())
        .is_some_and(|catalog| catalog.get("models").is_some_and(Value::is_object))
}

/// FLM's built-in catalog, then the user catalog `flm-add` writes (FLM reads it only when
/// `FLM_CONFIG_PATH` names it). A later list overrides an earlier one, tag by tag.
pub fn default_model_lists(paths: &FlmPaths) -> Vec<PathBuf> {
    let mut lists = vec![PathBuf::from(BUILTIN_MODEL_LIST)];
    if let Some(user) = &paths.config
        && !lists.contains(user)
    {
        lists.push(user.clone());
    }
    lists
}

/// Where FLM keeps model folders: its model root (`FLM_MODEL_PATH`, else `~/.config/flm`) with
/// the effective catalog's `model_path` appended, then the older places, for reading only.
pub fn default_models_dirs(model_lists: &[PathBuf], paths: &FlmPaths) -> Vec<PathBuf> {
    let home = std::env::var_os("HOME")
        .map(PathBuf::from)
        .unwrap_or_default()
        .join(".config/flm");
    let custom_root = paths.model_root.clone();
    let root = custom_root.clone().unwrap_or_else(|| home.clone());

    let relative = model_lists
        .iter()
        .rev()
        .find_map(|path| {
            let data: Value = serde_json::from_slice(&fs::read(path).ok()?).ok()?;
            data.get("model_path")?.as_str().map(str::to_owned)
        })
        .unwrap_or_else(|| "models".to_owned());

    let mut dirs = vec![root.join(relative)];
    dirs.extend(custom_root);
    dirs.push(home.join("models"));
    let mut unique = Vec::new();
    for dir in dirs {
        if !unique.contains(&dir) {
            unique.push(dir);
        }
    }
    unique
}

pub struct Catalog {
    lists: Vec<PathBuf>,
    dirs: Vec<PathBuf>,
    cache: Mutex<Option<CatalogRead>>,
}

/// The entries, with the list files' modification times they were read at.
struct CatalogRead {
    read_at: Vec<Option<SystemTime>>,
    entries: Arc<Entries>,
}

impl Catalog {
    pub fn new(lists: Vec<PathBuf>, dirs: Vec<PathBuf>) -> Self {
        Self {
            lists,
            dirs,
            cache: Mutex::new(None),
        }
    }

    /// The models directory FLM downloads to; the others are only read. (The working folder
    /// when there are none, which only a test does.)
    pub fn models_dir(&self) -> &Path {
        self.dirs.first().map_or(Path::new("."), PathBuf::as_path)
    }

    /// The catalog's entries, read again when a list file changes.
    pub fn entries(&self) -> Arc<Entries> {
        let stamps: Vec<Option<SystemTime>> = self
            .lists
            .iter()
            .map(|path| fs::metadata(path).and_then(|m| m.modified()).ok())
            .collect();
        if let Some(CatalogRead { read_at, entries }) = &*self.cache.lock().unwrap()
            && *read_at == stamps
        {
            return entries.clone();
        }

        let mut entries = Entries::new();
        for (path, stamp) in self.lists.iter().zip(&stamps) {
            if stamp.is_none() {
                continue;
            }
            let Some(data) = fs::read(path)
                .ok()
                .and_then(|bytes| serde_json::from_slice::<Value>(&bytes).ok())
            else {
                continue;
            };
            let models = data.get("models").unwrap_or(&data);
            for (family, sizes) in models.as_object().into_iter().flatten() {
                for (size, entry) in sizes.as_object().into_iter().flatten() {
                    if entry.is_object() {
                        entries.insert(format!("{family}:{size}"), entry.clone());
                    }
                }
            }
        }
        let entries = Arc::new(entries);
        *self.cache.lock().unwrap() = Some(CatalogRead {
            read_at: stamps,
            entries: entries.clone(),
        });
        entries
    }

    /// The folders a model's files may be in, one per models directory. None for a name that
    /// would leave the models directory.
    pub fn model_folders(&self, entry: Option<&Value>) -> Vec<PathBuf> {
        let name = entry
            .and_then(|e| e.get("name"))
            .and_then(Value::as_str)
            .unwrap_or("");
        if name.is_empty() || name.contains(['/', '\\']) || name == "." || name == ".." {
            return Vec::new();
        }
        self.dirs.iter().map(|dir| dir.join(name)).collect()
    }

    /// Whether a model is installed, from its files on disk: the fallback for when the `flm`
    /// command can't say. A model built on a base model needs the base's files too.
    pub fn installed(&self, entry: Option<&Value>, entries: &Entries) -> bool {
        let Some(entry) = entry else { return false };
        if !self.files_present(entry) {
            return false;
        }
        let base = entry.get("base_model").filter(|b| is_truthy(b));
        let Some(base) = base else { return true };
        let Some(base_entry) = base.as_str().and_then(|tag| entries.get(tag)) else {
            return false;
        };
        !base_entry.get("base_model").is_some_and(is_truthy) && self.files_present(base_entry)
    }

    /// Every file the entry lists (or config.json, for an older custom catalog that lists none)
    /// is in one of the model's folders.
    fn files_present(&self, entry: &Value) -> bool {
        let default = Value::from(vec!["config.json"]);
        let files = entry
            .get("files")
            .filter(|f| is_truthy(f))
            .unwrap_or(&default);
        let Some(files) = files.as_array() else {
            return false;
        };
        let names: Option<Vec<&str>> = files
            .iter()
            .map(|f| f.as_str().filter(|name| is_safe_file_name(name)))
            .collect();
        let Some(names) = names else { return false };
        self.model_folders(Some(entry))
            .iter()
            .any(|folder| names.iter().all(|name| folder.join(name).is_file()))
    }
}

/// A file name relative to its model folder: no way out of it.
fn is_safe_file_name(name: &str) -> bool {
    let path = Path::new(name);
    !name.is_empty()
        && !name.contains('\\')
        && !path.is_absolute()
        && !path.components().any(|c| c == Component::ParentDir)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn entries(value: Value) -> Entries {
        value.as_object().unwrap().clone()
    }

    #[test]
    fn installed_refuses_path_tricks() {
        let dir = tempfile::tempdir().unwrap();
        fs::create_dir(dir.path().join("m")).unwrap();
        fs::write(dir.path().join("m/config.json"), "{}").unwrap();
        let catalog = Catalog::new(vec![], vec![dir.path().to_owned()]);
        let none = Entries::new();
        let folder_name = dir.path().file_name().unwrap().to_str().unwrap();

        assert!(catalog.installed(Some(&json!({"name": "m"})), &none));
        let escape = json!({"name": format!("../{folder_name}/m")});
        assert!(!catalog.installed(Some(&escape), &none));
        assert!(!catalog.installed(Some(&json!({"name": ".."})), &none));
    }

    #[test]
    fn installed_fallback_requires_the_base_and_all_final_files() {
        let dir = tempfile::tempdir().unwrap();
        let models = entries(json!({
            "base:1": {"name": "base", "files": ["config.json", "weights.bin"]},
            "draft:1": {"name": "draft", "files": ["config.json"], "base_model": "base:1"},
        }));
        for folder in ["base", "draft"] {
            fs::create_dir(dir.path().join(folder)).unwrap();
            fs::write(dir.path().join(folder).join("config.json"), "{}").unwrap();
        }
        fs::write(dir.path().join("base/weights.bin.part"), "unfinished").unwrap();
        let catalog = Catalog::new(vec![], vec![dir.path().to_owned()]);

        assert!(!catalog.installed(models.get("draft:1"), &models));
        fs::write(dir.path().join("base/weights.bin"), "finished").unwrap();
        assert!(catalog.installed(models.get("draft:1"), &models));
    }

    #[test]
    fn entries_are_read_again_when_the_list_changes() {
        let dir = tempfile::tempdir().unwrap();
        let list = dir.path().join("model_list.json");
        fs::write(&list, r#"{"models": {"a": {"1b": {"name": "A"}}}}"#).unwrap();
        let catalog = Catalog::new(vec![list.clone()], vec![]);
        assert!(catalog.entries().contains_key("a:1b"));

        std::thread::sleep(std::time::Duration::from_millis(20));
        fs::write(&list, r#"{"models": {"b": {"2b": {"name": "B"}}}}"#).unwrap();
        let read = catalog.entries();
        assert!(read.contains_key("b:2b") && !read.contains_key("a:1b"));
    }

    #[test]
    fn the_user_catalog_in_its_usual_place_stands_in_for_flm_config_path() {
        let home = std::env::temp_dir().join(format!("nektar-home-{}", std::process::id()));
        let list = home.join(USER_MODEL_LIST);
        fs::create_dir_all(list.parent().unwrap()).unwrap();

        // nothing there: FLM's built-in catalog
        assert_eq!(FlmPaths::from_vars(None, None, Some(&home)).config, None);
        // not a catalog
        fs::write(&list, "{\"model_path\": \"models\"}").unwrap();
        assert_eq!(FlmPaths::from_vars(None, None, Some(&home)).config, None);

        fs::write(&list, r#"{"model_path": "models", "models": {}}"#).unwrap();
        assert_eq!(
            FlmPaths::from_vars(None, None, Some(&home)).config,
            Some(list)
        );
        // the variable, when set, wins
        let named = PathBuf::from("/elsewhere/model_list.json");
        let paths = FlmPaths::from_vars(Some(named.clone()), None, Some(&home));
        assert_eq!(paths.config, Some(named));
    }
}
