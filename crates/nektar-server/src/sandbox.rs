//! The sandbox where the chat's model runs code, with Settings' "Running code" on
//! (plans/sandbox.md).
//!
//! Each run is a Podman container of its own, from the image deploy/sandbox describes, which
//! nektar builds when asked: no network, a read-only system, no capabilities, and limits on
//! memory, processes and time. It sees the turn's files read-only in `/work/in`, and what
//! earlier runs of the turn wrote in `/work/prev`; the conversation's packages too, read-only
//! (packages.rs), in `/work/node_modules`, `/work/deno` and `/work/python-packages`. It writes to `/work/out`, a folder in its
//! memory; its entry point, nektar-run, sends that folder back as a tar on standard output, with
//! the code's output and exit code. So nothing in the container reaches the network or this
//! machine's disk, and what comes back is read here, within limits.
//!
//! A turn has a folder of its own (`TurnFolder`): `in` with the originals of what was attached,
//! and `out` with what the runs wrote. It goes when the turn ends; folders and containers left
//! by a server that stopped are removed when the next one starts (`clean_up`).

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
pub const IMAGE: &str = "localhost/nektar-sandbox:2";
/// marks the containers nektar starts, to find those left behind: the label's name, whose value
/// says which server's they are (`Sandbox::label`)
const LABEL: &str = "nektar-sandbox";
/// the build context, as nektar was built with it: the sandbox's image's, and the fetch image's
/// (fetch.rs)
pub(crate) const CONTEXT: [(&str, &str); 5] = [
    (
        "Containerfile",
        include_str!("../../../deploy/sandbox/Containerfile"),
    ),
    (
        "nektar-run",
        include_str!("../../../deploy/sandbox/nektar-run"),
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
/// How long a run may take before its container is stopped, how much memory it may use, and
/// how many files of the out folder are kept: Settings' "Time a run may take", "Memory a run
/// may use" and "Files kept", under Running code.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Limits {
    pub time: Duration,
    /// in GB
    pub memory: u64,
    /// the files kept of the turn's out folder
    pub files: usize,
}

impl Default for Limits {
    fn default() -> Self {
        Limits {
            time: Duration::from_secs(300),
            memory: 2,
            files: 100,
        }
    }
}

/// A run's time, as the model and the user are told it: "5 minutes", "90 seconds".
pub fn spoken(time: Duration) -> String {
    match time.as_secs() {
        60 => "1 minute".to_owned(),
        s if s % 60 == 0 => format!("{} minutes", s / 60),
        s => format!("{s} seconds"),
    }
}
/// the code itself stops this much before, so its output and files still come back
const CODE_MARGIN: Duration = Duration::from_secs(2);
/// the in-memory out folder's size, in MB
const OUT_MB: usize = 50;
/// the in-memory folder Node, bun and Deno run the code from, in MB
const RUN_MB: usize = 16;
/// the most names of files left out that a run's note lists
const LEFT_OUT_NAMED: usize = 20;
/// the most read of a run's tar: the out folder, and at most 64 KB of each output
const MAX_TAR: usize = (OUT_MB + 2) << 20;
/// the most kept of podman's own errors
const MAX_PODMAN_ERROR: usize = 4000;
/// runs at once, over all turns
const RUNS_AT_ONCE: usize = 2;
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
    /// the code's exit code; none when the container was stopped
    pub exit: Option<i32>,
    /// stopped at the time limit
    pub timed_out: bool,
    pub stdout: String,
    pub stderr: String,
    /// the turn's out folder after the run, every file
    pub files: Vec<OutFile>,
    /// what the model should know besides: files left out, and why
    pub notes: Vec<String>,
}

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
        Ok(())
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
            eprintln!("nektar: could not remove {}: {error}", self.path.display());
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
        }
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
            eprintln!("nektar: building the sandbox's image {IMAGE}, which isn't there");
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
            eprintln!("nektar: could not remove the sandbox's folders: {error}");
        }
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
                .args(["rm", "--force"])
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
        let names = in_names(originals.iter().map(|(name, _)| name.as_str()));
        let folder = TurnFolder {
            path,
            files: names,
            packages: Mounts::default(),
            limits: Limits::default(),
        };
        for (name, (_, stored)) in folder.files.iter().zip(originals) {
            // a copy, which btrfs and XFS make without copying the bytes
            std::fs::copy(stored, folder.path.join("in").join(name))?;
        }
        Ok(folder)
    }

    /// Runs `code` in a container of its own, with the turn's folder.
    #[expect(
        clippy::too_many_lines,
        reason = "one straight line, and the arguments that confine the container read best in one place"
    )]
    pub async fn run(
        &self,
        folder: &TurnFolder,
        language: Language,
        code: &str,
    ) -> Result<Run, String> {
        let mut command = self.podman()?;
        let _permit = self.runs.acquire().await.map_err(|e| e.to_string())?;
        let out = folder.out();
        let before = tokio::task::spawn_blocking({
            let out = out.clone();
            move || hashes(&out)
        })
        .await
        .map_err(|e| e.to_string())?;

        let name = format!(
            "{LABEL}-{}-{}",
            std::process::id(),
            COUNT.fetch_add(1, Ordering::Relaxed)
        );
        let Limits {
            time,
            memory,
            files,
        } = folder.limits;
        let code_time = time.saturating_sub(CODE_MARGIN).max(Duration::from_secs(1));
        let mount = |from: PathBuf, to: &str| format!("{}:{to}:ro,z", from.display());
        command
            .args(["run", "--rm", "--interactive", "--name", &name])
            .arg(format!("--label={}", self.label))
            .args(["--network=none", "--read-only"])
            .args(["--tmpfs", "/tmp:rw,size=256m,mode=1777"])
            .args(["--tmpfs", &format!("/work/out:rw,size={OUT_MB}m,mode=1777")])
            .args(["--tmpfs", &format!("/work/run:rw,size={RUN_MB}m,mode=1777")])
            .args(["--cap-drop=all", "--security-opt", "no-new-privileges"])
            .args([
                "--userns=keep-id",
                &format!("--memory={memory}g"),
                "--cpus=2",
                "--pids-limit=256",
            ])
            .args(["-e", &format!("NEKTAR_TIME={}", code_time.as_secs())])
            .args(["-v", &mount(folder.path.join("in"), "/work/in")])
            .args(["-v", &mount(out.clone(), "/work/prev")]);
        for (set, at) in &folder.packages.folders {
            command.args(["-v", &mount(set.clone(), at)]);
        }
        for (key, value) in &folder.packages.env {
            command.args(["-e", &format!("{key}={value}")]);
        }
        command
            .args([IMAGE, language.as_str()])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        let started = Instant::now();
        let mut child = command
            .spawn()
            .map_err(|e| format!("Couldn't start podman: {e}"))?;
        // a run given up on (the reply stopped) stops its container too
        let mut running = Running {
            podman: self.podman.clone(),
            name: name.clone(),
        };
        let mut stdin = child.stdin.take().expect("piped");
        let stdout = child.stdout.take().expect("piped");
        let stderr = child.stderr.take().expect("piped");
        let code = code.to_owned();
        let finished = tokio::time::timeout(time, async {
            let write = async move {
                // the code may not read it all: what it leaves isn't an error
                let _ = stdin.write_all(code.as_bytes()).await;
                drop(stdin);
            };
            let ((), tar, errors, status) = tokio::join!(
                write,
                read_at_most(stdout, MAX_TAR),
                read_at_most(stderr, MAX_PODMAN_ERROR),
                child.wait()
            );
            (tar, errors, status)
        })
        .await;
        let Ok((tar, errors, _status)) = finished else {
            running.podman = None;
            self.stop(&name).await;
            return Ok(Run {
                exit: None,
                timed_out: true,
                stdout: String::new(),
                stderr: String::new(),
                files: listing(&out, &before),
                notes: vec![format!(
                    "Stopped after {}; its output and files are lost.",
                    spoken(time)
                )],
            });
        };
        running.podman = None;
        let elapsed = started.elapsed();

        let entries = untar(&tar);
        let text = |name: &str| {
            entries
                .iter()
                .find(|(path, _)| path == name)
                .map(|(_, bytes)| String::from_utf8_lossy(bytes).into_owned())
        };
        let Some(exit) = text("exit") else {
            let errors = String::from_utf8_lossy(&errors).trim().to_owned();
            return Err(if errors.is_empty() {
                "The sandbox didn't run the code.".to_owned()
            } else {
                format!("The sandbox didn't run the code: {errors}")
            });
        };
        let exit: Option<i32> = exit.trim().parse().ok();
        let stdout = text("stdout").unwrap_or_default();
        let stderr = text("stderr").unwrap_or_default();
        let mut notes = Vec::new();
        if tar.len() >= MAX_TAR {
            notes.push("What came back was too large: some files are lost.".to_owned());
        }
        let written: Vec<(String, Vec<u8>)> = entries
            .into_iter()
            .filter_map(|(path, bytes)| Some((out_path(&path)?, bytes)))
            .collect();
        let kept = tokio::task::spawn_blocking({
            let out = out.clone();
            move || keep_files(&out, written, files)
        })
        .await
        .map_err(|e| e.to_string())?
        .map_err(|e| format!("Couldn't keep the files written: {e}"))?;
        notes.extend(kept);
        Ok(Run {
            exit,
            // `timeout` in nektar-run ends the code with KILL
            timed_out: matches!(exit, Some(124 | 137)) && elapsed >= code_time,
            stdout,
            stderr,
            files: listing(&out, &before),
            notes,
        })
    }

    async fn stop(&self, name: &str) {
        if let Ok(mut command) = self.podman() {
            let _ = command
                .args(["kill", name])
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .status()
                .await;
        }
    }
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

