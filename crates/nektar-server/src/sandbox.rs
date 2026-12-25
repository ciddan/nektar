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

use std::collections::{HashMap, VecDeque};
use std::io;
use std::path::{Component, Path, PathBuf};
use std::process::Stdio;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use tokio::io::{AsyncBufReadExt, AsyncRead, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::process::Command;
use tokio::sync::Semaphore;

use crate::packages::Mounts;

/// The image, its number raised when deploy/sandbox changes.
pub const IMAGE: &str = "localhost/nektar-sandbox:4";
/// marks the containers nektar starts, to find those left behind: the label's name, whose value
/// says which server's they are (`Sandbox::label`)
const LABEL: &str = "nektar-sandbox";
/// the build context, as nektar was built with it: the sandbox's image's, and the fetch image's
/// (fetch.rs)
pub(crate) const CONTEXT: [(&str, &str); 6] = [
    (
        "Containerfile",
        include_str!("../../../deploy/sandbox/Containerfile"),
    ),
    (
        "nektar-run",
        include_str!("../../../deploy/sandbox/nektar-run"),
    ),
    (
        "nektar-kernel.py",
        include_str!("../../../deploy/sandbox/nektar-kernel.py"),
    ),
    (
        "inventory.py",
        include_str!("../../../deploy/sandbox/inventory.py"),
    ),
    (
        "nektar-fetch",
        include_str!("../../../deploy/sandbox/nektar-fetch"),
    ),
    (
        "nektar-relay",
        include_str!("../../../deploy/sandbox/nektar-relay"),
    ),
];
/// what the image has, written into it when it was built (inventory.py)
const INVENTORY: &str = "/etc/nektar-sandbox/inventory.txt";
/// How long a run may take before it is stopped, how much memory the answer's sandbox may use,
/// and how many files of the out folder are kept: Settings' "Time a run may take", "Memory a run
/// may use" and "Files kept", under Running code.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Limits {
    pub time: Duration,
    /// in GB
    pub memory: u64,
    /// the swap it may use besides, in GB
    pub swap: u64,
    /// the files kept of the turn's out folder
    pub files: usize,
    /// the scratch folder's size, in MB: it is in the container's memory
    pub scratch_mb: usize,
}

impl Default for Limits {
    fn default() -> Self {
        Limits {
            time: Duration::from_secs(300),
            memory: 2,
            swap: 1,
            files: 100,
            scratch_mb: 200,
        }
    }
}

