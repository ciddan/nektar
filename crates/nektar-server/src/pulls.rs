//! Downloading a model with `flm pull`: one at a time, in the slot downloads.rs keeps.

use std::collections::{HashSet, VecDeque};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{ExitStatus, Stdio};
use std::sync::Arc;
use std::time::Duration;

use axum::http::StatusCode;
use parking_lot::Mutex;
use serde_json::{Value, json};
use tokio::process::Child;

use crate::App;
use crate::catalog::BUILTIN_MODEL_LIST;
use crate::catalog::default_models_dirs;
use crate::child::signal_group;
use crate::downloads::{self, Downloads, Job, ModelError, Pull, State};
use crate::library::{ModelLibrary, is_installed};
use crate::pull_progress::{PullProgress, strip_ansi};

/// How often the files are measured while `flm pull` is quiet.
const PROGRESS_INTERVAL: Duration = Duration::from_secs(1);
/// How long `flm pull` has to stop before it is killed.
const STOP_TIMEOUT: Duration = Duration::from_secs(2);
/// How much of the command's last output is kept, for a failure's message, in bytes.
const TAIL_BYTES: usize = 8 << 10;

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

/// A download of one of FLM's models, as the page follows it.
#[derive(Clone, PartialEq, serde::Serialize, ts_rs::TS)]
#[ts(rename = "ModelPull")]
pub struct Snapshot {
    id: String,
    model: String,
    phase: Phase,
    bytes_done: u64,
    /// none until `flm pull` has said what every file of it is
    bytes_total: Option<u64>,
    message: Option<String>,
}

impl downloads::Snapshot for Snapshot {
    fn is_active(&self) -> bool {
        self.phase.is_active()
    }
}

/// A download of one of FLM's models.
pub struct FlmPull {
    shown: Snapshot,
    /// the model, and its base model when that is missing too
    tags: Vec<String>,
    progress: PullProgress,
    /// `flm pull`'s process group, while it runs
    group: Option<i32>,
}

impl FlmPull {
    fn measure(&mut self) {
        (self.shown.bytes_done, self.shown.bytes_total) = self.progress.measure();
    }

    fn cancel(&mut self) {
        self.shown.phase = Phase::Cancelling;
        if let Some(group) = self.group {
            signal_group(group, libc::SIGTERM);
        }
    }
}

impl Pull for FlmPull {
    type Snapshot = Snapshot;

    const WAITS_FOR_REMOVAL: bool = true;

    fn last(state: &mut State) -> &mut Option<Job<Self>> {
        &mut state.flm
    }

    fn snapshot(&self) -> &Snapshot {
        &self.shown
    }

    fn stop(&mut self) -> Result<(), ModelError> {
        if self.shown.phase == Phase::Downloading && self.group.is_some() {
            self.cancel();
        } else if self.shown.phase != Phase::Cancelling {
            return Err(ModelError::new(
                StatusCode::CONFLICT,
                "This download has already finished transferring.",
            ));
        }
        Ok(())
    }

    fn close(&mut self) {
        if self.shown.phase == Phase::Downloading {
            self.cancel();
        }
    }
}

/// Starts downloading `tag`, and answers the first snapshot.
pub async fn start(app: &Arc<App>, tag: &str) -> Result<Snapshot, ModelError> {
    app.downloads.check_free::<FlmPull>()?;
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

    // Another download may have started while the inventory was read: the slot is looked at
    // again as it is taken.
    let mut running = None;
    let snapshot = app.downloads.begin(|id| {
        let (child, output) = spawn_pull(&app.library, tag).map_err(|e| {
            ModelError::new(
                StatusCode::SERVICE_UNAVAILABLE,
                format!("Could not start FastFlowLM: {e}"),
            )
        })?;
        let mut pull = FlmPull {
            shown: Snapshot {
                id,
                model: tag.to_owned(),
                phase: Phase::Downloading,
                bytes_done: 0,
                bytes_total: None,
                message: None,
            },
            progress: PullProgress::new(app.catalog.models_dir(), &tags),
            tags,
            group: child.id().and_then(|pid| i32::try_from(pid).ok()),
        };
        pull.measure();
        running = Some((child, output));
        Ok(pull)
    })?;
    if let Some((child, output)) = running {
        tokio::spawn(run(app.clone(), snapshot.id.clone(), child, output));
    }
    Ok(snapshot)
}

