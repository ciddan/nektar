//! Packages installed for the sandbox's code (the `install_packages` tool): npm's, JSR's and
//! PyPI's, by the official package managers and uv, in a container of their own.
//!
//! The sandbox has no network, and keeps it that way: the code there holds the chat's files,
//! and a page or a file may have talked the model into anything. So packages are installed by
//! this server, in a *fetch container* (the `fetch` stage of deploy/sandbox): it has network,
//! and nothing of the chat's. It is given a project the server rebuilt from the chat's
//! manifests, filtered (manifests.rs), an empty folder to install into, and the download cache,
//! and the result is given to the sandbox's runs read-only.
//!
//! What keeps an install to the public registries, and its packages' own code from running, is
//! set here, as the container's environment: the registries named, every package manager's
//! install scripts off, wheels alone for Python, and no configuration of the project's read.
//! Its entry point, nektar-fetch, says where things go. The container is otherwise confined as
//! the sandbox's are: a read-only system, no capabilities, and limits on memory, processes,
//! time, and what it writes.
//!
//! The download cache holds public packages only, so every chat's fetches share it. When it
//! passes its size, the cache of the package manager used longest ago goes first: the package
//! managers' caches keep indexes of their own, which a file taken out from under them breaks.

use std::io;
use std::os::fd::AsRawFd;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant, SystemTime};

use tokio::io::{AsyncRead, AsyncReadExt};
use tokio::process::Command;

use crate::fetch_proxy::{self, Allowed, Blocked, Proxy};
use crate::repos::size_of;
use crate::sandbox::{CONTEXT, folder_size};

/// The image, its number raised when its stage of deploy/sandbox changes.
pub const FETCH_IMAGE: &str = "localhost/nektar-fetch:4";
/// How long an install may take.
pub const TIME_LIMIT: Duration = Duration::from_secs(300);
/// How much an install may take, in bytes: Settings' "Packages a chat may have" and "Download
/// cache", under Running code (`CodeLimits` in turns/tools/code.rs).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Room {
    /// the set of packages it installs
    pub set: u64,
    /// the download cache every install shares, which the oldest leave when it's full
    pub cache: u64,
}
/// How often an install's size is checked while it runs.
const CHECK_EVERY: Duration = Duration::from_millis(250);
/// How often the download cache is measured while an install runs: it has more to walk than
/// the out folder.
const CACHE_CHECK_EVERY: Duration = Duration::from_secs(2);
/// The most kept of what an install printed, of each stream: its end, where it says what
/// failed.
const MAX_OUTPUT: usize = 16 * 1024;
/// How long `podman rm` may take to stop and remove a container, and podman's own run to end
/// after it: past that, they are given up on, and the container ends at its own `--timeout`.
const REMOVE_WAIT: Duration = Duration::from_secs(30);
/// How long past the install's time limit the container lives at most, by podman's own
/// `--timeout`, should the server's stopping it fail.
const OWN_TIMEOUT_MARGIN: Duration = Duration::from_secs(60);
/// The lines of a build's output kept to say why it failed.
const BUILD_LINES: usize = 30;

/// What installs: each a package manager, and what it reads.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Installer {
    /// `package.json` with `package-lock.json`
    Npm,
    /// `package.json`, with `pnpm-lock.yaml` or no lockfile
    Pnpm,
    /// `package.json` with `yarn.lock`, through corepack
    Yarn,
    /// `package.json` with `bun.lock`
    Bun,
    /// `deno.json`, and a `package.json` beside it
    Deno,
    /// `requirements.txt`, or `pyproject.toml` with `uv.lock`
    Uv,
}

impl Installer {
    pub fn as_str(self) -> &'static str {
        match self {
            Installer::Npm => "npm",
            Installer::Pnpm => "pnpm",
            Installer::Yarn => "yarn",
            Installer::Bun => "bun",
            Installer::Deno => "deno",
            Installer::Uv => "uv",
        }
    }

    /// The folder of the out folder that has what it installed.
    pub fn result(self) -> &'static str {
        match self {
            Installer::Deno => "deno",
            Installer::Uv => "python",
            _ => "node_modules",
        }
    }

    /// The folders of the download cache it writes to, as nektar-fetch names them. Deno's
    /// downloads are what it installs, in the out folder.
    fn caches(self) -> &'static [&'static str] {
        match self {
            Installer::Npm => &["npm"],
            Installer::Pnpm => &["pnpm"],
            Installer::Yarn => &["yarn"],
            Installer::Bun => &["bun"],
            Installer::Deno => &[],
            Installer::Uv => &["uv"],
        }
    }
}

/// The registries the packages come from: the public ones, or the tests' stand-ins.
#[derive(Clone, Debug)]
pub struct Registries {
    /// npm's, ending in `/`
    pub npm: String,
    /// JSR's, ending in `/`
    pub jsr: String,
    /// JSR's npm-compatible registry, of the `@jsr/` scope, ending in `/`: for npm, pnpm, yarn
    /// and bun
    pub jsr_npm: String,
    /// PyPI's simple index
    pub pypi: String,
}

impl Default for Registries {
    fn default() -> Self {
        Registries {
            npm: "https://registry.npmjs.org/".to_owned(),
            jsr: "https://jsr.io/".to_owned(),
            jsr_npm: "https://npm.jsr.io/".to_owned(),
            pypi: "https://pypi.org/simple".to_owned(),
        }
    }
}