/// A run's time, as the model and the user are told it: "5 minutes", "90 seconds".
pub fn spoken(time: Duration) -> String {
    match time.as_secs() {
        1 => "1 second".to_owned(),
        60 => "1 minute".to_owned(),
        s if s % 60 == 0 => format!("{} minutes", s / 60),
        s => format!("{s} seconds"),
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
/// How a run that had no room for its code begins its answer.
const NO_ROOM_SAID: &str = "The sandbox had no room for the code:";
/// How long an answer's container may wait for its next run: past it the next run starts a new
/// one, and the model is told. So an answer whose model thinks for long, or one a server that
/// stopped left, doesn't hold its memory for long. The container stops itself a minute later
/// (nektar-run's `wait`), should the server be gone.
const IDLE: Duration = Duration::from_secs(600);
const IDLE_IN_CONTAINER: Duration = Duration::from_secs(660);
/// How long `podman run --detach` may take
const START_TIME: Duration = Duration::from_secs(30);
/// the in-memory out folder's size, in MB
const OUT_MB: usize = 50;
/// the in-memory folder Node, bun and Deno run the code from, in MB
const RUN_MB: usize = 16;
/// the most names of files left out that a run's note lists
const LEFT_OUT_NAMED: usize = 20;
/// The most read of a run's tar: the out folder, what changed in the scratch folder (of
/// `scratch_mb`), and at most 64 KB of each output, with the scratch folder's list of names.
fn max_tar(scratch_mb: usize) -> usize {
    (OUT_MB + scratch_mb + 3) << 20
}
/// the most kept of podman's own errors
const MAX_PODMAN_ERROR: usize = 4000;
/// runs at once, over all turns
const RUNS_AT_ONCE: usize = 2;
/// nektar-run in the image, which each run execs
const RUN_COMMAND: &str = "/usr/local/bin/nektar-run";
/// the lines of a build's output kept for Settings
const BUILD_LINES: usize = 400;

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
    /// the podman command; none: Podman isn't installed
    podman: Option<PathBuf>,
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

/// Numbers the containers, across every sandbox in the process: two containers can't share a
/// name, and the tests make sandboxes of their own side by side.
static COUNT: AtomicU64 = AtomicU64::new(0);

#[derive(Default)]
struct Build {
    building: bool,
    /// why the last build failed
    failed: Option<String>,
    output: VecDeque<String>,
}

/// What Settings shows of the sandbox.
#[derive(Serialize, Debug, ts_rs::TS)]
#[ts(rename = "SandboxStatus")]
pub struct Status {
    pub podman: bool,
    /// the image is built
    pub image: bool,
    pub building: bool,
    /// why the last build failed
    pub failed: Option<String>,
    /// the last build's output, its last lines
    pub output: Vec<String>,
    /// what the image has, a few lines
    pub inventory: Option<String>,
}

/// What a run did.
#[derive(Debug)]
pub struct Run {
    /// the code's exit code; none when the server stopped it
    pub exit: Option<i32>,
    /// stopped at the time limit
    pub timed_out: bool,
    pub stdout: String,
    pub stderr: String,
    /// the turn's out folder after the run, every file
    pub files: Vec<OutFile>,
    /// what the model should know besides: files left out, and why; state lost, and which
    pub notes: Vec<String>,
}

/// What the model is told when the answer's sandbox started again, by what it had before.
pub const SANDBOX_RESTARTED: &str = "Python's variables and imports, the shell's folder and \
                                 exports, /tmp and background processes are gone; the files kept \
                                 in /work/out remain.";

#[derive(Debug, PartialEq)]
pub struct OutFile {
    /// its path in the out folder
    pub name: String,
    pub size: u64,
    /// new or changed by this run
    pub changed: bool,
}

/// A turn's folder: the originals of what was attached in `in`, the runs' files in `out`.
/// Removed when dropped.
pub struct TurnFolder {
    path: PathBuf,
    /// the names of the files in `in`
    files: Vec<String>,
    /// the conversation's packages, which each run is given read-only
    packages: Mounts,
    /// what each run may take
    limits: Limits,
    /// the answer's container, once a run started it; held while a run uses it, so the turn's
    /// runs take turns in it
    container: tokio::sync::Mutex<Option<Container>>,
}

/// A container that lasts an answer, removed when it is dropped.
struct Container {
    name: String,
    podman: PathBuf,
    /// when its last run ended, or it started
    used: Instant,
}

impl Drop for Container {
    fn drop(&mut self) {
        remove_container(self.podman.clone(), std::mem::take(&mut self.name));
    }
}

/// Removes a container, whatever it runs, without waiting for it: on a thread of its own,
/// which waits for podman whether or not there is a runtime to spawn on.
fn remove_container(podman: PathBuf, name: String) {
    std::thread::spawn(move || {
        let _ = std::process::Command::new(podman)
            .args(["rm", "--force", "--time", "0", &name])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status();
    });
}

impl TurnFolder {
    /// The files in `/work/in`, by the names the code finds them under.
    #[cfg(test)]
    pub fn files(&self) -> &[String] {
        &self.files
    }

    pub fn out(&self) -> PathBuf {
        self.path.join("out")
    }

    /// The scratch folder: the turn's own, or a link to the conversation's ([`give_scratch`]).
    ///
    /// [`give_scratch`]: TurnFolder::give_scratch
    pub fn scratch(&self) -> PathBuf {
        self.path.join("scratch")
    }

    /// Gives the turn's folder at `path` the conversation's scratch folder, `kept`, made if it
    /// isn't there: its runs start from what it holds, and what they change goes there.
    pub fn give_scratch(path: &Path, kept: &Path) -> io::Result<()> {
        std::fs::create_dir_all(kept)?;
        let scratch = path.join("scratch");
        match std::fs::symlink_metadata(&scratch) {
            Ok(meta) if meta.is_dir() => std::fs::remove_dir_all(&scratch)?,
            Ok(_) => std::fs::remove_file(&scratch)?,
            Err(_) => {}
        }
        std::os::unix::fs::symlink(kept, scratch)
    }

    /// Lets each run take `limits`, rather than the defaults.
    pub fn set_limits(&mut self, limits: Limits) {
        self.limits = limits;
    }

    /// The folder itself.
    pub fn path(&self) -> &Path {
        &self.path
    }

    /// How many of the originals `in` has: those the folder was made with, and those given
    /// since.
    pub fn given(&self) -> usize {
        self.files.len()
    }

    /// Gives `in` of the turn's folder at `path`, which has the first `given` of `originals`,
    /// the rest: files that came in the turn, such as the pictures it made. Answers the names of
    /// all of them, as [`Sandbox::turn_folder`] would have named them.
    pub fn give_more(
        path: &Path,
        given: usize,
        originals: &[(String, PathBuf)],
    ) -> io::Result<Vec<String>> {
        let names = in_names(originals.iter().map(|(name, _)| name.as_str()));
        for (name, (_, stored)) in names.iter().zip(originals).skip(given) {
            std::fs::copy(stored, path.join("in").join(name))?;
        }
        Ok(names)
    }

    /// Gives the runs after this the conversation's packages, as they are now.
    pub fn give_packages(&mut self, packages: Mounts) {
        self.packages = packages;
    }

    /// The folder has the originals named `names` in `in`: those answered by [`give_more`].
    ///
    /// [`give_more`]: TurnFolder::give_more
    pub fn now_has(&mut self, names: Vec<String>) {
        self.files = names;
    }

    /// Gives `in/skills` of the turn's folder at `path` the files of the skills loaded, as they
    /// were then, in place of what it had: each a skill's name, and its files' names and where
    /// the store keeps them.
    pub fn give_skills(path: &Path, skills: &[(String, Vec<(String, PathBuf)>)]) -> io::Result<()> {
        let folder = path.join("in").join(SKILLS_FOLDER);
        match std::fs::remove_dir_all(&folder) {
            Err(error) if error.kind() != io::ErrorKind::NotFound => return Err(error),
            _ => {}
        }
        for (skill, files) in skills.iter().filter(|(_, files)| !files.is_empty()) {
            let dir = folder.join(safe_name(skill));
            std::fs::create_dir_all(&dir)?;
            for (name, stored) in files {
                std::fs::copy(stored, dir.join(safe_name(name)))?;
            }
        }
        Ok(())
    }
}

impl TurnFolder {
    /// Gives `in/documents` of the turn's folder at `path` the files of the documents read, as
    /// they were then, in place of what it had: each a document's type and topic, and its
    /// files' names and where the store keeps them. A topic is a folder's name already
    /// (`store::valid_topic`).
    pub fn give_documents(path: &Path, documents: &[GivenDocument]) -> io::Result<()> {
        let folder = path.join("in").join(DOCUMENTS_FOLDER);
        match std::fs::remove_dir_all(&folder) {
            Err(error) if error.kind() != io::ErrorKind::NotFound => return Err(error),
            _ => {}
        }
        for (document_type, topic, files) in documents.iter().filter(|(_, _, f)| !f.is_empty()) {
            let dir = folder.join(safe_name(document_type)).join(safe_name(topic));
            std::fs::create_dir_all(&dir)?;
            for (name, stored) in files {
                std::fs::copy(stored, dir.join(safe_name(name)))?;
            }
        }
        Ok(())
    }

    /// Gives `in/repos` of the turn's folder at `path` the conversation's repositories, in
    /// place of what it had: each its folder's name and where it is kept. Their files are
    /// linked, not copied, as a repository may have thousands; the sandbox sees them read-only.
    pub fn give_repos(path: &Path, repos: &[(String, PathBuf)]) -> io::Result<()> {
        let folder = path.join("in").join(REPOS_FOLDER);
        match std::fs::remove_dir_all(&folder) {
            Err(error) if error.kind() != io::ErrorKind::NotFound => return Err(error),
            _ => {}
        }
        for (name, kept) in repos {
            link_tree(kept, &folder.join(name))?;
        }
        // a hard link keeps its file's label, which the answer's container, running already,
        // would be refused
        label_like(&path.join("in"), &folder);
        Ok(())
    }
}

/// The SELinux label of the files of an extended attribute's name.
const SELINUX: &std::ffi::CStr = c"security.selinux";

/// Gives `folder` and what it holds the SELinux label `like` has, where they have another: what
/// Podman's `:z` does for a mount's files as its container starts, for files added since. Does
/// nothing where there is no SELinux.
pub(crate) fn label_like(like: &Path, folder: &Path) {
    let Some(label) = selinux_label(like) else {
        return;
    };
    let mut folders = vec![folder.to_owned()];
    while let Some(folder) = folders.pop() {
        set_label(&folder, &label);
        let Ok(entries) = std::fs::read_dir(&folder) else {
            continue;
        };
        for entry in entries.flatten() {
            match entry.file_type() {
                Ok(kind) if kind.is_dir() => folders.push(entry.path()),
                Ok(kind) if kind.is_file() => set_label(&entry.path(), &label),
                _ => {}
            }
        }
    }
}

fn c_path(path: &Path) -> Option<std::ffi::CString> {
    use std::os::unix::ffi::OsStrExt;
    std::ffi::CString::new(path.as_os_str().as_bytes()).ok()
}

/// A file's SELinux label, without following a link; none without SELinux.
fn selinux_label(path: &Path) -> Option<Vec<u8>> {
    let path = c_path(path)?;
    let mut label = vec![0u8; 256];
    // SAFETY: both pointers are valid for the lengths given, and the path is NUL-terminated
    let size = unsafe {
        libc::lgetxattr(
            path.as_ptr(),
            SELINUX.as_ptr(),
            label.as_mut_ptr().cast(),
            label.len(),
        )
    };
    let size = usize::try_from(size).ok()?;
    label.truncate(size);
    Some(label)
}

fn set_label(path: &Path, label: &[u8]) {
    if selinux_label(path).as_deref() == Some(label) {
        return;
    }
    let Some(c_path) = c_path(path) else {
        return;
    };
    // SAFETY: both pointers are valid for the lengths given, and the path is NUL-terminated
    let set = unsafe {
        libc::lsetxattr(
            c_path.as_ptr(),
            SELINUX.as_ptr(),
            label.as_ptr().cast(),
            label.len(),
            0,
        )
    };
    if set != 0 {
        tracing::warn!(target: crate::telemetry::LOCAL,
            "could not label {} for the sandbox: {}",
            path.display(),
            io::Error::last_os_error()
        );
    }
}

/// What a folder takes, its files' sizes added up, without following symbolic links.
pub(crate) fn folder_size(folder: &Path) -> u64 {
    let mut size = 0;
    let mut folders = vec![folder.to_owned()];
    while let Some(folder) = folders.pop() {
        let Ok(entries) = std::fs::read_dir(&folder) else {
            continue;
        };
        for entry in entries.flatten() {
            match entry.file_type() {
                Ok(kind) if kind.is_dir() => folders.push(entry.path()),
                Ok(kind) if kind.is_file() => size += entry.metadata().map_or(0, |m| m.len()),
                _ => {}
            }
        }
    }
    size
}

/// `to`, made with the folders and files of `from`, each file a hard link to its original, or
/// a copy where it can't be one. Symbolic links are left out: one could point anywhere on this
/// machine.
pub(crate) fn link_tree(from: &Path, to: &Path) -> io::Result<()> {
    std::fs::create_dir_all(to)?;
    for entry in std::fs::read_dir(from)? {
        let entry = entry?;
        let (source, target) = (entry.path(), to.join(entry.file_name()));
        let kind = entry.file_type()?;
        if kind.is_dir() {
            link_tree(&source, &target)?;
        } else if kind.is_file() && std::fs::hard_link(&source, &target).is_err() {
            std::fs::copy(&source, &target)?;
        }
    }
    Ok(())
}

impl Drop for TurnFolder {
    fn drop(&mut self) {
        if let Err(error) = std::fs::remove_dir_all(&self.path)
            && error.kind() != io::ErrorKind::NotFound
        {
            tracing::warn!(target: crate::telemetry::LOCAL, "could not remove {}: {error}", self.path.display());
        }
    }
}

/// The label of the containers started by a server whose turns' folders are in `root`: the
/// same for each server with that data folder, and for no other.
pub(crate) fn label_for(root: &Path) -> String {
    let hash = Sha256::digest(root.as_os_str().as_encoded_bytes());
    format!("{LABEL}={}", &hex::encode(hash)[..16])
}

impl Sandbox {
    pub fn new(podman: Option<PathBuf>, root: PathBuf) -> Self {
        Sandbox {
            podman,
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

    fn podman(&self) -> Result<Command, String> {
        let path = self
            .podman
            .as_ref()
            .ok_or("Podman isn't installed: the sandbox runs in it.")?;
        let mut command = Command::new(path);
        command.kill_on_drop(true).stdin(Stdio::null());
        Ok(command)
    }

    /// Whether the image is built.
    pub async fn image_exists(&self) -> bool {
        let Ok(mut command) = self.podman() else {
            return false;
        };
        command
            .args(["image", "exists", IMAGE])
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .await
            .is_ok_and(|status| status.success())
    }

    /// Whether Podman is installed, so that code can run once the image is built.
    pub fn installed(&self) -> bool {
        self.podman.is_some()
    }

    /// Whether code can run: Podman installed and the image built.
    pub async fn ready(&self) -> bool {
        self.podman.is_some() && self.image_exists().await
    }

    /// Whether code can run, as for `ready`; when it can't only because the image isn't built,
    /// a build is started. A new Nektar can want an image of a new tag, which nothing else would
    /// build for those who turned Running code on before. A build that failed isn't
    /// tried again here: Settings says why, and builds it again when asked.
    pub async fn ready_or_build(self: &std::sync::Arc<Self>) -> bool {
        if self.ready().await {
            return true;
        }
        if self.podman.is_none() {
            return false;
        }
        let failed = self.build.lock().failed.is_some();
        if !failed && self.build().is_ok() {
            tracing::info!("building the sandbox's image {IMAGE}, which isn't there");
        }
        false
    }

    pub async fn status(&self) -> Status {
        let image = self.image_exists().await;
        let inventory = if image { self.inventory().await } else { None };
        let build = self.build.lock();
        Status {
            podman: self.podman.is_some(),
            image,
            building: build.building,
            failed: build.failed.clone(),
            output: build.output.iter().cloned().collect(),
            inventory,
        }
    }

    /// What the image has (inventory.py), read from it once.
    pub async fn inventory(&self) -> Option<String> {
        if let Some(known) = self.inventory.lock().clone() {
            return Some(known);
        }
        let mut command = self.podman().ok()?;
        let output = command
            .args([
                "run",
                "--rm",
                "--network=none",
                "--entrypoint",
                "cat",
                IMAGE,
                INVENTORY,
            ])
            .output()
            .await
            .ok()?;
        let text = String::from_utf8_lossy(&output.stdout).trim().to_owned();
        if !output.status.success() || text.is_empty() {
            return None;
        }
        *self.inventory.lock() = Some(text.clone());
        Some(text)
    }

    /// Starts building the image, unless a build is under way. Its output is kept for
    /// `status`.
    pub fn build(self: &std::sync::Arc<Self>) -> Result<(), String> {
        let command = self.podman()?;
        {
            let mut build = self.build.lock();
            if build.building {
                return Ok(());
            }
            *build = Build {
                building: true,
                ..Build::default()
            };
        }
        let sandbox = self.clone();
        tokio::spawn(async move {
            let failed = sandbox.run_build(command).await.err();
            if failed.is_none() {
                *sandbox.inventory.lock() = None;
                sandbox.inventory().await;
            }
            let mut build = sandbox.build.lock();
            build.building = false;
            build.failed = failed;
        });
        Ok(())
    }

    async fn run_build(&self, mut command: Command) -> Result<(), String> {
        let context = tempfile::tempdir().map_err(|e| format!("No folder to build in: {e}"))?;
        for (name, text) in CONTEXT {
            std::fs::write(context.path().join(name), text)
                .map_err(|e| format!("Couldn't write {name} to build: {e}"))?;
        }
        let containerfile = context.path().join("Containerfile");
        let mut child = command
            .arg("build")
            .args(["--pull=missing", "--tag", IMAGE, "--file"])
            .arg(&containerfile)
            .arg(context.path())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(|e| format!("Couldn't start podman: {e}"))?;
        let stdout = child.stdout.take().expect("piped");
        let stderr = child.stderr.take().expect("piped");
        let ((), (), status) = tokio::join!(
            self.keep_lines(stdout),
            self.keep_lines(stderr),
            child.wait()
        );
        match status {
            Ok(status) if status.success() => Ok(()),
            Ok(status) => Err(format!("The build failed ({status}).")),
            Err(e) => Err(format!("The build failed: {e}")),
        }
    }

    /// Keeps a build's output lines as they come.
    async fn keep_lines(&self, stream: impl AsyncRead + Unpin) {
        let mut lines = BufReader::new(stream).lines();
        while let Ok(Some(line)) = lines.next_line().await {
            let mut build = self.build.lock();
            if build.output.len() == BUILD_LINES {
                build.output.pop_front();
            }
            build.output.push_back(line.chars().take(400).collect());
        }
    }

    /// Removes the turns' folders and the containers a server before this one left: one with
    /// this data folder, as another Nektar running beside this one (a debug build beside the
    /// installed app) has containers of its own, which may be running code now.
    pub async fn clean_up(&self) {
        let root = self.root.clone();
        let removed = tokio::task::spawn_blocking(move || match std::fs::remove_dir_all(&root) {
            Err(error) if error.kind() != io::ErrorKind::NotFound => Err(error),
            _ => Ok(()),
        })
        .await;
        if let Ok(Err(error)) = removed {
            tracing::warn!("could not remove the sandbox's folders: {error}");
        }
        self.remove_containers().await;
    }

    /// Removes this server's containers, as it stops: the answers going on end with it, and
    /// their containers would otherwise wait out their idle time, holding their memory.
    pub async fn shut_down(&self) {
        if tokio::time::timeout(Duration::from_secs(10), self.remove_containers())
            .await
            .is_err()
        {
            tracing::warn!("the sandbox's containers weren't all removed in 10 seconds");
        }
    }

    /// Removes the containers labelled as this server's, whatever they run.
    async fn remove_containers(&self) {
        let Ok(mut command) = self.podman() else {
            return;
        };
        let filter = format!("label={}", self.label);
        let Ok(listed) = command
            .args(["ps", "--all", "--quiet", "--filter", &filter])
            .output()
            .await
        else {
            return;
        };
        let ids: Vec<String> = String::from_utf8_lossy(&listed.stdout)
            .split_whitespace()
            .map(str::to_owned)
            .collect();
        if ids.is_empty() {
            return;
        }
        if let Ok(mut command) = self.podman() {
            let _ = command
                .args(["rm", "--force", "--time", "0"])
                .args(&ids)
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .status()
                .await;
        }
    }

    /// A folder for turn `turn`, with copies of `originals` (each a name and the stored file)
    /// in `in`, each under a name of its own.
    pub fn turn_folder(
        &self,
        turn: &str,
        originals: &[(String, PathBuf)],
    ) -> io::Result<TurnFolder> {
        let valid = !turn.is_empty()
            && turn
                .bytes()
                .all(|c| c.is_ascii_alphanumeric() || c == b'-' || c == b'_');
        if !valid {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "invalid turn id",
            ));
        }
        let path = self.root.join(turn);
        if path.exists() {
            std::fs::remove_dir_all(&path)?;
        }
        std::fs::create_dir_all(path.join("in"))?;
        std::fs::create_dir_all(path.join("out"))?;
        std::fs::create_dir_all(path.join("scratch"))?;
        let names = in_names(originals.iter().map(|(name, _)| name.as_str()));
        let folder = TurnFolder {
            path,
            files: names,
            packages: Mounts::default(),
            limits: Limits::default(),
            container: tokio::sync::Mutex::default(),
        };
        for (name, (_, stored)) in folder.files.iter().zip(originals) {
            // a copy, which btrfs and XFS make without copying the bytes
            std::fs::copy(stored, folder.path.join("in").join(name))?;
        }
        Ok(folder)
    }

    /// Runs `code` as [`Sandbox::run_with`] does, in the answer's container as it is.
    #[cfg(test)]
    pub async fn run(
        &self,
        folder: &TurnFolder,
        language: Language,
        code: &str,
    ) -> Result<Run, String> {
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
    ) -> Result<Run, String> {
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
            Err(why) if why.starts_with(NO_ROOM_SAID) => ("stopped", Some("room")),
            Err(_) => ("failed", None),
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
    ) -> Result<Run, String> {
        // Podman is there, before waiting for a turn
        self.podman()?;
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
            scratch_mb,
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
                    return Err(why);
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
                    return Err(format!(
                        "{NO_ROOM_SAID} {errors}. Run with fresh: true to start a new sandbox, \
                         with the files kept in /work/out."
                    ));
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
                return Err(if errors.is_empty() {
                    format!(
                        "The sandbox didn't run the code, and was restarted: {SANDBOX_RESTARTED}"
                    )
                } else {
                    format!(
                        "The sandbox didn't run the code, and was restarted: {errors}. \
                         {SANDBOX_RESTARTED}"
                    )
                });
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
        if tar.len() >= max_tar(scratch_mb) {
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

    /// Starts the answer's container: the same confinement for every run in it, its main
    /// process waiting for them.
    async fn start(&self, folder: &TurnFolder) -> Result<Container, String> {
        let mut command = self.podman()?;
        let podman = self.podman.clone().expect("installed");
        let name = format!(
            "{LABEL}-{}-{}",
            std::process::id(),
            COUNT.fetch_add(1, Ordering::Relaxed)
        );
        // the conversation's packages, there before any is installed, so the mount has
        // something to show the sets in as they come
        if let Some(packages) = folder.packages.folder.clone() {
            tokio::task::spawn_blocking(move || std::fs::create_dir_all(packages))
                .await
                .map_err(|e| e.to_string())?
                .map_err(|e| format!("Couldn't make the packages' folder: {e}"))?;
        }
        let Limits {
            memory,
            swap,
            scratch_mb,
            ..
        } = folder.limits;
        let mount = |from: &Path, to: &str| format!("{}:{to}:ro,z", from.display());
        // the conversation's, which the turn's folder links to: Podman is given the folder itself
        let scratch = folder.scratch();
        let scratch = tokio::task::spawn_blocking(move || {
            std::fs::create_dir_all(&scratch)?;
            scratch.canonicalize()
        })
        .await
        .map_err(|e| e.to_string())?
        .map_err(|e| format!("Couldn't make the scratch folder: {e}"))?;
        command
            .args(["run", "--detach", "--init", "--rm", "--name", &name])
            .arg(format!("--label={}", self.label))
            .args(["--network=none", "--read-only"])
            .args(["--tmpfs", "/tmp:rw,size=256m,mode=1777"])
            .args(["--tmpfs", &format!("/work/out:rw,size={OUT_MB}m,mode=1777")])
            .args([
                "--tmpfs",
                &format!("/work/scratch:rw,size={scratch_mb}m,mode=1777"),
            ])
            .args(["--tmpfs", &format!("/work/run:rw,size={RUN_MB}m,mode=1777")])
            .args(["--cap-drop=all", "--security-opt", "no-new-privileges"])
            .args([
                "--userns=keep-id",
                &format!("--memory={memory}g"),
                // memory and swap together: without it, Podman allows as much swap as memory
                &format!("--memory-swap={}g", memory + swap),
                "--cpus=2",
                "--pids-limit=256",
            ])
            .args(["-v", &mount(&folder.path.join("in"), "/work/in")])
            .args(["-v", &mount(&folder.out(), "/work/prev")])
            .args(["-v", &mount(&scratch, "/work/.scratch")]);
        if let Some(packages) = &folder.packages.folder {
            command.args(["-v", &mount(packages, "/work/.packages")]);
        }
        command
            .args([
                IMAGE,
                "wait",
                &self.idle_in_container().as_secs().to_string(),
            ])
            .stdout(Stdio::null())
            .stderr(Stdio::piped());
        let mut child = command
            .spawn()
            .map_err(|e| format!("Couldn't start podman: {e}"))?;
        // In a task of its own, which goes on should the run be given up on: the container is
        // either handed over, or dropped there, which removes it. Killing podman midway instead
        // could leave a container behind it.
        let container = Container {
            name,
            podman,
            used: Instant::now(),
        };
        let start_time = self.start_time;
        let (started, answer) = tokio::sync::oneshot::channel();
        tokio::spawn(async move {
            let stderr = child.stderr.take().expect("piped");
            let finished = tokio::time::timeout(start_time, async {
                tokio::join!(read_at_most(stderr, MAX_PODMAN_ERROR), child.wait())
            })
            .await;
            let result = match finished {
                Err(_) => {
                    // stopped before the container is removed, so it can't come after
                    let _ = child.kill().await;
                    Err(format!(
                        "The sandbox didn't start in {}.",
                        spoken(start_time)
                    ))
                }
                Ok((_, Err(e))) => Err(format!("Couldn't start podman: {e}")),
                Ok((errors, Ok(status))) if !status.success() => {
                    let errors = String::from_utf8_lossy(&errors).trim().to_owned();
                    Err(format!("The sandbox didn't start: {errors}"))
                }
                Ok(_) => Ok(container),
            };
            // a container not handed over is dropped here, and removed
            let _ = started.send(result);
        });
        answer
            .await
            .map_err(|_| "The sandbox didn't start.".to_owned())?
    }

    /// How long the container waits for a run before it stops itself.
    fn idle_in_container(&self) -> Duration {
        self.idle + (IDLE_IN_CONTAINER - IDLE)
    }

    /// Runs `code` in the container `name`: the code stopped after `code_time`, and podman
    /// after `limit`. Answers what came back on its standard output and error, and podman's
    /// exit code; none when it was still going at `limit`.
    async fn exec(
        &self,
        folder: &TurnFolder,
        name: &str,
        language: Language,
        code: &str,
        code_time: Duration,
        limit: Duration,
    ) -> Result<Option<(Vec<u8>, Vec<u8>, Option<i32>)>, String> {
        let mut command = self.podman()?;
        command
            .args(["exec", "--interactive"])
            .args(["-e", &format!("NEKTAR_TIME={}", code_time.as_secs())]);
        for (key, value) in &folder.packages.env {
            command.args(["-e", &format!("{key}={value}")]);
        }
        command
            .args([name, RUN_COMMAND, language.as_str()])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        let mut child = command
            .spawn()
            .map_err(|e| format!("Couldn't start podman: {e}"))?;
        // a run given up on (the reply stopped) takes the container with it: its state is half
        // made. The next run finds it gone, and starts another
        let mut running = Running {
            podman: self.podman.clone(),
            name: name.to_owned(),
        };
        let mut stdin = child.stdin.take().expect("piped");
        let stdout = child.stdout.take().expect("piped");
        let stderr = child.stderr.take().expect("piped");
        let code = code.to_owned();
        let finished = tokio::time::timeout(limit, async {
            let write = async move {
                // the code may not read it all: what it leaves isn't an error
                let _ = stdin.write_all(code.as_bytes()).await;
                drop(stdin);
            };
            let ((), tar, errors, status) = tokio::join!(
                write,
                read_at_most(stdout, max_tar(folder.limits.scratch_mb)),
                read_at_most(stderr, MAX_PODMAN_ERROR),
                child.wait()
            );
            (tar, errors, status)
        })
        .await;
        let Ok((tar, errors, status)) = finished else {
            // stuck: the caller lets the container go, which removes it
            running.podman = None;
            return Ok(None);
        };
        running.podman = None;
        Ok(Some((tar, errors, status.ok().and_then(|s| s.code()))))
    }
}

/// What the model is told of the sandbox's state, by what nektar-run and the kernel said of it
/// (`state` in the tar, a line each), the sandbox having `memory` GB.
fn state_notes(state: &str, memory: u64) -> Vec<String> {
    let mut notes = Vec::new();
    let mut figures = Vec::new();
    for line in state.lines() {
        match line {
            "python kept" => notes.push(
                "Python was interrupted at the time limit (KeyboardInterrupt): its variables and \
                 imports are kept."
                    .to_owned(),
            ),
            "python restarted" => notes.push(
                "Python didn't stop when interrupted, so it was restarted: its variables and \
                 imports are gone; the files in /work/out are kept."
                    .to_owned(),
            ),
            "python lost" => notes.push(format!(
                "Python itself stopped during the run, killed or out of memory (the sandbox has \
                 {memory} GB): its variables and imports are gone; the files in /work/out are \
                 kept. The next Python run starts afresh."
            )),
            "tmp full" => notes.push(
                "The sandbox's /tmp is full, so this run's output was lost: free space in /tmp \
                 (rm in a bash run), or run with fresh: true."
                    .to_owned(),
            ),
            "python fresh" => notes.push(
                "Python had stopped since the last run, so this run began without its \
                 variables and imports; the files in /work/out are kept."
                    .to_owned(),
            ),
            _ => {
                if let Some(name) = line.strip_prefix("figure ") {
                    figures.push(name);
                }
            }
        }
    }
    if !figures.is_empty() {
        notes.push(format!(
            "The figures left open were saved to /work/out and closed: {}.",
            figures.join(", ")
        ));
    }
    notes
}

/// Reads a stream to its end, keeping at most `most` bytes of it.
pub(crate) async fn read_at_most(mut stream: impl AsyncRead + Unpin, most: usize) -> Vec<u8> {
    let mut kept = Vec::new();
    let mut buffer = vec![0u8; 64 * 1024];
    loop {
        match stream.read(&mut buffer).await {
            Ok(0) | Err(_) => return kept,
            Ok(n) => {
                let room = most.saturating_sub(kept.len());
                kept.extend_from_slice(&buffer[..n.min(room)]);
            }
        }
    }
}

/// The regular files of a ustar archive, by path; it ends at the first block that doesn't read.
fn untar(mut data: &[u8]) -> Vec<(String, Vec<u8>)> {
    let mut files = Vec::new();
    while data.len() >= 512 {
        let header = &data[..512];
        if header.iter().all(|&b| b == 0) {
            break;
        }
        let field = |from: usize, to: usize| {
            let bytes = &header[from..to];
            let end = bytes.iter().position(|&b| b == 0).unwrap_or(bytes.len());
            &bytes[..end]
        };
        let size = std::str::from_utf8(field(124, 136))
            .ok()
            .and_then(|size| usize::from_str_radix(size.trim(), 8).ok());
        let Some(size) = size else { break };
        let padded = size.div_ceil(512) * 512;
        let Some(body) = data.get(512..512 + padded) else {
            break;
        };
        if matches!(header[156], b'0' | 0) {
            let name = String::from_utf8_lossy(field(0, 100));
            let prefix = String::from_utf8_lossy(field(345, 500));
            let path = if prefix.is_empty() {
                name.into_owned()
            } else {
                format!("{prefix}/{name}")
            };
            files.push((path, body[..size].to_vec()));
        }
        data = &data[512 + padded..];
    }
    files
}

/// A path in the tar's folder `folder` (out, scratch) as a path in the turn's: relative, without
/// `..`.
fn in_folder(folder: &str, path: &str) -> Option<String> {
    let inner = path.strip_prefix(folder)?.strip_prefix('/')?;
    let parts: Vec<&str> = Path::new(inner)
        .components()
        .map(|part| match part {
            Component::Normal(name) => name.to_str(),
            _ => None,
        })
        .collect::<Option<_>>()?;
    (!parts.is_empty()).then(|| parts.join("/"))
}

/// Puts the out folder as the run left it in place of what it had: at most `most` files, by
/// name. Answers what was left out.
fn keep_files(
    out: &Path,
    mut written: Vec<(String, Vec<u8>)>,
    most: usize,
) -> io::Result<Vec<String>> {
    written.sort_by(|a, b| a.0.cmp(&b.0));
    let mut notes = Vec::new();
    if written.len() > most {
        let left: Vec<String> = written.drain(most..).map(|(name, _)| name).collect();
        let mut named = left[..left.len().min(LEFT_OUT_NAMED)].join(", ");
        if left.len() > LEFT_OUT_NAMED {
            named += &format!(" and {} more", left.len() - LEFT_OUT_NAMED);
        }
        notes.push(format!("Only {most} files are kept; left out: {named}."));
    }
    // emptied, not removed: the answer's container has this folder mounted, and would keep
    // the one removed
    std::fs::create_dir_all(out)?;
    for entry in std::fs::read_dir(out)? {
        let entry = entry?;
        if entry.file_type()?.is_dir() {
            std::fs::remove_dir_all(entry.path())?;
        } else {
            std::fs::remove_file(entry.path())?;
        }
    }
    for (name, bytes) in written {
        let path = out.join(&name);
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        std::fs::write(path, bytes)?;
    }
    Ok(notes)
}

/// Makes the scratch folder what the run left: the files `changed` written, and those not in
/// `all` (the paths of what it holds, each ended by a NUL, `scratch/` first) removed, with the
/// folders left empty. The folder is the conversation's, through the turn's link to it.
fn keep_scratch(scratch: &Path, all: &[u8], changed: Vec<(String, Vec<u8>)>) -> io::Result<()> {
    let held: std::collections::HashSet<String> = all
        .split(|&b| b == 0)
        .filter_map(|name| in_folder("scratch", &String::from_utf8_lossy(name)))
        .collect();
    std::fs::create_dir_all(scratch)?;
    for (name, path) in files_in(scratch) {
        if !held.contains(&name) {
            std::fs::remove_file(path)?;
        }
    }
    remove_empty_folders(scratch);
    for (name, bytes) in changed {
        let path = scratch.join(&name);
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        std::fs::write(path, bytes)?;
    }
    Ok(())
}

/// Removes the empty folders under `dir`, those emptied by it included; not `dir` itself.
fn remove_empty_folders(dir: &Path) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        if entry.file_type().is_ok_and(|kind| kind.is_dir()) {
            let path = entry.path();
            remove_empty_folders(&path);
            let _ = std::fs::remove_dir(&path);
        }
    }
}

/// Each file of the out folder, by its path in it, with a hash of its bytes.
fn hashes(out: &Path) -> HashMap<String, Vec<u8>> {
    files_in(out)
        .into_iter()
        .filter_map(|(name, path)| {
            let bytes = std::fs::read(path).ok()?;
            Some((name, Sha256::digest(bytes).to_vec()))
        })
        .collect()
}

/// The out folder's files, and which are new or changed since `before`.
fn listing(out: &Path, before: &HashMap<String, Vec<u8>>) -> Vec<OutFile> {
    let after = hashes(out);
    let mut files: Vec<OutFile> = files_in(out)
        .into_iter()
        .map(|(name, path)| OutFile {
            size: std::fs::metadata(path).map_or(0, |m| m.len()),
            changed: before.get(&name) != after.get(&name),
            name,
        })
        .collect();
    files.sort_by(|a, b| a.name.cmp(&b.name));
    files
}

/// The files under `dir`, by their paths in it.
fn files_in(dir: &Path) -> Vec<(String, PathBuf)> {
    let mut found = Vec::new();
    let mut folders = vec![dir.to_owned()];
    while let Some(folder) = folders.pop() {
        let Ok(entries) = std::fs::read_dir(&folder) else {
            continue;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            match entry.file_type() {
                Ok(kind) if kind.is_dir() => folders.push(path),
                Ok(kind) if kind.is_file() => {
                    if let Ok(name) = path.strip_prefix(dir) {
                        found.push((name.to_string_lossy().into_owned(), path));
                    }
                }
                _ => {}
            }
        }
    }
    found
}

/// A run in the answer's container, which removes the container when this is dropped before the
/// run ends.
struct Running {
    /// none once the run has ended
    podman: Option<PathBuf>,
    name: String,
}

impl Drop for Running {
    fn drop(&mut self) {
        if let Some(podman) = self.podman.take() {
            remove_container(podman, std::mem::take(&mut self.name));
        }
    }
}

/// The names the attached files `names` have in `/work/in`, in their order: each made safe, and
/// each its own.
pub fn in_names<'a>(names: impl IntoIterator<Item = &'a str>) -> Vec<String> {
    // the folders of the skills' files, the documents' and the repositories are taken
    let mut taken: Vec<String> = vec![
        SKILLS_FOLDER.to_owned(),
        DOCUMENTS_FOLDER.to_owned(),
        REPOS_FOLDER.to_owned(),
    ];
    for name in names {
        let name = unique_name(&safe_name(name), &taken);
        taken.push(name);
    }
    taken.split_off(3)
}

/// The folder in `/work/in` that holds the files of the skills loaded, each skill's in a folder
/// of its name ([`safe_name`]).
pub const SKILLS_FOLDER: &str = "skills";

/// A document read, as the sandbox is given it: its type, its topic, and its files' names and
/// where the store keeps them.
pub type GivenDocument = (String, String, Vec<(String, PathBuf)>);

/// The folder in `/work/in` that holds the files of the documents the answer read, each in
/// `<type>/<topic>/`.
pub const DOCUMENTS_FOLDER: &str = "documents";

/// The folder in `/work/in` that holds the git repositories the conversation cloned
/// (repos.rs), each in a folder of its own.
pub const REPOS_FOLDER: &str = "repos";

/// The media type a file written in the sandbox is kept with, by its extension.
pub fn mime_for(name: &str) -> &'static str {
    let extension = name
        .rsplit_once('.')
        .map(|(_, extension)| extension.to_ascii_lowercase())
        .unwrap_or_default();
    match extension.as_str() {
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "webp" => "image/webp",
        "gif" => "image/gif",
        "avif" => "image/avif",
        "svg" => "image/svg+xml",
        "pdf" => "application/pdf",
        "txt" | "log" => "text/plain",
        "md" => "text/markdown",
        "csv" => "text/csv",
        "json" => "application/json",
        "html" | "htm" => "text/html",
        "xml" => "application/xml",
        "yaml" | "yml" => "application/yaml",
        "py" => "text/x-python",
        "sh" => "application/x-sh",
        "xlsx" => "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet",
        "docx" => "application/vnd.openxmlformats-officedocument.wordprocessingml.document",
        "zip" => "application/zip",
        "mp3" => "audio/mpeg",
        "wav" => "audio/wav",
        "mp4" => "video/mp4",
        "webm" => "video/webm",
        _ => "application/octet-stream",
    }
}

