//! llama.cpp models from Hugging Face: a repository's GGUF files, grouped for picking, and
//! downloading the ones picked into Nektar's models folder.
//!
//! A repository's files are read at one commit, with their sizes and SHA-256 (a GGUF is stored
//! with Git LFS, whose `lfs.oid` is its SHA-256), and the download fetches that commit's files.
//! Files go into `<id>.partial/` in the models folder. A download that stops keeps them, and the
//! next one for the same files continues them with `Range`; it also continues after a broken
//! connection, a few times. Each file's checksum is checked once it's all there. Then the
//! model's `model.json` is written and the folder renamed to the model's id, so a download
//! never shows as a model until it's whole.
//!
//! One download runs at a time, FLM's included, as FLM's do. A gated or private repository
//! needs `HF_TOKEN` in Nektar's environment; there's no field for it.

use std::collections::HashMap;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use axum::http::StatusCode;
use percent_encoding::{AsciiSet, NON_ALPHANUMERIC, utf8_percent_encode};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use tokio::io::AsyncWriteExt;
use tokio::sync::watch;

use crate::llama_models::{self, Role, Source};
use crate::pulls::{ModelError, is_active_snapshot};
use crate::{App, random_hex};

/// Hugging Face's address when nothing names another.
pub const HUGGING_FACE: &str = "https://huggingface.co";
/// How long reading a repository's file list may take.
const LIST_TIMEOUT: Duration = Duration::from_secs(30);
/// How long a download may wait for its next bytes.
const READ_TIMEOUT: Duration = Duration::from_secs(60);
/// How many times a file's download continues after a broken connection.
const RETRIES: u32 = 5;
/// How often the page hears of a download's progress.
const PUBLISH_INTERVAL: Duration = Duration::from_millis(250);
/// The most pages of a file list read.
const MAX_PAGES: usize = 50;
/// A download's own record in its folder: the repository, commit and files it is for.
const PULL_FILE: &str = "pull.json";

/// What a path's parts keep as they are in a URL.
const PATH_PART: &AsciiSet = &NON_ALPHANUMERIC
    .remove(b'-')
    .remove(b'.')
    .remove(b'_')
    .remove(b'~');

// ------------------------------------------------------------------ a repository's files

/// A file in a repository's list.
#[derive(Debug, Clone, Deserialize)]
pub struct TreeEntry {
    #[serde(rename = "type")]
    pub kind: String,
    pub path: String,
    #[serde(default)]
    pub size: u64,
    #[serde(default)]
    pub lfs: Option<Lfs>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct Lfs {
    pub oid: String,
}

/// A GGUF file in a repository.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct HfFile {
    /// in the repository
    pub path: String,
    pub size: u64,
    pub sha256: Option<String>,
}

impl HfFile {
    fn name(&self) -> &str {
        self.path.rsplit('/').next().unwrap_or(&self.path)
    }
}

/// One quantization of the model: one file, or the parts of one in several.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Quantization {
    /// what sets it apart from the others, such as `UD-Q4_K_XL`
    pub label: String,
    pub files: Vec<HfFile>,
    pub size: u64,
}

/// A repository's GGUF files, grouped.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Grouped {
    pub quantizations: Vec<Quantization>,
    /// `mmproj` files, which let a model read pictures
    pub projectors: Vec<HfFile>,
    /// draft models for speculative decoding: names with `mtp` or `draft`
    pub drafts: Vec<HfFile>,
}

/// Groups a repository's GGUF files by what their names say: projectors, drafts, and the
/// quantizations of the model, smallest first, a model in parts counted once. LoRA adapters
/// aren't models, and are left out. Quantizations of the same name in different folders are
/// told apart by their folder.
pub fn group(entries: &[TreeEntry]) -> Grouped {
    let mut projectors = Vec::new();
    let mut drafts = Vec::new();
    // by folder and stem without the part number, in the order met
    let mut quantizations: Vec<(String, Vec<HfFile>)> = Vec::new();
    for entry in entries {
        if entry.kind != "file" || !entry.path.to_ascii_lowercase().ends_with(".gguf") {
            continue;
        }
        let file = HfFile {
            path: entry.path.clone(),
            size: entry.size,
            sha256: entry.lfs.as_ref().map(|lfs| lfs.oid.to_ascii_lowercase()),
        };
        let lower = file.name().to_ascii_lowercase();
        if is_lora(&lower) {
            continue;
        }
        if lower.contains("mmproj") {
            projectors.push(file);
        } else if lower.contains("mtp") || lower.contains("draft") {
            drafts.push(file);
        } else {
            let (folder, _) = entry.path.rsplit_once('/').unwrap_or(("", ""));
            let key = format!("{folder}/{}", stem(file.name()));
            match quantizations.iter_mut().find(|(k, _)| *k == key) {
                Some((_, files)) => files.push(file),
                None => quantizations.push((key, vec![file])),
            }
        }
    }
    let stems: Vec<String> = quantizations
        .iter()
        .map(|(_, files)| stem(files[0].name()))
        .collect();
    let prefix = common_prefix(&stems);
    let mut quantizations: Vec<Quantization> = quantizations
        .into_iter()
        .zip(&stems)
        .map(|((_, mut files), stem)| {
            files.sort_by(|a, b| a.path.cmp(&b.path));
            let label = stem[prefix..].to_owned();
            Quantization {
                label: if label.is_empty() {
                    stem.clone()
                } else {
                    label
                },
                size: files.iter().map(|f| f.size).sum(),
                files,
            }
        })
        .collect();
    name_folders_of_twins(&mut quantizations);
    quantizations.sort_by_key(|q| q.size);
    for list in [&mut projectors, &mut drafts] {
        list.sort_by_key(|f| f.size);
    }
    Grouped {
        quantizations,
        projectors,
        drafts,
    }
}