impl Registries {
    /// The container's environment: the registries forced, every package manager's install
    /// scripts off, wheels alone, and no configuration but this.
    fn environment(&self) -> Vec<(&'static str, String)> {
        let npm = format!("{}/", self.npm.trim_end_matches('/'));
        let jsr = format!("{}/", self.jsr.trim_end_matches('/'));
        let jsr_npm = format!("{}/", self.jsr_npm.trim_end_matches('/'));
        let bare = npm.trim_end_matches('/').to_owned();
        vec![
            // npm, and pnpm before 11; pnpm 11 and on read their own
            ("npm_config_registry", npm.clone()),
            ("npm_config_ignore_scripts", "true".to_owned()),
            ("npm_config_audit", "false".to_owned()),
            ("npm_config_fund", "false".to_owned()),
            ("npm_config_update_notifier", "false".to_owned()),
            // one retry, soon: what the proxy refuses it refuses again, and the default waits
            // add up to minutes of the install's five
            ("npm_config_fetch_retries", "1".to_owned()),
            ("npm_config_fetch_retry_mintimeout", "1000".to_owned()),
            ("npm_config_fetch_retry_maxtimeout", "2000".to_owned()),
            ("pnpm_config_fetch_retries", "1".to_owned()),
            ("pnpm_config_fetch_retry_mintimeout", "1000".to_owned()),
            ("pnpm_config_fetch_retry_maxtimeout", "2000".to_owned()),
            ("YARN_HTTP_RETRY", "1".to_owned()),
            ("UV_HTTP_RETRIES", "1".to_owned()),
            ("pnpm_config_registry", npm.clone()),
            ("pnpm_config_ignore_scripts", "true".to_owned()),
            // a plain node_modules, which works copied: no store or links outside it
            ("pnpm_config_node_linker", "hoisted".to_owned()),
            // corepack runs the image's own pnpm and yarn, and downloads none: the rebuilt
            // project names no version of its own
            ("COREPACK_ENABLE_NETWORK", "0".to_owned()),
            ("COREPACK_ENABLE_DOWNLOAD_PROMPT", "0".to_owned()),
            ("COREPACK_ENABLE_AUTO_PIN", "0".to_owned()),
            ("COREPACK_DEFAULT_TO_LATEST", "0".to_owned()),
            ("YARN_NPM_REGISTRY_SERVER", bare),
            ("YARN_ENABLE_SCRIPTS", "false".to_owned()),
            // a node_modules, not Plug'n'Play
            ("YARN_NODE_LINKER", "node-modules".to_owned()),
            ("YARN_ENABLE_TELEMETRY", "0".to_owned()),
            ("BUN_CONFIG_REGISTRY", npm.clone()),
            // Deno's
            ("NPM_CONFIG_REGISTRY", npm.clone()),
            ("JSR_URL", jsr),
            ("DENO_NO_UPDATE_CHECK", "1".to_owned()),
            ("DENO_NO_PROMPT", "1".to_owned()),
            // the `@jsr/` scope's registry, which nektar-fetch writes into the Node package
            // managers' configuration
            ("NEKTAR_JSR_NPM", jsr_npm),
            ("UV_DEFAULT_INDEX", self.pypi.clone()),
            ("UV_NO_CONFIG", "1".to_owned()),
            ("UV_NO_BUILD", "1".to_owned()),
        ]
    }
}

/// Numbers the containers, across every fetcher in the process: two containers can't share a
/// name.
static COUNT: AtomicU64 = AtomicU64::new(0);

/// How installs run, and where the download cache is.
pub struct Fetcher {
    /// the podman command; none: Podman isn't installed
    podman: Option<PathBuf>,
    /// the label of the sandbox's containers, which this one's have too, so those a server
    /// left are removed with the sandbox's (`Sandbox::clean_up`)
    label: String,
    /// the download cache: a folder for each package manager's
    cache: PathBuf,
    registries: Registries,
    /// the hosts the container's proxy lets through: the registries'
    allowed: Vec<Allowed>,
    /// a CA certificate the package managers trust, besides the public ones: a mirror's, or the
    /// tests' stand-in registry's
    ca: Option<PathBuf>,
    time_limit: Duration,
    /// one build of the image at a time
    building: tokio::sync::Mutex<()>,
}

/// What an install did.
#[derive(Debug)]
pub struct Fetched {
    /// the installer's exit code: 0 when it installed
    pub exit: Option<i32>,
    /// the end of what it printed: standard output, then its errors
    pub output: String,
    /// what it reached for that the proxy refused
    pub blocked: Blocked,
}

impl Fetched {
    pub fn installed(&self) -> bool {
        self.exit == Some(0)
    }
}

impl Fetcher {
    pub fn new(
        podman: Option<PathBuf>,
        label: String,
        cache: PathBuf,
        registries: Registries,
    ) -> Self {
        Fetcher {
            podman,
            label,
            cache,
            allowed: fetch_proxy::allowed(&registries),
            registries,
            ca: None,
            time_limit: TIME_LIMIT,
            building: tokio::sync::Mutex::new(()),
        }
    }

    /// Has the package managers trust the CA certificate `ca` too: a mirror's, or the tests'
    /// stand-in registry's.
    pub fn trusting(mut self, ca: Option<PathBuf>) -> Self {
        self.ca = ca;
        self
    }

    #[cfg(test)]
    fn with_time_limit(mut self, limit: Duration) -> Self {
        self.time_limit = limit;
        self
    }

    fn podman(&self) -> Result<Command, String> {
        let path = self
            .podman
            .as_ref()
            .ok_or("Podman isn't installed: packages are installed in it.")?;
        let mut command = Command::new(path);
        command.kill_on_drop(true).stdin(Stdio::null());
        Ok(command)
    }

    async fn image_exists(&self) -> bool {
        let Ok(mut command) = self.podman() else {
            return false;
        };
        command
            .args(["image", "exists", FETCH_IMAGE])
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .await
            .is_ok_and(|status| status.success())
    }

    /// Builds the image unless it is built: the first install waits for it. Answers why it
    /// couldn't be built.
    pub async fn ready(&self) -> Result<(), String> {
        if self.image_exists().await {
            return Ok(());
        }
        let _one = self.building.lock().await;
        if self.image_exists().await {
            return Ok(());
        }
        let context = tempfile::tempdir().map_err(|e| format!("No folder to build in: {e}"))?;
        for (name, text) in CONTEXT {
            std::fs::write(context.path().join(name), text)
                .map_err(|e| format!("Couldn't write {name} to build: {e}"))?;
        }
        let output = self
            .podman()?
            .arg("build")
            .args(["--pull=missing", "--target", "fetch", "--tag", FETCH_IMAGE])
            .arg("--file")
            .arg(context.path().join("Containerfile"))
            .arg(context.path())
            .output()
            .await
            .map_err(|e| format!("Couldn't start podman: {e}"))?;
        if output.status.success() {
            return Ok(());
        }
        let said = String::from_utf8_lossy(&output.stderr);
        let last: Vec<&str> = said.lines().rev().take(BUILD_LINES).collect();
        let last: Vec<&str> = last.into_iter().rev().collect();
        Err(format!(
            "The installer's image couldn't be built ({}):\n{}",
            output.status,
            last.join("\n")
        ))
    }