/// The longest a file's name in `/work/in` is, in bytes: file systems take 255, and
/// [`unique_name`] may add ` (2)` and so on.
const MOST_NAME_BYTES: usize = 200;

/// The longest extension a name that's cut keeps, in bytes: a longer one is cut with the rest.
const MOST_EXTENSION_BYTES: usize = 16;

/// A file name as the code finds it: no folders, no control characters, not hidden, and no
/// longer than [`MOST_NAME_BYTES`], cut before its extension.
pub fn safe_name(name: &str) -> String {
    let base = name.rsplit(['/', '\\']).next().unwrap_or_default();
    let clean: String = base.chars().filter(|c| !c.is_control()).collect();
    // not hidden: no dot first, nor one behind spaces
    let clean = clean
        .trim_start_matches(|c: char| c == '.' || c.is_whitespace())
        .trim_end();
    if clean.is_empty() {
        return "file".to_owned();
    }
    if clean.len() <= MOST_NAME_BYTES {
        return clean.to_owned();
    }
    match clean.rsplit_once('.') {
        Some((stem, extension)) if extension.len() < MOST_EXTENSION_BYTES => {
            let stem = cut_bytes(stem, MOST_NAME_BYTES - extension.len() - 1).trim_end();
            let stem = if stem.is_empty() { "file" } else { stem };
            format!("{stem}.{extension}")
        }
        _ => cut_bytes(clean, MOST_NAME_BYTES).trim_end().to_owned(),
    }
}