/// Whether a file name (lower case) is a LoRA adapter's: `lora` as a word of it.
fn is_lora(name: &str) -> bool {
    name.split(['-', '_', '.', ' ']).any(|word| word == "lora")
}

/// Labels that more than one quantization has: those in a folder get the folder in front, as
/// `folder · label`, so each label names one quantization.
fn name_folders_of_twins(quantizations: &mut [Quantization]) {
    let labels: Vec<String> = quantizations.iter().map(|q| q.label.clone()).collect();
    for q in quantizations.iter_mut() {
        if labels.iter().filter(|label| **label == q.label).count() < 2 {
            continue;
        }
        if let Some((folder, _)) = q.files[0].path.rsplit_once('/') {
            q.label = format!("{folder} · {}", q.label);
        }
    }
}

/// A file name without `.gguf` or a split's part number.
fn stem(file_name: &str) -> String {
    let stem = file_name
        .get(..file_name.len().saturating_sub(5))
        .filter(|_| file_name.to_ascii_lowercase().ends_with(".gguf"))
        .unwrap_or(file_name);
    match stem.rsplit_once("-of-") {
        Some((rest, count)) if count.len() == 5 && count.bytes().all(|b| b.is_ascii_digit()) => {
            match rest.rsplit_once('-') {
                Some((base, part))
                    if part.len() == 5 && part.bytes().all(|b| b.is_ascii_digit()) =>
                {
                    base.to_owned()
                }
                _ => stem.to_owned(),
            }
        }
        _ => stem.to_owned(),
    }
}

/// How much of the start the names share, up to a `-`, `_` or `.` after it; 0 for one name.
fn common_prefix(names: &[String]) -> usize {
    let [first, rest @ ..] = names else { return 0 };
    if rest.is_empty() {
        return 0;
    }
    let mut length = first.len();
    for name in rest {
        length = first
            .bytes()
            .zip(name.bytes())
            .take(length)
            .take_while(|(a, b)| a == b)
            .count();
    }
    first[..length]
        .rfind(['-', '_', '.'])
        .map_or(0, |separator| separator + 1)
}

/// A repository named as `owner/name`, or by its address on Hugging Face.
pub fn repo_name(given: &str) -> Result<String, String> {
    let given = given.trim();
    let path = ["https://", "http://"]
        .iter()
        .find_map(|scheme| given.strip_prefix(scheme))
        .map_or(given, |rest| {
            rest.split_once('/').map_or("", |(_, path)| path)
        });
    let mut parts = path.trim_matches('/').split('/');
    let allowed = |part: &str| {
        !part.is_empty()
            && !part.starts_with('.')
            && part
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || "-_.".contains(c))
    };
    match (parts.next(), parts.next()) {
        (Some(owner), Some(name)) if allowed(owner) && allowed(name) => {
            Ok(format!("{owner}/{name}"))
        }
        _ => Err(format!(
            "{given:?} isn't a Hugging Face repository: give it as owner/name, or its address."
        )),
    }
}

/// An id for a model from a repository and a quantization: `unsloth/gemma-4-26B-A4B-it-GGUF`
/// is `gemma-4-26b-a4b-it`.
pub fn suggested_id_base(repo: &str) -> String {
    let name = repo.rsplit('/').next().unwrap_or(repo);
    let lower = name.to_ascii_lowercase();
    let name = lower
        .strip_suffix("-gguf")
        .or_else(|| lower.strip_suffix("_gguf"))
        .unwrap_or(&lower);
    llama_models::id_from_name(name)
}

// ------------------------------------------------------------------ Hugging Face's API

/// Hugging Face, or a stand-in for the tests.
pub struct Hub {
    client: reqwest::Client,
    base: String,
    token: Option<String>,
}

/// A repository at one commit.
pub struct Repo {
    pub name: String,
    pub revision: String,
    pub entries: Vec<TreeEntry>,
}

impl Hub {
    pub fn new(base: &str, token: Option<String>) -> Self {
        let client = reqwest::Client::builder()
            .user_agent("nektar")
            .connect_timeout(Duration::from_secs(30))
            .read_timeout(READ_TIMEOUT)
            .build()
            .expect("an HTTP client builds");
        Self {
            client,
            base: base.trim_end_matches('/').to_owned(),
            token: token.filter(|t| !t.trim().is_empty()),
        }
    }

    fn get(&self, url: &str) -> reqwest::RequestBuilder {
        let request = self.client.get(url);
        match &self.token {
            Some(token) => request.bearer_auth(token),
            None => request,
        }
    }