/// A path in the tar's out folder as a path in the turn's: relative, without `..`.
fn out_path(path: &str) -> Option<String> {
    let inner = path.strip_prefix("out/")?;
    let parts: Vec<&str> = Path::new(inner)
        .components()
        .map(|part| match part {
            Component::Normal(name) => name.to_str(),
            _ => None,
        })
        .collect::<Option<_>>()?;
    (!parts.is_empty()).then(|| parts.join("/"))
}

/// Puts the out folder as the run left it in place of the one before: at most `most` files, by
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
    match std::fs::remove_dir_all(out) {
        Err(error) if error.kind() != io::ErrorKind::NotFound => return Err(error),
        _ => {}
    }
    std::fs::create_dir_all(out)?;
    for (name, bytes) in written {
        let path = out.join(&name);
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        std::fs::write(path, bytes)?;
    }
    Ok(notes)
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

/// A container running, which is stopped when this is dropped before the run ends.
struct Running {
    /// none once the run has ended
    podman: Option<PathBuf>,
    name: String,
}

impl Drop for Running {
    fn drop(&mut self) {
        let Some(podman) = self.podman.take() else {
            return;
        };
        let Ok(runtime) = tokio::runtime::Handle::try_current() else {
            return;
        };
        let name = std::mem::take(&mut self.name);
        runtime.spawn(async move {
            let _ = Command::new(podman)
                .args(["kill", &name])
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .status()
                .await;
        });
    }
}

