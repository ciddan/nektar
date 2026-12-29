//! A model runner's server that nektar starts and stops itself: FastFlowLM's `flm serve` and
//! llama.cpp's `llama-server`.
//!
//! The server runs in a process group of its own, so stopping it stops what it started too
//! (llama.cpp's router starts a server for each model it loads). Its output goes to a log file,
//! whose last lines say why it failed if it does. It's ready once it answers on its port, or, for
//! one whose port may answer first, once a page of it does ([`Ready`]).
//! Stopping it sends SIGTERM to the group, and SIGKILL if it hasn't gone within 10 seconds. If
//! nektar dies without stopping it (killed, or crashed), the server gets a SIGTERM too, so it
//! doesn't stay behind holding a model's memory.

use std::fs;
use std::net::{Ipv4Addr, SocketAddr};
use std::path::{Path, PathBuf};
use std::process::{ExitStatus, Stdio};
use std::sync::{Arc, OnceLock};
use std::time::Duration;

use parking_lot::Mutex;
use tokio::net::TcpStream;
use tokio::process::{Child, Command};
use tokio::sync::watch;
use tokio::time::{sleep, timeout};

use crate::child::signal_group;

/// How long a server has to stop before it is killed.
const STOP_TIMEOUT: Duration = Duration::from_secs(10);
/// How long a check that something answers on a port may take.
const PROBE_TIMEOUT: Duration = Duration::from_millis(500);
/// How long a check that a server's page answers may take.
const PAGE_TIMEOUT: Duration = Duration::from_secs(2);
/// How often a started server is asked whether it is ready.
const ASK_EVERY: Duration = Duration::from_millis(250);
/// How many of the log's last lines a failure shows.
const TAIL_LINES: usize = 8;

/// Where a server answers.
#[derive(Clone, Debug)]
pub struct Target {
    pub port: u16,
    pub addresses: Vec<SocketAddr>,
}

impl Target {
    /// The port on loopback.
    pub fn loopback(port: u16) -> Self {
        Self {
            port,
            addresses: vec![SocketAddr::from((Ipv4Addr::LOCALHOST, port))],
        }
    }
}

/// What says that a started server is ready.
pub enum Ready {
    /// something listens at one of the addresses
    Port(Vec<SocketAddr>),
    /// the page at `url` answers with success: for a server whose port answers before it does, as
    /// a container's does
    Page {
        client: reqwest::Client,
        url: String,
    },
}

impl Ready {
    async fn now(&self) -> bool {
        match self {
            Self::Port(addresses) => answers(addresses).await,
            Self::Page { client, url } => {
                let asked = client.get(url).timeout(PAGE_TIMEOUT).send().await;
                asked.is_ok_and(|response| response.status().is_success())
            }
        }
    }
}

/// Why a server wasn't started.
#[derive(Debug)]
pub enum StartError {
    /// nektar can't start it here
    Unavailable(String),
    /// something nektar didn't start answers on its port
    Running,
    /// its command couldn't be started
    Failed(String),
}

impl StartError {
    /// The HTTP status and the words for it: a server that can't be started as things stand is
    /// a conflict, one that didn't start a failure. `running` is said when something else has
    /// its port.
    pub fn explain(self, running: &str) -> (axum::http::StatusCode, String) {
        use axum::http::StatusCode;
        match self {
            Self::Unavailable(why) => (StatusCode::CONFLICT, why),
            Self::Running => (StatusCode::CONFLICT, running.to_owned()),
            Self::Failed(why) => (StatusCode::INTERNAL_SERVER_ERROR, why),
        }
    }
}

/// Whether the server nektar started answers yet.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum State {
    Starting,
    Running,
}

/// How a server nektar may start stands, as Settings shows it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, ts_rs::TS)]
#[serde(rename_all = "lowercase")]
pub enum ServeState {
    /// nektar started it, and it doesn't answer yet
    Starting,
    /// nektar started it
    Running,
    /// nektar started it, and it ended
    Failed,
    Stopped,
    /// something else started the one that answers
    External,
}