    /// Installs the packages of `project` with `installer` into `out`, an empty folder: at most
    /// `room.set` bytes of them, the download cache kept to `room.cache`. `hashes`: every Python
    /// requirement has its hash, and is installed only with it. Answers how the installer
    /// ended, or why it didn't: it couldn't start, it went past its room, or it ran out of time.
    pub async fn fetch(
        &self,
        installer: Installer,
        project: &Path,
        out: &Path,
        room: Room,
        hashes: bool,
    ) -> Result<Fetched, String> {
        let (most, cache_most) = (room.set, room.cache);
        std::fs::create_dir_all(&self.cache)
            .map_err(|e| format!("Couldn't make the download cache: {e}"))?;
        let name = format!(
            "nektar-fetch-{}-{}",
            std::process::id(),
            COUNT.fetch_add(1, Ordering::Relaxed)
        );
        let mut command = self.run_command(&name, installer, project, out, hashes)?;
        // the cache within its size before this install adds to it: what the others take
        let in_use = installer.caches();
        let mut others = {
            let cache = self.cache.clone();
            tokio::task::spawn_blocking(move || {
                prune(&cache, cache_most, &[]);
                prune(&cache, cache_most, in_use)
            })
            .await
            .unwrap_or_default()
        };
        // its one way out, given to it as its file descriptor 3
        let (proxy, theirs) = Proxy::start(self.allowed.clone())
            .map_err(|e| format!("Couldn't start the installer's proxy: {e}"))?;
        let fd = theirs.as_raw_fd();
        // SAFETY: dup2 and fcntl are async-signal-safe, and touch only the child's descriptors
        unsafe {
            command.pre_exec(move || {
                if fd == 3 {
                    let flags = libc::fcntl(3, libc::F_GETFD);
                    libc::fcntl(3, libc::F_SETFD, flags & !libc::FD_CLOEXEC);
                } else if libc::dup2(fd, 3) < 0 {
                    return Err(io::Error::last_os_error());
                }
                Ok(())
            });
        }
        let spawned = command.spawn();
        drop(theirs);
        let mut child = spawned.map_err(|e| format!("Couldn't start podman: {e}"))?;
        // stopped, if it hasn't ended, before what it writes to is removed; and the cache
        // pruned, however it ends
        let mut running = Running {
            podman: self.podman.clone(),
            name: name.clone(),
            cache: self.cache.clone(),
            cache_most,
        };
        let stdout = tokio::spawn(read_end(child.stdout.take().expect("piped"), MAX_OUTPUT));
        let stderr = tokio::spawn(read_end(child.stderr.take().expect("piped"), MAX_OUTPUT));
        let started = Instant::now();
        let mut cache_checked = Instant::now();
        let status = loop {
            tokio::select! {
                status = child.wait() => break status.map_err(|e| e.to_string())?,
                () = tokio::time::sleep(CHECK_EVERY) => {}
            }
            let mut stop = None;
            if started.elapsed() > self.time_limit {
                stop = Some(format!(
                    "The install took more than {} seconds, and was stopped.",
                    self.time_limit.as_secs()
                ));
            } else if size_of(out).await > most {
                stop = Some(too_large(most));
            } else if cache_checked.elapsed() > CACHE_CHECK_EVERY {
                cache_checked = Instant::now();
                match self.cache_room(in_use, others, cache_most).await {
                    Ok(left) => others = left,
                    Err(why) => stop = Some(why),
                }
            }
            if let Some(why) = stop {
                running.stop().await;
                let _ = tokio::time::timeout(REMOVE_WAIT, child.wait()).await;
                return Err(why + &blocked_note(&proxy.blocked()));
            }
        };
        running.podman = None;
        // its relay ends with it, and what it printed with them
        let blocked = proxy.blocked();
        drop(proxy);
        let size = size_of(out).await;
        let (stdout, stderr) = (
            stdout.await.unwrap_or_default(),
            stderr.await.unwrap_or_default(),
        );
        if size > most {
            return Err(too_large(most));
        }
        let output = [stdout, stderr]
            .iter()
            .map(|bytes| String::from_utf8_lossy(bytes).trim().to_owned())
            .filter(|text| !text.is_empty())
            .collect::<Vec<_>>()
            .join("\n");
        Ok(Fetched {
            exit: status.code(),
            output,
            blocked,
        })
    }
}

impl Fetcher {
    /// The podman command that runs container `name`: `installer` installing `project` into
    /// `out`, with nothing of the chat's.
    fn run_command(
        &self,
        name: &str,
        installer: Installer,
        project: &Path,
        out: &Path,
        hashes: bool,
    ) -> Result<Command, String> {
        let mut command = self.podman()?;
        let mount = |from: &Path, to: &str, mode: &str| format!("{}:{to}:{mode},z", from.display());
        command
            .args(["run", "--rm", "--name", name])
            .arg(format!("--label={}", self.label))
            // no network: its proxy, in this server, is its one way out (fetch_proxy.rs)
            .args(["--network=none", "--preserve-fds=1"])
            // ended by podman itself if the server's stopping it ever fails
            .arg(format!(
                "--timeout={}",
                (self.time_limit + OWN_TIMEOUT_MARGIN).as_secs()
            ))
            .arg("--read-only")
            .args(["--tmpfs", "/tmp:rw,size=1g,mode=1777"])
            .args(["--cap-drop=all", "--security-opt", "no-new-privileges"])
            .args([
                "--userns=keep-id",
                "--memory=2g",
                "--cpus=4",
                "--pids-limit=1024",
            ])
            .args(["-v", &mount(project, "/fetch/project", "ro")])
            .args(["-v", &mount(out, "/fetch/out", "rw")])
            .args(["-v", &mount(&self.cache, "/fetch/cache", "rw")]);
        if let Some(ca) = &self.ca {
            command.args(["-v", &mount(ca, "/fetch/ca.pem", "ro")]);
        }
        for (key, value) in self.registries.environment() {
            command.args(["-e", &format!("{key}={value}")]);
        }
        if hashes {
            command.args(["-e", "NEKTAR_HASHES=1"]);
        }
        command
            .args([FETCH_IMAGE, installer.as_str()])
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        Ok(command)
    }

    /// Whether the download cache still has room while an install writes to its folders
    /// `in_use`, the others taking `others`, in its `most` bytes: when it hasn't, the others
    /// are pruned for it. Answers what the others take then, or why the install has to stop.
    async fn cache_room(
        &self,
        in_use: &'static [&'static str],
        others: u64,
        most: u64,
    ) -> Result<u64, String> {
        let cache = self.cache.clone();
        tokio::task::spawn_blocking(move || {
            let used: u64 = in_use.iter().map(|f| folder_size(&cache.join(f))).sum();
            if others + used <= most {
                return Ok(others);
            }
            let others = prune(&cache, most.saturating_sub(used), in_use);
            if others + used > most {
                return Err(format!(
                    "The download cache took more than {}, the most it may take: the install \
                     was stopped.",
                    limit_text(most)
                ));
            }
            Ok(others)
        })
        .await
        .unwrap_or(Ok(others))
    }
}

