//! `flm serve`, which nektar starts when it isn't running, if the user's settings say so. Only
//! the desktop app (or the server with `--start-flm`) does this.
//!
//! nektar stops only an `flm serve` it started itself: one the user started keeps running when
//! nektar quits, and nektar won't restart it. Its output goes to a log file, whose last lines
//! say why it failed if it does.

use std::fs;
use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::process::{ExitStatus, Stdio};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use serde_json::{Value, json};
use tokio::net::TcpStream;
use tokio::process::Child;
use tokio::sync::watch;
use tokio::time::{sleep, timeout};
use url::Url;

use crate::library::ModelLibrary;
use crate::serve_settings::{self, ServeSettings};

/// How long flm serve has to stop before it is killed.
const STOP_TIMEOUT: Duration = Duration::from_secs(10);
/// How long a check that something answers on FLM's port may take.
const PROBE_TIMEOUT: Duration = Duration::from_millis(500);
/// How many of the log's last lines a failure shows.
const TAIL_LINES: usize = 8;

pub struct FlmServe {
    /// where flm serve answers, when nektar may start it there; why not, when not
    target: Result<Target, String>,
    /// nektar's config file; none: the settings last only while nektar runs
    config_file: Option<PathBuf>,
    log_file: PathBuf,
    settings: Mutex<ServeSettings>,
    /// why the config file couldn't be read, at start
    settings_error: Option<String>,
    run: Arc<Mutex<Run>>,
    /// one start, restart or stop at a time
    busy: tokio::sync::Mutex<()>,
}

#[derive(Debug)]
struct Target {
    port: u16,
    addresses: Vec<SocketAddr>,
}

#[derive(Default)]
struct Run {
    /// the flm serve nektar started, while it runs
    process: Option<Process>,
    /// why the last one nektar started stopped, when nektar didn't stop it
    failure: Option<String>,
}

struct Process {
    /// its process group: it and what it starts
    group: i32,
    /// the settings it stands for
    settings: ServeSettings,
    /// started without the settings' model, to free its memory for llama.cpp
    emptied: bool,
    /// a request for one of its models went to it since it started
    used: bool,
    /// it answers on its port
    ready: bool,
    /// nektar is stopping it
    stopping: bool,
    exited: watch::Receiver<bool>,
}

/// Why flm serve wasn't started.
#[derive(Debug)]
pub enum StartError {
    /// nektar can't start flm serve here
    Unavailable(String),
    /// something nektar didn't start answers on FLM's port
    Running,
    /// the `flm` command couldn't be started
    Failed(String),
}

impl FlmServe {
    /// `enabled`: nektar may start flm serve. It also has to be on this machine, at `flm_url`.
    pub fn new(
        enabled: bool,
        flm_url: &str,
        config_file: Option<PathBuf>,
        log_file: PathBuf,
    ) -> Self {
        let target = if enabled {
            target(flm_url)
        } else {
            Err("Nektar starts flm serve only in the desktop app, or with --start-flm.".into())
        };
        let (settings, settings_error) = match &config_file {
            Some(path) => match serve_settings::read(path) {
                Ok(settings) => (settings, None),
                Err(why) => (ServeSettings::default(), Some(why)),
            },
            None => (ServeSettings::default(), None),
        };
        Self {
            target,
            config_file,
            log_file,
            settings: Mutex::new(settings),
            settings_error,
            run: Arc::default(),
            busy: tokio::sync::Mutex::new(()),
        }
    }

    pub fn settings(&self) -> ServeSettings {
        self.settings.lock().unwrap().clone()
    }

    /// Saves new settings. They apply the next time nektar starts flm serve.
    pub fn save(&self, settings: ServeSettings) -> Result<(), String> {
        if let Some(path) = &self.config_file {
            serve_settings::write(path, &settings)?;
        }
        *self.settings.lock().unwrap() = settings;
        Ok(())
    }

    /// The context length the running flm serve was started with, when nektar started it with
    /// one.
    pub fn ctx_len(&self) -> Option<u32> {
        let run = self.run.lock().unwrap();
        run.process.as_ref().and_then(|p| p.settings.ctx_len)
    }

    /// What the Settings page shows: whether nektar can start flm serve, whether it runs and
    /// who started it, and the settings.
    pub async fn status(&self) -> Value {
        let settings = self.settings();
        let mut status = json!({
            "available": self.target.is_ok(),
            "settings": settings,
            "settings_error": self.settings_error,
            "log": self.log_file,
        });
        let target = match &self.target {
            Ok(target) => target,
            Err(why) => {
                status["reason"] = json!(why);
                return status;
            }
        };
        let (state, applied, error) = {
            let run = self.run.lock().unwrap();
            match &run.process {
                Some(process) => {
                    let state = if process.ready { "running" } else { "starting" };
                    (Some(state), process.settings == settings, None)
                }
                None => (None, false, run.failure.clone()),
            }
        };
        let state = match state {
            Some(state) => state,
            None if answers(&target.addresses).await => "external",
            None if error.is_some() => "failed",
            None => "stopped",
        };
        status["state"] = json!(state);
        status["applied"] = json!(applied);
        status["error"] = json!(if state == "failed" { error } else { None });
        status
    }

