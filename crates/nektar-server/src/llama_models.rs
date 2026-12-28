//! llama.cpp's models: Nektar's registry of them, and the router's presets written from it.
//!
//! llama.cpp has no list of installed models Nektar could read, as `flm list` is for FLM, so
//! Nektar keeps one. The store (`models` in Nektar's data folder) has a folder per model, named
//! by its id, holding a `model.json`: its name, its files (the model, and optionally a
//! projector, which lets it read pictures, and a draft for speculative decoding), where they
//! came from, what their GGUF headers say, and its run options. Files on this computer are
//! registered where they are, so their folder holds only `model.json`.
//!
//! A model is installed when its `model.json` is there and its files are, at their sizes.
//! `model.json` is written last, so a model half added never shows. Folders without one, or
//! with one that doesn't read, are left alone and not listed.
//!
//! The router reads its models from a preset file, which Nektar writes from the installed
//! models after each change (`$XDG_STATE_HOME/nektar/llama-models.ini`), with each model's run
//! options. The router reads it when it starts, and again when asked.

use std::fs;
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use parking_lot::Mutex;
use serde::{Deserialize, Serialize};

use crate::gguf::{self, Header};
use crate::llama_options::{self, ExtraOption};

/// The registration's file name in a model's folder.
const MODEL_FILE: &str = "model.json";
/// The context a model runs with when its trained one is larger: the KV cache for a 262k
/// context wouldn't fit in memory beside the model.
pub const DEFAULT_CONTEXT: u64 = 16_384;
/// The longest id.
const MAX_ID: usize = 64;
/// What a download's folder ends in, until it's installed.
const PARTIAL: &str = ".partial";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ts_rs::TS)]
#[serde(rename_all = "lowercase")]
#[ts(rename = "LlamaRole")]
pub enum Role {
    Model,
    Projector,
    Draft,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ModelFile {
    pub role: Role,
    /// absolute for files registered where they are
    pub path: PathBuf,
    pub size: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sha256: Option<String>,
    /// its header's architecture: a draft's says how it drafts
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub architecture: Option<String>,
}

impl ModelFile {
    /// How llama.cpp drafts with this draft model (`spec-type`): a multi-token-prediction head
    /// made for its model (Gemma 4's `gemma4-assistant`), or a small model of the same family.
    fn spec_type(&self) -> &'static str {
        let named_mtp = || {
            self.path
                .file_name()
                .is_some_and(|n| n.to_string_lossy().to_ascii_lowercase().contains("mtp"))
        };
        match &self.architecture {
            Some(architecture) if architecture.ends_with("-assistant") => "draft-mtp",
            None if named_mtp() => "draft-mtp",
            _ => "draft-simple",
        }
    }
}

/// Where a model's files came from.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "lowercase")]
pub enum Source {
    /// files on this computer, registered where they are
    Local,
    /// downloaded from a Hugging Face repository, at a commit, into the model's folder
    Huggingface { repo: String, revision: String },
}

/// What a model's GGUF header says about it, read when it's added.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, ts_rs::TS)]
#[ts(rename = "LlamaFacts", optional_fields)]
pub struct Facts {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub architecture: Option<String>,
    /// `general.name`
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    /// `general.basename`, such as "gemma-4"
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub base_name: Option<String>,
    /// `general.size_label`, such as "26B-A4B"
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub size_label: Option<String>,
    /// the file type llama.cpp names, such as "Q4_K_M"
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub quantization: Option<String>,
    /// the context it was trained with
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub context_length: Option<u64>,
    /// for a mixture of experts: how many, and how many each token uses
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub experts: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub experts_used: Option<u64>,
    /// its chat template turns thinking on and off (`enable_thinking`)
    #[serde(default)]
    pub thinks: bool,
    /// it holds its own multi-token-prediction head, which drafts for speculative decoding with
    /// no draft model (`{arch}.nextn_predict_layers`, as Qwen 4's and GLM's do); none: not read
    /// yet, in a model added before Nektar read it, and read when the models are next listed
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub drafter: Option<bool>,
}

/// How a model runs, set in the Models view. Those a `model.json` leaves out are the defaults.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RunOptions {
    /// the context size the router gives it (`ctx-size`)
    pub context: u64,
    /// what its KV cache holds each number in
    #[serde(default)]
    pub kv_cache: KvCache,
    /// where it runs
    #[serde(default)]
    pub device: Device,
    /// speculative decoding with its draft model, or with its own drafter when it has no draft
    /// model
    #[serde(default)]
    pub speculative: bool,
    /// any other llama-server options, checked against its `--help`
    #[serde(default)]
    pub extra: Vec<ExtraOption>,
}

impl RunOptions {
    /// A new model's: its trained context, or [`DEFAULT_CONTEXT`] when that's larger.
    fn for_model(facts: &Facts) -> Self {
        Self {
            context: facts
                .context_length
                .map_or(DEFAULT_CONTEXT, |trained| trained.min(DEFAULT_CONTEXT)),
            kv_cache: KvCache::default(),
            device: Device::default(),
            speculative: false,
            extra: Vec::new(),
        }
    }
}

/// A KV cache's numbers: 16 bits, or quantized to 8 or 4, which takes a half or a quarter of
/// the memory. llama.cpp turns flash attention on for a quantized one.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, ts_rs::TS)]
pub enum KvCache {
    #[default]
    #[serde(rename = "f16")]
    F16,
    #[serde(rename = "q8_0")]
    Q8,
    #[serde(rename = "q4_0")]
    Q4,
}

impl KvCache {
    /// llama.cpp's name for it (`cache-type-k`, `cache-type-v`).
    fn name(self) -> &'static str {
        match self {
            KvCache::F16 => "f16",
            KvCache::Q8 => "q8_0",
            KvCache::Q4 => "q4_0",
        }
    }
}

/// Where a model runs: on the GPU, or all on the CPU (`device = none`), for one the GPU
/// can't map.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Device {
    #[default]
    Gpu,
    Cpu,
}

/// The smallest context a model can be given.
pub const MIN_CONTEXT: u64 = 512;
/// The largest, for a model whose header doesn't say what it was trained with.
const MAX_CONTEXT: u64 = 1 << 20;

/// A model's `model.json`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Registration {
    /// its name in the API, and its folder's
    pub id: String,
    /// what the page shows
    pub name: String,
    pub files: Vec<ModelFile>,
    pub source: Source,
    pub facts: Facts,
    pub options: RunOptions,
    /// when it was added, in seconds since 1970
    pub added: u64,
}

