//! Downloading a repository's files into the models folder.
//!
//! The download fetches the files of the commit they were listed at. Files go into
//! `<id>.partial/` in the models folder. A download that stops keeps them, and the next one for
//! the same files continues them with `Range`; it also continues after a broken connection, a
//! few times. Each file's checksum is checked once it's all there. Then the model's
//! `model.json` is written and the folder renamed to the model's id, so a download never shows
//! as a model until it's whole.
//!
//! One download runs at a time, FLM's included, as FLM's do.

use std::collections::HashMap;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use axum::http::StatusCode;
use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use tokio::io::AsyncWriteExt;
use tokio::sync::watch;

use super::files::{TreeEntry, repo_name};
use super::hub::Hub;
use crate::llama_models::{Role, Source};
use crate::pulls::{ModelError, is_active_snapshot};
use crate::telemetry::http::SendTraced;
use crate::{App, random_hex};

/// How many times a file's download continues after a broken connection.
const RETRIES: u32 = 5;

/// How often the page hears of a download's progress.
const PUBLISH_INTERVAL: Duration = Duration::from_millis(250);

/// A download's own record in its folder: the repository, commit and files it is for.
const PULL_FILE: &str = "pull.json";

/// What `POST /llama/pull` asks for: a repository at a commit, the files to fetch by their
/// paths there, and the model's id and name.
#[derive(Debug, Clone, Deserialize, ts_rs::TS)]
#[ts(rename = "HfPullRequest", optional_fields)]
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
        let state = self.state.lock();
        state.job.as_ref().is_some_and(|job| job.phase.is_active())
    }

    /// The last download, or null.
    pub fn snapshot(&self) -> Value {
        let state = self.state.lock();
        state.job.as_ref().map_or(Value::Null, Job::snapshot)
    }

    /// The snapshots of download `id`, from the current one on.
    pub fn subscribe(&self, id: &str) -> Result<watch::Receiver<Value>, ModelError> {
        let state = self.state.lock();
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
        let entries = self.hub.tree(&repo, &request.revision).await?;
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

        // Checked again: another download may have started while Hugging Face was asked. None
        // starts between this look and the download's taking the slot.
        let _turn = app.pulls.turn();
        let flm_busy = is_active_snapshot(&app.pulls.snapshot());
        let mut state = self.state.lock();
        let busy = state.closing || state.job.as_ref().is_some_and(|job| job.phase.is_active());
        if busy || flm_busy {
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
        let mut state = self.state.lock();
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
        let mut state = self.state.lock();
        state.closing = true;
        if let Some(job) = state.job.as_mut().filter(|job| job.phase.is_active()) {
            job.stop.store(true, Ordering::Relaxed);
        }
    }

    /// Waits up to `timeout` for a download to end.
    pub async fn wait_idle(&self, timeout: Duration) {
        let receiver = {
            let state = self.state.lock();
            state.job.as_ref().map(|job| job.snapshots.subscribe())
        };
        if let Some(mut receiver) = receiver {
            let ended = receiver.wait_for(|snapshot| !is_active_snapshot(snapshot));
            let _ = tokio::time::timeout(timeout, ended).await;
        }
    }

    /// Changes download `id`: what returns None does nothing.
    fn update<T>(&self, id: &str, change: impl FnOnce(&mut Job) -> T) -> Option<T> {
        let mut state = self.state.lock();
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
            .send_traced()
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
        .map_err(|_| "Installing the model failed.".to_owned())?
        .map_err(|why| why.to_string())?;
        if let Err(why) = crate::llama::apply_presets(&self.app).await {
            tracing::warn!("{why}");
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
    use super::super::files::tests::entry;
    use super::*;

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