    /// Why Hugging Face refused to give `repo`.
    fn refused(&self, repo: &str, status: reqwest::StatusCode) -> String {
        if matches!(status.as_u16(), 401 | 403 | 404) {
            let hint = if self.token.is_some() {
                "If it's gated, accept its terms on Hugging Face with the account HF_TOKEN is for."
            } else {
                "A gated or private one needs HF_TOKEN set where Nektar starts."
            };
            format!("Hugging Face has no repository {repo} that Nektar can read. {hint}")
        } else {
            format!("Hugging Face answered HTTP {status} for {repo}.")
        }
    }

    /// The JSON at `url`, or why not.
    async fn json(&self, repo: &str, url: &str) -> Result<(Value, Option<String>), String> {
        let response = self
            .get(url)
            .timeout(LIST_TIMEOUT)
            .send()
            .await
            .map_err(|e| format!("Couldn't reach Hugging Face: {e}"))?;
        if !response.status().is_success() {
            return Err(self.refused(repo, response.status()));
        }
        let next = response
            .headers()
            .get_all(reqwest::header::LINK)
            .iter()
            .filter_map(|v| v.to_str().ok())
            .find_map(next_link);
        let bytes = response
            .bytes()
            .await
            .map_err(|e| format!("Couldn't read Hugging Face's answer: {e}"))?;
        let json = serde_json::from_slice(&bytes)
            .map_err(|_| "Hugging Face's answer wasn't JSON.".to_owned())?;
        Ok((json, next))
    }

    /// `repo`'s files at its latest commit.
    pub async fn repo(&self, repo: &str) -> Result<Repo, String> {
        let (info, _) = self
            .json(repo, &format!("{}/api/models/{repo}", self.base))
            .await?;
        let revision = info["sha"]
            .as_str()
            .ok_or("Hugging Face didn't say which commit the repository is at.")?
            .to_owned();
        let entries = self.tree(repo, &revision).await?;
        Ok(Repo {
            name: repo.to_owned(),
            revision,
            entries,
        })
    }

    /// `repo`'s files at `revision`, every page of them.
    pub async fn tree(&self, repo: &str, revision: &str) -> Result<Vec<TreeEntry>, String> {
        if !revision.chars().all(|c| c.is_ascii_hexdigit()) || revision.is_empty() {
            return Err(format!("{revision:?} isn't a commit."));
        }
        let mut url = format!(
            "{}/api/models/{repo}/tree/{revision}?recursive=1",
            self.base
        );
        let mut entries = Vec::new();
        for _ in 0..MAX_PAGES {
            let (page, next) = self.json(repo, &url).await?;
            let page: Vec<TreeEntry> = serde_json::from_value(page)
                .map_err(|_| "Hugging Face's file list didn't read.".to_owned())?;
            entries.extend(page);
            match next {
                Some(next) => url = next,
                None => return Ok(entries),
            }
        }
        Err(format!("{repo} lists too many files."))
    }

    /// A file's address at a commit.
    fn file_url(&self, repo: &str, revision: &str, path: &str) -> String {
        let path: Vec<String> = path
            .split('/')
            .map(|part| utf8_percent_encode(part, PATH_PART).to_string())
            .collect();
        format!("{}/{repo}/resolve/{revision}/{}", self.base, path.join("/"))
    }
}

/// The next page's address in a `Link` header.
fn next_link(header: &str) -> Option<String> {
    header.split(',').find_map(|link| {
        let (url, params) = link.split_once(';')?;
        params
            .split(';')
            .any(|p| p.trim() == "rel=\"next\"")
            .then(|| {
                url.trim()
                    .trim_start_matches('<')
                    .trim_end_matches('>')
                    .to_owned()
            })
    })
}

// ------------------------------------------------------------------ downloads

/// What `POST /llama/pull` asks for: a repository at a commit, the files to fetch by their
/// paths there, and the model's id and name.
#[derive(Debug, Clone, Deserialize)]
pub struct PullRequest {
    pub repo: String,
    pub revision: String,
    pub id: String,
    #[serde(default)]
    pub name: Option<String>,
    /// the model's file, or its parts
    pub model: Vec<String>,
    #[serde(default)]
    pub projector: Option<String>,
    #[serde(default)]
    pub draft: Option<String>,
}

/// A file to fetch.
#[derive(Debug, Clone, Serialize, PartialEq)]
struct Planned {
    role: Role,
    path: String,
    /// its name in the model's folder
    name: String,
    size: u64,
    sha256: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, ts_rs::TS)]
#[serde(rename_all = "lowercase")]
#[ts(rename = "LlamaPullPhase")]
pub(crate) enum Phase {
    Downloading,
    Cancelling,
    Verifying,
    Done,
    Cancelled,
    Failed,
}

impl Phase {
    fn is_active(self) -> bool {
        matches!(self, Self::Downloading | Self::Cancelling | Self::Verifying)
    }
}

/// A download of a llama.cpp model from Hugging Face, as the page follows it.
#[derive(Serialize, ts_rs::TS)]
#[ts(rename = "LlamaPull")]
pub(crate) struct Snapshot<'a> {
    id: &'a str,
    /// the model's id
    model: &'a str,
    repo: &'a str,
    phase: Phase,
    /// the file being fetched or checked
    file: Option<&'a str>,
    bytes_done: u64,
    bytes_total: u64,
    message: Option<&'a str>,
}