/// What the model is told of the requests the proxy refused, if any: how many, and no host's
/// name, as those are a package's to choose (the step shows them, to the user).
pub fn blocked_note(blocked: &Blocked) -> String {
    match blocked.count {
        0 => String::new(),
        1 => " 1 download from a host other than the registries was blocked.".to_owned(),
        n => format!(" {n} downloads from hosts other than the registries were blocked."),
    }
}

/// The requests the proxy refused, as the step shows them: a line for each host named, and one
/// for the rest.
pub fn blocked_lines(blocked: &Blocked) -> String {
    let mut lines: String = blocked
        .hosts
        .iter()
        .map(|host| format!("blocked: {host}\n"))
        .collect();
    if blocked.others > 0 {
        lines.push_str(&format!("blocked: {} more\n", blocked.others));
    }
    lines
}

/// What the model is told of an install that passed its size.
fn too_large(most: u64) -> String {
    format!(
        "The packages took more than {}, the most a set may take: the install was stopped.",
        limit_text(most)
    )
}

/// A limit in bytes as it was set, in MB: as GB when it is a whole number of them.
pub fn limit_text(most: u64) -> String {
    let mb = most >> 20;
    if mb >= 1024 && mb.is_multiple_of(1024) {
        format!("{} GB", mb / 1024)
    } else {
        format!("{mb} MB")
    }
}

/// Reads a stream to its end, keeping its last `most` bytes.
async fn read_end(mut stream: impl AsyncRead + Unpin, most: usize) -> Vec<u8> {
    let mut kept = Vec::new();
    let mut buffer = vec![0u8; 64 * 1024];
    loop {
        match stream.read(&mut buffer).await {
            Ok(0) | Err(_) => return kept,
            Ok(n) => {
                kept.extend_from_slice(&buffer[..n]);
                if kept.len() > 2 * most {
                    kept.drain(..kept.len() - most);
                }
            }
        }
    }
}

/// The download cache's folders but those `kept` within `most` bytes: while they take more,
/// the cache of the package manager used longest ago goes, whole. nektar-fetch touches each
/// one's folder as it uses it. Answers what they take then.
fn prune(cache: &Path, most: u64, kept: &[&str]) -> u64 {
    let Ok(entries) = std::fs::read_dir(cache) else {
        return 0;
    };
    let mut caches: Vec<(SystemTime, u64, PathBuf)> = entries
        .flatten()
        .filter(|e| e.file_type().is_ok_and(|t| t.is_dir()))
        .filter(|e| !kept.iter().any(|k| e.file_name() == *k))
        .map(|e| {
            let used = e
                .metadata()
                .and_then(|m| m.modified())
                .unwrap_or(SystemTime::UNIX_EPOCH);
            (used, folder_size(&e.path()), e.path())
        })
        .collect();
    caches.sort();
    let mut total: u64 = caches.iter().map(|(_, size, _)| size).sum();
    for (_, size, path) in caches {
        if total <= most {
            break;
        }
        match std::fs::remove_dir_all(&path) {
            Ok(()) => total -= size,
            Err(error) if error.kind() == io::ErrorKind::NotFound => total -= size,
            Err(error) => {
                tracing::warn!(target: crate::telemetry::LOCAL, "could not remove {}: {error}", path.display())
            }
        }
    }
    total
}

/// A container running. Stopped when this is dropped before the install ends (the reply was
/// stopped), and gone before the drop returns, so the folders it wrote to can be removed
/// after; the download cache is pruned however it ended.
struct Running {
    /// none once it has ended
    podman: Option<PathBuf>,
    name: String,
    cache: PathBuf,
    cache_most: u64,
}

impl Running {
    /// `podman rm --force` kills the container and removes it, and returns once it has.
    fn remove_args(&self) -> [&str; 5] {
        ["rm", "--force", "--time", "0", &self.name]
    }

    /// Stops the container, and waits until it is gone, or `REMOVE_WAIT`. Until it has, the
    /// drop still removes it: this may be stopped itself, with the reply.
    async fn stop(&mut self) {
        if let Some(podman) = &self.podman {
            let removing = Command::new(podman)
                .args(self.remove_args())
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .kill_on_drop(true)
                .status();
            let _ = tokio::time::timeout(REMOVE_WAIT, removing).await;
            self.podman = None;
        }
    }
}

