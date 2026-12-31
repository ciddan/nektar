//! The sandbox where the chat's model runs code, with Settings' "Running code" on
//! (plans/sandbox.md).
//!
//! An answer's runs share a Podman container of their own (plans/sandbox-state.md), from the
//! image deploy/sandbox describes, which nektar builds when asked: no network, a read-only
//! system, no capabilities, and limits on memory, processes and time. It sees the turn's files
//! read-only in `/work/in`, and what earlier runs of the turn wrote in `/work/prev`; the
//! conversation's packages too, read-only (packages.rs), mounted whole at `/work/.packages`, to
//! which `/work/node_modules`, `/work/deno` and `/work/python-packages` link. It writes to
//! `/work/out`, a folder in its memory, for the user, and `/work/scratch`, in its memory too,
//! for its own working files: the conversation's, which later answers find again (scratch.rs),
//! and which aren't the reply's files.
//!
//! The answer's first run starts the container, whose main process only waits; each run is a
//! `podman exec` of nektar-run in it, which sends the out folder back as a tar on standard
//! output, with the code's output and exit code. So nothing in the container reaches the
//! network or this machine's disk, and what comes back is read here, within limits. Within the
//! answer, Python keeps its variables (a kernel in the image), bash its folder and exports, and
//! `/tmp`, `/work/out` and background processes stay; a run stopped by the server, or one asked
//! to start fresh, starts a new container, which has only the out folder's files.
//!
//! A turn has a folder of its own (`TurnFolder`): `in` with the originals of what was attached,
//! and `out` with what the runs wrote, and the answer's container. They go when the turn ends;
//! folders and containers left by a server that stopped are removed when the next one starts
//! (`clean_up`). How long a container lasts is the folder's: keeping it longer than an answer
//! would mean keeping it somewhere that outlives the folder.

mod container;
mod error;
mod folder;
mod image;
mod label;
mod result;
#[cfg(test)]
mod testing;
#[cfg(test)]
mod tests;

use std::path::PathBuf;
use std::time::{Duration, Instant};

use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use tokio::sync::Semaphore;

use self::container::max_tar;
use self::image::Build;
use self::result::{hashes, in_folder, keep_files, keep_scratch, listing, state_notes, untar};
use crate::num::spoken;
use crate::podman::Podman;

pub(crate) use self::container::label_for;
pub use self::error::RunError;
pub use self::folder::{DOCUMENTS_FOLDER, GivenDocument, REPOS_FOLDER, TurnFolder, in_names};
pub(crate) use self::image::CONTEXT;
/// for the tests of packages, and the page's types (page_types.rs)
#[cfg(test)]
pub use self::image::{IMAGE, Status};
pub use self::result::{OutFile, Run};

/// How long a run may take before it is stopped, how much memory the answer's sandbox may use,
/// how many files of the out folder are kept, and how large its folders are: Settings' limits of
/// these, under Running code.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Limits {
    pub time: Duration,
    /// in GB
    pub memory: u64,
    /// the swap it may use besides, in GB
    pub swap: u64,
    /// the files kept of the turn's out folder
    pub files: usize,
    /// the out folder's size, in MB: it is in the container's memory
    pub out_mb: usize,
    /// the scratch folder's size, in MB: it is in the container's memory
    pub scratch_mb: usize,
    /// the size of its /tmp, in MB: it is in the container's memory
    pub tmp_mb: usize,
}

impl Default for Limits {
    fn default() -> Self {
        Limits {
            time: Duration::from_secs(300),
            memory: 2,
            swap: 1,
            files: 100,
            out_mb: 50,
            scratch_mb: 200,
            tmp_mb: 256,
        }
    }
}

/// the code itself stops this much before, so its output and files still come back: Python is
/// interrupted then, and killed when it hasn't stopped by the time limit (nektar-kernel.py)
const CODE_MARGIN: Duration = Duration::from_secs(2);

/// the server gives up on a run this much after its time limit, and restarts the container
const SERVER_MARGIN: Duration = Duration::from_secs(3);

/// podman's exit code when it couldn't do what it was asked, as when the container is gone
const PODMAN_FAILED: i32 = 125;

/// nektar-run's exit code when it had no room to write the code (nektar-run)
const NO_ROOM: i32 = 3;

/// How long an answer's container may wait for its next run: past it the next run starts a new
/// one, and the model is told. So an answer whose model thinks for long, or one a server that
/// stopped left, doesn't hold its memory for long. The container stops itself a minute later
/// (nektar-run's `wait`), should the server be gone.
const IDLE: Duration = Duration::from_secs(600);
const IDLE_IN_CONTAINER: Duration = Duration::from_secs(660);

/// How long `podman run --detach` may take
const START_TIME: Duration = Duration::from_secs(30);

/// runs at once, over all turns
const RUNS_AT_ONCE: usize = 2;

#[derive(Clone, Copy, Deserialize, Serialize, PartialEq, Eq, Debug)]
#[serde(rename_all = "lowercase")]
pub enum Language {
    Python,
    Bash,
    /// JavaScript, or TypeScript of erasable syntax, run by Node as an ES module
    Node,
    /// JavaScript or TypeScript, run by bun
    Bun,
    /// JavaScript or TypeScript, run by Deno
    Deno,
}