impl ServeState {
    /// The state of a server nektar may start: `started`, as its supervisor has it; `failed`,
    /// whether the last one nektar started ended by itself; `answers`, whether one answers at
    /// its address all the same.
    pub fn of(started: Option<State>, failed: bool, answers: bool) -> Self {
        match started {
            Some(State::Running) => ServeState::Running,
            Some(State::Starting) => ServeState::Starting,
            None if answers => ServeState::External,
            None if failed => ServeState::Failed,
            None => ServeState::Stopped,
        }
    }
}

/// One server nektar starts, with `S`, what it was started with.
pub struct Supervisor<S> {
    /// the server, for messages: `flm serve`, `llama-server`
    name: &'static str,
    log_file: PathBuf,
    run: Arc<Mutex<Run<S>>>,
}

struct Run<S> {
    /// the server nektar started, while it runs
    process: Option<Process<S>>,
    /// why the last one nektar started stopped, when nektar didn't stop it
    failure: Option<String>,
}

struct Process<S> {
    /// its process group: it and what it starts
    group: i32,
    started: S,
    /// how far it has come: the task that follows it and `stop` say, and those who wait for it
    /// to answer or to go are told
    stage: watch::Sender<Stage>,
}

/// How far a started server has come.
#[derive(Clone, Copy, Default)]
struct Stage {
    /// it answers, as its [`Ready`] says
    ready: bool,
    /// nektar is stopping it
    stopping: bool,
    /// it has exited
    gone: bool,
}