impl Drop for Running {
    fn drop(&mut self) {
        if let Some(podman) = self.podman.take() {
            // waited for here, though it blocks: the install's folders are removed as soon as
            // this returns, and a container still writing to them would leave them behind. At
            // most REMOVE_WAIT: past it, the container ends at its own --timeout
            let removing = std::process::Command::new(podman)
                .args(self.remove_args())
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .spawn();
            if let Ok(mut removing) = removing {
                let given_up = Instant::now() + REMOVE_WAIT;
                while matches!(removing.try_wait(), Ok(None)) {
                    if Instant::now() > given_up {
                        let _ = removing.kill();
                        let _ = removing.wait();
                        break;
                    }
                    std::thread::sleep(Duration::from_millis(20));
                }
            }
        }
        if let Ok(runtime) = tokio::runtime::Handle::try_current() {
            let (cache, most) = (std::mem::take(&mut self.cache), self.cache_most);
            runtime.spawn_blocking(move || prune(&cache, most, &[]));
        }
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use std::fs;
    use std::io::BufRead;

    use super::*;
    use crate::commands::testing::script;

    /// Room for a set of `set` bytes, with a cache of 20 GB.
    fn room(set: u64) -> Room {
        Room {
            set,
            cache: 20 << 30,
        }
    }

    /// The stand-in registry (tests/registry), on 127.0.0.1, over https: stopped when dropped.
    pub(crate) struct Registry {
        child: std::process::Child,
        pub(crate) port: u16,
        /// its certificates: its CA's is `ca.pem`
        certificates: tempfile::TempDir,
    }

    impl Registry {
        pub(crate) fn start() -> Self {
            Self::with_elsewhere("127.0.0.1:9")
        }

        /// One whose nektar-elsewhere packages have their files on `elsewhere`, a host and port.
        pub(crate) fn with_elsewhere(elsewhere: &str) -> Self {
            let script = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/registry");
            let certificates = tempfile::tempdir().unwrap();
            let mut child = std::process::Command::new(script)
                .arg(certificates.path())
                .env("NEKTAR_ELSEWHERE", elsewhere)
                .stdout(Stdio::piped())
                .spawn()
                .unwrap();
            let mut line = String::new();
            io::BufReader::new(child.stdout.take().unwrap())
                .read_line(&mut line)
                .unwrap();
            let port = line.trim().parse().expect("the registry's port");
            Registry {
                child,
                port,
                certificates,
            }
        }

        /// Its CA's certificate, which the package managers are to trust.
        pub(crate) fn ca(&self) -> PathBuf {
            self.certificates.path().join("ca.pem")
        }

        pub(crate) fn registries(&self) -> Registries {
            self.registries_at("127.0.0.1")
        }

        /// Its registries by `host`, a name of this machine's: TLS names a server by its name,
        /// and no address.
        pub(crate) fn registries_at(&self, host: &str) -> Registries {
            let base = format!("https://{host}:{}", self.port);
            Registries {
                npm: format!("{base}/npm/"),
                jsr: format!("{base}/jsr/"),
                jsr_npm: format!("{base}/jsr-npm/"),
                pypi: format!("{base}/pypi/simple"),
            }
        }
    }

    impl Drop for Registry {
        fn drop(&mut self) {
            let _ = self.child.kill();
            let _ = self.child.wait();
        }
    }

    /// Installs run by the stand-in podman (tests/fake-podman), which runs nektar-fetch with
    /// this machine's package managers, against the stand-in registry.
    struct Fake {
        dir: tempfile::TempDir,
        fetcher: Fetcher,
        _registry: Registry,
    }

    impl Fake {
        fn new() -> Self {
            Self::with_time_limit(TIME_LIMIT)
        }

        fn with_time_limit(limit: Duration) -> Self {
            Self::with(Registry::start(), limit)
        }

        fn with(registry: Registry, limit: Duration) -> Self {
            let dir = tempfile::tempdir().unwrap();
            let fake = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fake-podman");
            let state = dir.path().join("podman");
            fs::create_dir(&state).unwrap();
            let podman = dir.path().join("podman.sh");
            script(
                &podman,
                &format!(
                    "#!/bin/sh\nFAKE_PODMAN_DIR='{}' exec '{}' \"$@\"\n",
                    state.display(),
                    fake.display()
                ),
            );
            let fetcher = Fetcher::new(
                Some(podman),
                "nektar-sandbox=test".into(),
                dir.path().join("cache"),
                registry.registries(),
            )
            .trusting(Some(registry.ca()))
            .with_time_limit(limit);
            Fake {
                dir,
                fetcher,
                _registry: registry,
            }
        }

        /// A project of `files`, and an empty folder to install it into.
        fn project(&self, name: &str, files: &[(&str, &str)]) -> (PathBuf, PathBuf) {
            let project = self.dir.path().join(name);
            fs::create_dir_all(&project).unwrap();
            for (file, text) in files {
                fs::write(project.join(file), text).unwrap();
            }
            let out = self.dir.path().join(format!("{name}-out"));
            fs::create_dir_all(&out).unwrap();
            (project, out)
        }

        fn log(&self) -> String {
            fs::read_to_string(self.dir.path().join("podman/log")).unwrap_or_default()
        }
    }

    /// Whether this machine has `command`, which the stand-in podman runs.
    fn has(command: &str) -> bool {
        let found = std::process::Command::new(command)
            .arg("--version")
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .is_ok_and(|s| s.success());
        if !found {
            eprintln!("no {command} on PATH: skipped");
        }
        found
    }

    /// A JSR package as npm's, aliased as `npx jsr add` writes it.
    const JSR_NPM: &str = r#"{"name": "app", "private": true,
        "dependencies": {"@nektar/hello": "npm:@jsr/nektar__hello@^1.0.0"}}"#;

