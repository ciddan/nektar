//! Downloading a model with `flm pull`: one download at a time, which the page follows as a
//! stream of snapshots and can stop. The download belongs to the server, not the page: the page
//! can leave and come back to it.
//!
//! A removal takes the same slot, so a download and a removal never overlap.

use std::collections::{HashSet, VecDeque};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{ExitStatus, Stdio};
use std::sync::Arc;
use std::time::Duration;

use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use parking_lot::Mutex;
use serde_json::{Value, json};
use tokio::process::Child;
use tokio::sync::watch;

use crate::catalog::BUILTIN_MODEL_LIST;
use crate::catalog::default_models_dirs;
use crate::library::{ModelLibrary, is_installed};
use crate::pull_progress::{PullProgress, strip_ansi};
use crate::{App, json::reply, random_hex};

/// How often the files are measured while `flm pull` is quiet.
const PROGRESS_INTERVAL: Duration = Duration::from_secs(1);
/// How long `flm pull` has to stop before it is killed.
const STOP_TIMEOUT: Duration = Duration::from_secs(2);
/// How many 1 KiB blocks of the command's last output are kept, for a failure's message.
const TAIL_BLOCKS: usize = 8;

/// A refusal from the Models routes: its status, and the message the page shows.
#[derive(Debug)]
pub struct ModelError {
    pub status: StatusCode,
    pub message: String,
}

impl ModelError {
    pub fn new(status: StatusCode, message: impl Into<String>) -> Self {
        Self {
            status,
            message: message.into(),
        }
    }
}

impl IntoResponse for ModelError {
    fn into_response(self) -> Response {
        reply(self.status, json!({"error": self.message}))
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, ts_rs::TS)]
#[serde(rename_all = "lowercase")]
#[ts(rename = "ModelPullPhase")]
pub(crate) enum Phase {
    Downloading,
    Cancelling,
    Verifying,
    Done,
    Cancelled,
    Failed,
    /// `flm pull` finished, but `flm list` couldn't say whether the model is ready
    Unconfirmed,
    /// the files are there, but for a newer FastFlowLM
    Incompatible,
}

impl Phase {
    fn is_active(self) -> bool {
        matches!(self, Self::Downloading | Self::Cancelling | Self::Verifying)
    }
}

/// Whether a snapshot is of a download still going.
pub fn is_active_snapshot(snapshot: &Value) -> bool {
    matches!(
        snapshot["phase"].as_str(),
        Some("downloading" | "cancelling" | "verifying")
    )
}

/// A download of one of FLM's models, as the page follows it.
#[derive(serde::Serialize, ts_rs::TS)]
#[ts(rename = "ModelPull")]
pub(crate) struct Snapshot<'a> {
    id: &'a str,
    model: &'a str,
    phase: Phase,
    bytes_done: u64,
    /// none until `flm pull` has said what every file of it is
    bytes_total: Option<u64>,
    message: Option<&'a str>,
}

struct Job {
    id: String,
    model: String,
    /// the model, and its base model when that is missing too
    tags: Vec<String>,
    progress: PullProgress,
    bytes_done: u64,
    bytes_total: Option<u64>,
    phase: Phase,
    message: Option<String>,
    /// `flm pull`'s process group, while it runs
    group: Option<i32>,
    /// the snapshots the page follows
    snapshots: watch::Sender<Value>,
}

impl Job {
    fn snapshot(&self) -> Value {
        json!(Snapshot {
            id: &self.id,
            model: &self.model,
            phase: self.phase,
            bytes_done: self.bytes_done,
            bytes_total: self.bytes_total,
            message: self.message.as_deref(),
        })
    }

    fn measure(&mut self) {
        (self.bytes_done, self.bytes_total) = self.progress.measure();
    }

    /// Tells the page's streams, when something changed.
    fn publish(&self) {
        let snapshot = self.snapshot();
        self.snapshots.send_if_modified(|current| {
            let changed = *current != snapshot;
            *current = snapshot;
            changed
        });
    }

    fn cancel(&mut self) {
        self.phase = Phase::Cancelling;
        if let Some(group) = self.group {
            signal_group(group, libc::SIGTERM);
        }
        self.publish();
    }
}

#[derive(Default)]
struct State {
    job: Option<Job>,
    removing: bool,
    closing: bool,
}

#[derive(Default)]
pub struct Pulls {
    state: Arc<Mutex<State>>,
    /// held by a download, FLM's or Hugging Face's, from seeing that none runs until it is the
    /// one that does
    starting: Mutex<()>,
}