impl Registration {
    pub fn file(&self, role: Role) -> Option<&ModelFile> {
        self.files.iter().find(|f| f.role == role)
    }

    pub fn size(&self) -> u64 {
        self.files.iter().map(|f| f.size).sum()
    }

    /// Whether its model file drafts for itself, with no draft model.
    pub fn drafts_itself(&self) -> bool {
        self.facts.drafter == Some(true)
    }

    /// The files that aren't there at their sizes.
    pub fn missing(&self) -> Vec<&Path> {
        self.files
            .iter()
            .filter(|f| fs::metadata(&f.path).map_or(true, |m| m.len() != f.size))
            .map(|f| f.path.as_path())
            .collect()
    }
}

/// A GGUF file in a folder, for picking the files of a model to add.
#[derive(Debug, Clone, PartialEq, Serialize, ts_rs::TS)]
#[ts(rename = "LlamaCandidate")]
pub struct Candidate {
    pub path: PathBuf,
    pub name: String,
    pub size: u64,
    /// what it looks like: a model, a projector or a draft; None when its header doesn't read
    pub role: Option<Role>,
    pub facts: Facts,
    /// the parts of a model split in several files, the first one included; empty otherwise
    #[serde(skip_serializing_if = "Vec::is_empty")]
    #[ts(as = "Option<Vec<PathBuf>>", optional)]
    pub parts: Vec<PathBuf>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub error: Option<String>,
    /// the id it could be added under
    pub suggested_id: String,
}

/// A folder's GGUF files and the folders in it.
#[derive(Debug, Clone, PartialEq, Serialize, ts_rs::TS)]
#[ts(rename = "LlamaFolder")]
pub struct Folder {
    pub dir: PathBuf,
    pub parent: Option<PathBuf>,
    pub dirs: Vec<String>,
    pub files: Vec<Candidate>,
}

/// What adding files on this computer asks for.
#[derive(Debug, Clone, Deserialize, ts_rs::TS)]
#[ts(rename = "LocalLlamaModel", optional_fields)]
pub struct LocalModel {
    pub id: String,
    #[serde(default)]
    pub name: Option<String>,
    pub model: PathBuf,
    #[serde(default)]
    pub projector: Option<PathBuf>,
    #[serde(default)]
    pub draft: Option<PathBuf>,
}

/// The store and the preset file. The store can move: it's a setting.
pub struct LlamaModels {
    store: Mutex<PathBuf>,
    presets: PathBuf,
}

impl LlamaModels {
    pub fn new(store: PathBuf, presets: PathBuf) -> Self {
        Self {
            store: Mutex::new(store),
            presets,
        }
    }

    pub fn store(&self) -> PathBuf {
        self.store.lock().clone()
    }

    /// Keeps the models in `store` from now on. Those in the old one stay there.
    pub fn set_store(&self, store: PathBuf) {
        *self.store.lock() = store;
    }

    pub fn presets(&self) -> &Path {
        &self.presets
    }

    /// The registered models, installed or not, by id.
    pub fn list(&self) -> Vec<Registration> {
        let Ok(entries) = fs::read_dir(self.store()) else {
            return Vec::new();
        };
        let mut models: Vec<Registration> = entries
            .flatten()
            .filter_map(|entry| {
                let folder = entry.file_name().into_string().ok()?;
                let bytes = fs::read(entry.path().join(MODEL_FILE)).ok()?;
                let mut model: Registration = serde_json::from_slice(&bytes).ok()?;
                if model.id != folder {
                    return None;
                }
                read_drafter(&entry.path(), &mut model);
                Some(model)
            })
            .collect();
        models.sort_by(|a, b| a.id.cmp(&b.id));
        models
    }

    pub fn get(&self, id: &str) -> Option<Registration> {
        if check_id(id).is_err() {
            return None;
        }
        self.list().into_iter().find(|m| m.id == id)
    }

    /// Registers files on this computer where they are. `taken` says whether another runner
    /// already has a model by that id.
    pub fn add_local(
        &self,
        request: &LocalModel,
        taken: impl Fn(&str) -> bool,
    ) -> Result<Registration, RegistryError> {
        self.check_new_id(&request.id, taken)
            .map_err(RegistryError::Invalid)?;
        let folder = self.store().join(&request.id);

        let model = examine(&request.model).map_err(RegistryError::Invalid)?;
        if model.role == Some(Role::Projector) {
            return Err(RegistryError::Invalid(format!(
                "{} is a projector, which goes with a model; it isn't a model itself.",
                model.name
            )));
        }
        let mut files = Vec::new();
        let parts = if model.parts.is_empty() {
            vec![model.path.clone()]
        } else {
            model.parts.clone()
        };
        for path in parts {
            // (a file the request names: that it can't be read is the request's fault)
            let size = fs::metadata(&path)
                .map_err(|e| RegistryError::Invalid(unreadable(&path, &e)))?
                .len();
            files.push(ModelFile {
                role: Role::Model,
                path,
                size,
                sha256: None,
                architecture: model.facts.architecture.clone(),
            });
        }
        if let Some(path) = &request.projector {
            let projector = examine(path).map_err(RegistryError::Invalid)?;
            if projector.role != Some(Role::Projector) {
                return Err(RegistryError::Invalid(format!(
                    "{} isn't a projector (an mmproj file).",
                    projector.name
                )));
            }
            files.push(ModelFile {
                role: Role::Projector,
                path: projector.path,
                size: projector.size,
                sha256: None,
                architecture: projector.facts.architecture,
            });
        }
        if let Some(path) = &request.draft {
            let draft = examine(path).map_err(RegistryError::Invalid)?;
            if draft.role == Some(Role::Projector) {
                return Err(RegistryError::Invalid(format!(
                    "{} is a projector, not a draft model.",
                    draft.name
                )));
            }
            files.push(ModelFile {
                role: Role::Draft,
                path: draft.path,
                size: draft.size,
                sha256: None,
                architecture: draft.facts.architecture,
            });
        }

        let name = request
            .name
            .as_deref()
            .map(str::trim)
            .filter(|n| !n.is_empty())
            .map(str::to_owned)
            .or_else(|| model.facts.name.clone())
            .unwrap_or_else(|| request.id.clone());
        let registration = Registration {
            id: request.id.clone(),
            name,
            files,
            source: Source::Local,
            options: RunOptions::for_model(&model.facts),
            facts: model.facts,
            added: SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map_or(0, |d| d.as_secs()),
        };
        fs::create_dir_all(&folder).map_err(|e| unwritable(&folder, &e))?;
        let json = serde_json::to_vec_pretty(&registration).expect("a registration serializes");
        write_atomically(&folder.join(MODEL_FILE), &json)
            .map_err(|e| unwritable(&folder.join(MODEL_FILE), &e))?;
        self.write_presets()?;
        Ok(registration)
    }