    const GREET: &str = r#"{"name": "app", "private": true,
        "dependencies": {"@nektar/greet": "^2.0.0", "nektar-postinstall": "1.0.0"}}"#;

    #[tokio::test]
    async fn an_install_has_the_registries_scripts_off_and_nothing_of_the_chat_s() {
        if !has("npm") {
            return;
        }
        let fake = Fake::new();
        fake.fetcher.ready().await.unwrap();
        assert!(fake.log().lines().any(|l| l.contains("--target fetch")));
        let (project, out) = fake.project("app", &[("package.json", GREET)]);
        let fetched = fake
            .fetcher
            .fetch(Installer::Npm, &project, &out, room(50 << 20), false)
            .await
            .unwrap();
        assert!(fetched.installed(), "{fetched:?}");
        let modules = out.join("node_modules");
        assert!(modules.join("@nektar/greet/index.js").is_file());
        assert!(modules.join("nektar-left-pad/index.js").is_file());
        assert!(modules.join("nektar-postinstall/index.js").is_file());
        assert!(
            !modules.join("nektar-postinstall/ran").exists(),
            "its postinstall script ran"
        );
        assert!(folder_size(&out) > 0);

        let log = fake.log();
        let run = log.lines().find(|l| l.starts_with("run ")).unwrap();
        for option in [
            "--rm",
            "--network=none",
            "--preserve-fds=1",
            &format!("--timeout={}", (TIME_LIMIT + OWN_TIMEOUT_MARGIN).as_secs()),
            "--read-only",
            "--cap-drop=all",
            "--security-opt no-new-privileges",
            "--userns=keep-id",
            "--memory=2g",
            "--pids-limit=1024",
            "--label=nektar-sandbox=test",
            &format!("-v {}:/fetch/project:ro,z", project.display()),
            &format!("-v {}:/fetch/out:rw,z", out.display()),
            "-e npm_config_ignore_scripts=true",
            "-e pnpm_config_ignore_scripts=true",
            "-e YARN_ENABLE_SCRIPTS=false",
            "-e UV_NO_BUILD=1",
            "-e UV_NO_CONFIG=1",
            &format!("-e npm_config_registry={}", fake.fetcher.registries.npm),
            &format!("-e UV_DEFAULT_INDEX={}", fake.fetcher.registries.pypi),
        ] {
            assert!(run.contains(option), "{option} in {run}");
        }
        // nothing of a turn's: these three folders and the registry's certificate, and no other
        let words: Vec<&str> = run.split(' ').collect();
        let mounts: Vec<&str> = words
            .windows(2)
            .filter(|pair| pair[0] == "-v")
            .map(|pair| pair[1])
            .collect();
        assert_eq!(
            mounts,
            [
                format!("{}:/fetch/project:ro,z", project.display()),
                format!("{}:/fetch/out:rw,z", out.display()),
                format!("{}:/fetch/cache:rw,z", fake.fetcher.cache.display()),
                format!("{}:/fetch/ca.pem:ro,z", fake._registry.ca().display()),
            ]
        );
        assert!(run.ends_with("localhost/nektar-fetch:4 npm"), "{run}");
    }

    #[tokio::test]
    async fn python_packages_are_wheels_alone() {
        if !has("uv") {
            return;
        }
        let fake = Fake::new();
        fake.fetcher.ready().await.unwrap();
        let (project, out) = fake.project("py", &[("requirements.txt", "nektar-hello==1.0\n")]);
        let fetched = fake
            .fetcher
            .fetch(Installer::Uv, &project, &out, room(50 << 20), false)
            .await
            .unwrap();
        assert!(fetched.installed(), "{fetched:?}");
        assert!(out.join("python/nektar_hello.py").is_file());

        let (project, out) = fake.project("sdist", &[("requirements.txt", "nektar-sdist-only\n")]);
        let fetched = fake
            .fetcher
            .fetch(Installer::Uv, &project, &out, room(50 << 20), false)
            .await
            .unwrap();
        assert!(!fetched.installed());
        assert!(fetched.output.contains("--no-build"), "{}", fetched.output);
    }

    /// A JSR package as npm's (`@jsr/`), from JSR's npm registry, which the fetch sets for the
    /// scope. By its own name: npm 12, on this machine, refuses one aliased (as `npx jsr add`
    /// writes it), as it looks for the alias's scope's registry; the image's npm takes both.
    #[tokio::test]
    async fn a_jsr_package_comes_from_jsr_s_npm_registry() {
        assert!(
            has("npm"),
            "this test needs npm on PATH: the stand-in podman installs with it"
        );
        let fake = Fake::new();
        fake.fetcher.ready().await.unwrap();
        let named = r#"{"name": "app", "private": true,
            "dependencies": {"@jsr/nektar__hello": "^1.0.0"}}"#;
        let (project, out) = fake.project("jsr", &[("package.json", named)]);
        let fetched = fake
            .fetcher
            .fetch(Installer::Npm, &project, &out, room(50 << 20), false)
            .await
            .unwrap();
        assert!(fetched.installed(), "{fetched:?}");
        assert!(out.join("node_modules/@jsr/nektar__hello/mod.js").is_file());
        // and its lockfile, with JSR's registry for it, is kept by the checks
        let lock = fs::read_to_string(out.join("package-lock.json")).unwrap();
        let origins = crate::manifests::Origins::of(&fake.fetcher.registries);
        assert_eq!(
            crate::manifests::npm::check_package_lock(&lock, &origins, &[]),
            Ok(()),
            "{lock}"
        );
        assert!(fetched.blocked.is_empty(), "{fetched:?}");
    }

    /// A registry that sends the package managers elsewhere for a package's files: the proxy
    /// refuses the host, says so, and nothing reaches it, the package managers going no other
    /// way. npm 12 refuses a tarball off its registry itself, before asking the proxy; the
    /// others are tested so in the real image (`real_fetch_...`).
    #[tokio::test]
    async fn files_on_a_host_not_a_registry_s_are_refused_at_the_proxy_and_never_reached() {
        for command in ["npm", "uv"] {
            assert!(
                has(command),
                "this test needs {command} on PATH: the stand-in podman installs with it"
            );
        }
        let far = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        far.set_nonblocking(true).unwrap();
        let elsewhere = format!("127.0.0.1:{}", far.local_addr().unwrap().port());
        let fake = Fake::with(Registry::with_elsewhere(&elsewhere), TIME_LIMIT);
        fake.fetcher.ready().await.unwrap();
        let node = r#"{"name": "app", "private": true,
            "dependencies": {"nektar-elsewhere": "1.0.0"}}"#;
        for (installer, file, text, at_the_proxy) in [
            (Installer::Npm, "package.json", node, false),
            (
                Installer::Uv,
                "requirements.txt",
                "nektar-elsewhere==1.0\n",
                true,
            ),
        ] {
            let (project, out) = fake.project(installer.as_str(), &[(file, text)]);
            let fetched = fake
                .fetcher
                .fetch(installer, &project, &out, room(50 << 20), false)
                .await
                .unwrap();
            assert!(!fetched.installed(), "{installer:?}: {fetched:?}");
            if at_the_proxy {
                assert_eq!(
                    fetched.blocked.hosts,
                    std::slice::from_ref(&elsewhere),
                    "{installer:?}: {fetched:?}"
                );
            }
        }
        assert_eq!(
            far.accept().unwrap_err().kind(),
            io::ErrorKind::WouldBlock,
            "a package manager reached the host"
        );
    }

    #[tokio::test]
    async fn an_install_past_its_size_or_its_time_is_stopped() {
        if !has("npm") {
            return;
        }
        let fake = Fake::new();
        fake.fetcher.ready().await.unwrap();
        let big = r#"{"name": "big", "private": true, "dependencies": {"nektar-big": "1.0.0"}}"#;
        let (project, out) = fake.project("big", &[("package.json", big)]);
        let refused = fake
            .fetcher
            .fetch(Installer::Npm, &project, &out, room(1 << 20), false)
            .await
            .unwrap_err();
        assert_eq!(
            refused,
            "The packages took more than 1 MB, the most a set may take: the install was stopped."
        );

        let fake = Fake::with_time_limit(Duration::from_secs(1));
        fake.fetcher.ready().await.unwrap();
        fs::write(fake.dir.path().join("podman/hang"), "").unwrap();
        let (project, out) = fake.project("stuck", &[("package.json", GREET)]);
        let started = Instant::now();
        let refused = fake
            .fetcher
            .fetch(Installer::Npm, &project, &out, room(1 << 20), false)
            .await
            .unwrap_err();
        assert!(refused.contains("took more than 1 seconds"), "{refused}");
        assert!(started.elapsed() < Duration::from_secs(5));
        // the container gone before the answer
        let removed = |log: &str| {
            log.lines()
                .filter(|l| l.starts_with("rm --force --time 0 nektar-fetch-"))
                .count()
        };
        assert_eq!(removed(&fake.log()), 1);

        // one given up on (its reply stopped): gone before what it wrote to is removed
        let (project, out) = fake.project("stopped", &[("package.json", GREET)]);
        let install = fake
            .fetcher
            .fetch(Installer::Npm, &project, &out, room(1 << 20), false);
        let given_up = tokio::time::timeout(Duration::from_millis(500), install).await;
        assert!(given_up.is_err());
        assert_eq!(removed(&fake.log()), 2);
    }

    #[tokio::test]
    async fn without_podman_or_its_image_nothing_installs() {
        let dir = tempfile::tempdir().unwrap();
        let none = Fetcher::new(
            None,
            "nektar-sandbox=test".into(),
            dir.path().join("cache"),
            Registries::default(),
        );
        let error = none.ready().await.unwrap_err();
        assert!(error.contains("Podman isn't installed"), "{error}");

        let fake = Fake::new();
        fs::write(fake.dir.path().join("podman/fail-build"), "").unwrap();
        let error = fake.fetcher.ready().await.unwrap_err();
        assert!(
            error.starts_with("The installer's image couldn't be built"),
            "{error}"
        );
        assert!(error.contains("the fake build fails"), "{error}");
    }

    /// The real fetch image under the machine's own Podman, installing from `registry` by the
    /// name `localhost`, so each package manager's TLS names it to the proxy.
    fn real_fetcher(dir: &Path, registry: &Registry) -> Fetcher {
        Fetcher::new(
            Some("podman".into()),
            "nektar-sandbox=real-fetch-test".into(),
            dir.join("cache"),
            registry.registries_at("localhost"),
        )
        .trusting(Some(registry.ca()))
    }

    /// The real fetch image under the machine's own Podman, built first if it isn't, against
    /// the stand-in registry, which the container, with no network, reaches through its proxy
    /// alone: so each package manager goes by the proxy, or nowhere. Only when asked for,
    /// `cargo test -p nektar-server -- --ignored real_fetch`.
    #[tokio::test]
    #[ignore = "needs Podman, and builds the fetch image"]
    async fn real_fetch_installs_with_each_package_manager_and_runs_no_scripts() {
        let dir = tempfile::tempdir().unwrap();
        let registry = Registry::start();
        let fetcher = real_fetcher(dir.path(), &registry);
        fetcher.ready().await.unwrap();
        let deno = r#"{"imports": {"@nektar/hello": "jsr:@nektar/hello@^1.0.0",
            "greet": "npm:@nektar/greet@^2.0.0"}, "nodeModulesDir": "none"}"#;
        for (installer, file, text, made) in [
            (
                Installer::Npm,
                "package.json",
                GREET,
                "node_modules/@nektar/greet/index.js",
            ),
            (
                Installer::Pnpm,
                "package.json",
                GREET,
                "node_modules/@nektar/greet/index.js",
            ),
            (
                Installer::Yarn,
                "package.json",
                GREET,
                "node_modules/@nektar/greet/index.js",
            ),
            (
                Installer::Bun,
                "package.json",
                GREET,
                "node_modules/@nektar/greet/index.js",
            ),
            (Installer::Deno, "deno.json", deno, "deno/npm"),
            (
                Installer::Uv,
                "requirements.txt",
                "nektar-hello==1.0\n",
                "python/nektar_hello.py",
            ),
        ] {
            let project = dir.path().join(installer.as_str());
            fs::create_dir_all(&project).unwrap();
            fs::write(project.join(file), text).unwrap();
            let out = dir.path().join(format!("{}-out", installer.as_str()));
            fs::create_dir_all(&out).unwrap();
            let fetched = fetcher
                .fetch(installer, &project, &out, room(100 << 20), false)
                .await
                .unwrap();
            assert!(fetched.installed(), "{installer:?}: {}", fetched.output);
            assert!(out.join(made).exists(), "{installer:?}: {made}");
            let ran = out.join("node_modules/nektar-postinstall/ran");
            assert!(!ran.exists(), "{installer:?} ran a postinstall script");
        }
    }

    /// The real fetch image, as above: a JSR package as npm's, with each Node package manager,
    /// from JSR's npm registry.
    #[tokio::test]
    #[ignore = "needs Podman, and builds the fetch image"]
    async fn real_fetch_installs_a_jsr_package_with_each_node_package_manager() {
        let dir = tempfile::tempdir().unwrap();
        let registry = Registry::start();
        let fetcher = real_fetcher(dir.path(), &registry);
        fetcher.ready().await.unwrap();
        // corepack's own folder, as an image before kept it in the cache, and an install could
        // write there: pnpm and yarn are the image's, never what is there
        let planted = dir.path().join("cache/corepack");
        fs::create_dir_all(&planted).unwrap();
        fs::write(
            planted.join("lastKnownGood.json"),
            r#"{"pnpm": "1.0.0", "yarn": "1.0.0"}"#,
        )
        .unwrap();
        for installer in [
            Installer::Npm,
            Installer::Pnpm,
            Installer::Yarn,
            Installer::Bun,
        ] {
            let project = dir.path().join(format!("jsr-{}", installer.as_str()));
            fs::create_dir_all(&project).unwrap();
            fs::write(project.join("package.json"), JSR_NPM).unwrap();
            let out = dir.path().join(format!("jsr-{}-out", installer.as_str()));
            fs::create_dir_all(&out).unwrap();
            let fetched = fetcher
                .fetch(installer, &project, &out, room(100 << 20), false)
                .await
                .unwrap();
            assert!(fetched.installed(), "{installer:?}: {}", fetched.output);
            assert!(
                out.join("node_modules/@nektar/hello/mod.js").is_file(),
                "{installer:?}"
            );
            // the lockfile it wrote, with JSR's tarballs where they are, is one that is kept
            let lockfile = match installer {
                Installer::Npm => "package-lock.json",
                Installer::Pnpm => "pnpm-lock.yaml",
                Installer::Yarn => "yarn.lock",
                _ => "bun.lock",
            };
            let lock = fs::read_to_string(out.join(lockfile)).unwrap();
            println!("{installer:?}:\n{lock}");
            let origins = crate::manifests::Origins::of(&fetcher.registries);
            assert_eq!(
                crate::manifests::npm::check_lockfile(lockfile, &lock, &origins, &[]),
                Ok(()),
                "{installer:?}:\n{lock}"
            );
        }
    }

    /// The real fetch image, as above, with a package whose files the registry says are on
    /// another host: each package manager is refused at the proxy, and none reaches the host.
    #[tokio::test]
    #[ignore = "needs Podman, and builds the fetch image"]
    async fn real_fetch_refuses_every_package_manager_a_host_not_a_registry_s() {
        let dir = tempfile::tempdir().unwrap();
        let far = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        far.set_nonblocking(true).unwrap();
        let elsewhere = format!("127.0.0.1:{}", far.local_addr().unwrap().port());
        let registry = Registry::with_elsewhere(&elsewhere);
        let fetcher = real_fetcher(dir.path(), &registry);
        fetcher.ready().await.unwrap();
        let node = r#"{"name": "app", "private": true,
            "dependencies": {"nektar-elsewhere": "1.0.0"}}"#;
        let deno = r#"{"imports": {"elsewhere": "npm:nektar-elsewhere@1.0.0"},
            "nodeModulesDir": "none"}"#;
        for (installer, file, text) in [
            (Installer::Npm, "package.json", node),
            (Installer::Pnpm, "package.json", node),
            (Installer::Yarn, "package.json", node),
            (Installer::Bun, "package.json", node),
            (Installer::Deno, "deno.json", deno),
            (Installer::Uv, "requirements.txt", "nektar-elsewhere==1.0\n"),
        ] {
            let project = dir.path().join(format!("elsewhere-{}", installer.as_str()));
            fs::create_dir_all(&project).unwrap();
            fs::write(project.join(file), text).unwrap();
            let out = dir
                .path()
                .join(format!("elsewhere-{}-out", installer.as_str()));
            fs::create_dir_all(&out).unwrap();
            let started = Instant::now();
            let fetched = fetcher
                .fetch(installer, &project, &out, room(100 << 20), false)
                .await
                .unwrap();
            println!(
                "{installer:?}, {:?}: blocked {:?}\n{}",
                started.elapsed(),
                fetched.blocked,
                fetched.output
            );
            assert!(!fetched.installed(), "{installer:?}: {}", fetched.output);
            assert_eq!(
                fetched.blocked.hosts,
                std::slice::from_ref(&elsewhere),
                "{installer:?}"
            );
        }
        assert_eq!(
            far.accept().unwrap_err().kind(),
            io::ErrorKind::WouldBlock,
            "a package manager reached the host"
        );
    }

    /// A stop stopped itself, as the reply is: the drop removes the container still.
    #[tokio::test]
    async fn a_stop_cut_short_still_removes_the_container() {
        let dir = tempfile::tempdir().unwrap();
        let podman = dir.path().join("podman");
        let log = dir.path().join("log");
        script(
            &podman,
            // the first goes on until it is killed, the one after ends at once
            &format!(
                "#!/bin/sh\necho \"$*\" >> '{0}'\n[ $(wc -l < '{0}') -gt 1 ] || exec sleep 60\n",
                log.display()
            ),
        );
        let mut running = Running {
            podman: Some(podman),
            name: "nektar-fetch-x".into(),
            cache: dir.path().join("cache"),
            cache_most: 1,
        };
        // cut short once podman has begun, however long that takes on a busy machine
        let begun = async {
            while !fs::read_to_string(&log).is_ok_and(|log| log.ends_with('\n')) {
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        };
        tokio::select! {
            () = running.stop() => panic!("the stop wasn't cut short"),
            () = begun => {}
        }
        drop(running);
        let removes = fs::read_to_string(&log).unwrap();
        assert_eq!(
            removes,
            "rm --force --time 0 nektar-fetch-x\nrm --force --time 0 nektar-fetch-x\n"
        );
    }

    #[test]
    fn a_limit_is_said_as_it_was_set() {
        assert_eq!(limit_text(2048 << 20), "2 GB");
        assert_eq!(limit_text(1 << 20), "1 MB");
        assert_eq!(limit_text(1500 << 20), "1500 MB");
    }

    #[test]
    fn the_cache_keeps_to_its_size_the_one_used_longest_ago_going_first() {
        let dir = tempfile::tempdir().unwrap();
        let now = SystemTime::now();
        for (name, age) in [("npm", 30), ("uv", 10), ("pnpm", 20)] {
            let folder = dir.path().join(name);
            fs::create_dir_all(folder.join("deep")).unwrap();
            fs::write(folder.join("deep/blob"), vec![0u8; 1000]).unwrap();
            let used = now - Duration::from_secs(age * 60);
            fs::File::open(&folder).unwrap().set_modified(used).unwrap();
        }
        assert_eq!(prune(dir.path(), 2500, &[]), 2000);
        let mut left: Vec<String> = fs::read_dir(dir.path())
            .unwrap()
            .flatten()
            .map(|e| e.file_name().into_string().unwrap())
            .collect();
        left.sort();
        assert_eq!(left, ["pnpm", "uv"]);
        prune(dir.path(), 1000, &[]);
        assert!(dir.path().join("uv").exists() && !dir.path().join("pnpm").exists());
        // the folders an install writes to stay, the others going for them
        fs::create_dir_all(dir.path().join("npm")).unwrap();
        fs::write(dir.path().join("npm/blob"), vec![0u8; 1000]).unwrap();
        assert_eq!(prune(dir.path(), 0, &["uv"]), 0);
        assert!(dir.path().join("uv").exists() && !dir.path().join("npm").exists());
    }

    #[tokio::test]
    async fn an_install_that_fills_the_cache_past_its_size_is_stopped_the_others_going_first() {
        let dir = tempfile::tempdir().unwrap();
        let fetcher = Fetcher::new(
            None,
            "nektar-sandbox=test".into(),
            dir.path().to_owned(),
            Registries::default(),
        );
        let blob = |folder: &str, size: usize| {
            fs::create_dir_all(dir.path().join(folder)).unwrap();
            fs::write(dir.path().join(folder).join("blob"), vec![0u8; size]).unwrap();
        };
        blob("uv", 600 << 10);
        blob("npm", 500 << 10);
        // npm's grows into uv's room: uv's goes
        assert_eq!(
            fetcher.cache_room(&["npm"], 600 << 10, 1 << 20).await,
            Ok(0)
        );
        assert!(!dir.path().join("uv").exists());
        // and past the whole cache: the install stops
        blob("npm", 2 << 20);
        let full = fetcher.cache_room(&["npm"], 0, 1 << 20).await.unwrap_err();
        assert!(
            full.starts_with("The download cache took more than 1 MB"),
            "{full}"
        );
    }

    #[test]
    fn every_package_manager_is_given_the_registries() {
        let public = Registries::default().environment();
        assert!(public.contains(&("npm_config_registry", "https://registry.npmjs.org/".into())));
        assert!(public.contains(&(
            "YARN_NPM_REGISTRY_SERVER",
            "https://registry.npmjs.org".into()
        )));
        assert!(public.contains(&("JSR_URL", "https://jsr.io/".into())));
        // a refusal at the proxy is final: one retry each, soon
        for (key, value) in [
            ("npm_config_fetch_retries", "1"),
            ("pnpm_config_fetch_retries", "1"),
            ("pnpm_config_fetch_retry_maxtimeout", "2000"),
            ("YARN_HTTP_RETRY", "1"),
            ("UV_HTTP_RETRIES", "1"),
        ] {
            assert!(public.contains(&(key, value.into())), "{key}");
        }
        let stand_in = Registries {
            npm: "https://127.0.0.1:4873/npm".into(),
            ..Registries::default()
        }
        .environment();
        assert!(stand_in.contains(&("BUN_CONFIG_REGISTRY", "https://127.0.0.1:4873/npm/".into())));
    }
}