impl<S: Send + 'static> Supervisor<S> {
    pub fn new(name: &'static str, log_file: PathBuf) -> Self {
        Self {
            name,
            log_file,
            run: Arc::new(Mutex::new(Run {
                process: None,
                failure: None,
            })),
        }
    }

    pub fn log_file(&self) -> &Path {
        &self.log_file
    }

    /// Starts `command`, its output going to the log, unless the server nektar started runs.
    /// It runs once it is `ready`.
    pub fn start(&self, mut command: Command, ready: Ready, started: S) -> Result<(), String> {
        if self.run.lock().process.is_some() {
            return Ok(());
        }
        let child = match self.spawn(&mut command) {
            Ok(child) => child,
            Err(e) => {
                let program = command.as_std().get_program().to_string_lossy();
                let why = format!("Couldn't start {program}: {e}");
                self.run.lock().failure = Some(why.clone());
                return Err(why);
            }
        };
        let stage = watch::Sender::new(Stage::default());
        let group = child
            .id()
            .and_then(|id| i32::try_from(id).ok())
            .unwrap_or(0);
        *self.run.lock() = Run {
            process: Some(Process {
                group,
                started,
                stage: stage.clone(),
            }),
            failure: None,
        };
        tokio::spawn(follow(
            self.name,
            child,
            group,
            self.run.clone(),
            ready,
            self.log_file.clone(),
            stage,
        ));
        Ok(())
    }

    fn spawn(&self, command: &mut Command) -> std::io::Result<Child> {
        if let Some(folder) = self.log_file.parent() {
            fs::create_dir_all(folder)?;
        }
        let log = fs::File::create(&self.log_file)?;
        let nektar = std::process::id();
        // SAFETY: between fork and exec, the closure only makes system calls, which allocate
        // nothing and take no locks.
        unsafe {
            command.pre_exec(move || {
                // the signal comes when the thread that started it ends: tokio's workers live
                // as long as nektar
                if libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGTERM) != 0 {
                    return Err(std::io::Error::last_os_error());
                }
                // nektar may have gone before the request took
                if u32::try_from(libc::getppid()).ok() != Some(nektar) {
                    return Err(std::io::Error::other("nektar has gone"));
                }
                Ok(())
            });
        }
        command
            .stdin(Stdio::null())
            .stdout(Stdio::from(log.try_clone()?))
            .stderr(Stdio::from(log))
            .process_group(0)
            .spawn()
    }

    /// Whether the server nektar started runs, and answers yet; None when it doesn't run.
    pub fn state(&self) -> Option<State> {
        let run = self.run.lock();
        run.process.as_ref().map(|process| {
            if process.stage.borrow().ready {
                State::Running
            } else {
                State::Starting
            }
        })
    }

    /// Whether nektar is stopping the server it started, which hasn't gone yet.
    pub fn is_stopping(&self) -> bool {
        let run = self.run.lock();
        let process = run.process.as_ref();
        process.is_some_and(|process| process.stage.borrow().stopping)
    }

    /// Why the last server nektar started stopped by itself, or couldn't start.
    pub fn failure(&self) -> Option<String> {
        self.run.lock().failure.clone()
    }

    /// Notes why a server couldn't be started, as if one had stopped.
    pub fn fail(&self, why: String) {
        self.run.lock().failure = Some(why);
    }

    /// Reads or changes what the running server was started with; None when none runs.
    pub fn with_started<R>(&self, f: impl FnOnce(&mut S) -> R) -> Option<R> {
        let mut run = self.run.lock();
        run.process.as_mut().map(|process| f(&mut process.started))
    }

    /// Waits, up to `limit`, for a server nektar is starting to be ready.
    pub async fn wait_ready(&self, limit: Duration) {
        let starting = self
            .run
            .lock()
            .process
            .as_ref()
            .map(|p| p.stage.subscribe());
        let Some(mut stage) = starting else {
            return;
        };
        // (one being stopped, or gone, won't answer)
        let settled = stage.wait_for(|stage| stage.ready || stage.stopping || stage.gone);
        let _ = timeout(limit, settled).await;
    }

    /// Stops the server nektar started, and waits until it has gone.
    pub async fn stop(&self) {
        let (group, mut stage) = {
            let run = self.run.lock();
            let Some(process) = run.process.as_ref() else {
                return;
            };
            process.stage.send_modify(|stage| stage.stopping = true);
            (process.group, process.stage.subscribe())
        };
        signal_group(group, libc::SIGTERM);
        if timeout(STOP_TIMEOUT, stage.wait_for(|stage| stage.gone))
            .await
            .is_err()
        {
            tracing::warn!(
                "{} didn't stop within {STOP_TIMEOUT:?}, so it was killed",
                self.name
            );
            signal_group(group, libc::SIGKILL);
            let _ = timeout(Duration::from_secs(2), stage.wait_for(|stage| stage.gone)).await;
        }
    }

    /// Asks the server nektar started to stop, without waiting: for when nektar can't.
    pub fn stop_now(&self) {
        let run = self.run.lock();
        if let Some(process) = run.process.as_ref() {
            process.stage.send_modify(|stage| stage.stopping = true);
            signal_group(process.group, libc::SIGTERM);
        }
    }
}

/// Follows a started server: notes when it answers, and when it exits, why.
async fn follow<S>(
    name: &'static str,
    mut child: Child,
    group: i32,
    run: Arc<Mutex<Run<S>>>,
    ready: Ready,
    log_file: PathBuf,
    stage: watch::Sender<Stage>,
) {
    let answering = async {
        while !ready.now().await {
            sleep(ASK_EVERY).await;
        }
    };
    let status = tokio::select! {
        status = child.wait() => status,
        () = answering => {
            stage.send_modify(|stage| stage.ready = true);
            child.wait().await
        }
    };
    {
        let mut run = run.lock();
        // (a server started since, after this one wouldn't stop, isn't this one's to clear)
        if run.process.take_if(|p| p.group == group).is_some() && !stage.borrow().stopping {
            run.failure = Some(failure(name, status, &log_file));
        }
    }
    stage.send_modify(|stage| stage.gone = true);
}

