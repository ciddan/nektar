//! Kokoro, the speech model's server, which nektar starts on a free loopback port if the user's
//! settings give its command line. Only the desktop app (or the server with `--start-kokoro`)
//! does this.
//!
//! Either of Kokoro's OpenAI-compatible servers will do, Kokoro-FastAPI or Kokoros, and in a
//! container or not: the command is the user's, in the config file alone, with `{port}` where
//! the port goes. One started elsewhere (`--kokoro-url`, `NEKTAR_KOKORO_URL` or
//! `[kokoro_server] url`) is used as it is and left alone. [`Managed`] starts and stops it.
//!
//! Something may answer on the port before Kokoro does (a container publishes its port at
//! once), so Kokoro is ready once its voice list answers, not merely its port
//! ([`Ready::Page`]).

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use serde::Serialize;
use tokio::process::Command;
use tokio::time::{sleep, timeout};
use ts_rs::TS;

use crate::managed::{Managed, Mode, Table};
use crate::serve_settings::{self, KokoroSettings};
use crate::supervisor::{Ready, ServeState, StartError, State};

/// How long a Kokoro nektar starts may take to answer: loading the model and its voices.
const START_TIMEOUT: Duration = Duration::from_secs(120);
/// How often someone who waits for Kokoro looks again at one that is being stopped.
const POLL: Duration = Duration::from_millis(500);

pub struct KokoroServe {
    managed: Managed<KokoroSettings>,
    client: reqwest::Client,
}

/// Kokoro as nektar sees it, for Settings.
#[derive(Serialize, TS)]
#[ts(rename = "KokoroServeStatus")]
pub struct Status {
    /// nektar runs Kokoro
    pub available: bool,
    /// why it doesn't, when it doesn't and none was started elsewhere
    #[serde(skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub reason: Option<String>,
    /// where nektar reaches it
    pub url: Option<String>,
    pub settings: KokoroSettings,
    /// why the config file couldn't be read
    pub settings_error: Option<String>,
    /// the config file, which alone sets the command
    pub config_file: Option<PathBuf>,
    /// where the output of a Kokoro nektar starts goes
    pub log: PathBuf,
    /// the program the command names
    #[serde(skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub command: Option<PathBuf>,
    /// why there is none
    #[serde(skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub command_error: Option<String>,
    /// where it stands: `external` for one started elsewhere
    #[serde(skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub state: Option<ServeState>,
    /// it runs with the saved settings
    #[serde(skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub applied: Option<bool>,
    /// why the one nektar started ended
    #[serde(skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub error: Option<Option<String>>,
}

impl KokoroServe {
    /// `enabled`: nektar may start Kokoro. `external`: one started elsewhere, which wins over the
    /// settings' and over starting one.
    pub fn new(
        enabled: bool,
        external: Option<String>,
        config_file: Option<PathBuf>,
        log_file: PathBuf,
    ) -> Self {
        let table = Table {
            read: serve_settings::read_kokoro,
            write: serve_settings::write_kokoro,
            at_launch: starts_at_launch,
        };
        let managed = Managed::new(
            "Kokoro",
            table,
            config_file,
            log_file,
            |settings: &KokoroSettings| {
                let external = external.or_else(|| settings.url.clone());
                let external = external.map(|url| url.trim_end_matches('/').to_owned());
                Mode::of("Kokoro", "--start-kokoro", enabled, external)
            },
        );
        Self {
            managed,
            client: reqwest::Client::new(),
        }
    }

    /// Where nektar reaches Kokoro, when it has one.
    pub fn url(&self) -> Option<String> {
        self.managed.url()
    }

    /// nektar starts Kokoro, rather than using one started elsewhere.
    pub fn is_managed(&self) -> bool {
        self.managed.is_managed()
    }

    pub fn settings(&self) -> KokoroSettings {
        self.managed.settings()
    }

    /// Takes up the config file again ([`Managed::read_again`]).
    pub fn read_again(&self) {
        self.managed.read_again();
    }

    /// Saves new settings. Whether Kokoro has to start again to apply them.
    pub fn save(&self, settings: KokoroSettings) -> Result<bool, String> {
        let old = self.managed.save(settings.clone())?;
        // the voice and the speech limits take effect at once
        let runs_as = |s: &KokoroSettings| (s.command.clone(), s.threads);
        Ok(runs_as(&old) != runs_as(&settings))
    }