    /// Whether a new model can have `id`; if not, why not. `taken` says whether another
    /// runner already has a model by that id.
    pub fn check_new_id(&self, id: &str, taken: impl Fn(&str) -> bool) -> Result<(), String> {
        check_id(id)?;
        if id.ends_with(PARTIAL) {
            return Err(format!(
                "A name ending in {PARTIAL} is a download's. Choose another."
            ));
        }
        if taken(id) {
            return Err(format!(
                "FastFlowLM has a model called {id}. Choose another name."
            ));
        }
        if self.store().join(id).join(MODEL_FILE).exists() {
            return Err(format!(
                "There is already a model called {id}. Choose another name."
            ));
        }
        Ok(())
    }

    /// The folder a download of `id` goes into until it's installed.
    pub fn partial_folder(&self, id: &str) -> PathBuf {
        self.store().join(format!("{id}{PARTIAL}"))
    }

    /// Installs a finished download: reads the model's header, writes `model.json` in the
    /// download's folder with the files where they'll be, and renames the folder to the
    /// model's. `files` are the downloaded files, by name, with their roles and checksums.
    pub fn install_download(
        &self,
        id: &str,
        name: Option<&str>,
        source: Source,
        files: &[(Role, String, Option<String>)],
    ) -> Result<Registration, RegistryError> {
        let partial = self.partial_folder(id);
        let folder = self.store().join(id);
        if folder.exists() {
            return Err(RegistryError::Invalid(format!(
                "{} is there already. Choose another name.",
                folder.display()
            )));
        }
        let mut registered = Vec::new();
        let mut facts = None;
        for (role, file_name, sha256) in files {
            let path = partial.join(file_name);
            let size = fs::metadata(&path)
                .map_err(|e| RegistryError::Failed(unreadable(&path, &e)))?
                .len();
            let architecture = match gguf::read(&path) {
                Ok(header) => {
                    if *role == Role::Model && facts.is_none() {
                        facts = Some(facts_of(&header));
                    }
                    header.str("general.architecture").map(str::to_owned)
                }
                Err(e) if *role == Role::Model && facts.is_none() => {
                    return Err(RegistryError::Invalid(format!(
                        "{file_name} isn't a GGUF model: {e}"
                    )));
                }
                Err(_) => None,
            };
            registered.push(ModelFile {
                role: *role,
                path: folder.join(file_name),
                size,
                sha256: sha256.clone(),
                architecture,
            });
        }
        let facts = facts
            .ok_or_else(|| RegistryError::Invalid("A download needs a model file.".to_owned()))?;
        let name = name
            .map(str::trim)
            .filter(|n| !n.is_empty())
            .map(str::to_owned)
            .or_else(|| facts.name.clone())
            .unwrap_or_else(|| id.to_owned());
        let registration = Registration {
            id: id.to_owned(),
            name,
            files: registered,
            source,
            options: RunOptions::for_model(&facts),
            facts,
            added: SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map_or(0, |d| d.as_secs()),
        };
        let json = serde_json::to_vec_pretty(&registration).expect("a registration serializes");
        let file = partial.join(MODEL_FILE);
        write_atomically(&file, &json).map_err(|e| unwritable(&file, &e))?;
        fs::rename(&partial, &folder).map_err(|e| unwritable(&folder, &e))?;
        self.write_presets()?;
        Ok(registration)
    }

    /// Forgets a model. Files registered where they are stay there, and only its folder in
    /// the store goes; a downloaded model's folder goes with its files.
    pub fn remove(&self, id: &str) -> Result<Registration, RegistryError> {
        let model = self.get(id).ok_or_else(|| no_model(id))?;
        let folder = self.store().join(id);
        let file = folder.join(MODEL_FILE);
        // first, so a model half removed is never listed
        fs::remove_file(&file).map_err(|e| unwritable(&file, &e))?;
        match model.source {
            Source::Huggingface { .. } => {
                fs::remove_dir_all(&folder).map_err(|e| unwritable(&folder, &e))?;
            }
            // empty now, unless something else was put there, which stays
            Source::Local => {
                let _ = fs::remove_dir(&folder);
            }
        }
        self.write_presets()?;
        Ok(model)
    }

    /// Gives a model new run options, checked against its files, and writes the presets.
    /// Answers its registration as it was.
    pub fn set_options(
        &self,
        id: &str,
        options: RunOptions,
    ) -> Result<Registration, RegistryError> {
        let mut model = self.get(id).ok_or_else(|| no_model(id))?;
        check_options(&model, &options).map_err(RegistryError::Invalid)?;
        let old = model.clone();
        model.options = options;
        let file = self.store().join(id).join(MODEL_FILE);
        let json = serde_json::to_vec_pretty(&model).expect("a registration serializes");
        write_atomically(&file, &json).map_err(|e| unwritable(&file, &e))?;
        self.write_presets()?;
        Ok(old)
    }

    /// The router's presets: a section per installed model, named by its id.
    pub fn presets_text(&self) -> String {
        let mut text = String::from(
            "; llama-server's models, written by Nektar from its models folder.\n\
             ; Nektar rewrites this file when its models or their run options change: change them there.\n",
        );
        for model in self.list() {
            if !model.missing().is_empty() {
                continue;
            }
            let Some(file) = model.file(Role::Model) else {
                continue;
            };
            text.push_str(&format!("\n[{}]\n", model.id));
            text.push_str(&format!("model = {}\n", file.path.display()));
            if let Some(projector) = model.file(Role::Projector) {
                text.push_str(&format!("mmproj = {}\n", projector.path.display()));
            }
            text.push_str(&format!("ctx-size = {}\n", model.options.context));
            text.push_str(&options_text(&model));
        }
        text
    }

    /// Writes the presets file from the store.
    pub fn write_presets(&self) -> Result<(), RegistryError> {
        if let Some(dir) = self.presets.parent() {
            fs::create_dir_all(dir).map_err(|e| unwritable(dir, &e))?;
        }
        write_atomically(&self.presets, self.presets_text().as_bytes())
            .map_err(|e| unwritable(&self.presets, &e))
    }