impl Language {
    pub fn as_str(self) -> &'static str {
        match self {
            Language::Python => "python",
            Language::Bash => "bash",
            Language::Node => "node",
            Language::Bun => "bun",
            Language::Deno => "deno",
        }
    }
}

pub struct Sandbox {
    podman: Podman,
    /// where the turns' folders are
    root: PathBuf,
    /// what its containers are labelled with: `nektar-sandbox=<its folder's hash>`
    label: String,
    build: Mutex<Build>,
    /// what the image has, once read from it
    inventory: Mutex<Option<String>>,
    runs: Semaphore,
    /// how long a container may take to start, and to wait between runs (shorter in tests)
    start_time: Duration,
    idle: Duration,
}

impl Sandbox {
    pub fn new(podman: Option<PathBuf>, root: PathBuf) -> Self {
        Sandbox {
            podman: Podman::new(podman, "the sandbox runs in it"),
            label: label_for(&root),
            root,
            build: Mutex::default(),
            inventory: Mutex::default(),
            runs: Semaphore::new(RUNS_AT_ONCE),
            start_time: START_TIME,
            idle: IDLE,
        }
    }

    /// The sandbox with other times for a container to start, and to wait for a run.
    #[cfg(test)]
    fn with_times(mut self, start_time: Duration, idle: Duration) -> Self {
        self.start_time = start_time;
        self.idle = idle;
        self
    }

    /// Runs `code` as [`Sandbox::run_with`] does, in the answer's container as it is.
    #[cfg(test)]
    pub async fn run(
        &self,
        folder: &TurnFolder,
        language: Language,
        code: &str,
    ) -> Result<Run, RunError> {
        self.run_with(folder, language, code, false).await
    }

    /// Runs `code` in the answer's container, with the turn's folder: started by the answer's
    /// first run, and again after one the server stopped. When `fresh`, in a new container,
    /// which has only the out folder's files of what the answer's earlier runs left.
    pub async fn run_with(
        &self,
        folder: &TurnFolder,
        language: Language,
        code: &str,
        fresh: bool,
    ) -> Result<Run, RunError> {
        let span = tracing::info_span!(
            "sandbox run",
            nektar.language = language.as_str(),
            nektar.fresh = fresh,
            process.exit.code = tracing::field::Empty,
            nektar.limit = tracing::field::Empty,
            nektar.outcome = tracing::field::Empty,
        );
        let started = Instant::now();
        let ran = self.run_in(folder, language, code, fresh);
        let ran = tracing::Instrument::instrument(ran, span.clone()).await;
        // the limit it met, if it met one: its time, its memory (killed, exit 137), or its room
        let (outcome, limit) = match &ran {
            Ok(run) if run.timed_out => ("stopped", Some("time")),
            Ok(run) if run.exit == Some(137) => ("stopped", Some("memory")),
            Ok(run) if run.exit == Some(0) => ("ok", None),
            Ok(_) => ("error", None),
            Err(RunError::NoRoom(_)) => ("stopped", Some("room")),
            Err(RunError::Failed(_)) => ("failed", None),
        };
        if let Ok(Run {
            exit: Some(exit), ..
        }) = &ran
        {
            span.record("process.exit.code", exit);
        }
        if let Some(limit) = limit {
            span.record("nektar.limit", limit);
        }
        span.record("nektar.outcome", outcome);
        if outcome == "failed" {
            crate::telemetry::fail(&span, "the sandbox couldn't run the code");
        }
        let took = started.elapsed();
        crate::telemetry::metrics::sandbox_run(language.as_str(), outcome, limit, took);
        ran
    }

