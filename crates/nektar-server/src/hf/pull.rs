//! Downloading a repository's files into the models folder.
//!
//! The download fetches the files of the commit they were listed at. Files go into
//! `<id>.partial/` in the models folder. A download that stops keeps them, and the next one for
//! the same files continues them with `Range`; it also continues after a broken connection, a
//! few times. Each file's checksum is checked once it's all there. Then the model's
//! `model.json` is written and the folder renamed to the model's id, so a download never shows
//! as a model until it's whole.
//!
//! One download runs at a time, FLM's included, in the slot downloads.rs keeps.

use std::collections::HashMap;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use axum::http::StatusCode;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use tokio::io::AsyncWriteExt;

use super::files::{TreeEntry, repo_name};
use crate::App;
use crate::downloads::{self, Job, ModelError, Pull, Snapshot as _, State};
use crate::llama_models::{Role, Source};
use crate::telemetry::http::SendTraced;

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

/// A download of a llama.cpp model from Hugging Face, as the page follows it.
#[derive(Clone, PartialEq, Serialize, ts_rs::TS)]
#[ts(rename = "LlamaPull")]
pub struct Snapshot {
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
}

impl downloads::Snapshot for Snapshot {
    fn is_active(&self) -> bool {
        matches!(
            self.phase,
            Phase::Downloading | Phase::Cancelling | Phase::Verifying
        )
    }
}

/// A download of a llama.cpp model from Hugging Face.
pub struct HfPull {
    shown: Snapshot,
    /// set for it to stop
    stop: Arc<AtomicBool>,
}

impl Pull for HfPull {
    type Snapshot = Snapshot;

    // a removal is of one of FLM's models: its files aren't these
    const WAITS_FOR_REMOVAL: bool = false;

    fn last(state: &mut State) -> &mut Option<Job<Self>> {
        &mut state.hf
    }

    fn snapshot(&self) -> &Snapshot {
        &self.shown
    }

    fn stop(&mut self) -> Result<(), ModelError> {
        if !self.shown.is_active() {
            return Err(ModelError::new(
                StatusCode::CONFLICT,
                "This download has already finished.",
            ));
        }
        self.stop.store(true, Ordering::Relaxed);
        self.shown.phase = Phase::Cancelling;
        Ok(())
    }

    fn close(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
    }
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

/// Starts a download, and answers its first snapshot.
pub async fn start(app: &Arc<App>, request: PullRequest) -> Result<Snapshot, ModelError> {
    app.downloads.check_free::<HfPull>()?;
    let bad = |why: String| ModelError::new(StatusCode::BAD_REQUEST, why);
    let repo = repo_name(&request.repo).map_err(bad)?;
    let flm_models = app.catalog.entries();
    app.llama_models
        .check_new_id(&request.id, |id| flm_models.contains_key(id))
        .map_err(bad)?;
    if request.model.is_empty() {
        return Err(bad("Choose the model's file.".to_owned()));
    }
    let entries = app.hf.tree(&repo, &request.revision).await?;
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

    // Another download may have started while Hugging Face was asked: the slot is looked at
    // again as it is taken.
    let stop = Arc::new(AtomicBool::new(false));
    let snapshot = app.downloads.begin(|id| {
        Ok(HfPull {
            shown: Snapshot {
                id,
                model: request.id.clone(),
                repo: repo.clone(),
                phase: Phase::Downloading,
                file: None,
                bytes_done: have,
                bytes_total: total,
                message: None,
            },
            stop: stop.clone(),
        })
    })?;
    let download = Download {
        app: app.clone(),
        job: snapshot.id.clone(),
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
        let (phase, message) = match self.fetch_all().await {
            Ok(()) => match self.install().await {
                Ok(()) => (Phase::Done, None),
                Err(why) => (Phase::Failed, Some(why)),
            },
            Err(Stopped::Asked) => (Phase::Cancelled, None),
            Err(Stopped::Failed(why)) => (Phase::Failed, Some(why)),
        };
        self.update(|shown| {
            shown.phase = phase;
            shown.message = message;
            shown.file = None;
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
        self.update(|shown| {
            if shown.phase != Phase::Cancelling {
                shown.phase = phase;
            }
            shown.file = Some(file.name.clone());
            shown.bytes_done = bytes;
        });
    }

    /// Changes what the page is sent of it.
    fn update(&self, change: impl FnOnce(&mut Snapshot)) {
        self.app
            .downloads
            .update(&self.job, |pull: &mut HfPull| change(&mut pull.shown));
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
        let hub = &self.app.hf;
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
        self.update(|shown| {
            shown.phase = Phase::Verifying;
            shown.file = None;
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

/// For the tests of the slot the downloads share (downloads.rs).
#[cfg(test)]
impl HfPull {
    pub fn going(model: &str) -> Self {
        HfPull {
            shown: Snapshot {
                id: "a".to_owned(),
                model: model.to_owned(),
                repo: "o/r".to_owned(),
                phase: Phase::Downloading,
                file: None,
                bytes_done: 0,
                bytes_total: 1,
                message: None,
            },
            stop: Arc::new(AtomicBool::new(false)),
        }
    }

    pub fn end(&mut self) {
        self.shown.phase = Phase::Done;
    }

    pub fn is_told_to_stop(&self) -> bool {
        self.stop.load(Ordering::Relaxed)
    }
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