    /// Whether the preset file says what the store does.
    pub fn presets_current(&self) -> bool {
        fs::read_to_string(&self.presets).is_ok_and(|text| text == self.presets_text())
    }
}

/// The preset lines for a model's run options, past its context: those that aren't
/// llama.cpp's defaults.
fn options_text(model: &Registration) -> String {
    let options = &model.options;
    let mut lines = Vec::new();
    if options.kv_cache != KvCache::F16 {
        let kind = options.kv_cache.name();
        lines.push(format!("cache-type-k = {kind}"));
        lines.push(format!("cache-type-v = {kind}"));
    }
    if options.device == Device::Cpu {
        lines.push("device = none".to_owned());
    }
    if options.speculative {
        if let Some(draft) = model.file(Role::Draft) {
            lines.push(format!("spec-type = {}", draft.spec_type()));
            lines.push(format!("spec-draft-model = {}", draft.path.display()));
        } else if model.drafts_itself() {
            // its own head drafts: no second model to load
            lines.push("spec-type = draft-mtp".to_owned());
        }
    }
    lines.extend(
        options
            .extra
            .iter()
            // checked when they were set; a model.json changed by hand could have anything
            .filter(|o| o.fits_a_preset())
            .map(ExtraOption::preset_line),
    );
    lines.iter().map(|line| format!("{line}\n")).collect()
}

/// Whether a model can run with `options`; if not, why not. The extra options were checked
/// against llama-server's when they were read.
pub fn check_options(model: &Registration, options: &RunOptions) -> Result<(), String> {
    let largest = model.facts.context_length.unwrap_or(MAX_CONTEXT);
    if !(MIN_CONTEXT..=largest).contains(&options.context) {
        return Err(format!(
            "The context must be between {MIN_CONTEXT} and {largest} tokens{}.",
            if model.facts.context_length.is_some() {
                ", the one it was trained with"
            } else {
                ""
            }
        ));
    }
    if options.speculative && model.file(Role::Draft).is_none() && !model.drafts_itself() {
        return Err(
            "Speculative decoding needs a draft model or a model that drafts for itself, \
             and this model is neither."
                .to_owned(),
        );
    }
    Ok(())
}

/// An id is its folder's name and its section in the presets: lower case letters, digits and
/// `.`, `_`, `-` and `:`, starting with a letter or digit.
pub fn check_id(id: &str) -> Result<(), String> {
    let allowed = |c: char| c.is_ascii_lowercase() || c.is_ascii_digit() || ".-_:".contains(c);
    let starts_well = id
        .chars()
        .next()
        .is_some_and(|c| c.is_ascii_lowercase() || c.is_ascii_digit());
    if id.len() > MAX_ID || !starts_well || !id.chars().all(allowed) {
        return Err(format!(
            "A model's name in the API is up to {MAX_ID} lower case letters, digits, dots, \
             dashes, underscores and colons, starting with a letter or digit."
        ));
    }
    Ok(())
}

/// An id for a model to add: from its header's base name and size label ("gemma-4" and
/// "26B-A4B": `gemma-4-26b-a4b`) when it has both, else from its file name.
fn suggested_id(facts: &Facts, name: &str) -> String {
    match (&facts.base_name, &facts.size_label) {
        (Some(base), Some(size)) => id_from_name(&format!("{base}-{size}")),
        _ => id_from_name(name),
    }
}

/// An id made from a file name: lower case, without `.gguf` or a split's part number, and
/// with other characters made dashes.
pub fn id_from_name(file_name: &str) -> String {
    let stem = file_name.strip_suffix(".gguf").unwrap_or(file_name);
    let stem = split_part(stem).map_or(stem, |(base, _, _)| base);
    let mut id = String::new();
    for c in stem.chars() {
        let c = c.to_ascii_lowercase();
        if c.is_ascii_lowercase() || c.is_ascii_digit() || ".-_".contains(c) {
            id.push(c);
        } else if !id.ends_with('-') {
            id.push('-');
        }
    }
    let id = id.trim_matches(|c: char| !c.is_ascii_alphanumeric());
    id.chars().take(MAX_ID).collect()
}

/// A split model's part: the stem without `-00001-of-00003`, the part and the count.
fn split_part(stem: &str) -> Option<(&str, u32, u32)> {
    let (rest, count) = stem.rsplit_once("-of-")?;
    let (base, part) = rest.rsplit_once('-')?;
    let digits = |s: &str| s.len() == 5 && s.bytes().all(|b| b.is_ascii_digit());
    if !digits(part) || !digits(count) {
        return None;
    }
    Some((base, part.parse().ok()?, count.parse().ok()?))
}

/// The GGUF files and folders in `dir`, hidden ones left out.
pub fn browse(dir: &Path) -> Result<Folder, String> {
    if !dir.is_absolute() {
        return Err("Give a folder's full path.".to_owned());
    }
    let dir = dir.canonicalize().map_err(|e| unreadable(dir, &e))?;
    let entries = fs::read_dir(&dir).map_err(|e| unreadable(&dir, &e))?;
    let mut dirs = Vec::new();
    let mut files = Vec::new();
    for entry in entries.flatten() {
        let Ok(name) = entry.file_name().into_string() else {
            continue;
        };
        if name.starts_with('.') {
            continue;
        }
        let path = entry.path();
        if path.is_dir() {
            dirs.push(name);
        } else if name.ends_with(".gguf") && is_listed_part(&name) {
            files.push(examine(&path).unwrap_or_else(|error| Candidate {
                path: path.clone(),
                suggested_id: suggested_id(&Facts::default(), &name),
                name,
                size: 0,
                role: None,
                facts: Facts::default(),
                parts: Vec::new(),
                error: Some(error),
            }));
        }
    }
    dirs.sort_by_key(|name| name.to_lowercase());
    files.sort_by_key(|file| file.name.to_lowercase());
    Ok(Folder {
        parent: dir.parent().map(Path::to_owned),
        dir,
        dirs,
        files,
    })
}

/// A split model shows as its first part only.
fn is_listed_part(file_name: &str) -> bool {
    let stem = file_name.strip_suffix(".gguf").unwrap_or(file_name);
    split_part(stem).is_none_or(|(_, part, _)| part == 1)
}