    #[expect(
        clippy::too_many_lines,
        reason = "one straight line: the run, the container started again when it must be, and what came back"
    )]
    async fn run_in(
        &self,
        folder: &TurnFolder,
        language: Language,
        code: &str,
        fresh: bool,
    ) -> Result<Run, RunError> {
        // Podman is there, before waiting for a turn
        self.podman.command()?;
        // the turn's runs one at a time, then no more than RUNS_AT_ONCE over all turns
        let mut held = folder.container.lock().await;
        let _permit = self.runs.acquire().await.map_err(|e| e.to_string())?;
        let out = folder.out();
        let before = tokio::task::spawn_blocking({
            let out = out.clone();
            move || hashes(&out)
        })
        .await
        .map_err(|e| e.to_string())?;
        let mut notes = Vec::new();
        if fresh && held.take().is_some() {
            notes.push(format!(
                "This run began in a fresh sandbox: {SANDBOX_RESTARTED}"
            ));
        }

        let Limits {
            time,
            memory,
            files,
            ..
        } = folder.limits;
        let code_time = time.saturating_sub(CODE_MARGIN).max(Duration::from_secs(1));
        let mut retried = false;
        // waited too long: gone, or about to go by itself
        if held
            .as_ref()
            .is_some_and(|container| container.used.elapsed() >= self.idle)
        {
            *held = None;
            notes.push(format!(
                "The sandbox had waited {} for a run, so it was stopped, and this run began in \
                 a new one: {SANDBOX_RESTARTED}",
                spoken(self.idle)
            ));
        }
        let (tar, elapsed) = loop {
            // Out of the folder while the code runs: when the run is given up on midway, as the
            // user steers the reply, the container is dropped with it, and the code it runs. The
            // answer's next run starts a new one.
            let mut container = match held.take() {
                Some(container) => container,
                None => self.start(folder).await?,
            };
            let started = Instant::now();
            let limit = time + SERVER_MARGIN;
            let ran = self
                .exec(folder, &container.name, language, code, code_time, limit)
                .await;
            let ran = match ran {
                Ok(ran) => ran,
                Err(why) => {
                    *held = Some(container);
                    return Err(why.into());
                }
            };
            let Some((tar, errors, status)) = ran else {
                // stuck: the container goes, and with it what the run would have given back
                return Ok(Run {
                    exit: None,
                    timed_out: true,
                    stdout: String::new(),
                    stderr: String::new(),
                    files: listing(&out, &before),
                    notes: vec![format!(
                        "Stopped after {}, and the sandbox was restarted: this run's output and \
                         files are lost. {SANDBOX_RESTARTED}",
                        spoken(time)
                    )],
                });
            };
            container.used = Instant::now();
            if !untar(&tar).iter().any(|(path, _)| path == "exit") {
                if status == Some(NO_ROOM) {
                    // the container is as it was: the model can make room, or start afresh
                    *held = Some(container);
                    let errors = String::from_utf8_lossy(&errors).trim().to_owned();
                    return Err(RunError::NoRoom(errors));
                }
                // the container is gone, or didn't run it: a new one for the next run, and for
                // this one if the old one was simply gone
                drop(container);
                if status == Some(PODMAN_FAILED) && !retried {
                    retried = true;
                    notes.push(format!(
                        "The sandbox had stopped, so it was started again: {SANDBOX_RESTARTED}"
                    ));
                    continue;
                }
                let errors = String::from_utf8_lossy(&errors).trim().to_owned();
                return Err(RunError::Failed(if errors.is_empty() {
                    format!(
                        "The sandbox didn't run the code, and was restarted: {SANDBOX_RESTARTED}"
                    )
                } else {
                    format!(
                        "The sandbox didn't run the code, and was restarted: {errors}. \
                         {SANDBOX_RESTARTED}"
                    )
                }));
            }
            *held = Some(container);
            break (tar, started.elapsed());
        };

        let entries = untar(&tar);
        let text = |name: &str| {
            entries
                .iter()
                .find(|(path, _)| path == name)
                .map(|(_, bytes)| String::from_utf8_lossy(bytes).into_owned())
        };
        let exit: Option<i32> = text("exit").and_then(|exit| exit.trim().parse().ok());
        let stdout = text("stdout").unwrap_or_default();
        let stderr = text("stderr").unwrap_or_default();
        let state = text("state").unwrap_or_default();
        notes.extend(state_notes(&state, memory));
        if tar.len() >= max_tar(&folder.limits) {
            notes.push("What came back was too large: some files are lost.".to_owned());
        }
        let scratch_all = entries
            .iter()
            .find(|(path, _)| path == "scratch-all")
            .map(|(_, bytes)| bytes.clone());
        let mut written = Vec::new();
        let mut scratch_changed = Vec::new();
        for (path, bytes) in entries {
            if let Some(name) = in_folder("out", &path) {
                written.push((name, bytes));
            } else if let Some(name) = in_folder("scratch", &path) {
                scratch_changed.push((name, bytes));
            }
        }
        // an image from before the scratch folder sends no list: the folder is left as it is
        if let Some(all) = scratch_all {
            let scratch = folder.scratch();
            tokio::task::spawn_blocking(move || keep_scratch(&scratch, &all, scratch_changed))
                .await
                .map_err(|e| e.to_string())?
                .map_err(|e| format!("Couldn't keep the scratch folder's files: {e}"))?;
        }
        let kept = tokio::task::spawn_blocking({
            let out = out.clone();
            move || keep_files(&out, written, files)
        })
        .await
        .map_err(|e| e.to_string())?
        .map_err(|e| format!("Couldn't keep the files written: {e}"))?;
        notes.extend(kept);
        // `timeout` in nektar-run ends the code with KILL; Python's kernel says so itself
        let timed_out = state.lines().any(|line| line == "timeout")
            || (matches!(exit, Some(124 | 137)) && elapsed >= code_time);
        Ok(Run {
            exit,
            timed_out,
            stdout,
            stderr,
            files: listing(&out, &before),
            notes,
        })
    }
}

/// What the model is told when the answer's sandbox started again, by what it had before.
pub const SANDBOX_RESTARTED: &str = "Python's variables and imports, the shell's folder and \
                                 exports, /tmp and background processes are gone; the files kept \
                                 in /work/out remain.";