struct Job {
    id: String,
    /// the model's id
    model: String,
    repo: String,
    phase: Phase,
    /// the file being fetched or checked
    file: Option<String>,
    bytes_done: u64,
    bytes_total: u64,
    message: Option<String>,
    stop: Arc<AtomicBool>,
    snapshots: watch::Sender<Value>,
}

impl Job {
    fn snapshot(&self) -> Value {
        json!(Snapshot {
            id: &self.id,
            model: &self.model,
            repo: &self.repo,
            phase: self.phase,
            file: self.file.as_deref(),
            bytes_done: self.bytes_done,
            bytes_total: self.bytes_total,
            message: self.message.as_deref(),
        })
    }

    fn publish(&self) {
        let snapshot = self.snapshot();
        self.snapshots.send_if_modified(|current| {
            let changed = *current != snapshot;
            *current = snapshot;
            changed
        });
    }
}

#[derive(Default)]
struct State {
    job: Option<Job>,
    closing: bool,
}

/// Hugging Face downloads, one at a time.
pub struct HfPulls {
    pub hub: Hub,
    state: Mutex<State>,
}

/// How a download ended early.
enum Stopped {
    /// asked to stop
    Asked,
    Failed(String),
}

impl From<String> for Stopped {
    fn from(why: String) -> Self {
        Stopped::Failed(why)
    }
}

impl HfPulls {
    pub fn new(hub: Hub) -> Self {
        Self {
            hub,
            state: Mutex::default(),
        }
    }

    /// Whether a download is going.
    pub fn is_active(&self) -> bool {
        let state = self.state.lock().unwrap();
        state.job.as_ref().is_some_and(|job| job.phase.is_active())
    }

    /// The last download, or null.
    pub fn snapshot(&self) -> Value {
        let state = self.state.lock().unwrap();
        state.job.as_ref().map_or(Value::Null, Job::snapshot)
    }

    /// The snapshots of download `id`, from the current one on.
    pub fn subscribe(&self, id: &str) -> Result<watch::Receiver<Value>, ModelError> {
        let state = self.state.lock().unwrap();
        match &state.job {
            Some(job) if job.id == id => Ok(job.snapshots.subscribe()),
            _ => Err(gone()),
        }
    }

    /// Starts a download, and answers its first snapshot.
    pub async fn start(&self, app: &Arc<App>, request: PullRequest) -> Result<Value, ModelError> {
        let conflict = |why: &str| ModelError::new(StatusCode::CONFLICT, why);
        if self.is_active() || is_active_snapshot(&app.pulls.snapshot()) {
            return Err(conflict("A model download is already running."));
        }
        let bad = |why: String| ModelError::new(StatusCode::BAD_REQUEST, why);
        let repo = repo_name(&request.repo).map_err(bad)?;
        let flm_models = app.catalog.entries();
        app.llama_models
            .check_new_id(&request.id, |id| flm_models.contains_key(id))
            .map_err(bad)?;
        if request.model.is_empty() {
            return Err(bad("Choose the model's file.".to_owned()));
        }
        let entries = self
            .hub
            .tree(&repo, &request.revision)
            .await
            .map_err(|why| ModelError::new(StatusCode::BAD_GATEWAY, why))?;
        let files = plan(&entries, &request).map_err(bad)?;

        let partial = app.llama_models.partial_folder(&request.id);
        let have: u64 = files
            .iter()
            .map(|f| file_size(&partial.join(&f.name)).min(f.size))
            .sum();
        let total: u64 = files.iter().map(|f| f.size).sum();
        if let Some(free) = disk_free(&partial)
            && total - have > free
        {
            return Err(ModelError::new(
                StatusCode::INSUFFICIENT_STORAGE,
                format!(
                    "The download needs {:.1} GB more, and the models folder's disk has {:.1} GB \
                     free.",
                    (total - have) as f64 / crate::system::GB,
                    free as f64 / crate::system::GB
                ),
            ));
        }

        let mut state = self.state.lock().unwrap();
        if state.closing || state.job.as_ref().is_some_and(|job| job.phase.is_active()) {
            return Err(conflict("A model download is already running."));
        }
        let stop = Arc::new(AtomicBool::new(false));
        let job = Job {
            id: random_hex(32),
            model: request.id.clone(),
            repo: repo.clone(),
            phase: Phase::Downloading,
            file: None,
            bytes_done: have,
            bytes_total: total,
            message: None,
            stop: stop.clone(),
            snapshots: watch::Sender::new(Value::Null),
        };
        job.publish();
        let snapshot = job.snapshot();
        let job_id = job.id.clone();
        state.job = Some(job);
        drop(state);
        let download = Download {
            app: app.clone(),
            job: job_id,
            repo,
            revision: request.revision,
            name: request.name,
            id: request.id,
            files,
            partial,
            stop,
        };
        tokio::spawn(download.run());
        Ok(snapshot)
    }