/// A GGUF file: what its header says it is.
pub fn examine(path: &Path) -> Result<Candidate, String> {
    if !path.is_absolute() {
        return Err(format!("{} isn't a full path.", path.display()));
    }
    let metadata = fs::metadata(path).map_err(|e| unreadable(path, &e))?;
    if !metadata.is_file() {
        return Err(format!("{} isn't a file.", path.display()));
    }
    let name = path
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    let header = gguf::read(path).map_err(|e| format!("{name} isn't a GGUF model: {e}"))?;
    let parts = split_parts(path, &name)?;
    let size = if parts.is_empty() {
        metadata.len()
    } else {
        parts
            .iter()
            .filter_map(|p| fs::metadata(p).ok())
            .map(|m| m.len())
            .sum()
    };
    let facts = facts_of(&header);
    Ok(Candidate {
        role: Some(role_of(&header, &name)),
        suggested_id: suggested_id(&facts, &name),
        facts,
        path: path.to_owned(),
        name,
        size,
        parts,
        error: None,
    })
}

/// A split model's parts, from its first; empty for a model in one file.
fn split_parts(path: &Path, name: &str) -> Result<Vec<PathBuf>, String> {
    let stem = name.strip_suffix(".gguf").unwrap_or(name);
    let Some((base, part, count)) = split_part(stem) else {
        return Ok(Vec::new());
    };
    if part != 1 {
        return Err(format!(
            "{name} is part {part} of a model in {count} files: choose the first part."
        ));
    }
    let dir = path.parent().unwrap_or(Path::new("/"));
    let parts: Vec<PathBuf> = (1..=count)
        .map(|n| dir.join(format!("{base}-{n:05}-of-{count:05}.gguf")))
        .collect();
    if let Some(missing) = parts.iter().find(|p| !p.is_file()) {
        return Err(format!(
            "{name} is the first of {count} parts, and {} isn't there.",
            missing.display()
        ));
    }
    Ok(parts)
}

/// A projector says so in its header. A draft is a model whose architecture is an assistant
/// to another (Gemma 4's MTP drafts), or whose file name says draft or MTP.
fn role_of(header: &Header, file_name: &str) -> Role {
    let architecture = header.str("general.architecture").unwrap_or_default();
    if header.str("general.type") == Some("mmproj") || architecture == "clip" {
        return Role::Projector;
    }
    let lower = file_name.to_ascii_lowercase();
    if architecture.ends_with("-assistant") || lower.contains("draft") || lower.contains("mtp") {
        return Role::Draft;
    }
    Role::Model
}

fn facts_of(header: &Header) -> Facts {
    let architecture = header.str("general.architecture").map(str::to_owned);
    let arch_key = |key: &str| {
        architecture
            .as_deref()
            .and_then(|arch| header.u64(&format!("{arch}.{key}")))
    };
    Facts {
        name: header.str("general.name").map(str::to_owned),
        base_name: header.str("general.basename").map(str::to_owned),
        size_label: header.str("general.size_label").map(str::to_owned),
        quantization: header
            .u64("general.file_type")
            .and_then(gguf::file_type_name)
            .map(str::to_owned),
        context_length: arch_key("context_length"),
        experts: arch_key("expert_count").filter(|&n| n > 1),
        experts_used: arch_key("expert_used_count").filter(|&n| n > 0),
        thinks: header
            .str("tokenizer.chat_template")
            .is_some_and(|t| t.contains("enable_thinking")),
        drafter: Some(arch_key("nextn_predict_layers").is_some_and(|n| n > 0)),
        architecture,
    }
}

/// Reads whether a model added before Nektar read it drafts for itself, from its model file's
/// header, and keeps the answer in its `model.json`: once, as the header can take a while.
fn read_drafter(folder: &Path, model: &mut Registration) {
    if model.facts.drafter.is_some() {
        return;
    }
    let Some(header) = model
        .file(Role::Model)
        .and_then(|f| gguf::read(&f.path).ok())
    else {
        return;
    };
    model.facts.drafter = facts_of(&header).drafter;
    let json = serde_json::to_vec_pretty(&model).expect("a registration serializes");
    // not kept: read again next time
    let _ = write_atomically(&folder.join(MODEL_FILE), &json);
}

/// Writes a file whole or not at all: to a file beside it, then renamed over it.
fn write_atomically(path: &Path, bytes: &[u8]) -> io::Result<()> {
    let name = path
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    let temporary = path.with_file_name(format!(".{name}.partial"));
    let mut file = fs::File::create(&temporary)?;
    file.write_all(bytes)?;
    file.sync_all()?;
    fs::rename(&temporary, path)
}

fn unreadable(path: &Path, error: &io::Error) -> String {
    format!("Couldn't read {}: {error}", path.display())
}

fn unwritable(path: &Path, error: &io::Error) -> RegistryError {
    RegistryError::Failed(format!("Couldn't write {}: {error}", path.display()))
}

fn no_model(id: &str) -> RegistryError {
    RegistryError::Missing(format!("There is no llama.cpp model called {id}."))
}

/// Why the registry couldn't do what it was asked.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RegistryError {
    /// what was asked for can't be: a name that is taken, a file that isn't a model
    Invalid(String),
    /// there is no model by that id
    Missing(String),
    /// Nektar couldn't read or write its own files
    Failed(String),
}

impl RegistryError {
    /// The HTTP status that says which it is.
    pub fn status(&self) -> StatusCode {
        match self {
            Self::Invalid(_) => StatusCode::BAD_REQUEST,
            Self::Missing(_) => StatusCode::NOT_FOUND,
            Self::Failed(_) => StatusCode::INTERNAL_SERVER_ERROR,
        }
    }
}

impl std::fmt::Display for RegistryError {
    fn fmt(&self, out: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let (Self::Invalid(why) | Self::Missing(why) | Self::Failed(why)) = self;
        out.write_str(why)
    }
}

impl std::error::Error for RegistryError {}

impl IntoResponse for RegistryError {
    fn into_response(self) -> Response {
        crate::json::error(self.status(), self.to_string())
    }
}