/// The slot a removal holds: no download starts until it is dropped.
pub struct RemovalSlot {
    state: Arc<Mutex<State>>,
}

impl Drop for RemovalSlot {
    fn drop(&mut self) {
        self.state.lock().removing = false;
    }
}

impl Pulls {
    /// Starts downloading `tag`, and answers the first snapshot.
    pub async fn start(&self, app: &Arc<App>, tag: &str) -> Result<Value, ModelError> {
        self.check_free()?;
        hf_free(app)?;
        if let Some(error) = store_error(app) {
            return Err(ModelError::new(StatusCode::SERVICE_UNAVAILABLE, error));
        }
        let inventory = app
            .library
            .inventory()
            .await
            .map_err(|e| ModelError::new(StatusCode::SERVICE_UNAVAILABLE, e))?;
        let Some(row) = inventory.get(tag).filter(|_| !tag.starts_with('-')) else {
            return Err(ModelError::new(
                StatusCode::NOT_FOUND,
                "This model is absent from the FastFlowLM catalog.",
            ));
        };
        if is_installed(row) {
            return Err(ModelError::new(
                StatusCode::CONFLICT,
                "This model is already installed.",
            ));
        }
        let metadata = row.as_object().cloned().unwrap_or_default();
        if let Some(reason) =
            app.library
                .unavailable_reason(tag, &metadata, &app.catalog.entries(), &app.catalog)
        {
            return Err(ModelError::new(StatusCode::CONFLICT, reason));
        }
        let mut tags = vec![tag.to_owned()];
        if let Some(base) = row["base_model"].as_str()
            && inventory.get(base).is_some_and(|b| !is_installed(b))
        {
            tags.push(base.to_owned());
        }

        // Checked again: another download may have started while the inventory was read. None
        // starts between this look and the download's taking the slot.
        let _turn = self.turn();
        hf_free(app)?;
        let mut state = self.state.lock();
        check_free(&state)?;
        let (child, output) = spawn_pull(&app.library, tag).map_err(|e| {
            ModelError::new(
                StatusCode::SERVICE_UNAVAILABLE,
                format!("Could not start FastFlowLM: {e}"),
            )
        })?;
        let job = Job {
            id: random_hex(32),
            model: tag.to_owned(),
            progress: PullProgress::new(app.catalog.models_dir(), &tags),
            tags,
            bytes_done: 0,
            bytes_total: None,
            phase: Phase::Downloading,
            message: None,
            group: child.id().and_then(|pid| i32::try_from(pid).ok()),
            snapshots: watch::Sender::new(Value::Null),
        };
        let id = job.id.clone();
        state.job = Some(job);
        let job = state.job.as_mut().expect("just set");
        job.measure();
        job.publish();
        let snapshot = job.snapshot();
        drop(state);
        tokio::spawn(run(app.clone(), id, child, output));
        Ok(snapshot)
    }

    fn check_free(&self) -> Result<(), ModelError> {
        check_free(&self.state.lock())
    }