    /// Stops download `id`. Its files so far stay, for the next try to continue.
    pub fn stop(&self, id: &str) -> Result<Value, ModelError> {
        let mut state = self.state.lock().unwrap();
        let Some(job) = state.job.as_mut().filter(|job| job.id == id) else {
            return Err(gone());
        };
        if !job.phase.is_active() {
            return Err(ModelError::new(
                StatusCode::CONFLICT,
                "This download has already finished.",
            ));
        }
        job.stop.store(true, Ordering::Relaxed);
        job.phase = Phase::Cancelling;
        job.publish();
        Ok(job.snapshot())
    }

    /// Stops a download and takes no more: the server is going away.
    pub fn close(&self) {
        let mut state = self.state.lock().unwrap();
        state.closing = true;
        if let Some(job) = state.job.as_mut().filter(|job| job.phase.is_active()) {
            job.stop.store(true, Ordering::Relaxed);
        }
    }

    /// Waits up to `timeout` for a download to end.
    pub async fn wait_idle(&self, timeout: Duration) {
        let receiver = {
            let state = self.state.lock().unwrap();
            state.job.as_ref().map(|job| job.snapshots.subscribe())
        };
        if let Some(mut receiver) = receiver {
            let ended = receiver.wait_for(|snapshot| !is_active_snapshot(snapshot));
            let _ = tokio::time::timeout(timeout, ended).await;
        }
    }

    /// Changes download `id`: what returns None does nothing.
    fn update<T>(&self, id: &str, change: impl FnOnce(&mut Job) -> T) -> Option<T> {
        let mut state = self.state.lock().unwrap();
        let job = state.job.as_mut().filter(|job| job.id == id)?;
        let result = change(job);
        job.publish();
        Some(result)
    }
}

fn gone() -> ModelError {
    ModelError::new(
        StatusCode::NOT_FOUND,
        "That download is no longer available.",
    )
}

/// The files a request picks, from the repository's list, each with its role and checksum.
fn plan(entries: &[TreeEntry], request: &PullRequest) -> Result<Vec<Planned>, String> {
    let by_path: HashMap<&str, &TreeEntry> = entries
        .iter()
        .filter(|e| e.kind == "file")
        .map(|e| (e.path.as_str(), e))
        .collect();
    let picked = request
        .model
        .iter()
        .map(|path| (Role::Model, path))
        .chain(request.projector.iter().map(|path| (Role::Projector, path)))
        .chain(request.draft.iter().map(|path| (Role::Draft, path)));
    let mut files: Vec<Planned> = Vec::new();
    for (role, path) in picked {
        let entry = by_path
            .get(path.as_str())
            .ok_or_else(|| format!("The repository has no file {path} at that commit."))?;
        if !path.to_ascii_lowercase().ends_with(".gguf") {
            return Err(format!("{path} isn't a GGUF file."));
        }
        let name = path.rsplit('/').next().unwrap_or(path).to_owned();
        if name.starts_with('.') || name == PULL_FILE {
            return Err(format!("{path} can't be downloaded."));
        }
        if files.iter().any(|f| f.name == name) {
            return Err(format!("Two of the files are called {name}."));
        }
        files.push(Planned {
            role,
            path: path.clone(),
            name,
            size: entry.size,
            sha256: entry.lfs.as_ref().map(|lfs| lfs.oid.to_ascii_lowercase()),
        });
    }
    Ok(files)
}

fn file_size(path: &Path) -> u64 {
    std::fs::metadata(path).map_or(0, |m| m.len())
}

/// The bytes free on the disk `path` would be on: its own, or its nearest folder's.
pub fn disk_free(path: &Path) -> Option<u64> {
    let existing = path.ancestors().find(|p| p.exists())?;
    let c_path = std::ffi::CString::new(existing.as_os_str().as_encoded_bytes()).ok()?;
    let mut stats: libc::statvfs = unsafe { std::mem::zeroed() };
    // SAFETY: statvfs fills `stats` for a NUL-terminated path.
    if unsafe { libc::statvfs(c_path.as_ptr(), &mut stats) } != 0 {
        return None;
    }
    Some(stats.f_bavail * stats.f_frsize)
}

/// A download under way.
struct Download {
    app: Arc<App>,
    job: String,
    repo: String,
    revision: String,
    name: Option<String>,
    id: String,
    files: Vec<Planned>,
    partial: PathBuf,
    stop: Arc<AtomicBool>,
}

impl Download {
    async fn run(self) {
        let pulls = &self.app.hf_pulls;
        let (phase, message) = match self.fetch_all().await {
            Ok(()) => match self.install().await {
                Ok(()) => (Phase::Done, None),
                Err(why) => (Phase::Failed, Some(why)),
            },
            Err(Stopped::Asked) => (Phase::Cancelled, None),
            Err(Stopped::Failed(why)) => (Phase::Failed, Some(why)),
        };
        pulls.update(&self.job, |job| {
            job.phase = phase;
            job.message = message;
            job.file = None;
        });
    }