    /// What the Settings page shows.
    pub async fn status(&self) -> Status {
        let settings = self.settings();
        // read with the settings, before the wait for the port: the card is of one moment
        let settings_error = self.managed.settings_error();
        let applies = |started: &_| *started == settings;
        let standing = self.managed.standing(applies).await;
        let (command, command_error) = match settings.program() {
            _ if !self.is_managed() => (None, None),
            None => (None, Some(self.no_command())),
            Some(program) => match crate::commands::find(&program) {
                Ok(path) => (Some(path), None),
                Err(why) => (None, Some(why)),
            },
        };
        Status {
            available: self.is_managed(),
            reason: standing.reason,
            url: self.url(),
            settings,
            settings_error,
            config_file: self.managed.config_file().map(Path::to_owned),
            log: self.managed.supervisor.log_file().to_owned(),
            command,
            command_error,
            state: standing.state,
            applied: standing.applied,
            error: standing.error,
        }
    }

    fn no_command(&self) -> String {
        format!(
            "Nektar has no command to start Kokoro with. Set it in {}.",
            crate::config_only::place("command under [kokoro_server]", self.managed.config_file())
        )
    }

    /// Starts Kokoro as nektar starts: if the settings say to and give its command.
    pub async fn start_at_launch(&self) {
        self.managed.launch(self.start()).await;
    }

    /// Starts Kokoro again with the saved settings; starts it, if it doesn't run.
    pub async fn restart(&self) -> Result<(), StartError> {
        self.managed.restart(self.start()).await
    }

    /// Stops Kokoro, if nektar started it.
    pub async fn stop(&self) {
        self.managed.stop().await;
    }

    /// Asks Kokoro to stop, if nektar started it, without waiting: for when nektar can't.
    pub fn stop_now(&self) {
        self.managed.supervisor.stop_now();
    }

    async fn start(&self) -> Result<(), StartError> {
        let Some(target) = self.managed.to_start().await? else {
            return Ok(());
        };
        let settings = self.settings();
        let failed = |why: String| self.managed.failed(why);
        let (program, args) = settings
            .command_line(target.port)
            .ok_or_else(|| failed(self.no_command()))?;
        let program = crate::commands::find(&program).map_err(failed)?;
        let mut command = Command::new(program);
        let threads = settings.threads.to_string();
        // what PyTorch's and ONNX Runtime's thread pools read; a container passes them on with
        // `-e OMP_NUM_THREADS`
        command
            .args(args)
            .env("OMP_NUM_THREADS", &threads)
            .env("MKL_NUM_THREADS", &threads);
        let voices = Ready::Page {
            client: self.client.clone(),
            url: format!("http://127.0.0.1:{}/v1/audio/voices", target.port),
        };
        self.managed.run(command, voices, settings)
    }

    /// Where to ask Kokoro, once it answers: one started elsewhere at once, one nektar started
    /// once its voice list answers (up to two minutes after its start). Why not, when it won't.
    pub async fn ready(&self) -> Result<String, String> {
        match self.managed.mode() {
            Mode::External(url) => return Ok(url.clone()),
            Mode::Off(why) => {
                return Err(format!("Speech is off: {why}"));
            }
            Mode::Managed(_) => {}
        }
        // asked for only once it runs: a start may take another port
        let url = || self.url().unwrap_or_default();
        if self.answers() && !self.managed.is_starting() {
            return Ok(url());
        }
        let since = Instant::now();
        // the start at launch, or a restart, under way; and a stop, after which there is none
        let _ = timeout(START_TIMEOUT, self.managed.started()).await;
        self.managed.settled().await;
        loop {
            if self.answers() {
                return Ok(url());
            }
            if self.managed.supervisor.state().is_none() {
                return Err(self.trouble());
            }
            let left = START_TIMEOUT.saturating_sub(since.elapsed());
            if left.is_zero() {
                return Err("Kokoro didn't answer within two minutes of its start.".into());
            }
            self.managed.supervisor.wait_ready(left).await;
            // the wait ends at once for one being stopped, which may take a while to go
            if self.managed.supervisor.is_stopping() {
                sleep(POLL).await;
            }
        }
    }

    /// Whether the one nektar started answers, and isn't on its way out.
    fn answers(&self) -> bool {
        let supervisor = &self.managed.supervisor;
        supervisor.state() == Some(State::Running) && !supervisor.is_stopping()
    }

    /// Why speech can't be had now, without waiting: off, or a Kokoro nektar runs that has
    /// stopped or is being stopped. None while it runs, starts, or is started elsewhere.
    pub fn unavailable(&self) -> Option<String> {
        match self.managed.mode() {
            Mode::External(_) => None,
            Mode::Off(why) => Some(format!("Speech is off: {why}")),
            Mode::Managed(_) => {
                let runs = self.managed.supervisor.state().is_some()
                    && !self.managed.supervisor.is_stopping();
                (!runs && !self.managed.is_starting()).then(|| self.trouble())
            }
        }
    }

    /// Why the Kokoro nektar runs doesn't answer.
    fn trouble(&self) -> String {
        let unset = self.settings().command.is_none();
        if unset && self.managed.supervisor.failure().is_none() {
            return self.no_command();
        }
        self.managed.trouble("Settings → Speech")
    }
}