/// The models a download is fetching, which the chat's picker leaves out. With
/// `include_unconfirmed`, also those of a download that may not have worked.
pub fn pending_tags(downloads: &Downloads, include_unconfirmed: bool) -> HashSet<String> {
    let pending = downloads.read(|pull: &FlmPull| {
        let phase = pull.shown.phase;
        let pending = phase.is_active()
            || (include_unconfirmed && matches!(phase, Phase::Unconfirmed | Phase::Incompatible));
        pending.then(|| pull.tags.iter().cloned().collect())
    });
    pending.flatten().unwrap_or_default()
}

/// Drops a finished download of a model that was removed since.
pub fn forget(downloads: &Downloads, tags: &HashSet<String>) {
    downloads.forget(|pull: &FlmPull| tags.contains(&pull.shown.model));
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

/// Follows download `id` to its end: reads the command's output for progress, measures the files
/// while it is quiet, and, once the command exits, checks the model is ready.
async fn run(app: Arc<App>, id: String, mut child: Child, output: std::io::PipeReader) {
    let downloads = &app.downloads;
    let tail = Arc::new(Mutex::new(VecDeque::new()));
    let reader = {
        let app = app.clone();
        let (id, tail) = (id.clone(), tail.clone());
        tokio::task::spawn_blocking(move || read_output(output, &app.downloads, &id, &tail))
    };

    let exit = wait(downloads, &id, &mut child).await;
    downloads.update(&id, |pull: &mut FlmPull| pull.group = None);
    let _ = tokio::time::timeout(STOP_TIMEOUT, reader).await;
    app.library.invalidate().await;

    let cancelled = downloads
        .update(&id, |pull: &mut FlmPull| {
            let cancelled = pull.shown.phase == Phase::Cancelling;
            if !cancelled && exit.as_ref().is_ok_and(ExitStatus::success) {
                pull.shown.phase = Phase::Verifying;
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
    downloads.update(&id, |pull: &mut FlmPull| {
        pull.measure();
        pull.shown.phase = phase;
        pull.shown.message = message;
    });
}

/// Waits for `flm pull` to exit, measuring the files every second. Once stopped, it has a moment
/// to exit before it is killed.
async fn wait(downloads: &Downloads, id: &str, child: &mut Child) -> std::io::Result<ExitStatus> {
    loop {
        tokio::select! {
            exit = child.wait() => return exit,
            () = tokio::time::sleep(PROGRESS_INTERVAL) => {}
        }
        let cancelling = downloads.update(id, |pull: &mut FlmPull| {
            pull.measure();
            pull.shown.phase == Phase::Cancelling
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

/// Reads the command's output into the progress, as it comes, keeping the last of it in `tail`.
fn read_output(
    mut output: std::io::PipeReader,
    downloads: &Downloads,
    id: &str,
    tail: &Mutex<VecDeque<u8>>,
) {
    let mut pending: Vec<u8> = Vec::new();
    let mut block = [0; 1024];
    loop {
        let n = match output.read(&mut block) {
            Ok(0) | Err(_) => break,
            Ok(n) => n,
        };
        keep_last(&mut tail.lock(), &block[..n]);
        pending.extend_from_slice(&block[..n]);
        // Progress bars redraw with \r: each counts as a line.
        let Some(last) = pending.iter().rposition(|&b| b == b'\n' || b == b'\r') else {
            if pending.len() > 4096 {
                pending.drain(..pending.len() - 4096);
            }
            continue;
        };
        let complete: Vec<u8> = pending.drain(..=last).collect();
        record_progress(downloads, id, complete.split(|&b| b == b'\n' || b == b'\r'));
    }
    if !pending.is_empty() {
        record_progress(downloads, id, std::iter::once(&pending[..]));
    }
}

/// Adds what was `read` to `tail`, which keeps the last [`TAIL_BYTES`], however little each read
/// was: a command that prints line by line is read line by line.
fn keep_last(tail: &mut VecDeque<u8>, read: &[u8]) {
    tail.extend(read);
    tail.drain(..tail.len().saturating_sub(TAIL_BYTES));
}

fn record_progress<'a>(downloads: &Downloads, id: &str, lines: impl Iterator<Item = &'a [u8]>) {
    downloads.update(id, |pull: &mut FlmPull| {
        if !pull.shown.phase.is_active() {
            return;
        }
        for line in lines {
            pull.progress.accept(&String::from_utf8_lossy(line));
        }
        pull.measure();
    });
}

/// After `flm pull` exited 0: whether `flm list` now reports the model ready.
async fn check_ready(app: &App, id: &str) -> (Phase, Option<String>) {
    let model = app
        .downloads
        .update(id, |pull: &mut FlmPull| pull.shown.model.clone());
    let Some(model) = model else {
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
fn failure_message(message: String, tail: &VecDeque<u8>) -> String {
    let output = strip_ansi(&String::from_utf8_lossy(
        &tail.iter().copied().collect::<Vec<u8>>(),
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

/// For the tests of the slot the downloads share (downloads.rs).
#[cfg(test)]
impl FlmPull {
    pub fn going(model: &str) -> Self {
        let tags = vec![model.to_owned(), "its-base".to_owned()];
        FlmPull {
            shown: Snapshot {
                id: "a".to_owned(),
                model: model.to_owned(),
                phase: Phase::Downloading,
                bytes_done: 0,
                bytes_total: None,
                message: None,
            },
            progress: PullProgress::new(Path::new("/nonexistent"), &tags),
            tags,
            group: None,
        }
    }

    pub fn end(&mut self) {
        self.shown.phase = Phase::Done;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_download_that_checks_its_files_can_t_be_stopped() {
        let mut pull = FlmPull::going("m");
        pull.shown.phase = Phase::Verifying;
        // even before its command is seen to have gone
        pull.group = Some(i32::MAX);
        let refused = pull.stop().unwrap_err();
        assert_eq!(
            refused.message,
            "This download has already finished transferring."
        );
        assert!(pull.shown.phase == Phase::Verifying);
        pull.shown.phase = Phase::Cancelling;
        assert!(pull.stop().is_ok(), "asked to stop once more");
    }

    #[test]
    fn a_model_s_missing_base_is_pending_with_it() {
        let downloads = Downloads::default();
        downloads.begin(|_| Ok(FlmPull::going("m"))).unwrap();
        let both = HashSet::from(["m".to_owned(), "its-base".to_owned()]);
        assert_eq!(pending_tags(&downloads, false), both);
    }

    #[test]
    fn a_failure_keeps_the_end_of_the_output() {
        let tail = VecDeque::from(
            b"[FLM]  Downloaded file size or hash did not match.\n\x1b[31mretry\x1b[0m\n".to_vec(),
        );
        let message = failure_message("FastFlowLM exited with status 1.".into(), &tail);
        assert_eq!(
            message,
            "A downloaded file did not match FastFlowLM’s expected size or hash.\n\
             [FLM]  Downloaded file size or hash did not match.\nretry"
        );
        assert_eq!(failure_message("Plain.".into(), &VecDeque::new()), "Plain.");
    }

    #[test]
    fn the_end_of_the_output_is_kept_by_its_size_not_by_the_reads() {
        let mut tail = VecDeque::new();
        let lines: Vec<String> = (1..=12).map(|n| format!("line {n}\n")).collect();
        for line in &lines {
            keep_last(&mut tail, line.as_bytes());
        }
        let message = failure_message("Failed.".into(), &tail);
        assert_eq!(message, format!("Failed.\n{}", lines.concat().trim()));
        // and no more than so much of it
        for _ in 0..TAIL_BYTES / 1000 {
            keep_last(&mut tail, &[b'x'; 1000]);
        }
        keep_last(&mut tail, &[b'y'; 1000]);
        assert_eq!(tail.len(), TAIL_BYTES);
        assert!(tail.iter().rev().take(1000).all(|&b| b == b'y'));
        assert_eq!(tail[0], b'x');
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