    /// Fetches every file into the download's folder, continuing what an earlier one left.
    async fn fetch_all(&self) -> Result<(), Stopped> {
        let record = json!({"repo": self.repo, "revision": self.revision, "files": self.files});
        let record_file = self.partial.join(PULL_FILE);
        let earlier = std::fs::read(&record_file)
            .ok()
            .and_then(|bytes| serde_json::from_slice::<Value>(&bytes).ok());
        if earlier.as_ref() != Some(&record) && self.partial.exists() {
            // another download's files: they can't be continued
            std::fs::remove_dir_all(&self.partial)
                .map_err(|e| format!("Couldn't clear {}: {e}", self.partial.display()))?;
        }
        std::fs::create_dir_all(&self.partial)
            .map_err(|e| format!("Couldn't make {}: {e}", self.partial.display()))?;
        std::fs::write(&record_file, record.to_string())
            .map_err(|e| format!("Couldn't write {}: {e}", record_file.display()))?;

        let mut finished = 0;
        for file in &self.files {
            self.fetch(file, finished).await?;
            finished += file.size;
        }
        Ok(())
    }

    /// Publishes the bytes there are: those of the files fetched, and of this one so far.
    fn progress(&self, file: &Planned, bytes: u64, phase: Phase) {
        self.app.hf_pulls.update(&self.job, |job| {
            if job.phase != Phase::Cancelling {
                job.phase = phase;
            }
            job.file = Some(file.name.clone());
            job.bytes_done = bytes;
        });
    }

    /// Fetches one file, continuing it after a broken connection, and checks its checksum.
    async fn fetch(&self, file: &Planned, finished: u64) -> Result<(), Stopped> {
        let path = self.partial.join(&file.name);
        let mut attempt = 0;
        loop {
            if file_size(&path) > file.size {
                let _ = std::fs::remove_file(&path);
            }
            let have = file_size(&path);
            self.progress(file, finished + have, Phase::Downloading);
            if have == file.size {
                break;
            }
            match self.transfer(file, &path, have, finished).await {
                Ok(()) => {}
                Err(Retry::Stopped(stopped)) => return Err(stopped),
                Err(Retry::Again(why)) => {
                    attempt += 1;
                    if attempt > RETRIES {
                        return Err(Stopped::Failed(format!(
                            "{} didn't come whole after {RETRIES} tries: {why}. Download it \
                             again to continue where it stopped.",
                            file.name
                        )));
                    }
                    self.wait(Duration::from_secs(u64::from(attempt))).await?;
                }
            }
        }

        let Some(expected) = &file.sha256 else {
            return Ok(());
        };
        self.progress(file, finished + file.size, Phase::Verifying);
        let (checked, stop) = (path.clone(), self.stop.clone());
        let sha256 = tokio::task::spawn_blocking(move || sha256_of(&checked, &stop))
            .await
            .map_err(|_| "Checking the file failed.".to_owned())??;
        let Some(sha256) = sha256 else {
            return Err(Stopped::Asked);
        };
        if sha256 != *expected {
            let _ = std::fs::remove_file(&path);
            return Err(Stopped::Failed(format!(
                "{} didn't match its checksum, so it was deleted. Download it again.",
                file.name
            )));
        }
        Ok(())
    }