    /// The turn to start a download, of either kind. Whoever has it sees whether one runs and
    /// takes the slot before the next looks, so two started at once can't both find it free.
    pub fn turn(&self) -> parking_lot::MutexGuard<'_, ()> {
        self.starting.lock()
    }

    /// Takes the slot for a removal.
    pub fn removal_slot(&self) -> Result<RemovalSlot, ModelError> {
        let mut state = self.state.lock();
        let busy = state.job.as_ref().is_some_and(|job| job.phase.is_active());
        if state.closing || state.removing || busy {
            return Err(ModelError::new(
                StatusCode::CONFLICT,
                "Wait for the current model operation to finish.",
            ));
        }
        state.removing = true;
        Ok(RemovalSlot {
            state: self.state.clone(),
        })
    }

    /// The last download, or null.
    pub fn snapshot(&self) -> Value {
        let state = self.state.lock();
        state.job.as_ref().map_or(Value::Null, Job::snapshot)
    }

    /// The models a download is fetching, which the chat's picker leaves out. With
    /// `include_unconfirmed`, also those of a download that may not have worked.
    pub fn pending_tags(&self, include_unconfirmed: bool) -> HashSet<String> {
        let state = self.state.lock();
        let Some(job) = &state.job else {
            return HashSet::new();
        };
        let pending = job.phase.is_active()
            || (include_unconfirmed
                && matches!(job.phase, Phase::Unconfirmed | Phase::Incompatible));
        if pending {
            job.tags.iter().cloned().collect()
        } else {
            HashSet::new()
        }
    }

    /// Drops a finished download of a model that was removed since.
    pub fn forget(&self, tags: &HashSet<String>) {
        let mut state = self.state.lock();
        if state
            .job
            .as_ref()
            .is_some_and(|job| !job.phase.is_active() && tags.contains(&job.model))
        {
            state.job = None;
        }
    }

    /// The snapshots of download `id`, from the current one on.
    pub fn subscribe(&self, id: &str) -> Result<watch::Receiver<Value>, ModelError> {
        let state = self.state.lock();
        match &state.job {
            Some(job) if job.id == id => Ok(job.snapshots.subscribe()),
            _ => Err(ModelError::new(
                StatusCode::NOT_FOUND,
                "That download is no longer available.",
            )),
        }
    }

    /// Stops download `id`. The files so far stay, for the next try to continue from.
    pub fn stop(&self, id: &str) -> Result<Value, ModelError> {
        let mut state = self.state.lock();
        let Some(job) = state.job.as_mut().filter(|job| job.id == id) else {
            return Err(ModelError::new(
                StatusCode::NOT_FOUND,
                "That download is no longer available.",
            ));
        };
        if job.phase == Phase::Downloading && job.group.is_some() {
            job.cancel();
        } else if job.phase != Phase::Cancelling {
            return Err(ModelError::new(
                StatusCode::CONFLICT,
                "This download has already finished transferring.",
            ));
        }
        Ok(job.snapshot())
    }

    /// Stops a download and takes no more: the server is going away.
    pub fn close(&self) {
        let mut state = self.state.lock();
        state.closing = true;
        if let Some(job) = state
            .job
            .as_mut()
            .filter(|job| job.phase == Phase::Downloading)
        {
            job.cancel();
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

    /// Changes download `id`, while it is going: what returns None does nothing.
    fn update<T>(&self, id: &str, change: impl FnOnce(&mut Job) -> T) -> Option<T> {
        let mut state = self.state.lock();
        let job = state.job.as_mut().filter(|job| job.id == id)?;
        let result = change(job);
        job.publish();
        Some(result)
    }
}

/// Refuses while Hugging Face downloads a model: the two kinds of download share the one slot.
fn hf_free(app: &App) -> Result<(), ModelError> {
    if app.hf_pulls.is_active() {
        return Err(ModelError::new(
            StatusCode::CONFLICT,
            "A model download is already running.",
        ));
    }
    Ok(())
}

fn check_free(state: &State) -> Result<(), ModelError> {
    if state.removing {
        return Err(ModelError::new(
            StatusCode::CONFLICT,
            "Wait for the model removal to finish.",
        ));
    }
    if state.closing || state.job.as_ref().is_some_and(|job| job.phase.is_active()) {
        return Err(ModelError::new(
            StatusCode::CONFLICT,
            "A model download is already running.",
        ));
    }
    Ok(())
}

/// Starts `flm pull TAG` in a process group of its own (so stopping it stops what it starts), its
/// output and errors in one pipe.
fn spawn_pull(library: &ModelLibrary, tag: &str) -> std::io::Result<(Child, std::io::PipeReader)> {
    let (reader, writer) = std::io::pipe()?;
    let child = library
        .command(&["pull", tag])
        .stdout(Stdio::from(writer.try_clone()?))
        .stderr(Stdio::from(writer))
        .process_group(0)
        .spawn()?;
    Ok((child, reader))
}

fn signal_group(group: i32, signal: i32) {
    // SAFETY: killpg only sends a signal. A group that has already gone answers ESRCH.
    unsafe {
        libc::killpg(group, signal);
    }
}

/// Follows download `id` to its end: reads the command's output for progress, measures the files
/// while it is quiet, and, once the command exits, checks the model is ready.
async fn run(app: Arc<App>, id: String, mut child: Child, output: std::io::PipeReader) {
    let pulls = &app.pulls;
    let tail = Arc::new(Mutex::new(VecDeque::new()));
    let reader = {
        let app = app.clone();
        let (id, tail) = (id.clone(), tail.clone());
        tokio::task::spawn_blocking(move || read_output(output, &app.pulls, &id, &tail))
    };

    let exit = wait(pulls, &id, &mut child).await;
    pulls.update(&id, |job| job.group = None);
    let _ = tokio::time::timeout(STOP_TIMEOUT, reader).await;
    app.library.invalidate().await;

    let cancelled = pulls
        .update(&id, |job| {
            let cancelled = job.phase == Phase::Cancelling;
            if !cancelled && exit.as_ref().is_ok_and(ExitStatus::success) {
                job.phase = Phase::Verifying;
            }
            cancelled
        })
        .unwrap_or(true);

    let (phase, message) = match exit {
        _ if cancelled => (Phase::Cancelled, None),
        Err(error) => (Phase::Failed, Some(error.to_string())),
        Ok(status) if !status.success() => {
            let how = match status.code() {
                Some(code) => format!("exited with status {code}"),
                None => "was stopped by a signal".to_owned(),
            };
            (Phase::Failed, Some(format!("FastFlowLM {how}.")))
        }
        Ok(_) => check_ready(&app, &id).await,
    };

    let message = match message {
        Some(message) if phase == Phase::Failed => Some(failure_message(message, &tail.lock())),
        other => other,
    };
    pulls.update(&id, |job| {
        job.measure();
        job.phase = phase;
        job.message = message;
    });
}

/// Waits for `flm pull` to exit, measuring the files every second. Once stopped, it has a moment
/// to exit before it is killed.
async fn wait(pulls: &Pulls, id: &str, child: &mut Child) -> std::io::Result<ExitStatus> {
    loop {
        tokio::select! {
            exit = child.wait() => return exit,
            () = tokio::time::sleep(PROGRESS_INTERVAL) => {}
        }
        let cancelling = pulls.update(id, |job| {
            job.measure();
            job.phase == Phase::Cancelling
        });
        if cancelling == Some(true) {
            if let Ok(exit) = tokio::time::timeout(STOP_TIMEOUT, child.wait()).await {
                return exit;
            }
            if let Some(group) = child.id().and_then(|pid| i32::try_from(pid).ok()) {
                signal_group(group, libc::SIGKILL);
            }
            return child.wait().await;
        }
    }
}

/// Reads the command's output, in blocks, into the progress, keeping the last few blocks.
fn read_output(
    mut output: std::io::PipeReader,
    pulls: &Pulls,
    id: &str,
    tail: &Mutex<VecDeque<Vec<u8>>>,
) {
    let mut pending: Vec<u8> = Vec::new();
    let mut block = [0; 1024];
    loop {
        let n = match output.read(&mut block) {
            Ok(0) | Err(_) => break,
            Ok(n) => n,
        };
        {
            let mut tail = tail.lock();
            if tail.len() == TAIL_BLOCKS {
                tail.pop_front();
            }
            tail.push_back(block[..n].to_vec());
        }
        pending.extend_from_slice(&block[..n]);
        // Progress bars redraw with \r: each counts as a line.
        let Some(last) = pending.iter().rposition(|&b| b == b'\n' || b == b'\r') else {
            if pending.len() > 4096 {
                pending.drain(..pending.len() - 4096);
            }
            continue;
        };
        let complete: Vec<u8> = pending.drain(..=last).collect();
        record_progress(pulls, id, complete.split(|&b| b == b'\n' || b == b'\r'));
    }
    if !pending.is_empty() {
        record_progress(pulls, id, std::iter::once(&pending[..]));
    }
}

fn record_progress<'a>(pulls: &Pulls, id: &str, lines: impl Iterator<Item = &'a [u8]>) {
    pulls.update(id, |job| {
        if !job.phase.is_active() {
            return;
        }
        for line in lines {
            job.progress.accept(&String::from_utf8_lossy(line));
        }
        job.measure();
    });
}