/// Why a server ended by itself, with the last lines it wrote.
fn failure(name: &str, status: std::io::Result<ExitStatus>, log_file: &Path) -> String {
    let ended = match status {
        Ok(status) => format!("{name} stopped ({status})."),
        Err(e) => format!("{name} stopped: {e}"),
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

/// Something listens at one of the addresses.
pub async fn answers(addresses: &[SocketAddr]) -> bool {
    for address in addresses {
        if let Ok(Ok(_)) = timeout(PROBE_TIMEOUT, TcpStream::connect(address)).await {
            return true;
        }
    }
    false
}

/// Who gives out the ports instead, in tests: many servers start at once there, and one that
/// found a port free may find it taken by the time it listens. Nothing sets it but a test.
pub static PORTS: OnceLock<fn() -> std::io::Result<u16>> = OnceLock::new();

/// A loopback port nothing listens on now.
pub fn free_port() -> std::io::Result<u16> {
    #[cfg(test)]
    PORTS.get_or_init(|| fake_flm::held_port);
    if let Some(given) = PORTS.get() {
        return given();
    }
    let probe = std::net::TcpListener::bind((Ipv4Addr::LOCALHOST, 0))?;
    Ok(probe.local_addr()?.port())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn shell(script: &str) -> Command {
        let mut command = Command::new("sh");
        command.args(["-c", script]);
        command
    }

    async fn gone<S: Send + 'static>(supervisor: &Supervisor<S>) {
        for _ in 0..100 {
            if supervisor.state().is_none() {
                return;
            }
            sleep(Duration::from_millis(50)).await;
        }
        panic!("the server didn't stop");
    }

    #[tokio::test]
    async fn a_server_is_ready_once_it_answers_and_stops_with_what_it_started() {
        let dir = tempfile::tempdir().unwrap();
        let supervisor = Supervisor::new("test server", dir.path().join("logs/server.log"));
        let port = free_port().unwrap();
        // the server's own child, in its process group, writes where it was started
        let script = "sleep 30 & echo started; wait";
        supervisor
            .start(
                shell(script),
                Ready::Port(Target::loopback(port).addresses),
                7,
            )
            .unwrap();
        assert_eq!(supervisor.state(), Some(State::Starting));
        assert_eq!(supervisor.with_started(|s| *s), Some(7));

        let listener = std::net::TcpListener::bind((Ipv4Addr::LOCALHOST, port)).unwrap();
        supervisor.wait_ready(Duration::from_secs(5)).await;
        assert_eq!(supervisor.state(), Some(State::Running));
        drop(listener);
        // (the port is the test's, so it answered before the script had run: its line comes)
        for _ in 0..100 {
            if !fs::read_to_string(supervisor.log_file())
                .unwrap()
                .is_empty()
            {
                break;
            }
            sleep(Duration::from_millis(20)).await;
        }

        supervisor.stop().await;
        assert_eq!(supervisor.state(), None);
        assert_eq!(
            supervisor.failure(),
            None,
            "stopped by nektar, it didn't fail"
        );
        assert_eq!(
            fs::read_to_string(supervisor.log_file()).unwrap(),
            "started\n"
        );
    }

    #[tokio::test]
    async fn a_server_ready_by_its_page_starts_until_that_answers_with_success() {
        use std::sync::atomic::{AtomicUsize, Ordering};

        use axum::http::StatusCode;

        // its port answers from the start, and its page the third time it is asked for
        let asked = Arc::new(AtomicUsize::new(0));
        let (seen, up) = (asked.clone(), Arc::new(tokio::sync::Notify::new()));
        let may = up.clone();
        let page = axum::routing::get(move || {
            let (seen, may) = (seen.clone(), may.clone());
            async move {
                match seen.fetch_add(1, Ordering::SeqCst) {
                    0 => StatusCode::SERVICE_UNAVAILABLE,
                    1 => {
                        may.notified().await;
                        StatusCode::NOT_FOUND
                    }
                    _ => StatusCode::OK,
                }
            }
        });
        let listener = tokio::net::TcpListener::bind((Ipv4Addr::LOCALHOST, 0))
            .await
            .unwrap();
        let address = listener.local_addr().unwrap();
        let app = axum::Router::new().route("/voices", page);
        tokio::spawn(async move { axum::serve(listener, app).await });

        let dir = tempfile::tempdir().unwrap();
        let supervisor = Supervisor::new("test server", dir.path().join("server.log"));
        let ready = Ready::Page {
            client: reqwest::Client::new(),
            url: format!("http://{address}/voices"),
        };
        supervisor.start(shell("sleep 30"), ready, ()).unwrap();
        let twice = async {
            while asked.load(Ordering::SeqCst) < 2 {
                sleep(Duration::from_millis(5)).await;
            }
        };
        timeout(Duration::from_secs(10), twice)
            .await
            .expect("a page that refuses is asked again");
        assert!(answers(&[address]).await);
        assert_eq!(supervisor.state(), Some(State::Starting));
        up.notify_one();
        supervisor.wait_ready(Duration::from_secs(10)).await;
        assert_eq!(supervisor.state(), Some(State::Running));
        assert_eq!(asked.load(Ordering::SeqCst), 3);
        assert!(!supervisor.is_stopping());
        supervisor.stop().await;
    }

    #[tokio::test]
    async fn the_wait_for_a_server_ends_when_it_is_stopped_or_goes() {
        use std::time::Instant;

        let dir = tempfile::tempdir().unwrap();
        let supervisor = Arc::new(Supervisor::new(
            "test server",
            dir.path().join("server.log"),
        ));
        // nothing answers on its port, so it is never ready
        let port = free_port().unwrap();
        let ready = || Ready::Port(Target::loopback(port).addresses);
        let long = Duration::from_secs(30);
        supervisor.start(shell("sleep 30"), ready(), ()).unwrap();
        let waiting = {
            let supervisor = supervisor.clone();
            tokio::spawn(async move {
                let since = Instant::now();
                supervisor.wait_ready(long).await;
                since.elapsed()
            })
        };
        sleep(Duration::from_millis(100)).await;
        supervisor.stop().await;
        assert!(waiting.await.unwrap() < Duration::from_secs(5));

        // one that ends by itself
        supervisor
            .start(shell("sleep 0.2; exit 3"), ready(), ())
            .unwrap();
        let since = Instant::now();
        supervisor.wait_ready(long).await;
        assert!(since.elapsed() < Duration::from_secs(5));

        // and with none started, there is nothing to wait for
        gone(&supervisor).await;
        let since = Instant::now();
        supervisor.wait_ready(long).await;
        assert!(since.elapsed() < Duration::from_secs(1));
    }

    #[tokio::test]
    async fn a_server_that_stops_by_itself_says_why() {
        let dir = tempfile::tempdir().unwrap();
        let supervisor = Supervisor::new("test server", dir.path().join("server.log"));
        let script = "echo 'no model here' >&2; exit 3";
        supervisor
            .start(
                shell(script),
                Ready::Port(Target::loopback(free_port().unwrap()).addresses),
                (),
            )
            .unwrap();
        gone(&supervisor).await;
        assert_eq!(
            supervisor.failure().unwrap(),
            "test server stopped (exit status: 3).\nno model here"
        );

        let missing = Command::new(dir.path().join("no-such-server"));
        let why = supervisor
            .start(missing, Ready::Port(Vec::new()), ())
            .unwrap_err();
        assert!(why.starts_with("Couldn't start "), "{why}");
        assert_eq!(supervisor.failure(), Some(why));
    }

    #[test]
    fn a_failure_shows_the_log_s_last_lines() {
        let dir = tempfile::tempdir().unwrap();
        let log = dir.path().join("flm-serve.log");
        let lines: Vec<String> = (1..=12).map(|n| format!("line {n}")).collect();
        fs::write(&log, lines.join("\n\n")).unwrap();
        let status = std::process::Command::new("false").status();
        let why = failure("flm serve", status, &log);
        assert!(
            why.starts_with("flm serve stopped (exit status: 1).\nline 5\nline 6"),
            "{why}"
        );
        assert!(why.ends_with("line 12"));
        assert_eq!(
            failure(
                "llama-server",
                Err(std::io::Error::other("gone")),
                &dir.path().join("none")
            ),
            "llama-server stopped: gone"
        );
    }
}