    /// Waits a while before trying again, unless asked to stop.
    async fn wait(&self, time: Duration) -> Result<(), Stopped> {
        let until = Instant::now() + time;
        while Instant::now() < until {
            if self.stop.load(Ordering::Relaxed) {
                return Err(Stopped::Asked);
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        Ok(())
    }

    /// One request for the rest of a file, from `have` bytes on.
    async fn transfer(
        &self,
        file: &Planned,
        path: &Path,
        mut have: u64,
        finished: u64,
    ) -> Result<(), Retry> {
        let hub = &self.app.hf_pulls.hub;
        let mut request = hub.get(&hub.file_url(&self.repo, &self.revision, &file.path));
        if have > 0 {
            request = request.header(reqwest::header::RANGE, format!("bytes={have}-"));
        }
        let mut response = request
            .send()
            .await
            .map_err(|e| Retry::Again(e.to_string()))?;
        let status = response.status();
        let mut output = tokio::fs::OpenOptions::new();
        output.create(true);
        if status == reqwest::StatusCode::PARTIAL_CONTENT {
            output.append(true);
        } else if status.is_success() {
            // the whole file, from the start
            output.write(true).truncate(true);
            have = 0;
        } else if status.is_server_error() || status == reqwest::StatusCode::TOO_MANY_REQUESTS {
            return Err(Retry::Again(format!("Hugging Face answered HTTP {status}")));
        } else {
            return Err(Retry::Stopped(Stopped::Failed(format!(
                "{} {}",
                hub.refused(&self.repo, status),
                file.path
            ))));
        }
        let mut output = output.open(path).await.map_err(|e| {
            Retry::Stopped(Stopped::Failed(format!(
                "Couldn't write {}: {e}",
                path.display()
            )))
        })?;
        let mut published = Instant::now();
        loop {
            if self.stop.load(Ordering::Relaxed) {
                let _ = output.flush().await;
                return Err(Retry::Stopped(Stopped::Asked));
            }
            let chunk = match response.chunk().await {
                Ok(Some(chunk)) => chunk,
                Ok(None) => break,
                Err(e) => {
                    let _ = output.flush().await;
                    return Err(Retry::Again(e.to_string()));
                }
            };
            if have + chunk.len() as u64 > file.size {
                return Err(Retry::Stopped(Stopped::Failed(format!(
                    "{} is bigger than Hugging Face's list says.",
                    file.name
                ))));
            }
            output.write_all(&chunk).await.map_err(|e| {
                Retry::Stopped(Stopped::Failed(format!(
                    "Couldn't write {}: {e}",
                    path.display()
                )))
            })?;
            have += chunk.len() as u64;
            if published.elapsed() >= PUBLISH_INTERVAL {
                published = Instant::now();
                self.progress(file, finished + have, Phase::Downloading);
            }
        }
        output.flush().await.map_err(|e| {
            Retry::Stopped(Stopped::Failed(format!(
                "Couldn't write {}: {e}",
                path.display()
            )))
        })?;
        if have < file.size {
            return Err(Retry::Again("the connection ended early".to_owned()));
        }
        Ok(())
    }

    /// Registers the download as a model, and has the router read the presets.
    async fn install(&self) -> Result<(), String> {
        self.app.hf_pulls.update(&self.job, |job| {
            job.phase = Phase::Verifying;
            job.file = None;
        });
        let _ = std::fs::remove_file(self.partial.join(PULL_FILE));
        let files: Vec<(Role, String, Option<String>)> = self
            .files
            .iter()
            .map(|f| (f.role, f.name.clone(), f.sha256.clone()))
            .collect();
        let source = Source::Huggingface {
            repo: self.repo.clone(),
            revision: self.revision.clone(),
        };
        let app = self.app.clone();
        let (id, name) = (self.id.clone(), self.name.clone());
        tokio::task::spawn_blocking(move || {
            app.llama_models
                .install_download(&id, name.as_deref(), source, &files)
        })
        .await
        .map_err(|_| "Installing the model failed.".to_owned())??;
        if let Err(why) = crate::llama::apply_presets(&self.app).await {
            eprintln!("nektar: {why}");
        }
        Ok(())
    }
}

/// Why a request for a file ended.
enum Retry {
    /// a broken connection, or a busy server: try again from where it stopped
    Again(String),
    Stopped(Stopped),
}

/// A file's SHA-256, in hex; None when asked to stop.
fn sha256_of(path: &Path, stop: &AtomicBool) -> Result<Option<String>, String> {
    let mut file =
        std::fs::File::open(path).map_err(|e| format!("Couldn't read {}: {e}", path.display()))?;
    let mut hasher = Sha256::new();
    let mut buffer = vec![0; 1 << 20];
    loop {
        if stop.load(Ordering::Relaxed) {
            return Ok(None);
        }
        let n = file
            .read(&mut buffer)
            .map_err(|e| format!("Couldn't read {}: {e}", path.display()))?;
        if n == 0 {
            break;
        }
        hasher.update(&buffer[..n]);
    }
    Ok(Some(
        hasher
            .finalize()
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect(),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(path: &str, size: u64) -> TreeEntry {
        TreeEntry {
            kind: "file".into(),
            path: path.into(),
            size,
            lfs: Some(Lfs {
                oid: format!("{size:064x}"),
            }),
        }
    }

    #[test]
    fn a_repository_s_files_are_grouped_by_their_names() {
        let entries = [
            entry("README.md", 10),
            entry("BF16/gemma-4-26B-A4B-it-BF16-00002-of-00002.gguf", 5),
            entry("BF16/gemma-4-26B-A4B-it-BF16-00001-of-00002.gguf", 50),
            entry("MTP/mtp-gemma-4-26B-A4B-it-Q8_0.gguf", 4),
            entry("gemma-4-26B-A4B-it-UD-Q4_K_XL.gguf", 17),
            entry("gemma-4-26B-A4B-it-Q8_0.gguf", 27),
            entry("mmproj-F32.gguf", 2),
            entry("mmproj-BF16.gguf", 1),
            entry("imatrix_unsloth.gguf_file", 1),
        ];
        let grouped = group(&entries);
        let quantizations: Vec<(&str, u64, usize)> = grouped
            .quantizations
            .iter()
            .map(|q| (q.label.as_str(), q.size, q.files.len()))
            .collect();
        assert_eq!(
            quantizations,
            [("UD-Q4_K_XL", 17, 1), ("Q8_0", 27, 1), ("BF16", 55, 2)]
        );
        assert_eq!(
            grouped.quantizations[2].files[0].path,
            "BF16/gemma-4-26B-A4B-it-BF16-00001-of-00002.gguf",
            "parts in order"
        );
        let names = |files: &[HfFile]| files.iter().map(|f| f.path.clone()).collect::<Vec<_>>();
        assert_eq!(
            names(&grouped.projectors),
            ["mmproj-BF16.gguf", "mmproj-F32.gguf"]
        );
        assert_eq!(
            names(&grouped.drafts),
            ["MTP/mtp-gemma-4-26B-A4B-it-Q8_0.gguf"]
        );
        assert_eq!(
            grouped.quantizations[0].files[0].sha256,
            Some(format!("{:064x}", 17))
        );

        // one quantization keeps its whole name
        let one = group(&[entry("Qwen3-4B-Q4_K_M.gguf", 3)]);
        assert_eq!(one.quantizations[0].label, "Qwen3-4B-Q4_K_M");
    }

    #[test]
    fn quantizations_of_one_name_in_two_folders_are_told_apart_and_lora_is_left_out() {
        // as AtomicChat/Qwen4-35B-A3B-Uncensored-GGUF has them: a second set in a folder
        let entries = [
            entry("Qwen4-35B-A3B-Uncensored-AD-Q4_K_M-00001-of-00002.gguf", 24),
            entry("Qwen4-35B-A3B-Uncensored-AD-Q4_K_M-00002-of-00002.gguf", 14),
            entry("Qwen4-35B-A3B-Uncensored-AD-IQ4_XS-00001-of-00002.gguf", 22),
            entry("Qwen4-35B-A3B-Uncensored-AD-IQ4_XS-00002-of-00002.gguf", 12),
            entry(
                "recompute-20261205/gguf/Qwen4-35B-A3B-Uncensored-AD-Q4_K_M.gguf",
                39,
            ),
            entry("Qwen4-35B-A3B-Uncensored-LoRA.gguf", 1),
            entry("recompute-20261205/Qwen4-35B-A3B-Uncensored-LoRA.gguf", 1),
            entry("mmproj-Qwen4-35B-A3B-BF16.gguf", 1),
        ];
        let grouped = group(&entries);
        let labels: Vec<&str> = grouped
            .quantizations
            .iter()
            .map(|q| q.label.as_str())
            .collect();
        assert_eq!(
            labels,
            ["IQ4_XS", "Q4_K_M", "recompute-20261205/gguf · Q4_K_M"]
        );
        assert_eq!(grouped.quantizations[1].files.len(), 2);
        assert_eq!(grouped.projectors.len(), 1);

        // a word in a name, not a part of one
        assert!(is_lora("model-lora-f16.gguf"));
        assert!(!is_lora("flora-7b-q4_k_m.gguf"));
    }

    #[test]
    fn repositories_are_named_or_given_by_address() {
        for given in [
            "unsloth/gemma-4-26B-A4B-it-GGUF",
            " https://huggingface.co/unsloth/gemma-4-26B-A4B-it-GGUF ",
            "https://huggingface.co/unsloth/gemma-4-26B-A4B-it-GGUF/tree/main/MTP",
            "https://hf.co/unsloth/gemma-4-26B-A4B-it-GGUF/",
        ] {
            assert_eq!(
                repo_name(given).unwrap(),
                "unsloth/gemma-4-26B-A4B-it-GGUF",
                "{given}"
            );
        }
        for wrong in ["gemma", "a/../b", "../x/y", "owner/na me", ""] {
            assert!(repo_name(wrong).is_err(), "{wrong}");
        }
        assert_eq!(
            suggested_id_base("unsloth/gemma-4-26B-A4B-it-GGUF"),
            "gemma-4-26b-a4b-it"
        );
    }

    #[test]
    fn the_next_page_is_in_the_link_header() {
        assert_eq!(
            next_link("<https://huggingface.co/api/x?cursor=abc>; rel=\"next\"").as_deref(),
            Some("https://huggingface.co/api/x?cursor=abc")
        );
        assert_eq!(next_link("<https://a>; rel=\"prev\""), None);
    }

    #[test]
    fn a_request_picks_files_from_the_list() {
        let entries = [
            entry("a/model-Q4.gguf", 10),
            entry("b/model-Q4.gguf", 10),
            entry("mmproj.gguf", 2),
            entry("README.md", 1),
        ];
        let request = |model: &[&str], projector: Option<&str>| PullRequest {
            repo: "o/r".into(),
            revision: "abc".into(),
            id: "m".into(),
            name: None,
            model: model.iter().map(|p| (*p).to_owned()).collect(),
            projector: projector.map(str::to_owned),
            draft: None,
        };
        let planned = plan(
            &entries,
            &request(&["a/model-Q4.gguf"], Some("mmproj.gguf")),
        )
        .unwrap();
        assert_eq!(
            planned
                .iter()
                .map(|f| (f.role, f.name.as_str()))
                .collect::<Vec<_>>(),
            [
                (Role::Model, "model-Q4.gguf"),
                (Role::Projector, "mmproj.gguf")
            ]
        );
        let refused = |model: &[&str]| plan(&entries, &request(model, None)).unwrap_err();
        assert!(refused(&["nope.gguf"]).contains("no file"));
        assert!(refused(&["README.md"]).contains("isn't a GGUF"));
        assert!(refused(&["a/model-Q4.gguf", "b/model-Q4.gguf"]).contains("Two of the files"));
    }

    #[test]
    fn a_file_s_checksum() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("x");
        std::fs::write(&path, "abc").unwrap();
        assert_eq!(
            sha256_of(&path, &AtomicBool::new(false))
                .unwrap()
                .as_deref(),
            Some("ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad")
        );
        assert_eq!(sha256_of(&path, &AtomicBool::new(true)).unwrap(), None);
        assert!(disk_free(&dir.path().join("not/yet")).is_some_and(|free| free > 0));
    }
}