/// After `flm pull` exited 0: whether `flm list` now reports the model ready.
async fn check_ready(app: &App, id: &str) -> (Phase, Option<String>) {
    let Some(model) = app.pulls.update(id, |job| job.model.clone()) else {
        return (Phase::Failed, None);
    };
    let inventory = match app.library.inventory().await {
        Ok(inventory) => inventory,
        Err(error) => {
            return (
                Phase::Unconfirmed,
                Some(format!("Couldn’t confirm the model is ready. {error}")),
            );
        }
    };
    let row = inventory.get(&model).cloned().unwrap_or(json!({}));
    if is_installed(&row) {
        return (Phase::Done, None);
    }
    let entries = app.catalog.entries();
    let mut metadata = entries
        .get(&model)
        .and_then(Value::as_object)
        .cloned()
        .unwrap_or_default();
    metadata.extend(
        row.as_object()
            .into_iter()
            .flatten()
            .map(|(k, v)| (k.clone(), v.clone())),
    );
    match app
        .library
        .unavailable_reason(&model, &metadata, &entries, &app.catalog)
    {
        Some(reason) => (Phase::Incompatible, Some(reason)),
        None => (
            Phase::Failed,
            Some("FastFlowLM did not report this model as ready.".to_owned()),
        ),
    }
}