/// The registry as the page lists it: each model with whether its files are there.
pub fn page_listing(models: &[Registration]) -> Vec<serde_json::Value> {
    models
        .iter()
        .map(|model| {
            let mut entry = serde_json::to_value(model).expect("a registration serializes");
            let missing: Vec<String> = model
                .missing()
                .iter()
                .map(|p| p.display().to_string())
                .collect();
            entry["installed"] = serde_json::json!(missing.is_empty());
            entry["missing"] = serde_json::json!(missing);
            entry["size"] = serde_json::json!(model.size());
            // the extra options as they're typed in the page
            entry["options"]["extra_args"] =
                serde_json::json!(llama_options::command_line(&model.options.extra));
            entry
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;
    use crate::gguf::testing::header;

    fn gguf(dir: &Path, name: &str, pairs: &[(&str, serde_json::Value)]) -> PathBuf {
        let path = dir.join(name);
        fs::write(&path, header(pairs)).unwrap();
        path
    }

    fn gemma(dir: &Path) -> PathBuf {
        gguf(
            dir,
            "gemma-4-26B-A4B-it-Q4_K_M.gguf",
            &[
                ("general.architecture", json!("gemma4")),
                ("general.name", json!("Gemma 4 26B A4B")),
                ("general.size_label", json!("26B-A4B")),
                ("general.file_type", json!(15)),
                ("gemma4.context_length", json!(262_144)),
                ("gemma4.expert_count", json!(128)),
                ("gemma4.expert_used_count", json!(8)),
                (
                    "tokenizer.chat_template",
                    json!("{% if enable_thinking %}…"),
                ),
            ],
        )
    }

    fn mmproj(dir: &Path) -> PathBuf {
        gguf(
            dir,
            "mmproj-gemma-4-BF16.gguf",
            &[
                ("general.architecture", json!("clip")),
                ("general.type", json!("mmproj")),
                ("general.file_type", json!(32)),
            ],
        )
    }

    fn mtp(dir: &Path) -> PathBuf {
        gguf(
            dir,
            "mtp-gemma-4-26B-A4B-it.gguf",
            &[("general.architecture", json!("gemma4-assistant"))],
        )
    }

    fn registry(dir: &Path) -> LlamaModels {
        LlamaModels::new(dir.join("store"), dir.join("state/llama-models.ini"))
    }

    fn request(id: &str, model: PathBuf) -> LocalModel {
        LocalModel {
            id: id.to_owned(),
            name: None,
            model,
            projector: None,
            draft: None,
        }
    }

    #[test]
    fn a_failure_says_whether_the_request_or_nektar_is_at_fault() {
        let dir = tempfile::tempdir().unwrap();
        let model = gemma(dir.path());
        // a file where the store's folder would go: nothing can be written there
        fs::write(dir.path().join("store"), b"").unwrap();
        let models = registry(dir.path());

        let failed = models
            .add_local(&request("gemma", model.clone()), |_| false)
            .unwrap_err();
        assert!(matches!(failed, RegistryError::Failed(_)), "{failed:?}");
        assert_eq!(failed.status(), StatusCode::INTERNAL_SERVER_ERROR);

        let refused = models
            .add_local(&request("Gemma", model), |_| false)
            .unwrap_err();
        assert_eq!(refused.status(), StatusCode::BAD_REQUEST, "{refused:?}");
        let nobody = models.remove("nobody").unwrap_err();
        assert_eq!(nobody.status(), StatusCode::NOT_FOUND, "{nobody:?}");
    }

    #[test]
    fn a_panic_while_holding_a_lock_leaves_it_usable() {
        let dir = tempfile::tempdir().unwrap();
        let models = registry(dir.path());
        let panicked = std::thread::scope(|scope| {
            let holding = scope.spawn(|| {
                let _held = models.store.lock();
                panic!("while holding the lock");
            });
            holding.join()
        });
        assert!(panicked.is_err());
        assert_eq!(models.store(), dir.path().join("store"));
    }

    #[test]
    fn local_files_are_registered_where_they_are() {
        let dir = tempfile::tempdir().unwrap();
        let models = registry(dir.path());
        let mut add = request("gemma4-26b", gemma(dir.path()));
        add.projector = Some(mmproj(dir.path()));
        add.draft = Some(mtp(dir.path()));
        let added = models.add_local(&add, |_| false).unwrap();

        assert_eq!(added.name, "Gemma 4 26B A4B");
        assert_eq!(added.source, Source::Local);
        assert_eq!(
            added.files.iter().map(|f| f.role).collect::<Vec<_>>(),
            [Role::Model, Role::Projector, Role::Draft]
        );
        assert_eq!(
            added.file(Role::Model).unwrap().path,
            dir.path().join("gemma-4-26B-A4B-it-Q4_K_M.gguf")
        );
        assert_eq!(added.facts.quantization.as_deref(), Some("Q4_K_M"));
        assert_eq!(added.facts.size_label.as_deref(), Some("26B-A4B"));
        assert_eq!(added.facts.context_length, Some(262_144));
        assert_eq!(added.facts.experts, Some(128));
        assert!(added.facts.thinks);
        assert_eq!(
            added.options.context, DEFAULT_CONTEXT,
            "not the trained 262k"
        );

        // its folder holds only model.json, and the files stay where they are
        let folder: Vec<_> = fs::read_dir(dir.path().join("store/gemma4-26b"))
            .unwrap()
            .map(|e| e.unwrap().file_name())
            .collect();
        assert_eq!(folder, ["model.json"]);
        assert_eq!(models.list(), std::slice::from_ref(&added));
        assert_eq!(models.get("gemma4-26b"), Some(added));
    }

    #[test]
    fn the_presets_name_each_installed_model_s_files() {
        let dir = tempfile::tempdir().unwrap();
        let models = registry(dir.path());
        let model = gemma(dir.path());
        let mut add = request("gemma4-26b", model.clone());
        add.projector = Some(mmproj(dir.path()));
        add.draft = Some(mtp(dir.path()));
        models.add_local(&add, |_| false).unwrap();

        let presets = fs::read_to_string(dir.path().join("state/llama-models.ini")).unwrap();
        let section = format!(
            "\n[gemma4-26b]\nmodel = {}\nmmproj = {}\nctx-size = 16384\n",
            model.display(),
            dir.path().join("mmproj-gemma-4-BF16.gguf").display()
        );
        assert!(presets.ends_with(&section), "{presets}");
        assert!(models.presets_current());

        // a model whose files went away isn't given to the router
        fs::remove_file(&model).unwrap();
        assert!(!models.presets_text().contains("[gemma4-26b]"));
        assert!(!models.presets_current());
        assert_eq!(models.list()[0].missing(), [model.as_path()]);
    }

    #[test]
    fn run_options_go_into_the_preset() {
        let dir = tempfile::tempdir().unwrap();
        let models = registry(dir.path());
        let mut add = request("gemma", gemma(dir.path()));
        add.draft = Some(mtp(dir.path()));
        let added = models.add_local(&add, |_| false).unwrap();
        assert_eq!(
            added.file(Role::Draft).unwrap().architecture.as_deref(),
            Some("gemma4-assistant")
        );
        let options = RunOptions {
            context: 32_768,
            kv_cache: KvCache::Q4,
            device: Device::Cpu,
            speculative: true,
            extra: vec![ExtraOption {
                option: "--temp".into(),
                value: Some("0.6".into()),
            }],
        };
        let old = models.set_options("gemma", options.clone()).unwrap();
        assert_eq!(old.options, added.options);
        assert_eq!(models.get("gemma").unwrap().options, options);
        let presets = fs::read_to_string(models.presets()).unwrap();
        assert!(
            presets.ends_with(&format!(
                "ctx-size = 32768\ncache-type-k = q4_0\ncache-type-v = q4_0\ndevice = none\n\
                 spec-type = draft-mtp\nspec-draft-model = {}\ntemp = 0.6\n",
                dir.path().join("mtp-gemma-4-26B-A4B-it.gguf").display()
            )),
            "{presets}"
        );

        // a model.json from before the run options reads with their defaults
        let file = dir.path().join("store/gemma/model.json");
        let mut json: serde_json::Value =
            serde_json::from_slice(&fs::read(&file).unwrap()).unwrap();
        json["options"] = json!({"context": 4096});
        fs::write(&file, json.to_string()).unwrap();
        let read = models.get("gemma").unwrap();
        assert_eq!(read.options.kv_cache, KvCache::F16);
        assert!(!read.options.speculative && read.options.extra.is_empty());
        assert!(models.presets_text().ends_with("ctx-size = 4096\n"));
    }

    #[test]
    fn a_model_with_its_own_drafter_decodes_speculatively_without_a_draft_model() {
        let dir = tempfile::tempdir().unwrap();
        let models = registry(dir.path());
        let qwen = gguf(
            dir.path(),
            "Qwen4-35B-A3B-Q4_K_M.gguf",
            &[
                ("general.architecture", json!("qwen4moe")),
                ("qwen4moe.context_length", json!(1_048_576)),
                ("qwen4moe.nextn_predict_layers", json!(1)),
            ],
        );
        let added = models
            .add_local(&request("qwen4", qwen), |_| false)
            .unwrap();
        assert_eq!(added.facts.drafter, Some(true));
        let options = RunOptions {
            speculative: true,
            ..added.options.clone()
        };
        models.set_options("qwen4", options).unwrap();
        let presets = fs::read_to_string(models.presets()).unwrap();
        assert!(
            presets.ends_with("ctx-size = 16384\nspec-type = draft-mtp\n"),
            "{presets}"
        );

        // a model with none, as Gemma's file is, says so
        let plain = models
            .add_local(&request("gemma", gemma(dir.path())), |_| false)
            .unwrap();
        assert_eq!(plain.facts.drafter, Some(false));

        // a model added before Nektar read it is read when listed, and its answer kept
        let file = dir.path().join("store/qwen4/model.json");
        let mut json: serde_json::Value =
            serde_json::from_slice(&fs::read(&file).unwrap()).unwrap();
        json["facts"].as_object_mut().unwrap().remove("drafter");
        fs::write(&file, json.to_string()).unwrap();
        assert!(models.get("qwen4").unwrap().drafts_itself());
        let kept: serde_json::Value = serde_json::from_slice(&fs::read(&file).unwrap()).unwrap();
        assert_eq!(kept["facts"]["drafter"], json!(true));
    }

    #[test]
    fn run_options_are_checked_against_the_model() {
        let dir = tempfile::tempdir().unwrap();
        let models = registry(dir.path());
        let added = models
            .add_local(&request("gemma", gemma(dir.path())), |_| false)
            .unwrap();
        let with = |change: fn(&mut RunOptions)| {
            let mut options = added.options.clone();
            change(&mut options);
            models
                .set_options("gemma", options)
                .map_err(|why| why.to_string())
        };
        assert!(with(|o| o.context = 262_144).is_ok(), "as trained");
        let refused = with(|o| o.context = 262_145).unwrap_err();
        assert!(refused.contains("the one it was trained with"), "{refused}");
        assert!(
            with(|o| o.context = 100)
                .unwrap_err()
                .contains("between 512")
        );
        let refused = with(|o| o.speculative = true).unwrap_err();
        assert!(refused.contains("this model is neither"), "{refused}");
        let nobody = models.set_options("nobody", added.options.clone());
        assert!(
            matches!(nobody, Err(RegistryError::Missing(_))),
            "{nobody:?}"
        );
    }

    #[test]
    fn a_draft_drafts_as_its_architecture_says() {
        let draft = |name: &str, architecture: Option<&str>| ModelFile {
            role: Role::Draft,
            path: PathBuf::from("/models").join(name),
            size: 1,
            sha256: None,
            architecture: architecture.map(str::to_owned),
        };
        assert_eq!(
            draft("a.gguf", Some("gemma4-assistant")).spec_type(),
            "draft-mtp"
        );
        assert_eq!(
            draft("mtp-x.gguf", None).spec_type(),
            "draft-mtp",
            "added before"
        );
        assert_eq!(
            draft("qwen3-0.6b.gguf", Some("qwen3")).spec_type(),
            "draft-simple"
        );
    }

    #[test]
    fn a_small_trained_context_is_kept() {
        let dir = tempfile::tempdir().unwrap();
        let small = gguf(
            dir.path(),
            "tiny.gguf",
            &[
                ("general.architecture", json!("llama")),
                ("llama.context_length", json!(4096)),
            ],
        );
        let added = registry(dir.path())
            .add_local(&request("tiny", small), |_| false)
            .unwrap();
        assert_eq!(added.options.context, 4096);
        assert_eq!(added.name, "tiny", "no general.name: the id");
    }

    #[test]
    fn a_model_is_refused_for_its_id_or_its_files() {
        let dir = tempfile::tempdir().unwrap();
        let models = registry(dir.path());
        let model = gemma(dir.path());
        let refused = |add: &LocalModel| match models.add_local(add, |id| id == "qwen3:0.6b") {
            Err(RegistryError::Invalid(why)) => why,
            other => panic!("{other:?}"),
        };

        assert!(refused(&request("Gemma", model.clone())).contains("lower case"));
        assert!(refused(&request("../escape", model.clone())).contains("lower case"));
        assert!(refused(&request("qwen3:0.6b", model.clone())).contains("FastFlowLM has a model"));
        assert!(refused(&request("x", mmproj(dir.path()))).contains("is a projector"));
        assert!(refused(&request("x", PathBuf::from("relative.gguf"))).contains("full path"));
        let text = dir.path().join("notes.gguf");
        fs::write(&text, "not a model").unwrap();
        assert!(refused(&request("x", text)).contains("isn't a GGUF model"));
        let mut wrong_projector = request("x", model.clone());
        wrong_projector.projector = Some(mtp(dir.path()));
        assert!(refused(&wrong_projector).contains("isn't a projector"));

        models
            .add_local(&request("gemma", model.clone()), |_| false)
            .unwrap();
        assert!(refused(&request("gemma", model)).contains("already a model called gemma"));
        assert_eq!(models.list().len(), 1, "nothing half added");
    }

    #[test]
    fn removing_forgets_a_model_and_leaves_its_files() {
        let dir = tempfile::tempdir().unwrap();
        let models = registry(dir.path());
        let model = gemma(dir.path());
        models
            .add_local(&request("gemma", model.clone()), |_| false)
            .unwrap();
        models.remove("gemma").unwrap();
        assert!(models.list().is_empty());
        assert!(!dir.path().join("store/gemma").exists());
        assert!(model.exists(), "the file stays where it is");
        assert!(!models.presets_text().contains("[gemma]"));
        assert!(models.remove("gemma").is_err());
    }

    #[test]
    fn folders_without_a_readable_model_json_are_not_listed() {
        let dir = tempfile::tempdir().unwrap();
        let models = registry(dir.path());
        models
            .add_local(&request("gemma", gemma(dir.path())), |_| false)
            .unwrap();
        fs::create_dir_all(dir.path().join("store/half.partial")).unwrap();
        fs::create_dir_all(dir.path().join("store/broken")).unwrap();
        fs::write(dir.path().join("store/broken/model.json"), "{").unwrap();
        // a model.json whose id isn't its folder's
        fs::create_dir_all(dir.path().join("store/moved")).unwrap();
        fs::copy(
            dir.path().join("store/gemma/model.json"),
            dir.path().join("store/moved/model.json"),
        )
        .unwrap();
        let ids: Vec<String> = models.list().into_iter().map(|m| m.id).collect();
        assert_eq!(ids, ["gemma"]);
    }

    #[test]
    fn a_split_model_is_registered_with_all_its_parts() {
        let dir = tempfile::tempdir().unwrap();
        let pairs = [("general.architecture", json!("qwen3moe"))];
        let first = gguf(dir.path(), "big-Q4_K_M-00001-of-00002.gguf", &pairs);
        let second = gguf(dir.path(), "big-Q4_K_M-00002-of-00002.gguf", &pairs);
        let models = registry(dir.path());
        let added = models
            .add_local(&request("big", first.clone()), |_| false)
            .unwrap();
        let paths: Vec<_> = added.files.iter().map(|f| f.path.clone()).collect();
        assert_eq!(paths, [first.clone(), second.clone()]);
        assert!(
            models
                .presets_text()
                .contains(&format!("model = {}\n", first.display()))
        );

        let refused = models
            .add_local(&request("big2", second.clone()), |_| false)
            .unwrap_err()
            .to_string();
        assert!(refused.contains("choose the first part"), "{refused}");
        fs::remove_file(&second).unwrap();
        let refused = models
            .add_local(&request("big3", first), |_| false)
            .unwrap_err()
            .to_string();
        assert!(refused.contains("isn't there"), "{refused}");
    }

    #[test]
    fn browsing_lists_gguf_files_with_what_they_are() {
        let dir = tempfile::tempdir().unwrap();
        gemma(dir.path());
        mmproj(dir.path());
        mtp(dir.path());
        fs::write(dir.path().join("notes.txt"), "").unwrap();
        fs::write(dir.path().join("broken.gguf"), "nope").unwrap();
        fs::create_dir(dir.path().join("more")).unwrap();
        fs::create_dir(dir.path().join(".hidden")).unwrap();
        let pairs = [("general.architecture", json!("qwen3moe"))];
        gguf(dir.path(), "big-00001-of-00002.gguf", &pairs);
        gguf(dir.path(), "big-00002-of-00002.gguf", &pairs);

        let folder = browse(dir.path()).unwrap();
        assert_eq!(folder.dirs, ["more"]);
        let roles: Vec<(&str, Option<Role>)> = folder
            .files
            .iter()
            .map(|f| (f.name.as_str(), f.role))
            .collect();
        assert_eq!(
            roles,
            [
                ("big-00001-of-00002.gguf", Some(Role::Model)),
                ("broken.gguf", None),
                ("gemma-4-26B-A4B-it-Q4_K_M.gguf", Some(Role::Model)),
                ("mmproj-gemma-4-BF16.gguf", Some(Role::Projector)),
                ("mtp-gemma-4-26B-A4B-it.gguf", Some(Role::Draft)),
            ]
        );
        assert_eq!(folder.files[0].parts.len(), 2);
        assert!(folder.files[1].error.is_some());
        assert!(browse(Path::new("relative")).is_err());
    }

    #[test]
    fn ids_are_suggested_from_headers_or_file_names() {
        assert_eq!(
            id_from_name("gemma-4-26B-A4B-it-Q4_K_M.gguf"),
            "gemma-4-26b-a4b-it-q4_k_m"
        );
        assert_eq!(id_from_name("Qwen3 Coder (30B).gguf"), "qwen3-coder-30b");
        assert_eq!(id_from_name("big-Q4_K_M-00001-of-00003.gguf"), "big-q4_k_m");
        assert!(check_id(&id_from_name("Some Model.gguf")).is_ok());

        let dir = tempfile::tempdir().unwrap();
        let named = gguf(
            dir.path(),
            "Gemma4-26B-A4B-QAT-Uncensored-Q4_K_M.gguf",
            &[
                ("general.basename", json!("gemma-4")),
                ("general.size_label", json!("26B-A4B")),
            ],
        );
        assert_eq!(examine(&named).unwrap().suggested_id, "gemma-4-26b-a4b");
        let unnamed = gguf(dir.path(), "Tiny Model.gguf", &[]);
        assert_eq!(examine(&unnamed).unwrap().suggested_id, "tiny-model");
    }
}