    /// Starts flm serve as nektar starts: if the settings say to, and it isn't running.
    pub async fn start_at_launch(&self, library: &ModelLibrary) {
        if !self.settings().start || self.target.is_err() {
            return;
        }
        let _busy = self.busy.lock().await;
        if let Err(StartError::Failed(why)) = self.start(library).await {
            eprintln!("nektar: {why}");
        }
    }

    /// Starts flm serve again with the saved settings, if nektar started it; starts it, if
    /// nothing runs.
    pub async fn restart(&self, library: &ModelLibrary) -> Result<(), StartError> {
        let _busy = self.busy.lock().await;
        self.stop_owned().await;
        self.start(library).await
    }

    /// Whether the flm serve nektar started holds a model in memory: one its settings load at
    /// start, or one asked for since. None when nektar didn't start the one that runs.
    pub fn holds_model(&self) -> Option<bool> {
        let run = self.run.lock().unwrap();
        let process = run.process.as_ref()?;
        Some(process.used || (process.settings.model.is_some() && !process.emptied))
    }

    /// Waits, up to `limit`, for an flm serve nektar is starting to answer on its port.
    pub async fn wait_ready(&self, limit: Duration) {
        let waiting = async {
            loop {
                let starting = {
                    let run = self.run.lock().unwrap();
                    run.process
                        .as_ref()
                        .is_some_and(|p| !p.ready && !p.stopping)
                };
                if !starting {
                    return;
                }
                sleep(Duration::from_millis(100)).await;
            }
        };
        let _ = timeout(limit, waiting).await;
    }

    /// Notes that a request for one of FLM's models is going to it.
    pub fn mark_used(&self) {
        if let Some(process) = self.run.lock().unwrap().process.as_mut() {
            process.used = true;
        }
    }

    /// Starts the flm serve nektar started again without a model, so it holds only FLM's small
    /// stand-in, and its model's memory is free. It loads a model again when one is asked for.
    pub async fn empty(&self, library: &ModelLibrary) -> Result<(), StartError> {
        let _busy = self.busy.lock().await;
        if self.run.lock().unwrap().process.is_none() {
            return Ok(());
        }
        self.stop_owned().await;
        self.start_as(library, true).await
    }

    /// Stops flm serve, if nektar started it.
    pub async fn stop(&self) {
        let _busy = self.busy.lock().await;
        self.stop_owned().await;
    }

    /// Asks flm serve to stop, if nektar started it, without waiting: for when nektar can't.
    pub fn stop_now(&self) {
        let mut run = self.run.lock().unwrap();
        if let Some(process) = run.process.as_mut() {
            process.stopping = true;
            signal_group(process.group, libc::SIGTERM);
        }
    }

    async fn start(&self, library: &ModelLibrary) -> Result<(), StartError> {
        self.start_as(library, false).await
    }

    /// Starts flm serve with the settings; `emptied`: without their model.
    async fn start_as(&self, library: &ModelLibrary, emptied: bool) -> Result<(), StartError> {
        let target = self
            .target
            .as_ref()
            .map_err(|why| StartError::Unavailable(why.clone()))?;
        if self.run.lock().unwrap().process.is_some() {
            return Ok(());
        }
        if answers(&target.addresses).await {
            return Err(StartError::Running);
        }
        let settings = self.settings();
        let started_with = ServeSettings {
            model: if emptied {
                None
            } else {
                settings.model.clone()
            },
            ..settings.clone()
        };
        let child = match self.spawn(library, &started_with, target.port) {
            Ok(child) => child,
            Err(why) => {
                let why = format!("Couldn't start {}: {why}", library.executable());
                self.run.lock().unwrap().failure = Some(why.clone());
                return Err(StartError::Failed(why));
            }
        };
        let (exited_tx, exited) = watch::channel(false);
        let group = child
            .id()
            .and_then(|id| i32::try_from(id).ok())
            .unwrap_or(0);
        *self.run.lock().unwrap() = Run {
            process: Some(Process {
                group,
                settings,
                emptied,
                used: false,
                ready: false,
                stopping: false,
                exited,
            }),
            failure: None,
        };
        tokio::spawn(follow(
            child,
            group,
            self.run.clone(),
            target.addresses.clone(),
            self.log_file.clone(),
            exited_tx,
        ));
        Ok(())
    }

    fn spawn(
        &self,
        library: &ModelLibrary,
        settings: &ServeSettings,
        port: u16,
    ) -> std::io::Result<Child> {
        if let Some(folder) = self.log_file.parent() {
            fs::create_dir_all(folder)?;
        }
        let log = fs::File::create(&self.log_file)?;
        let args = settings.args(port);
        let args: Vec<&str> = args.iter().map(String::as_str).collect();
        library
            .command(&args)
            .stdout(Stdio::from(log.try_clone()?))
            .stderr(Stdio::from(log))
            .process_group(0)
            .spawn()
    }