/// A failure's message, with the end of the command's output.
fn failure_message(message: String, tail: &VecDeque<Vec<u8>>) -> String {
    let output = strip_ansi(&String::from_utf8_lossy(
        &tail.iter().flatten().copied().collect::<Vec<u8>>(),
    ));
    let mut message = if output.contains("Downloaded file size or hash did not match.") {
        "A downloaded file did not match FastFlowLM’s expected size or hash.".to_owned()
    } else {
        message
    };
    let lines: Vec<&str> = output.trim().lines().collect();
    let details = lines[lines.len().saturating_sub(16)..].join("\n");
    let details = crate::library::tail(&details, 1800);
    if !details.is_empty() {
        message += "\n";
        message += details;
    }
    message
}

// ------------------------------------------------------------------ the model store

/// The catalog the `flm` command reads: `FLM_CONFIG_PATH`, else one beside the command, in the
/// working folder, or in its installation's `share/flm`, else the built-in one.
pub fn catalog_path(library: &ModelLibrary) -> Option<PathBuf> {
    let executable = crate::commands::find(library.executable())
        .ok()
        .and_then(|path| std::fs::canonicalize(path).ok());
    let directory = executable
        .as_ref()
        .and_then(|path| path.parent().map(Path::to_owned))
        .or_else(|| std::env::current_dir().ok())
        .unwrap_or_default();
    let mut candidates: Vec<PathBuf> = library.paths().config.iter().cloned().collect();
    candidates.push(directory.join("model_list.json"));
    if let Ok(cwd) = std::env::current_dir() {
        candidates.push(cwd.join("model_list.json"));
    }
    if let Some(parent) = directory.parent() {
        candidates.push(parent.join("share/flm/model_list.json"));
    }
    candidates.push(PathBuf::from(BUILTIN_MODEL_LIST));
    candidates.into_iter().find(|path| path.is_file())
}

/// Why nektar can't download or remove models here, if it can't.
pub fn store_error(app: &App) -> Option<String> {
    if !app.upstream.is_loopback() {
        return Some("Model management needs a local FastFlowLM backend.".into());
    }
    let Some(path) = catalog_path(&app.library) else {
        return Some(
            "Set FLM_CONFIG_PATH to the catalog used by your FastFlowLM installation.".into(),
        );
    };
    let flm_root = default_models_dirs(&[path], app.library.paths()).remove(0);
    if real_path(&flm_root) != real_path(app.catalog.models_dir()) {
        return Some(
            "FLM_MODEL_PATH and nektar’s models directory must point to the same store.".into(),
        );
    }
    None
}

/// A path with its links resolved, as far as it exists.
pub fn real_path(path: &Path) -> PathBuf {
    let mut rest = Vec::new();
    let mut existing = path;
    loop {
        if let Ok(real) = std::fs::canonicalize(existing) {
            return rest.iter().rev().fold(real, |path, part| path.join(part));
        }
        match (existing.parent(), existing.file_name()) {
            (Some(parent), Some(name)) => {
                rest.push(name.to_owned());
                existing = parent;
            }
            _ => return path.to_owned(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_failure_keeps_the_end_of_the_output() {
        let tail = VecDeque::from([
            b"[FLM]  Downloaded file size or hash did not match.\n\x1b[31mretry\x1b[0m\n".to_vec(),
        ]);
        let message = failure_message("FastFlowLM exited with status 1.".into(), &tail);
        assert_eq!(
            message,
            "A downloaded file did not match FastFlowLM’s expected size or hash.\n\
             [FLM]  Downloaded file size or hash did not match.\nretry"
        );
        assert_eq!(failure_message("Plain.".into(), &VecDeque::new()), "Plain.");
    }

    #[test]
    fn a_real_path_resolves_what_exists() {
        let dir = tempfile::tempdir().unwrap();
        std::os::unix::fs::symlink(dir.path(), dir.path().join("link")).unwrap();
        let real = std::fs::canonicalize(dir.path()).unwrap();
        assert_eq!(
            real_path(&dir.path().join("link/not/yet")),
            real.join("not/yet")
        );
    }
}
