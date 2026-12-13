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
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant, SystemTime};

use tokio::io::{AsyncRead, AsyncReadExt};
use tokio::process::Command;

use crate::repos::size_of;
use crate::sandbox::{CONTEXT, folder_size};

/// The image, its number raised when its stage of deploy/sandbox changes.
pub const FETCH_IMAGE: &str = "localhost/nektar-fetch:1";
/// How long an install may take.
pub const TIME_LIMIT: Duration = Duration::from_secs(300);
/// The most a set of packages may take, in MB, unless NEKTAR_PACKAGES_MB says otherwise.
pub const SET_MB: u64 = 2048;
/// The most the download cache may take, in MB, unless NEKTAR_PACKAGE_CACHE_MB says otherwise.
pub const CACHE_MB: u64 = 20 * 1024;
/// How often an install's size is checked while it runs.
const CHECK_EVERY: Duration = Duration::from_millis(250);
/// How often the download cache is measured while an install runs: it has more to walk than
/// the out folder.
const CACHE_CHECK_EVERY: Duration = Duration::from_secs(2);
/// The most kept of what an install printed, of each stream: its end, where it says what
/// failed.
const MAX_OUTPUT: usize = 16 * 1024;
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
            Installer::Pnpm => &["pnpm", "corepack"],
            Installer::Yarn => &["yarn", "corepack"],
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
    /// PyPI's simple index
    pub pypi: String,
}