/// Whether nektar starts Kokoro as it starts itself.
fn starts_at_launch(settings: &KokoroSettings) -> bool {
    settings.start && settings.command.is_some()
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use super::*;

    #[test]
    fn one_started_elsewhere_wins() {
        let dir = tempfile::tempdir().unwrap();
        let config = dir.path().join("config.toml");
        std::fs::write(
            &config,
            "[kokoro_server]\nurl = \"http://127.0.0.1:8880/\"\n",
        )
        .unwrap();
        let log = dir.path().join("kokoro.log");
        let new = |enabled, external: Option<&str>| {
            KokoroServe::new(
                enabled,
                external.map(str::to_owned),
                Some(config.clone()),
                log.clone(),
            )
        };

        let configured = new(true, None);
        assert!(!configured.is_managed());
        assert_eq!(configured.url().as_deref(), Some("http://127.0.0.1:8880"));
        let given = new(true, Some("http://127.0.0.1:9"));
        assert_eq!(given.url().as_deref(), Some("http://127.0.0.1:9"));

        std::fs::remove_file(&config).unwrap();
        let managed = new(true, None);
        assert!(managed.is_managed());
        assert!(managed.url().unwrap().starts_with("http://127.0.0.1:"));
        let off = new(false, None);
        assert_eq!(off.url(), None);
    }

    /// A Kokoro whose command is `script`, run by a shell.
    fn kokoro(dir: &std::path::Path, script: &str) -> Arc<KokoroServe> {
        let config = dir.join("config.toml");
        // (the command has to say where it answers)
        let table = format!("[kokoro_server]\ncommand = \"\"\"sh -c '{script}' {{port}}\"\"\"\n");
        std::fs::write(&config, table).unwrap();
        Arc::new(KokoroServe::new(
            true,
            None,
            Some(config),
            dir.join("kokoro.log"),
        ))
    }

    /// How long a test waits for anything before it fails, as those in `tests/server` do
    /// (waiting.rs): far longer than the slowest machine takes.
    const PATIENCE: Duration = Duration::from_mins(2);

    async fn until(what: &str, done: impl Fn() -> bool) {
        let looks = async {
            while !done() {
                sleep(Duration::from_millis(10)).await;
            }
        };
        assert!(timeout(PATIENCE, looks).await.is_ok(), "never {what}");
    }

    #[tokio::test]
    async fn one_being_stopped_isn_t_one_being_started() {
        let dir = tempfile::tempdir().unwrap();
        // it goes only once it may, whatever signal it gets
        let (up, go) = (dir.path().join("up"), dir.path().join("go"));
        let kokoro = kokoro(
            dir.path(),
            &format!(
                "trap : TERM; touch {up}; \
                 while [ -e {up} ] && [ ! -e {go} ]; do sleep 0.02; done",
                up = up.display(),
                go = go.display()
            ),
        );
        // before its start at launch has begun, it is one that starts
        assert_eq!(kokoro.unavailable(), None);
        kokoro.start_at_launch().await;
        assert_eq!(kokoro.unavailable(), None);
        until("up", || up.exists()).await;

        let stopping = tokio::spawn({
            let kokoro = kokoro.clone();
            async move { kokoro.stop().await }
        });
        until("being stopped", || kokoro.managed.supervisor.is_stopping()).await;
        let why = "Kokoro isn't running. Start it in Settings → Speech.";
        assert_eq!(kokoro.unavailable().as_deref(), Some(why));
        // asked to start again meanwhile, it will
        let restarting = tokio::spawn({
            let kokoro = kokoro.clone();
            async move { kokoro.restart().await }
        });
        until("asked to start", || kokoro.managed.is_starting()).await;
        assert_eq!(kokoro.unavailable(), None);

        std::fs::write(&go, "").unwrap();
        stopping.await.unwrap();
        restarting.await.unwrap().unwrap();
        assert!(!kokoro.managed.is_starting());
        // the one started since goes at once, as it may
        until("gone", || kokoro.managed.supervisor.state().is_none()).await;
        assert!(kokoro.unavailable().is_some());
    }

    #[tokio::test]
    async fn whoever_wants_speech_at_once_waits_for_the_start_at_launch() {
        let dir = tempfile::tempdir().unwrap();
        let kokoro = kokoro(dir.path(), "exit 4");
        let mut asked = tokio::spawn({
            let kokoro = kokoro.clone();
            async move { kokoro.ready().await }
        });
        // it is asked before the start has begun, and waits rather than say none runs
        let early = timeout(Duration::from_millis(200), &mut asked).await;
        assert!(early.is_err(), "{early:?}");
        kokoro.start_at_launch().await;
        let said = timeout(PATIENCE, asked).await;
        let why = said.expect("the wait ends").unwrap().unwrap_err();
        assert_eq!(
            why,
            "Kokoro stopped (exit status: 4). Settings → Speech has more."
        );
    }

    #[tokio::test]
    async fn kokoro_is_ready_once_it_has_its_voices_not_once_its_port_answers() {
        use axum::http::StatusCode;

        let dir = tempfile::tempdir().unwrap();
        // the test answers on its port, as the command would
        let kokoro = kokoro(dir.path(), "exec sleep 30");
        kokoro.start_at_launch().await;
        let port = kokoro.url().unwrap().rsplit(':').next().unwrap().to_owned();
        let listener = tokio::net::TcpListener::bind(format!("127.0.0.1:{port}"))
            .await
            .unwrap();
        // (how often its voices were asked for, and whether it has them)
        let asked = Arc::new(tokio::sync::watch::Sender::new((0, false)));
        let voices = {
            let asked = asked.clone();
            axum::routing::get(async move || {
                asked.send_modify(|(times, _)| *times += 1);
                if asked.borrow().1 {
                    StatusCode::OK
                } else {
                    StatusCode::SERVICE_UNAVAILABLE
                }
            })
        };
        let app = axum::Router::new().route("/v1/audio/voices", voices);
        tokio::spawn(async move { axum::serve(listener, app).await });

        // asked twice: the port has answered by then, and the first answer been read
        let mut times = asked.subscribe();
        let twice = times.wait_for(|(times, _)| *times >= 2);
        let twice = timeout(PATIENCE, twice).await;
        drop(twice.expect("its voices are asked for until they come"));
        assert_eq!(kokoro.managed.supervisor.state(), Some(State::Starting));

        asked.send_modify(|(_, has)| *has = true);
        let ready = timeout(PATIENCE, kokoro.ready()).await;
        assert_eq!(ready.expect("the start ends"), Ok(kokoro.url().unwrap()));
        assert_eq!(kokoro.managed.supervisor.state(), Some(State::Running));
        kokoro.stop().await;
    }

    /// Answers as Kokoro's voice list, where it is asked for now.
    async fn has_voices(kokoro: &KokoroServe) -> fake_flm::Served {
        let port = kokoro.url().unwrap().rsplit(':').next().unwrap().to_owned();
        let app = axum::Router::new().route("/v1/audio/voices", axum::routing::get(|| async {}));
        fake_flm::serve(port.parse().unwrap(), app).await.unwrap()
    }

    #[tokio::test]
    async fn speech_asked_for_while_kokoro_is_restarted_goes_to_the_one_started_since() {
        let dir = tempfile::tempdir().unwrap();
        // the first goes only once it may, whatever signal it gets, or once the test has ended
        let (up, go) = (dir.path().join("up"), dir.path().join("go"));
        let kokoro = kokoro(
            dir.path(),
            &format!(
                "[ -e {up} ] && exec sleep 30; trap : TERM; touch {up}; \
                 while [ -e {up} ] && [ ! -e {go} ]; do sleep 0.02; done",
                up = up.display(),
                go = go.display()
            ),
        );
        kokoro.start_at_launch().await;
        let first = kokoro.url().unwrap();
        // (it stays, so the next Kokoro finds its port taken)
        let _voices = has_voices(&kokoro).await;
        until("up", || up.exists()).await;
        assert_eq!(kokoro.ready().await, Ok(first.clone()));

        let restarting = tokio::spawn({
            let kokoro = kokoro.clone();
            async move { kokoro.restart().await }
        });
        until("being stopped", || kokoro.managed.supervisor.is_stopping()).await;
        let asked = kokoro.ready();
        tokio::pin!(asked);
        assert!(
            futures_util::poll!(&mut asked).is_pending(),
            "it is on its way out"
        );
        std::fs::write(&go, "").unwrap();
        restarting.await.unwrap().unwrap();
        let next = kokoro.url().unwrap();
        assert_ne!(next, first);
        let _voices = has_voices(&kokoro).await;
        let ready = timeout(PATIENCE, asked).await;
        assert_eq!(ready.expect("the start ends"), Ok(next));
        kokoro.stop().await;
    }

    #[tokio::test]
    async fn speech_waits_for_no_start_when_there_is_none_at_launch() {
        let dir = tempfile::tempdir().unwrap();
        let kokoro = kokoro(dir.path(), "exit 4");
        // turned off between Nektar's start and Kokoro's
        let off = KokoroSettings {
            start: false,
            ..kokoro.settings()
        };
        kokoro.save(off).unwrap();
        kokoro.start_at_launch().await;
        let why = "Kokoro isn't running. Start it in Settings → Speech.";
        assert_eq!(kokoro.unavailable().as_deref(), Some(why));
        assert_eq!(kokoro.ready().await.unwrap_err(), why);
    }
}