    async fn stop_owned(&self) {
        let (group, mut exited) = {
            let mut run = self.run.lock().unwrap();
            let Some(process) = run.process.as_mut() else {
                return;
            };
            process.stopping = true;
            (process.group, process.exited.clone())
        };
        signal_group(group, libc::SIGTERM);
        if timeout(STOP_TIMEOUT, exited.wait_for(|gone| *gone))
            .await
            .is_err()
        {
            eprintln!("nektar: flm serve didn't stop within {STOP_TIMEOUT:?}, so it was killed");
            signal_group(group, libc::SIGKILL);
            let _ = timeout(Duration::from_secs(2), exited.wait_for(|gone| *gone)).await;
        }
    }
}

/// Follows a started flm serve: notes when it answers, and when it exits, why.
async fn follow(
    mut child: Child,
    group: i32,
    run: Arc<Mutex<Run>>,
    addresses: Vec<SocketAddr>,
    log_file: PathBuf,
    exited: watch::Sender<bool>,
) {
    let answering = async {
        while !answers(&addresses).await {
            sleep(Duration::from_millis(250)).await;
        }
    };
    let status = tokio::select! {
        status = child.wait() => status,
        () = answering => {
            if let Some(process) = run.lock().unwrap().process.as_mut()
                && process.group == group
            {
                process.ready = true;
            }
            child.wait().await
        }
    };
    {
        let mut run = run.lock().unwrap();
        // (a process started since, after this one wouldn't stop, isn't this one's to clear)
        if let Some(process) = run.process.take_if(|p| p.group == group)
            && !process.stopping
        {
            run.failure = Some(failure(status, &log_file));
        }
    }
    let _ = exited.send(true);
}

/// Why flm serve ended by itself, with the last lines it wrote.
fn failure(status: std::io::Result<ExitStatus>, log_file: &Path) -> String {
    let ended = match status {
        Ok(status) => format!("flm serve stopped ({status})."),
        Err(e) => format!("flm serve stopped: {e}"),
    };
    let log = fs::read(log_file).unwrap_or_default();
    let log = String::from_utf8_lossy(&log);
    let lines: Vec<&str> = log.lines().filter(|l| !l.trim().is_empty()).collect();
    let tail = lines[lines.len().saturating_sub(TAIL_LINES)..].join("\n");
    if tail.is_empty() {
        ended
    } else {
        format!("{ended}\n{tail}")
    }
}

/// Where flm serve answers at `flm_url`, if that's on this machine.
fn target(flm_url: &str) -> Result<Target, String> {
    let url = Url::parse(flm_url).map_err(|e| format!("{flm_url:?} is not a URL: {e}"))?;
    let local = match url.host() {
        Some(url::Host::Domain(name)) => name == "localhost",
        Some(url::Host::Ipv4(ip)) => ip.is_loopback(),
        Some(url::Host::Ipv6(ip)) => ip.is_loopback(),
        None => false,
    };
    if !local {
        return Err(format!(
            "FLM's address, {flm_url}, isn't on this machine, so Nektar can't start flm serve there."
        ));
    }
    let port = url
        .port_or_known_default()
        .ok_or_else(|| format!("{flm_url:?} names no port"))?;
    let addresses = url
        .socket_addrs(|| None)
        .map_err(|e| format!("{flm_url}: {e}"))?;
    Ok(Target { port, addresses })
}

/// Something listens at one of the addresses.
async fn answers(addresses: &[SocketAddr]) -> bool {
    for address in addresses {
        if let Ok(Ok(_)) = timeout(PROBE_TIMEOUT, TcpStream::connect(address)).await {
            return true;
        }
    }
    false
}

fn signal_group(group: i32, signal: i32) {
    if group <= 0 {
        return;
    }
    // SAFETY: killpg only sends a signal. A group that has already gone answers ESRCH.
    unsafe {
        libc::killpg(group, signal);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn starts_flm_serve_only_on_this_machine() {
        let local = target("http://127.0.0.1:52625").unwrap();
        assert_eq!(local.port, 52625);
        assert_eq!(target("http://localhost").unwrap().port, 80);
        assert!(target("http://[::1]:9").is_ok());
        assert!(
            target("http://192.168.1.20:52625")
                .unwrap_err()
                .contains("isn't on this machine")
        );
    }

    #[test]
    fn a_failure_shows_the_log_s_last_lines() {
        let dir = tempfile::tempdir().unwrap();
        let log = dir.path().join("flm-serve.log");
        let lines: Vec<String> = (1..=12).map(|n| format!("line {n}")).collect();
        fs::write(&log, lines.join("\n\n")).unwrap();
        let status = std::process::Command::new("false").status();
        let why = failure(status, &log);
        assert!(
            why.starts_with("flm serve stopped (exit status: 1).\nline 5\nline 6"),
            "{why}"
        );
        assert!(why.ends_with("line 12"));
        assert_eq!(
            failure(Err(std::io::Error::other("gone")), &dir.path().join("none")),
            "flm serve stopped: gone"
        );
    }
}