/// The names the attached files `names` have in `/work/in`, in their order: each made safe, and
/// each its own.
pub fn in_names<'a>(names: impl IntoIterator<Item = &'a str>) -> Vec<String> {
    // the folders of the skills' files and the repositories are taken
    let mut taken: Vec<String> = vec![SKILLS_FOLDER.to_owned(), REPOS_FOLDER.to_owned()];
    for name in names {
        let name = unique_name(&safe_name(name), &taken);
        taken.push(name);
    }
    taken.split_off(2)
}

/// The folder in `/work/in` that holds the files of the skills loaded, each skill's in a folder
/// of its name ([`safe_name`]).
pub const SKILLS_FOLDER: &str = "skills";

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
        sandbox: Arc<Sandbox>,
    }

    impl Fake {
        fn new() -> Self {
            let dir = tempfile::tempdir().unwrap();
            let fake = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fake-podman");
            let state = dir.path().join("podman");
            fs::create_dir(&state).unwrap();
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
                sandbox: Arc::new(sandbox),
            }
        }

        fn state(&self, name: &str) -> PathBuf {
            self.dir.path().join("podman").join(name)
        }

        fn built(self) -> Self {
            fs::write(self.state("image"), "").unwrap();
            self
        }

        fn log(&self) -> String {
            fs::read_to_string(self.state("log")).unwrap_or_default()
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
        assert_eq!(run.stdout, "The NPU is fast.\n");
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
            "--rm",
            "--network=none",
            "--read-only",
            "--cap-drop=all",
            "--security-opt no-new-privileges",
            "--userns=keep-id",
            "--memory=2g",
            "--cpus=2",
            "--pids-limit=256",
            &format!("--label={}", fake.sandbox.label),
            "--tmpfs /work/out:rw,size=50m,mode=1777",
            "--tmpfs /work/run:rw,size=16m,mode=1777",
            "-e NEKTAR_TIME=298",
        ] {
            assert!(run.contains(option), "{option} in {run}");
        }
        let in_dir = folder.path.join("in");
        assert!(run.contains(&format!("-v {}:/work/in:ro,z", in_dir.display())));
        assert!(run.contains(&format!("-v {}:/work/prev:ro,z", folder.out().display())));
        assert!(run.ends_with("localhost/nektar-sandbox:2 bash"), "{run}");
    }

    #[tokio::test]
    async fn a_run_takes_the_time_and_memory_the_settings_give_it() {
        let fake = Fake::new().built();
        let mut folder = fake.folder(&[]);
        folder.set_limits(Limits {
            time: Duration::from_secs(90),
            memory: 6,
            ..Limits::default()
        });
        fake.sandbox
            .run(&folder, Language::Bash, "true")
            .await
            .unwrap();
        let log = fake.log();
        let run = log.lines().find(|line| line.starts_with("run ")).unwrap();
        assert!(run.contains("--memory=6g"), "{run}");
        assert!(run.contains("-e NEKTAR_TIME=88"), "{run}");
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
        assert!(
            log.lines()
                .any(|l| l.ends_with("localhost/nektar-sandbox:2 node"))
        );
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

        fs::write(fake.state("hang"), "").unwrap();
        let started = Instant::now();
        let run = fake
            .sandbox
            .run(&folder, Language::Bash, "true")
            .await
            .unwrap();
        assert!(started.elapsed() < Duration::from_secs(6));
        assert!(run.timed_out);
        assert_eq!(run.exit, None);
        assert_eq!(run.files.len(), 1, "the files from before stay");
        assert!(
            fake.log()
                .lines()
                .any(|line| line.starts_with("kill nektar-sandbox-"))
        );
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
            "Containerfile\ninventory.py\nnektar-fetch\nnektar-relay\nnektar-run\n"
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
        assert!(log.lines().any(|line| line == "rm --force abc123 def456"));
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

        // at most 2 GB of memory
        let run = python("b = bytearray(3 * 1024**3); print('allocated')")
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

    #[test]
    fn an_attached_file_never_takes_the_skills_or_the_repositories_folder() {
        assert_eq!(
            in_names(["skills", "repos", "a.txt"]),
            ["skills (2)", "repos (2)", "a.txt"]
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
            out_path("out/charts/a.svg").as_deref(),
            Some("charts/a.svg")
        );
        for escaping in ["out/../x", "out//etc/passwd", "stdout", "out/", "out/./a"] {
            assert_eq!(out_path(escaping), None, "{escaping}");
        }
    }
}