impl Default for Registries {
    fn default() -> Self {
        Registries {
            npm: "https://registry.npmjs.org/".to_owned(),
            jsr: "https://jsr.io/".to_owned(),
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
        let bare = npm.trim_end_matches('/').to_owned();
        let mut env = vec![
            // npm, and pnpm before 11; pnpm 11 and on read their own
            ("npm_config_registry", npm.clone()),
            ("npm_config_ignore_scripts", "true".to_owned()),
            ("npm_config_audit", "false".to_owned()),
            ("npm_config_fund", "false".to_owned()),
            ("npm_config_update_notifier", "false".to_owned()),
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
            ("UV_DEFAULT_INDEX", self.pypi.clone()),
            ("UV_NO_CONFIG", "1".to_owned()),
            ("UV_NO_BUILD", "1".to_owned()),
        ];
        // a stand-in over http, which yarn refuses unless told
        if let Some(host) = npm
            .strip_prefix("http://")
            .and_then(|rest| rest.split(['/', ':']).next())
        {
            env.push(("YARN_UNSAFE_HTTP_WHITELIST", host.to_owned()));
        }
        env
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
    /// the most the cache may take, in bytes
    cache_most: u64,
    registries: Registries,
    time_limit: Duration,
    /// the container's network, for the tests: its stand-in registries are on this machine's
    /// loopback, which a container can't reach by default
    network: Option<String>,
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
        cache_mb: u64,
        registries: Registries,
    ) -> Self {
        Fetcher {
            podman,
            label,
            cache,
            cache_most: cache_mb << 20,
            registries,
            time_limit: TIME_LIMIT,
            network: None,
            building: tokio::sync::Mutex::new(()),
        }
    }

    /// Runs the containers on `network`, for the tests.
    #[cfg(test)]
    pub fn on_network(mut self, network: &str) -> Self {
        self.network = Some(network.to_owned());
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
    /// `most` bytes of them. `hashes`: every Python requirement has its hash, and is installed
    /// only with it. Answers how the installer ended, or why it didn't: it couldn't start, it
    /// went past `most`, or it ran out of time.
    pub async fn fetch(
        &self,
        installer: Installer,
        project: &Path,
        out: &Path,
        most: u64,
        hashes: bool,
    ) -> Result<Fetched, String> {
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
            let (cache, most) = (self.cache.clone(), self.cache_most);
            tokio::task::spawn_blocking(move || {
                prune(&cache, most, &[]);
                prune(&cache, most, in_use)
            })
            .await
            .unwrap_or_default()
        };
        let mut child = command
            .spawn()
            .map_err(|e| format!("Couldn't start podman: {e}"))?;
        // stopped, if it hasn't ended, before what it writes to is removed; and the cache
        // pruned, however it ends
        let mut running = Running {
            podman: self.podman.clone(),
            name: name.clone(),
            cache: self.cache.clone(),
            cache_most: self.cache_most,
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
                match self.cache_room(in_use, others).await {
                    Ok(left) => others = left,
                    Err(why) => stop = Some(why),
                }
            }
            if let Some(why) = stop {
                running.stop().await;
                let _ = child.wait().await;
                return Err(why);
            }
        };
        running.podman = None;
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
            .args(self.network.iter().map(|n| format!("--network={n}")))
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
    /// `in_use`, the others taking `others`: when it hasn't, the others are pruned for it.
    /// Answers what the others take then, or why the install has to stop.
    async fn cache_room(
        &self,
        in_use: &'static [&'static str],
        others: u64,
    ) -> Result<u64, String> {
        let (cache, most) = (self.cache.clone(), self.cache_most);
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
            Err(error) => eprintln!("nektar: could not remove {}: {error}", path.display()),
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

    /// Stops the container, and waits until it is gone.
    async fn stop(&mut self) {
        if let Some(podman) = self.podman.take() {
            let _ = Command::new(podman)
                .args(self.remove_args())
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .status()
                .await;
        }
    }
}

impl Drop for Running {
    fn drop(&mut self) {
        if let Some(podman) = self.podman.take() {
            // waited for here, though it blocks: the install's folders are removed as soon as
            // this returns, and a container still writing to them would leave them behind
            let _ = std::process::Command::new(podman)
                .args(self.remove_args())
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .status();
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

    /// The stand-in registry (tests/registry), on 127.0.0.1: stopped when dropped.
    pub(crate) struct Registry {
        child: std::process::Child,
        pub(crate) port: u16,
    }

    impl Registry {
        pub(crate) fn start() -> Self {
            let script = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/registry");
            let mut child = std::process::Command::new(script)
                .stdout(Stdio::piped())
                .spawn()
                .unwrap();
            let mut line = String::new();
            io::BufReader::new(child.stdout.take().unwrap())
                .read_line(&mut line)
                .unwrap();
            let port = line.trim().parse().expect("the registry's port");
            Registry { child, port }
        }

        pub(crate) fn registries(&self) -> Registries {
            let base = format!("http://127.0.0.1:{}", self.port);
            Registries {
                npm: format!("{base}/npm/"),
                jsr: format!("{base}/jsr/"),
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
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(&podman, fs::Permissions::from_mode(0o755)).unwrap();
            let registry = Registry::start();
            let fetcher = Fetcher::new(
                Some(podman),
                "nektar-sandbox=test".into(),
                dir.path().join("cache"),
                CACHE_MB,
                registry.registries(),
            )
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
            .fetch(Installer::Npm, &project, &out, 50 << 20, false)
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
        // nothing of a turn's: these three folders, and no other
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
            ]
        );
        assert!(run.ends_with("localhost/nektar-fetch:1 npm"), "{run}");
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
            .fetch(Installer::Uv, &project, &out, 50 << 20, false)
            .await
            .unwrap();
        assert!(fetched.installed(), "{fetched:?}");
        assert!(out.join("python/nektar_hello.py").is_file());

        let (project, out) = fake.project("sdist", &[("requirements.txt", "nektar-sdist-only\n")]);
        let fetched = fake
            .fetcher
            .fetch(Installer::Uv, &project, &out, 50 << 20, false)
            .await
            .unwrap();
        assert!(!fetched.installed());
        assert!(fetched.output.contains("--no-build"), "{}", fetched.output);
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
            .fetch(Installer::Npm, &project, &out, 1 << 20, false)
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
            .fetch(Installer::Npm, &project, &out, 1 << 20, false)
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
            .fetch(Installer::Npm, &project, &out, 1 << 20, false);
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
            CACHE_MB,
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

    /// The real fetch image under the machine's own Podman, built first if it isn't, against
    /// the stand-in registry, which the container reaches on this machine's network: only when
    /// asked for, `cargo test -p nektar-server -- --ignored real_fetch`.
    #[tokio::test]
    #[ignore = "needs Podman, and builds the fetch image"]
    async fn real_fetch_installs_with_each_package_manager_and_runs_no_scripts() {
        let dir = tempfile::tempdir().unwrap();
        let registry = Registry::start();
        let fetcher = Fetcher::new(
            Some("podman".into()),
            "nektar-sandbox=real-fetch-test".into(),
            dir.path().join("cache"),
            CACHE_MB,
            registry.registries(),
        )
        .on_network("host");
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
                .fetch(installer, &project, &out, 100 << 20, false)
                .await
                .unwrap();
            assert!(fetched.installed(), "{installer:?}: {}", fetched.output);
            assert!(out.join(made).exists(), "{installer:?}: {made}");
            let ran = out.join("node_modules/nektar-postinstall/ran");
            assert!(!ran.exists(), "{installer:?} ran a postinstall script");
        }
    }

    #[test]
    fn a_limit_is_said_as_it_was_set() {
        assert_eq!(limit_text(SET_MB << 20), "2 GB");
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
            1,
            Registries::default(),
        );
        let blob = |folder: &str, size: usize| {
            fs::create_dir_all(dir.path().join(folder)).unwrap();
            fs::write(dir.path().join(folder).join("blob"), vec![0u8; size]).unwrap();
        };
        blob("uv", 600 << 10);
        blob("npm", 500 << 10);
        // npm's grows into uv's room: uv's goes
        assert_eq!(fetcher.cache_room(&["npm"], 600 << 10).await, Ok(0));
        assert!(!dir.path().join("uv").exists());
        // and past the whole cache: the install stops
        blob("npm", 2 << 20);
        let full = fetcher.cache_room(&["npm"], 0).await.unwrap_err();
        assert!(
            full.starts_with("The download cache took more than 1 MB"),
            "{full}"
        );
    }

    #[test]
    fn a_stand_in_over_http_is_let_through_yarn_and_nothing_else_changes() {
        let public = Registries::default().environment();
        assert!(public.contains(&("npm_config_registry", "https://registry.npmjs.org/".into())));
        assert!(public.contains(&(
            "YARN_NPM_REGISTRY_SERVER",
            "https://registry.npmjs.org".into()
        )));
        assert!(public.contains(&("JSR_URL", "https://jsr.io/".into())));
        assert!(
            !public
                .iter()
                .any(|(k, _)| *k == "YARN_UNSAFE_HTTP_WHITELIST")
        );
        let stand_in = Registries {
            npm: "http://127.0.0.1:4873/npm".into(),
            ..Registries::default()
        }
        .environment();
        assert!(stand_in.contains(&("YARN_UNSAFE_HTTP_WHITELIST", "127.0.0.1".into())));
        assert!(stand_in.contains(&("BUN_CONFIG_REGISTRY", "http://127.0.0.1:4873/npm/".into())));
    }
}