/// The longest start of `text` that's at most `most` bytes, on a character's boundary.
fn cut_bytes(text: &str, most: usize) -> &str {
    let mut end = most.min(text.len());
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    &text[..end]
}

/// `name`, or `name (2)` and so on before its extension, whichever `taken` doesn't have.
pub fn unique_name(name: &str, taken: &[String]) -> String {
    if !taken.iter().any(|t| t == name) {
        return name.to_owned();
    }
    let (stem, extension) = match name.rsplit_once('.') {
        Some((stem, extension)) if !stem.is_empty() => (stem, format!(".{extension}")),
        _ => (name, String::new()),
    };
    (2..)
        .map(|n| format!("{stem} ({n}){extension}"))
        .find(|candidate| !taken.contains(candidate))
        .expect("a free name")
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::sync::Arc;

    use super::*;

    /// A sandbox run by the stand-in podman (tests/fake-podman), with its state in a folder of
    /// its own.
    struct Fake {
        dir: tempfile::TempDir,
        /// the stand-in's state
        state: PathBuf,
        sandbox: Arc<Sandbox>,
    }

    impl Fake {
        fn new() -> Self {
            Self::with_state("podman")
        }

        /// A stand-in whose state, its containers' folders with it, is at `state` in its folder.
        fn with_state(state: &str) -> Self {
            let dir = tempfile::tempdir().unwrap();
            let fake = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fake-podman");
            let state = dir.path().join(state);
            fs::create_dir_all(&state).unwrap();
            let podman = dir.path().join("podman.sh");
            fs::write(
                &podman,
                format!(
                    "#!/bin/sh\nFAKE_PODMAN_DIR='{}' exec '{}' \"$@\"\n",
                    state.display(),
                    fake.display()
                ),
            )
            .unwrap();
            make_runnable(&podman);
            let sandbox = Sandbox::new(Some(podman), dir.path().join("sandbox"));
            Fake {
                dir,
                state,
                sandbox: Arc::new(sandbox),
            }
        }

        fn state(&self, name: &str) -> PathBuf {
            self.state.join(name)
        }

        /// With these times to start a container in, and for one to wait for a run.
        fn with_times(mut self, start_time: Duration, idle: Duration) -> Self {
            let sandbox = Arc::try_unwrap(self.sandbox).ok().expect("not shared yet");
            self.sandbox = Arc::new(sandbox.with_times(start_time, idle));
            self
        }

        fn built(self) -> Self {
            fs::write(self.state("image"), "").unwrap();
            self
        }

        fn log(&self) -> String {
            fs::read_to_string(self.state("log")).unwrap_or_default()
        }

        /// How many containers were started.
        fn started(&self) -> usize {
            self.log()
                .lines()
                .filter(|l| l.starts_with("run --detach"))
                .count()
        }

        /// The containers there now, by name.
        fn containers(&self) -> Vec<String> {
            let mut names: Vec<String> = fs::read_dir(self.state("containers"))
                .map(|entries| {
                    entries
                        .flatten()
                        .map(|e| e.file_name().to_string_lossy().into_owned())
                        .collect()
                })
                .unwrap_or_default();
            names.sort();
            names
        }

        /// A container's folder, as the stand-in keeps it: its /work and /tmp.
        fn container(&self) -> PathBuf {
            let names = self.containers();
            assert_eq!(names.len(), 1, "{names:?}");
            self.state("containers").join(&names[0])
        }

        fn folder(&self, originals: &[(&str, &str)]) -> TurnFolder {
            let stored: Vec<(String, PathBuf)> = originals
                .iter()
                .enumerate()
                .map(|(i, (name, text))| {
                    let path = self.dir.path().join(format!("stored-{i}"));
                    fs::write(&path, text).unwrap();
                    (name.to_string(), path)
                })
                .collect();
            self.sandbox.turn_folder("turn-1", &stored).unwrap()
        }
    }

    /// Waits for `done`, at most 5 seconds.
    async fn wait_for(done: impl Fn() -> bool) {
        for _ in 0..100 {
            if done() {
                return;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        assert!(done(), "not done in 5 seconds");
    }

    fn make_runnable(path: &Path) {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(path, fs::Permissions::from_mode(0o755)).unwrap();
    }

    #[tokio::test]
    async fn code_reads_the_turn_s_files_and_keeps_what_it_writes_for_the_next_run() {
        let fake = Fake::new().built();
        let folder = fake.folder(&[("notes.txt", "The NPU is fast."), ("notes.txt", "again")]);
        assert_eq!(folder.files(), ["notes.txt", "notes (2).txt"]);

        let code = "import os\n\
                    print(open('in/notes.txt').read())\n\
                    open('out/count.txt', 'w').write(str(len(os.listdir('in'))))\n";
        let run = fake
            .sandbox
            .run(&folder, Language::Python, code)
            .await
            .unwrap();
        assert_eq!(run.exit, Some(0));
        assert!(!run.timed_out);
        // and the last line's value, as a notebook shows it: what write answers
        assert_eq!(run.stdout, "The NPU is fast.\n1\n");
        assert_eq!(
            run.files,
            [OutFile {
                name: "count.txt".into(),
                size: 1,
                changed: true
            }]
        );

        let code = "cat out/count.txt; mkdir -p out/charts; echo plot > out/charts/a.svg\n\
                    echo oops >&2; exit 3";
        let run = fake
            .sandbox
            .run(&folder, Language::Bash, code)
            .await
            .unwrap();
        assert_eq!(
            (run.exit, run.stdout.as_str(), run.stderr.as_str()),
            (Some(3), "2", "oops\n")
        );
        let files: Vec<(&str, bool)> = run
            .files
            .iter()
            .map(|f| (f.name.as_str(), f.changed))
            .collect();
        assert_eq!(files, [("charts/a.svg", true), ("count.txt", false)]);
        assert_eq!(
            fs::read_to_string(folder.out().join("charts/a.svg")).unwrap(),
            "plot\n"
        );

        let path = folder.path.clone();
        drop(folder);
        assert!(!path.exists(), "the turn's folder goes with it");
    }

    #[tokio::test]
    async fn the_scratch_folder_is_kept_apart_from_the_files_for_the_user() {
        let fake = Fake::new().built();
        let mut folder = fake.folder(&[]);
        folder.set_limits(Limits {
            scratch_mb: 64,
            ..Limits::default()
        });
        // the conversation's, with what an earlier answer left
        let kept = fake.dir.path().join("chat-scratch");
        fs::create_dir_all(kept.join("old")).unwrap();
        fs::write(kept.join("old/note.txt"), "from before").unwrap();
        fs::write(kept.join("gone.txt"), "removed").unwrap();
        TurnFolder::give_scratch(&folder.path, &kept).unwrap();

        let code = "cat scratch/old/note.txt\n\
                    mkdir -p scratch/crops && printf one > scratch/crops/1.png\n\
                    printf two > scratch/2.png && rm scratch/gone.txt\n\
                    printf report > out/report.txt";
        let run = fake
            .sandbox
            .run(&folder, Language::Bash, code)
            .await
            .unwrap();
        assert_eq!((run.exit, run.stdout.as_str()), (Some(0), "from before"));
        // only /work/out's are the user's
        let names: Vec<&str> = run.files.iter().map(|f| f.name.as_str()).collect();
        assert_eq!(names, ["report.txt"]);
        let read = |name: &str| fs::read_to_string(kept.join(name)).ok();
        assert_eq!(read("crops/1.png").as_deref(), Some("one"));
        assert_eq!(read("2.png").as_deref(), Some("two"));
        assert_eq!(read("old/note.txt").as_deref(), Some("from before"));
        assert_eq!(read("gone.txt"), None);

        // a rename keeps the file's bytes, so only the list says where it went
        let code = "mv scratch/2.png scratch/crops/2.png && rm -r scratch/old";
        let run = fake
            .sandbox
            .run(&folder, Language::Bash, code)
            .await
            .unwrap();
        assert_eq!(run.exit, Some(0));
        assert_eq!(read("crops/2.png").as_deref(), Some("two"));
        assert_eq!(read("2.png"), None);
        assert!(!kept.join("old").exists(), "the emptied folder goes too");

        // a fresh sandbox starts from the conversation's
        let run = fake
            .sandbox
            .run_with(
                &folder,
                Language::Bash,
                "find scratch -type f | sort | tr '\\n' ' '",
                true,
            )
            .await
            .unwrap();
        assert_eq!(run.stdout, "scratch/crops/1.png scratch/crops/2.png ");
        let log = fake.log();
        assert!(
            log.contains("--tmpfs /work/scratch:rw,size=64m,mode=1777"),
            "{log}"
        );

        // the turn's folder goes, the conversation's stays
        let path = folder.path.clone();
        drop(folder);
        assert!(!path.exists());
        assert_eq!(read("crops/1.png").as_deref(), Some("one"));
    }

    #[tokio::test]
    async fn a_run_is_shut_off_from_the_network_and_the_machine() {
        let fake = Fake::new().built();
        let folder = fake.folder(&[]);
        fake.sandbox
            .run(&folder, Language::Bash, "true")
            .await
            .unwrap();
        let log = fake.log();
        let run = log.lines().find(|line| line.starts_with("run ")).unwrap();
        for option in [
            "--detach",
            "--init",
            "--rm",
            "--network=none",
            "--read-only",
            "--cap-drop=all",
            "--security-opt no-new-privileges",
            "--userns=keep-id",
            "--memory=2g",
            "--memory-swap=3g",
            "--cpus=2",
            "--pids-limit=256",
            &format!("--label={}", fake.sandbox.label),
            "--tmpfs /work/out:rw,size=50m,mode=1777",
            "--tmpfs /work/run:rw,size=16m,mode=1777",
            "--tmpfs /work/scratch:rw,size=200m,mode=1777",
        ] {
            assert!(run.contains(option), "{option} in {run}");
        }
        let in_dir = folder.path.join("in");
        assert!(run.contains(&format!("-v {}:/work/in:ro,z", in_dir.display())));
        assert!(run.contains(&format!("-v {}:/work/prev:ro,z", folder.out().display())));
        let scratch = folder.scratch().canonicalize().unwrap();
        assert!(run.contains(&format!("-v {}:/work/.scratch:ro,z", scratch.display())));
        assert!(
            run.ends_with("localhost/nektar-sandbox:4 wait 660"),
            "{run}"
        );
        // the run itself, in it
        let exec = log.lines().find(|line| line.starts_with("exec ")).unwrap();
        assert!(exec.contains("-e NEKTAR_TIME=298"), "{exec}");
        assert!(exec.ends_with(" /usr/local/bin/nektar-run bash"), "{exec}");
    }

    #[tokio::test]
    async fn a_run_takes_the_time_and_memory_the_settings_give_it() {
        let fake = Fake::new().built();
        let mut folder = fake.folder(&[]);
        folder.set_limits(Limits {
            time: Duration::from_secs(90),
            memory: 6,
            swap: 0,
            ..Limits::default()
        });
        fake.sandbox
            .run(&folder, Language::Bash, "true")
            .await
            .unwrap();
        let log = fake.log();
        let run = log.lines().find(|line| line.starts_with("run ")).unwrap();
        assert!(run.contains("--memory=6g"), "{run}");
        assert!(run.contains("--memory-swap=6g"), "no swap: {run}");
        let exec = log.lines().find(|line| line.starts_with("exec ")).unwrap();
        assert!(exec.contains("-e NEKTAR_TIME=88"), "{exec}");
        assert_eq!(spoken(Duration::from_secs(90)), "90 seconds");
        assert_eq!(spoken(Duration::from_secs(60)), "1 minute");
        assert_eq!(spoken(Duration::from_secs(300)), "5 minutes");
    }

    #[tokio::test]
    async fn javascript_runs_as_a_module_from_the_run_folder() {
        // Node from this machine's PATH, as the fake runs nektar-run outside a container
        let has_node = std::process::Command::new("node")
            .arg("--version")
            .output()
            .is_ok_and(|o| o.status.success());
        if !has_node {
            eprintln!("no node on PATH: skipped");
            return;
        }
        let fake = Fake::new().built();
        let folder = fake.folder(&[]);
        let code = "const answer: number = 6 * 7;\n\
                    await Promise.resolve();\n\
                    console.log(answer, import.meta.url);";
        let run = fake
            .sandbox
            .run(&folder, Language::Node, code)
            .await
            .unwrap();
        assert_eq!((run.exit, run.stderr.as_str()), (Some(0), ""), "{run:?}");
        assert!(run.stdout.starts_with("42 file://"), "{}", run.stdout);
        assert!(run.stdout.ends_with("/run/main.mts\n"), "{}", run.stdout);
        let log = fake.log();
        assert!(log.lines().any(|l| l.ends_with("nektar-run node")));
    }

    #[tokio::test]
    async fn slow_code_is_stopped_with_its_output_and_a_stuck_run_by_the_server() {
        let fake = Fake::new().built();
        let mut folder = fake.folder(&[]);
        folder.set_limits(Limits {
            time: Duration::from_secs(3),
            ..Limits::default()
        });
        let run = fake
            .sandbox
            .run(
                &folder,
                Language::Bash,
                "echo begun; echo x > out/a.txt; sleep 10",
            )
            .await
            .unwrap();
        assert!(run.timed_out);
        assert_eq!(run.exit, Some(137));
        assert_eq!(run.stdout, "begun\n");
        assert_eq!(run.files.len(), 1);

        // the container lives on: the next run is in it
        let run = fake
            .sandbox
            .run(&folder, Language::Bash, "ls out")
            .await
            .unwrap();
        assert_eq!(run.stdout, "a.txt\n");
        assert_eq!(fake.started(), 1);

        fs::write(fake.state("hang"), "").unwrap();
        let started = Instant::now();
        let run = fake
            .sandbox
            .run(&folder, Language::Bash, "true")
            .await
            .unwrap();
        // its time, and the server's margin
        assert!(started.elapsed() < Duration::from_secs(9));
        assert!(run.timed_out);
        assert_eq!(run.exit, None);
        assert_eq!(run.files.len(), 1, "the files from before stay");
        assert!(
            run.notes[0].contains("the sandbox was restarted"),
            "{run:?}"
        );
        wait_for(|| {
            fake.log()
                .lines()
                .any(|line| line.starts_with("rm --force --time 0 nektar-sandbox-"))
        })
        .await;
        // and the next run is in another, with the files
        fs::remove_file(fake.state("hang")).unwrap();
        wait_for(|| fake.containers().is_empty()).await;
        let run = fake
            .sandbox
            .run(&folder, Language::Bash, "ls out")
            .await
            .unwrap();
        assert_eq!(run.stdout, "a.txt\n");
        assert_eq!(fake.started(), 2);
    }

    #[tokio::test]
    async fn an_answer_s_runs_share_python_s_variables_the_shell_s_state_and_tmp() {
        let fake = Fake::new().built();
        let folder = fake.folder(&[]);
        let run = |language, code: &'static str| fake.sandbox.run(&folder, language, code);

        // like notebook cells: the last expression's value is shown, unless it ends with `;`
        let first = run(
            Language::Python,
            "import math\nrows = [1, 2, 3]\nsum(rows) * 7",
        )
        .await
        .unwrap();
        assert_eq!(
            (first.exit, first.stdout.as_str()),
            (Some(0), "42\n"),
            "{first:?}"
        );
        let second = run(
            Language::Python,
            "rows.append(4)\nprint(math.prod(rows))\nlen(rows);",
        )
        .await
        .unwrap();
        assert_eq!(second.stdout, "24\n", "{second:?}");
        // a script's own guard still runs; sys.exit is the exit code, and the variables stay
        let third = run(
            Language::Python,
            "if __name__ == '__main__':\n    print('main', len(rows))\nimport sys\nsys.exit(3)",
        )
        .await
        .unwrap();
        assert_eq!((third.exit, third.stdout.as_str()), (Some(3), "main 4\n"));
        let fourth = run(Language::Python, "def f():\n    return 1 / 0\nf()")
            .await
            .unwrap();
        assert_eq!(fourth.exit, Some(1));
        assert!(
            fourth.stderr.contains("File \"<run 4>\", line 2, in f"),
            "{}",
            fourth.stderr
        );
        assert!(
            !fourth.stderr.contains("nektar-kernel"),
            "{}",
            fourth.stderr
        );
        assert!(fourth.notes.is_empty(), "{fourth:?}");

        // the shell keeps its folder and exports, not its other variables; /tmp stays
        run(
            Language::Bash,
            // the stand-in's /tmp
            "cd \"$NEKTAR_TMP\"; mkdir -p shell; cd shell\n\
             export GREETING=hello; LOCAL=gone; echo kept > note.txt; exit 0",
        )
        .await
        .unwrap();
        let shell = run(
            Language::Bash,
            "basename \"$PWD\"; echo \"$GREETING ${LOCAL:-unset}\"; cat note.txt",
        )
        .await
        .unwrap();
        assert_eq!(shell.stdout, "shell\nhello unset\nkept\n", "{shell:?}");
        // and Python doesn't take the shell's folder
        let python = run(Language::Python, "import os\nos.path.basename(os.getcwd())")
            .await
            .unwrap();
        assert_ne!(python.stdout, "'shell'\n");
        assert_eq!(fake.started(), 1, "one container for the answer");
    }

    #[tokio::test]
    async fn python_keeps_its_variables_however_deep_the_folders_are() {
        // the page's tests keep the stand-in's state deep in their output: the kernel's socket
        // there is longer than a socket's address may be
        let fake = Fake::with_state(&"deep-folder-".repeat(10));
        let fake = fake.built();
        let folder = fake.folder(&[]);
        let first = fake
            .sandbox
            .run(&folder, Language::Python, "x = 6")
            .await
            .unwrap();
        assert_eq!(
            (first.exit, first.stderr.as_str()),
            (Some(0), ""),
            "{first:?}"
        );
        let second = fake
            .sandbox
            .run(&folder, Language::Python, "x * 7")
            .await
            .unwrap();
        assert_eq!(second.stdout, "42\n", "{second:?}");
    }

    #[tokio::test]
    async fn python_stopped_at_the_time_limit_keeps_its_variables_and_one_that_won_t_stop_is_restarted()
     {
        let fake = Fake::new().built();
        let mut folder = fake.folder(&[]);
        folder.set_limits(Limits {
            time: Duration::from_secs(3),
            memory: 2,
            ..Limits::default()
        });
        let run = |code: &'static str| fake.sandbox.run(&folder, Language::Python, code);

        let slow = run("total = 41\nprint('begun', flush=True)\nimport time\ntime.sleep(30)")
            .await
            .unwrap();
        assert!(slow.timed_out, "{slow:?}");
        assert_eq!(slow.exit, Some(124));
        assert_eq!(slow.stdout, "begun\n");
        assert!(slow.stderr.contains("KeyboardInterrupt"), "{slow:?}");
        assert_eq!(
            slow.notes,
            [
                "Python was interrupted at the time limit (KeyboardInterrupt): its variables and \
              imports are kept."
            ]
        );
        let after = run("total + 1").await.unwrap();
        assert_eq!(
            (after.exit, after.stdout.as_str()),
            (Some(0), "42\n"),
            "{after:?}"
        );

        // code that ignores the interrupt is killed, and Python with it
        let stuck = run(
            "import signal, time\nsignal.signal(signal.SIGINT, signal.SIG_IGN)\n\
             time.sleep(30)",
        )
        .await
        .unwrap();
        assert!(stuck.timed_out, "{stuck:?}");
        assert_eq!(stuck.exit, Some(137));
        assert!(
            stuck.notes[0].starts_with("Python didn't stop when interrupted, so it was restarted")
        );
        let after = run("print(total)").await.unwrap();
        assert!(after.stderr.contains("NameError"), "{after:?}");
        assert!(after.notes.is_empty(), "said once: {after:?}");
        assert_eq!(fake.started(), 1, "the container lived on");
    }

    #[tokio::test]
    async fn a_first_python_run_that_won_t_stop_is_killed_in_time() {
        let fake = Fake::new().built();
        let mut folder = fake.folder(&[]);
        folder.set_limits(Limits {
            time: Duration::from_secs(3),
            memory: 2,
            ..Limits::default()
        });
        let began = Instant::now();
        let stuck = fake
            .sandbox
            .run(
                &folder,
                Language::Python,
                "import signal, time\nsignal.signal(signal.SIGINT, signal.SIG_IGN)\n\
                 print('begun', flush=True)\ntime.sleep(30)",
            )
            .await
            .unwrap();
        // the time, then the 2 seconds it is given to stop: not the server's margin too
        let took = began.elapsed();
        assert!(took < Duration::from_millis(6500), "{took:?}");
        assert!(stuck.timed_out, "{stuck:?}");
        assert_eq!((stuck.exit, stuck.stdout.as_str()), (Some(137), "begun\n"));
        assert!(
            stuck.notes[0].starts_with("Python didn't stop when interrupted, so it was restarted"),
            "{stuck:?}"
        );
        let after = fake
            .sandbox
            .run(&folder, Language::Python, "print('again')")
            .await
            .unwrap();
        assert_eq!(after.stdout, "again\n", "{after:?}");
        assert_eq!(fake.started(), 1);
    }

    #[tokio::test]
    async fn a_file_kept_open_in_out_and_a_background_writer_go_on_writing_there() {
        let fake = Fake::new().built();
        let folder = fake.folder(&[]);
        let run = |language, code: &'static str| fake.sandbox.run(&folder, language, code);
        run(
            Language::Python,
            "log = open('out/log.txt', 'w')\nlog.write('a\\n')\nlog.flush()",
        )
        .await
        .unwrap();
        run(
            Language::Bash,
            "(for i in 1 2 3; do echo $i >> out/count.txt; sleep 0.2; done) &",
        )
        .await
        .unwrap();
        let more = run(Language::Python, "log.write('b\\n')\nlog.flush()")
            .await
            .unwrap();
        assert_eq!(more.exit, Some(0), "{more:?}");
        tokio::time::sleep(Duration::from_millis(1000)).await;
        let read = run(Language::Bash, "cat out/log.txt out/count.txt")
            .await
            .unwrap();
        assert_eq!(read.stdout, "a\nb\n1\n2\n3\n", "{read:?}");
        // and the server keeps them as they are
        assert_eq!(
            fs::read_to_string(folder.out().join("log.txt")).unwrap(),
            "a\nb\n"
        );
    }

    #[tokio::test]
    async fn a_start_that_hangs_is_given_up_on_and_its_container_removed() {
        let fake = Fake::new().built().with_times(Duration::from_secs(1), IDLE);
        fs::write(fake.state("start-seconds"), "60").unwrap();
        let folder = fake.folder(&[]);
        let began = Instant::now();
        let error = fake
            .sandbox
            .run(&folder, Language::Bash, "true")
            .await
            .unwrap_err();
        assert!(began.elapsed() < Duration::from_secs(5));
        assert!(error.starts_with("The sandbox didn't start in"), "{error}");
        let removed = || {
            fake.log()
                .lines()
                .any(|l| l.starts_with("rm --force --time 0 nektar-sandbox-"))
        };
        wait_for(removed).await;
        assert!(fake.containers().is_empty());
    }

    #[tokio::test]
    async fn a_run_given_up_on_as_its_container_starts_leaves_no_container() {
        let fake = Fake::new().built();
        fs::write(fake.state("start-seconds"), "1").unwrap();
        let folder = fake.folder(&[]);
        let run = fake.sandbox.run(&folder, Language::Bash, "true");
        assert!(
            tokio::time::timeout(Duration::from_millis(300), run)
                .await
                .is_err()
        );
        // it started after all, and was removed then
        let removed = || {
            fake.log()
                .lines()
                .any(|l| l.starts_with("rm --force --time 0 nektar-sandbox-"))
        };
        wait_for(|| removed() && fake.containers().is_empty()).await;
        assert_eq!(fake.started(), 1);
    }

    #[tokio::test]
    async fn a_container_that_waited_too_long_for_a_run_is_stopped_and_the_model_told() {
        let fake = Fake::new()
            .built()
            .with_times(START_TIME, Duration::from_secs(1));
        let folder = fake.folder(&[]);
        let run = |code: &'static str| fake.sandbox.run(&folder, Language::Python, code);
        run("x = 1").await.unwrap();
        let started = fake.log();
        let line = started.lines().find(|l| l.starts_with("run ")).unwrap();
        assert!(line.ends_with(" wait 61"), "{line}");
        tokio::time::sleep(Duration::from_millis(1200)).await;
        let after = run("print(x)").await.unwrap();
        assert!(after.stderr.contains("NameError"), "{after:?}");
        assert_eq!(after.notes.len(), 1, "{after:?}");
        assert!(
            after.notes[0]
                .starts_with("The sandbox had waited 1 second for a run, so it was stopped"),
            "{after:?}"
        );
        assert_eq!(fake.started(), 2);
        // the old one removed
        wait_for(|| fake.containers().len() == 1).await;
    }

    #[tokio::test]
    async fn shutting_down_removes_the_containers() {
        let fake = Fake::new().built();
        let folder = fake.folder(&[]);
        fake.sandbox
            .run(&folder, Language::Bash, "sleep 100 &")
            .await
            .unwrap();
        assert_eq!(fake.containers().len(), 1);
        fake.sandbox.shut_down().await;
        assert!(fake.containers().is_empty());
    }

    #[tokio::test]
    async fn a_full_tmp_or_run_folder_is_said_so() {
        let fake = Fake::new().built();
        let folder = fake.folder(&[]);
        let run = |code: &'static str| fake.sandbox.run(&folder, Language::Python, code);
        run("x = 5").await.unwrap();

        // the code runs, which may be what makes room, but its output is lost
        fs::write(fake.state("full-tmp"), "").unwrap();
        let lost = run("x += 1\nprint('lost')").await.unwrap();
        assert_eq!((lost.exit, lost.stdout.as_str()), (Some(0), ""));
        assert_eq!(
            lost.notes,
            [
                "The sandbox's /tmp is full, so this run's output was lost: free space in /tmp \
                 (rm in a bash run), or run with fresh: true."
            ]
        );
        fs::remove_file(fake.state("full-tmp")).unwrap();
        assert_eq!(run("print(x)").await.unwrap().stdout, "6\n");

        // with no room for the code, it isn't run
        fs::write(fake.state("full-run"), "").unwrap();
        let error = run("x += 1").await.unwrap_err();
        assert!(
            error.starts_with("The sandbox had no room for the code:")
                && error.contains("/work/run is full")
                && error.contains("fresh: true"),
            "{error}"
        );
        fs::remove_file(fake.state("full-run")).unwrap();
        assert_eq!(run("print(x)").await.unwrap().stdout, "6\n");
        assert_eq!(fake.started(), 1);
    }

    #[tokio::test]
    async fn python_s_code_runs_as_main_for_pickle_and_multiprocessing() {
        let fake = Fake::new().built();
        let folder = fake.folder(&[]);
        let run = |code: &'static str| fake.sandbox.run(&folder, Language::Python, code);
        let pickled = run("import pickle, sys\n\
             class Point:\n    def __init__(self, x):\n        self.x = x\n\
             p = pickle.loads(pickle.dumps(Point(3)))\n\
             print(p.x, Point.__module__, sys.modules['__main__'].Point is Point)")
        .await
        .unwrap();
        assert_eq!(pickled.stdout, "3 __main__ True\n", "{pickled:?}");
        let pooled = run("import multiprocessing\n\
             def square(n):\n    return n * n\n\
             with multiprocessing.get_context('fork').Pool(2) as pool:\n    \
             print(pool.map(square, [1, 2, 3]))\n\
             print(pickle.loads(pickle.dumps(Point(4))).x)")
        .await
        .unwrap();
        assert_eq!(pooled.stdout, "[1, 4, 9]\n4\n", "{pooled:?}");
    }

    #[tokio::test]
    async fn python_s_last_value_and_its_streams_are_as_a_notebook_s() {
        let fake = Fake::new().built();
        let folder = fake.folder(&[]);
        let run = |code: &'static str| fake.sandbox.run(&folder, Language::Python, code);
        // `;` after text that isn't ASCII
        assert_eq!(
            run("print('x')\n\"Försäljning\";").await.unwrap().stdout,
            "x\n"
        );
        assert_eq!(
            run("\"Försäljning\"  # en kommentar").await.unwrap().stdout,
            "'Försäljning'\n"
        );
        // streams the code closed are new the next run, and an error still gets out
        let closed = run("import sys\nsys.stderr.close()\n1 / 0").await.unwrap();
        assert_eq!(closed.exit, Some(1));
        assert!(closed.stderr.contains("ZeroDivisionError"), "{closed:?}");
        let next = run("sys.stdout.close()\nint('a')").await.unwrap();
        assert!(next.stderr.contains("ValueError"), "{next:?}");
        assert_eq!(run("print('back')").await.unwrap().stdout, "back\n");
    }

    #[tokio::test]
    async fn python_that_died_is_said_to_have_lost_its_variables() {
        let fake = Fake::new().built();
        let folder = fake.folder(&[]);
        let run = |code: &'static str| fake.sandbox.run(&folder, Language::Python, code);
        run("kept = 1").await.unwrap();

        // during a run, as when it runs out of memory
        let died = run("import os, signal\nos.kill(os.getpid(), signal.SIGKILL)")
            .await
            .unwrap();
        assert_eq!(died.exit, Some(137));
        assert!(!died.timed_out);
        assert!(
            died.notes[0].starts_with("Python itself stopped during the run, killed or out of memory (the sandbox has 2 GB)"),
            "{died:?}"
        );
        run("kept = 2").await.unwrap();

        // between runs: by a background process's memory, say
        let pid = fs::read_to_string(fake.container().join("work/run/.nektar/kernel.pid")).unwrap();
        std::process::Command::new("kill")
            .args(["-KILL", pid.trim()])
            .status()
            .unwrap();
        let after = run("print(kept)").await.unwrap();
        assert!(after.stderr.contains("NameError"), "{after:?}");
        assert_eq!(
            after.notes,
            [
                "Python had stopped since the last run, so this run began without its variables \
              and imports; the files in /work/out are kept."
            ]
        );
    }

    #[tokio::test]
    async fn a_fresh_run_starts_a_new_container_with_the_files_alone() {
        let fake = Fake::new().built();
        let folder = fake.folder(&[]);
        fake.sandbox
            .run(
                &folder,
                Language::Python,
                "x = 1\nopen('out/a.txt', 'w').write('a')",
            )
            .await
            .unwrap();
        let old = fake.containers();
        let fresh = fake
            .sandbox
            .run_with(
                &folder,
                Language::Python,
                "print(open('out/a.txt').read())\nx",
                true,
            )
            .await
            .unwrap();
        assert_eq!(fresh.stdout, "a\n");
        assert!(fresh.stderr.contains("NameError"), "{fresh:?}");
        assert_eq!(
            fresh.notes,
            [
                "This run began in a fresh sandbox: Python's variables and imports, the shell's \
              folder and exports, /tmp and background processes are gone; the files kept in \
              /work/out remain."
            ]
        );
        assert_eq!(fake.started(), 2);
        wait_for(|| fake.containers().len() == 1).await;
        assert_ne!(fake.containers(), old);
    }

    #[tokio::test]
    async fn a_container_that_went_away_is_started_again_and_the_model_told() {
        let fake = Fake::new().built();
        let folder = fake.folder(&[]);
        let run = |code: &'static str| fake.sandbox.run(&folder, Language::Bash, code);
        run("export A=1; echo x > out/x.txt").await.unwrap();
        fs::remove_dir_all(fake.container()).unwrap();
        let again = run("echo \"${A:-unset}\"; ls out").await.unwrap();
        assert_eq!(again.stdout, "unset\nx.txt\n");
        assert!(
            again.notes[0].starts_with("The sandbox had stopped, so it was started again"),
            "{again:?}"
        );
        assert_eq!(fake.started(), 2);
    }

    #[tokio::test]
    async fn the_container_goes_with_the_turn_and_one_a_stopped_server_left_with_the_next() {
        let fake = Fake::new().built();
        let folder = fake.folder(&[]);
        fake.sandbox
            .run(&folder, Language::Python, "x = 1")
            .await
            .unwrap();
        let [name] = &fake.containers()[..] else {
            panic!("one container");
        };
        let kernel = fs::read_to_string(fake.container().join("work/run/.nektar/kernel.pid"))
            .unwrap()
            .trim()
            .to_owned();
        drop(folder);
        wait_for(|| fake.containers().is_empty()).await;
        assert!(
            fake.log()
                .lines()
                .any(|l| l == format!("rm --force --time 0 {name}")),
            "{}",
            fake.log()
        );
        // gone, or a zombie no one has reaped yet
        let alive = || {
            fs::read_to_string(format!("/proc/{kernel}/stat")).is_ok_and(|stat| {
                !stat
                    .rsplit_once(") ")
                    .is_some_and(|(_, s)| s.starts_with('Z'))
            })
        };
        wait_for(|| !alive()).await;

        // a server that stopped: its turn's folder isn't dropped, its container left
        let folder = fake.folder(&[]);
        fake.sandbox
            .run(&folder, Language::Bash, "true")
            .await
            .unwrap();
        let [left] = &fake.containers()[..] else {
            panic!("one container");
        };
        let left = left.clone();
        std::mem::forget(folder);
        fake.sandbox.clean_up().await;
        assert!(fake.containers().is_empty());
        assert!(
            fake.log()
                .lines()
                .any(|l| l == format!("rm --force --time 0 {left}"))
        );
    }

    #[tokio::test]
    async fn packages_installed_during_the_answer_are_found_by_its_next_runs() {
        let fake = Fake::new().built();
        let mut folder = fake.folder(&[]);
        let packages = fake.dir.path().join("packages/chat");
        folder.give_packages(Mounts {
            folder: Some(packages.clone()),
            env: Vec::new(),
        });
        let run = |folder, code: &'static str| fake.sandbox.run(folder, Language::Python, code);
        let before = run(&folder, "import greet").await.unwrap();
        assert!(before.stderr.contains("ModuleNotFoundError"), "{before:?}");
        assert!(packages.is_dir(), "made for the mount");
        assert!(
            fake.log()
                .contains(&format!("-v {}:/work/.packages:ro,z", packages.display()))
        );

        // installed as packages.rs does: the set made aside, then renamed into place
        let install = |module: &str| {
            let staging = packages.join(".installing-python");
            fs::create_dir_all(&staging).unwrap();
            fs::write(
                staging.join(format!("{module}.py")),
                format!("NAME = '{module}'\n"),
            )
            .unwrap();
            let set = packages.join("python");
            if set.exists() {
                fs::remove_dir_all(&set).unwrap();
            }
            fs::rename(&staging, &set).unwrap();
        };
        install("greet");
        let first = run(&folder, "import greet\ngreet.NAME").await.unwrap();
        assert_eq!(first.stdout, "'greet'\n", "{first:?}");
        // and installed again, in place of that
        install("hello");
        let second = run(&folder, "import hello\nhello.NAME").await.unwrap();
        assert_eq!(second.stdout, "'hello'\n", "{second:?}");
        // the shell's runs find them too
        let shell = fake
            .sandbox
            .run(
                &folder,
                Language::Bash,
                "ls \"${NEKTAR_WORK:-/work}/python-packages\"",
            )
            .await
            .unwrap();
        assert_eq!(shell.stdout, "hello.py\n", "{shell:?}");
        assert_eq!(fake.started(), 1);
    }

    #[tokio::test]
    async fn figures_left_open_are_saved_to_out_unless_the_code_saved_them() {
        let fake = Fake::new().built();
        let mut folder = fake.folder(&[]);
        // a stand-in for Matplotlib, as a package of the conversation's: this machine may have
        // none
        let packages = fake.dir.path().join("packages/chat");
        let set = packages.join("python/matplotlib");
        fs::create_dir_all(&set).unwrap();
        fs::write(set.join("__init__.py"), "").unwrap();
        fs::write(
            set.join("figure.py"),
            "class Figure:\n    def savefig(self, path, **kwargs):\n        open(path, 'w').write('png')\n",
        )
        .unwrap();
        fs::write(
            set.join("pyplot.py"),
            "from matplotlib.figure import Figure\n\
             figures = {}\n\
             def figure(number=None):\n    \
                 number = number or len(figures) + 1\n    \
                 return figures.setdefault(number, Figure())\n\
             def get_fignums():\n    return sorted(figures)\n\
             def close(which):\n    figures.clear()\n",
        )
        .unwrap();
        folder.give_packages(Mounts {
            folder: Some(packages),
            env: Vec::new(),
        });
        let run = fake
            .sandbox
            .run(
                &folder,
                Language::Python,
                "import matplotlib.pyplot as plt\n\
                 plt.figure()\n\
                 plt.figure().savefig('out/mine.png');",
            )
            .await
            .unwrap();
        assert_eq!((run.exit, run.stderr.as_str()), (Some(0), ""), "{run:?}");
        let names: Vec<&str> = run.files.iter().map(|f| f.name.as_str()).collect();
        assert_eq!(names, ["figure-1.png", "mine.png"]);
        assert_eq!(
            run.notes,
            ["The figures left open were saved to /work/out and closed: figure-1.png."]
        );
        let next = fake
            .sandbox
            .run(&folder, Language::Python, "plt.figure()\nNone")
            .await
            .unwrap();
        let written: Vec<&str> = next
            .files
            .iter()
            .filter(|f| f.changed)
            .map(|f| f.name.as_str())
            .collect();
        assert_eq!(written, ["figure-2.png"], "a name of its own");
    }

    #[tokio::test]
    async fn an_answer_s_runs_take_turns_in_its_container() {
        let fake = Fake::new().built();
        let folder = fake.folder(&[]);
        let (a, b) = tokio::join!(
            fake.sandbox.run(
                &folder,
                Language::Bash,
                "echo a >> out/order.txt; sleep 1; echo a >> out/order.txt"
            ),
            fake.sandbox
                .run(&folder, Language::Bash, "echo b >> out/order.txt"),
        );
        let (a, b) = (a.unwrap(), b.unwrap());
        assert_eq!((a.exit, b.exit), (Some(0), Some(0)));
        let order = fs::read_to_string(folder.out().join("order.txt")).unwrap();
        assert!(order == "a\na\nb\n" || order == "b\na\na\n", "{order}");
        assert_eq!(fake.started(), 1);
    }

    #[test]
    fn files_linked_into_in_get_its_label() {
        let dir = tempfile::tempdir().unwrap();
        let (like, folder) = (dir.path().join("in"), dir.path().join("in/repos/r"));
        fs::create_dir_all(&folder).unwrap();
        let stored = dir.path().join("stored.txt");
        fs::write(&stored, "x").unwrap();
        fs::hard_link(&stored, folder.join("linked.txt")).unwrap();
        if selinux_label(&like).is_none() {
            eprintln!("no SELinux here: nothing to label");
            label_like(&like, &folder);
            return;
        }
        // `in` as Podman's `:z` leaves it, the file as it was stored
        set_label(&like, b"system_u:object_r:container_file_t:s0\0");
        let label = selinux_label(&like).unwrap();
        assert_ne!(selinux_label(&stored).unwrap(), label);
        label_like(&like, &folder);
        assert_eq!(
            selinux_label(&folder.join("linked.txt")),
            Some(label.clone())
        );
        assert_eq!(selinux_label(&folder), Some(label));
    }

    #[tokio::test]
    async fn output_and_files_are_kept_within_limits() {
        let fake = Fake::new().built();
        let mut folder = fake.folder(&[]);
        folder.set_limits(Limits {
            files: 20,
            ..Limits::default()
        });
        let code = "head -c 100000 /dev/zero | tr '\\0' a\n\
                    for i in $(seq 1 25); do echo $i > out/file-$(printf %02d $i).txt; done";
        let run = fake
            .sandbox
            .run(&folder, Language::Bash, code)
            .await
            .unwrap();
        assert_eq!(run.stdout.len(), 65536);
        assert_eq!(run.files.len(), 20);
        assert_eq!(run.files.last().unwrap().name, "file-20.txt");
        assert_eq!(
            run.notes,
            [
                "Only 20 files are kept; left out: file-21.txt, file-22.txt, file-23.txt, file-24.txt, file-25.txt."
            ]
        );
    }

    #[tokio::test]
    async fn a_hundred_files_are_kept_by_default_and_a_long_list_left_out_is_cut_short() {
        let fake = Fake::new().built();
        let folder = fake.folder(&[]);
        let code = "for i in $(seq 1 125); do echo $i > out/file-$(printf %03d $i).txt; done";
        let run = fake
            .sandbox
            .run(&folder, Language::Bash, code)
            .await
            .unwrap();
        assert_eq!(run.files.len(), 100);
        assert_eq!(run.files.last().unwrap().name, "file-100.txt");
        let named: Vec<String> = (101..=120).map(|i| format!("file-{i}.txt")).collect();
        assert_eq!(
            run.notes,
            [format!(
                "Only 100 files are kept; left out: {} and 5 more.",
                named.join(", ")
            )]
        );
    }

    #[tokio::test]
    async fn without_the_image_or_podman_nothing_runs() {
        let fake = Fake::new();
        let folder = fake.folder(&[]);
        let error = fake
            .sandbox
            .run(&folder, Language::Bash, "true")
            .await
            .unwrap_err();
        assert!(error.contains("image not known"), "{error}");
        assert!(!fake.sandbox.ready().await);

        let none = Arc::new(Sandbox::new(None, fake.dir.path().join("none")));
        assert!(!none.ready().await);
        assert!(none.build().unwrap_err().contains("Podman isn't installed"));
        let status = none.status().await;
        assert!(!status.podman && !status.image);
    }

    #[tokio::test]
    async fn an_image_that_isn_t_there_is_built_when_a_turn_wants_it_but_a_failed_one_isn_t_retried()
     {
        let fake = Fake::new();
        fs::write(fake.state("build-seconds"), "0").unwrap();
        let built = |fake: &Fake| {
            fake.log()
                .lines()
                .filter(|l| l.starts_with("build"))
                .count()
        };
        let settled = async |fake: &Fake| loop {
            let status = fake.sandbox.status().await;
            if !status.building {
                break status;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        };

        // not there: not ready for this turn, but built for the next
        assert!(!fake.sandbox.ready_or_build().await);
        assert!(settled(&fake).await.image);
        assert!(fake.sandbox.ready_or_build().await);
        assert_eq!(built(&fake), 1);

        // a build that failed is left to Settings
        fs::remove_file(fake.state("image")).unwrap();
        fs::write(fake.state("fail-build"), "").unwrap();
        fake.sandbox.build().unwrap();
        assert!(settled(&fake).await.failed.is_some());
        assert!(!fake.sandbox.ready_or_build().await);
        assert!(!fake.sandbox.status().await.building);
        assert_eq!(built(&fake), 2);

        let none = Arc::new(Sandbox::new(None, fake.dir.path().join("none")));
        assert!(!none.ready_or_build().await);
    }

    #[tokio::test]
    async fn the_image_is_built_from_the_files_nektar_has_and_says_what_it_has() {
        let fake = Fake::new();
        fs::write(fake.state("build-seconds"), "1").unwrap();
        fake.sandbox.build().unwrap();
        assert!(fake.sandbox.status().await.building);
        fake.sandbox.build().unwrap(); // one build at a time
        let status = loop {
            let status = fake.sandbox.status().await;
            if !status.building {
                break status;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        };
        assert!(status.image);
        assert_eq!(status.failed, None);
        assert!(
            status
                .output
                .iter()
                .any(|line| line.starts_with("STEP 1/8"))
        );
        assert_eq!(
            status.inventory.as_deref(),
            Some("Python 3.13 (fake), with Pillow.\nText and files: grep sed.")
        );
        assert_eq!(
            fs::read_to_string(fake.state("context")).unwrap(),
            "Containerfile\ninventory.py\nnektar-fetch\nnektar-kernel.py\nnektar-relay\nnektar-run\n"
        );
        assert_eq!(
            fake.log()
                .lines()
                .filter(|l| l.starts_with("build"))
                .count(),
            1
        );

        fs::remove_file(fake.state("image")).unwrap();
        fs::write(fake.state("fail-build"), "").unwrap();
        fs::write(fake.state("build-seconds"), "0").unwrap();
        fake.sandbox.build().unwrap();
        let status = loop {
            let status = fake.sandbox.status().await;
            if !status.building {
                break status;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        };
        assert!(!status.image);
        assert!(status.failed.unwrap().starts_with("The build failed"));
        assert!(
            status
                .output
                .iter()
                .any(|line| line.contains("the fake build fails"))
        );
    }

    #[tokio::test]
    async fn starting_removes_what_a_server_before_left() {
        let fake = Fake::new();
        let left = fake.sandbox.turn_folder("old-turn", &[]).unwrap();
        let path = left.path.clone();
        std::mem::forget(left); // as if the server had stopped
        fs::write(fake.state("leftovers"), "abc123\ndef456\n").unwrap();
        fake.sandbox.clean_up().await;
        assert!(!path.exists());
        let log = fake.log();
        assert!(
            log.lines()
                .any(|line| line == "rm --force --time 0 abc123 def456")
        );
        // only its own: those labelled as this server's runs are
        let listed = log.lines().find(|line| line.starts_with("ps ")).unwrap();
        let own = format!("--filter label={}", fake.sandbox.label);
        assert!(listed.ends_with(&own), "{listed}");
    }

    #[test]
    fn each_data_folder_s_containers_are_labelled_apart() {
        let label = |root: &str| Sandbox::new(None, PathBuf::from(root)).label;
        let installed = label("/home/me/.local/share/nektar/sandbox");
        assert_eq!(installed, label("/home/me/.local/share/nektar/sandbox"));
        assert_ne!(installed, label("/src/nektar/.dev-data/sandbox"));
        let (name, value) = installed.split_once('=').unwrap();
        assert_eq!(name, "nektar-sandbox");
        assert_eq!(value.len(), 16);
        assert!(value.chars().all(|c| c.is_ascii_hexdigit()), "{value}");
    }

    /// The real image under the machine's own Podman, built first (deploy/sandbox): only when
    /// asked for, `cargo test -p nektar-server -- --ignored real_sandbox`.
    #[tokio::test]
    #[ignore = "needs Podman and the sandbox's image"]
    async fn real_sandbox_runs_code_shut_off_from_the_network_and_the_machine() {
        let dir = tempfile::tempdir().unwrap();
        let sandbox = Sandbox::new(Some("podman".into()), dir.path().join("sandbox"));
        assert!(
            sandbox.ready().await,
            "podman build -t {IMAGE} deploy/sandbox"
        );
        let inventory = sandbox.inventory().await.unwrap();
        println!("{inventory}");
        assert!(inventory.starts_with("Python 3.13"));
        let stored = dir.path().join("stored");
        fs::write(&stored, "The NPU is fast.").unwrap();
        let folder = sandbox
            .turn_folder("real-turn", &[("notes.txt".into(), stored)])
            .unwrap();
        let python = |code: &'static str| sandbox.run(&folder, Language::Python, code);
        let bash = |code: &'static str| sandbox.run(&folder, Language::Bash, code);

        let run = python(
            "from PIL import Image\n\
             import numpy, pandas, matplotlib, docx, pypdf, lxml, bs4, yaml, openpyxl\n\
             print(open('in/notes.txt').read())\n\
             Image.new('RGB', (8, 8)).save('out/dot.png')",
        )
        .await
        .unwrap();
        assert_eq!((run.exit, run.stderr.as_str()), (Some(0), ""), "{run:?}");
        assert_eq!(run.stdout, "The NPU is fast.\n");
        assert_eq!(run.files[0].name, "dot.png");

        let run = bash(
            "id -u; ls out; for c in rg fd jq magick ffmpeg exiftool pdftotext qpdf sqlite3 git; \
             do command -v $c >/dev/null || echo missing $c; done",
        )
        .await
        .unwrap();
        assert_eq!(run.exit, Some(0), "{run:?}");
        let uid = unsafe { libc::getuid() }.to_string();
        assert_eq!(
            run.stdout,
            format!("{uid}\ndot.png\n"),
            "the same user, the earlier file"
        );

        // JavaScript and TypeScript, run from /work/run as modules
        let js = |language, code: &'static str| sandbox.run(&folder, language, code);
        for language in [Language::Node, Language::Bun, Language::Deno] {
            let run = js(
                language,
                "const n: number = 6 * 7;\nawait Promise.resolve();\nconsole.log(n, import.meta.url);",
            )
            .await
            .unwrap();
            assert!(
                run.stdout.starts_with("42 file:///work/run/main."),
                "{language:?}: {run:?}"
            );
        }

        // nothing outside: no network, no writing but out
        let run = python(
            "import socket\n\
             try:\n    socket.create_connection(('1.1.1.1', 53), timeout=3); print('reached')\n\
             except OSError as e: print('no network')",
        )
        .await
        .unwrap();
        assert_eq!(run.stdout, "no network\n", "{run:?}");
        let run = bash("touch /etc/x 2>&1; touch in/x 2>&1; touch /work/x 2>&1; echo done")
            .await
            .unwrap();
        assert_eq!(
            run.stdout.matches("Read-only file system").count(),
            3,
            "{run:?}"
        );

        // at most 2 GB of memory, and 1 GB of swap
        let run = python("b = bytearray(4 * 1024**3); print('allocated')")
            .await
            .unwrap();
        assert_ne!(run.exit, Some(0), "{run:?}");
        assert!(!run.stdout.contains("allocated"));
        // and 50 MB of files
        let run = bash("head -c 60000000 /dev/zero > out/big; echo $?")
            .await
            .unwrap();
        assert_ne!(run.stdout.trim(), "0", "{run:?}");
    }

    /// The conversation's scratch folder in the real image, under the machine's own Podman: only
    /// when asked for, `cargo test -p nektar-server -- --ignored real_sandbox`.
    #[tokio::test]
    #[ignore = "needs Podman and the sandbox's image"]
    async fn real_sandbox_keeps_the_scratch_folder_for_the_conversation() {
        let dir = tempfile::tempdir().unwrap();
        let sandbox = Sandbox::new(Some("podman".into()), dir.path().join("sandbox"));
        assert!(
            sandbox.ready().await,
            "podman build -t {IMAGE} deploy/sandbox"
        );
        let kept = dir.path().join("chat-scratch");
        let answer = |turn: &str| {
            let mut folder = sandbox.turn_folder(turn, &[]).unwrap();
            folder.set_limits(Limits {
                time: Duration::from_secs(20),
                scratch_mb: 32,
                ..Limits::default()
            });
            TurnFolder::give_scratch(&folder.path, &kept).unwrap();
            folder
        };

        let folder = answer("real-scratch-1");
        let code = "from PIL import Image\n\
                    import os\n\
                    os.makedirs('scratch/crops', exist_ok=True)\n\
                    Image.new('RGB', (40, 30), 'red').save('scratch/crops/1.png')\n\
                    open('scratch/a.txt', 'w').write('a')\n\
                    open('scratch/gone.txt', 'w').write('gone')\n\
                    open('out/report.txt', 'w').write('for the user')";
        let run = sandbox.run(&folder, Language::Python, code).await.unwrap();
        assert_eq!(run.exit, Some(0), "{}", run.stderr);
        let names: Vec<&str> = run.files.iter().map(|f| f.name.as_str()).collect();
        assert_eq!(names, ["report.txt"]);
        assert!(kept.join("crops/1.png").is_file());

        // a rename and a removal, which change no file's bytes
        let code = "mv scratch/a.txt scratch/crops/a.txt && rm scratch/gone.txt";
        let run = sandbox.run(&folder, Language::Bash, code).await.unwrap();
        assert_eq!(run.exit, Some(0), "{}", run.stderr);
        assert_eq!(fs::read_to_string(kept.join("crops/a.txt")).unwrap(), "a");
        assert!(!kept.join("a.txt").exists());
        assert!(!kept.join("gone.txt").exists());

        // too much for the folder: the run says so, and what fitted is kept
        let code = "head -c 40000000 /dev/zero > scratch/big.bin; echo $?";
        let run = sandbox.run(&folder, Language::Bash, code).await.unwrap();
        assert_ne!(run.stdout.trim(), "0", "{}", run.stdout);
        assert!(
            run.stderr.contains("No space left on device"),
            "{}",
            run.stderr
        );
        let run = sandbox
            .run(&folder, Language::Bash, "rm scratch/big.bin")
            .await
            .unwrap();
        assert_eq!(run.exit, Some(0), "{}", run.stderr);
        drop(folder);

        // the next answer, in a new container, finds the folder as the last run left it
        let folder = answer("real-scratch-2");
        let code = "find scratch -type f | sort | tr '\\n' ' '; cat scratch/crops/a.txt";
        let run = sandbox.run(&folder, Language::Bash, code).await.unwrap();
        assert_eq!(run.exit, Some(0), "{}", run.stderr);
        assert_eq!(run.stdout, "scratch/crops/1.png scratch/crops/a.txt a");
        assert!(run.files.is_empty(), "{:?}", run.files);
        drop(folder);
        sandbox.shut_down().await;
    }

    /// The answer's state in the real image, under the machine's own Podman: only when asked
    /// for, `cargo test -p nektar-server -- --ignored real_sandbox`.
    #[tokio::test]
    #[ignore = "needs Podman and the sandbox's image"]
    #[expect(
        clippy::too_many_lines,
        reason = "one answer's runs, in order, each building on the last"
    )]
    async fn real_sandbox_keeps_an_answer_s_state_and_lets_it_go_with_the_turn() {
        let dir = tempfile::tempdir().unwrap();
        let sandbox = Sandbox::new(Some("podman".into()), dir.path().join("sandbox"));
        assert!(
            sandbox.ready().await,
            "podman build -t {IMAGE} deploy/sandbox"
        );
        let mut folder = sandbox.turn_folder("real-state", &[]).unwrap();
        folder.set_limits(Limits {
            time: Duration::from_secs(6),
            memory: 2,
            ..Limits::default()
        });
        let packages = dir.path().join("packages/real");
        folder.give_packages(Mounts {
            folder: Some(packages.clone()),
            env: Vec::new(),
        });
        let run = |language, code: &'static str| sandbox.run(&folder, language, code);
        let names = || async {
            let listed = std::process::Command::new("podman")
                .args(["ps", "--all", "--format", "{{.Names}}", "--filter"])
                .arg(format!("label={}", sandbox.label))
                .output()
                .unwrap();
            String::from_utf8_lossy(&listed.stdout).trim().to_owned()
        };

        // Python's variables, the last value, and the shell's folder and exports
        let first = run(
            Language::Python,
            "import numpy as np\na = np.arange(5)\na.sum()",
        )
        .await
        .unwrap();
        assert_eq!(first.stdout, "np.int64(10)\n", "{first:?}");
        let started = names().await;
        assert!(started.starts_with("nektar-sandbox-"), "{started}");
        let shell = run(
            Language::Bash,
            "mkdir -p /tmp/w && cd /tmp/w && export GREETING=hi && echo x > f\n\
             sleep 300 > /dev/null 2>&1 &\necho $! > bg.pid",
        )
        .await
        .unwrap();
        assert_eq!(shell.exit, Some(0), "{shell:?}");
        let shell = run(
            Language::Bash,
            "pwd; echo $GREETING; cat f; kill -0 $(cat bg.pid) && echo running",
        )
        .await
        .unwrap();
        assert_eq!(shell.stdout, "/tmp/w\nhi\nx\nrunning\n", "{shell:?}");
        let again = run(Language::Python, "print(a * 2)").await.unwrap();
        assert_eq!(again.stdout, "[0 2 4 6 8]\n", "{again:?}");

        // the code is __main__: pickle and multiprocessing find what it defines
        let main = run(
            Language::Python,
            "import multiprocessing, pickle\n\
             class Point:\n    def __init__(self, x):\n        self.x = x\n\
             def square(n):\n    return n * n\n\
             with multiprocessing.Pool(2) as pool:\n    print(pool.map(square, [1, 2, 3]))\n\
             print(pickle.loads(pickle.dumps(Point(3))).x)\n\
             \"Försäljning\";",
        )
        .await
        .unwrap();
        assert_eq!(main.stdout, "[1, 4, 9]\n3\n", "{main:?}");
        // a file kept open in out, written to from run to run
        run(
            Language::Python,
            "log = open('out/log.txt', 'w')\nlog.write('a\\n')\nlog.flush()",
        )
        .await
        .unwrap();
        run(Language::Python, "log.write('b\\n')\nlog.flush()")
            .await
            .unwrap();
        let log = run(Language::Bash, "cat /work/out/log.txt").await.unwrap();
        assert_eq!(log.stdout, "a\nb\n", "{log:?}");
        // stopping every sleep stops the code's, not the container
        let killed = run(
            Language::Bash,
            "for p in /proc/[0-9]*; do\n\
             [ \"$(cat $p/comm 2>/dev/null)\" = sleep ] && kill ${p#/proc/}\ndone\necho done",
        )
        .await
        .unwrap();
        assert_eq!(killed.stdout, "done\n", "{killed:?}");

        // figures left open are saved, not those the code saved itself
        let figures = run(
            Language::Python,
            "import matplotlib.pyplot as plt\nplt.plot([1, 3, 2]); plt.show()\n\
             mine = plt.figure(); plt.plot([2, 1]); mine.savefig('out/mine.png')",
        )
        .await
        .unwrap();
        assert_eq!(
            (figures.exit, figures.stderr.as_str()),
            (Some(0), ""),
            "{figures:?}"
        );
        let names_out: Vec<&str> = figures.files.iter().map(|f| f.name.as_str()).collect();
        assert_eq!(
            names_out,
            ["figure-1.png", "log.txt", "mine.png"],
            "{figures:?}"
        );

        // a time limit interrupts Python and keeps it; code that won't stop restarts it
        let slow = run(Language::Python, "b = 7\nimport time\ntime.sleep(60)")
            .await
            .unwrap();
        assert!(slow.timed_out && slow.exit == Some(124), "{slow:?}");
        assert!(
            slow.notes[0].starts_with("Python was interrupted"),
            "{slow:?}"
        );
        let kept = run(Language::Python, "b + a.sum()").await.unwrap();
        assert_eq!(kept.stdout, "np.int64(17)\n", "{kept:?}");
        let began = Instant::now();
        let stuck = run(
            Language::Python,
            "import signal, time\nsignal.signal(signal.SIGINT, signal.SIG_IGN)\ntime.sleep(60)",
        )
        .await
        .unwrap();
        assert_eq!(stuck.exit, Some(137), "{stuck:?}");
        // killed at the limit, before the server would give up on it
        assert!(
            began.elapsed() < Duration::from_secs(8),
            "{:?}",
            began.elapsed()
        );
        assert!(
            stuck.notes[0].starts_with("Python didn't stop"),
            "{stuck:?}"
        );
        let gone = run(Language::Python, "b").await.unwrap();
        assert!(gone.stderr.contains("NameError"), "{gone:?}");
        // and one that runs out of memory
        let big = run(Language::Python, "c = 1\nb = bytearray(4 * 1024**3)")
            .await
            .unwrap();
        assert_eq!(big.exit, Some(137), "{big:?}");
        assert!(big.notes[0].starts_with("Python itself stopped"), "{big:?}");
        // a full /tmp: the code runs, which may make room, its output lost, and the model told
        run(Language::Bash, "head -c 300M /dev/zero > /tmp/fill")
            .await
            .unwrap();
        let lost = run(Language::Python, "print('lost')").await.unwrap();
        assert_eq!(lost.stdout, "", "{lost:?}");
        assert!(
            lost.notes
                .iter()
                .any(|n| n.starts_with("The sandbox's /tmp is full")),
            "{lost:?}"
        );
        run(Language::Bash, "rm /tmp/fill").await.unwrap();
        let room = run(Language::Bash, "echo room").await.unwrap();
        assert_eq!(room.stdout, "room\n", "{room:?}");
        assert_eq!(names().await, started, "the same container all along");

        // what comes in during the answer: packages, renamed into place as an install does,
        // and a repository's files, linked into `in` (their label is the store's)
        let staging = packages.join(".installing-python");
        fs::create_dir_all(&staging).unwrap();
        fs::write(staging.join("late.py"), "def hi(): return 'hi'\n").unwrap();
        fs::rename(&staging, packages.join("python")).unwrap();
        let store = dir.path().join("repos/real/tools");
        fs::create_dir_all(&store).unwrap();
        fs::write(store.join("README"), "a tool\n").unwrap();
        TurnFolder::give_repos(folder.path(), &[("tools".to_owned(), store)]).unwrap();
        let late = run(
            Language::Python,
            "import late\nprint(late.hi(), open('/work/in/repos/tools/README').read().strip())",
        )
        .await
        .unwrap();
        assert_eq!(late.stdout, "hi a tool\n", "{late:?}");

        // a fresh run: a new container, with the out folder's files alone
        let fresh = sandbox
            .run_with(
                &folder,
                Language::Bash,
                "pwd; echo ${GREETING:-unset}; ls out",
                true,
            )
            .await
            .unwrap();
        assert_eq!(
            fresh.stdout, "/work\nunset\nfigure-1.png\nlog.txt\nmine.png\n",
            "{fresh:?}"
        );
        let second = names().await;
        assert!(second.starts_with("nektar-sandbox-") && second != started);

        // the turn's end takes its container; so does the next server, for one a server left
        drop(folder);
        for _ in 0..100 {
            if names().await.is_empty() {
                break;
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        assert_eq!(names().await, "", "removed with the turn");
        let folder = sandbox.turn_folder("real-left", &[]).unwrap();
        sandbox.run(&folder, Language::Bash, "true").await.unwrap();
        assert!(!names().await.is_empty());
        std::mem::forget(folder);
        sandbox.clean_up().await;
        assert_eq!(names().await, "", "swept");
    }

    #[test]
    fn an_attached_file_never_takes_the_skills_or_the_repositories_folder() {
        assert_eq!(
            in_names(["skills", "documents", "repos", "a.txt"]),
            ["skills (2)", "documents (2)", "repos (2)", "a.txt"]
        );
    }

    #[test]
    fn a_turn_is_given_the_repositories_without_their_symbolic_links() {
        let fake = Fake::new();
        let folder = fake.folder(&[]);
        let kept = fake.dir.path().join("kept/tools");
        fs::create_dir_all(kept.join("src")).unwrap();
        fs::write(kept.join("src/main.py"), "print(1)").unwrap();
        std::os::unix::fs::symlink("/etc/passwd", kept.join("passwd")).unwrap();
        let repos = [("tools".to_owned(), kept.clone())];
        TurnFolder::give_repos(folder.path(), &repos).unwrap();
        let given = folder.path().join("in/repos/tools");
        assert_eq!(
            fs::read_to_string(given.join("src/main.py")).unwrap(),
            "print(1)"
        );
        assert!(fs::symlink_metadata(given.join("passwd")).is_err());
        // given again, in place of what it had: a repository no longer kept goes
        TurnFolder::give_repos(folder.path(), &[]).unwrap();
        assert!(!folder.path().join("in/repos").exists());
        assert!(kept.join("src/main.py").exists());
    }

    #[test]
    fn names_and_paths_stay_inside_their_folders() {
        assert_eq!(safe_name("../../etc/passwd"), "passwd");
        assert_eq!(safe_name("C:\\photos\\.cat.png"), "cat.png");
        assert_eq!(safe_name("..."), "file");
        // nor hidden behind spaces, however long
        assert_eq!(safe_name(". .csv"), "csv");
        let spaced = format!(". {}.csv", " ".repeat(300));
        assert_eq!(safe_name(&spaced), "csv");
        let spaced = format!("a{}.csv", " ".repeat(300));
        assert_eq!(safe_name(&spaced), "a.csv");
        // a long name is cut in bytes, on a character's boundary, before its extension
        let long = format!("{}.csv", "中".repeat(100));
        let cut = safe_name(&long);
        assert!(cut.len() <= MOST_NAME_BYTES, "{} bytes", cut.len());
        assert!(cut.starts_with("中中") && cut.ends_with("中.csv"), "{cut}");
        assert_eq!(safe_name(&"a".repeat(300)), "a".repeat(MOST_NAME_BYTES));
        // an extension too long to keep is cut with the rest
        let odd = format!("xx.{}", "中".repeat(100));
        assert_eq!(safe_name(&odd).len(), MOST_NAME_BYTES - 2);
        assert_eq!(
            unique_name("a.png", &["a.png".into(), "a (2).png".into()]),
            "a (3).png"
        );
        assert_eq!(unique_name("README", &["README".into()]), "README (2)");
        assert_eq!(
            in_folder("out", "out/charts/a.svg").as_deref(),
            Some("charts/a.svg")
        );
        assert_eq!(
            in_folder("scratch", "scratch/crops/1.png").as_deref(),
            Some("crops/1.png")
        );
        for escaping in [
            "out/../x",
            "out//etc/passwd",
            "stdout",
            "out/",
            "out/./a",
            "outside/a",
        ] {
            assert_eq!(in_folder("out", escaping), None, "{escaping}");
        }
        assert_eq!(in_folder("scratch", "scratch-all"), None);
    }
}
