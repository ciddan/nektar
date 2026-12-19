//! Kokoro, the speech model's server, which nektar starts on a free loopback port if the user's
//! settings give its command line. Only the desktop app (or the server with `--start-kokoro`)
//! does this.
//!
//! Either of Kokoro's OpenAI-compatible servers will do, Kokoro-FastAPI or Kokoros, and in a
//! container or not: the command is the user's, in the config file alone, with `{port}` where
//! the port goes. One started elsewhere (`--kokoro-url`, `NEKTAR_KOKORO_URL` or
//! `[kokoro_server] url`) is used as it is and left alone. [`Supervisor`] runs the process.
//!
//! Something may answer on the port before Kokoro does (a container publishes its port at
//! once), so Kokoro is ready once its voice list answers, not merely its port.

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use parking_lot::Mutex;
use serde::Serialize;
use tokio::process::Command;
use tokio::time::sleep;
use ts_rs::TS;

use crate::serve_settings::{self, KokoroSettings};
use crate::supervisor::{ServeState, StartError, Supervisor, Target, answers, free_port};

/// How long a Kokoro nektar starts may take to answer: loading the model and its voices.
const START_TIMEOUT: Duration = Duration::from_secs(120);
/// How often a start checks whether Kokoro answers yet.
const POLL: Duration = Duration::from_millis(500);

/// How nektar reaches Kokoro.
enum Mode {
    /// nektar starts it, on this port
    Managed(Target),
    /// it was started elsewhere, at this address
    External(String),
    /// nektar has none: why
    Off(String),
}

pub struct KokoroServe {
    mode: Mode,
    /// nektar's config file; none: the settings last only while nektar runs
    config_file: Option<PathBuf>,
    settings: Mutex<KokoroSettings>,
    /// why the config file couldn't be read, when it was last
    settings_error: Mutex<Option<String>>,
    supervisor: Supervisor<KokoroSettings>,
    /// one start, restart or stop at a time
    busy: tokio::sync::Mutex<()>,
    /// the Kokoro nektar started has answered with its voices
    answered: AtomicBool,
    /// nektar is to start Kokoro as it starts, and hasn't yet
    launching: AtomicBool,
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
        let (settings, settings_error) = match &config_file {
            Some(path) => match serve_settings::read_kokoro(path) {
                Ok(settings) => (settings, None),
                Err(why) => (KokoroSettings::default(), Some(why)),
            },
            None => (KokoroSettings::default(), None),
        };
        let mode = match external.or_else(|| settings.url.clone()) {
            Some(url) => Mode::External(url.trim_end_matches('/').to_owned()),
            None if enabled => match free_port() {
                Ok(port) => Mode::Managed(Target::loopback(port)),
                Err(e) => Mode::Off(format!("Nektar found no free port for Kokoro: {e}")),
            },
            None => Mode::Off(
                "Nektar starts Kokoro only in the desktop app, or with --start-kokoro.".into(),
            ),
        };
        let launching =
            matches!(mode, Mode::Managed(_)) && settings.start && settings.command.is_some();
        Self {
            mode,
            config_file,
            launching: AtomicBool::new(launching),
            settings: Mutex::new(settings),
            settings_error: Mutex::new(settings_error),
            supervisor: Supervisor::new("Kokoro", log_file),
            busy: tokio::sync::Mutex::new(()),
            answered: AtomicBool::new(false),
            client: reqwest::Client::new(),
        }
    }

    /// Where nektar reaches Kokoro, when it has one.
    pub fn url(&self) -> Option<String> {
        match &self.mode {
            Mode::Managed(target) => Some(format!("http://127.0.0.1:{}", target.port)),
            Mode::External(url) => Some(url.clone()),
            Mode::Off(_) => None,
        }
    }

    /// nektar starts Kokoro, rather than using one started elsewhere.
    pub fn is_managed(&self) -> bool {
        matches!(self.mode, Mode::Managed(_))
    }

    pub fn settings(&self) -> KokoroSettings {
        self.settings.lock().clone()
    }

    /// Takes up the config file again, before a start the page asks for: the command is edited
    /// there. A file that can't be read leaves the settings as they are, and says why.
    pub fn read_again(&self) {
        let Some(path) = &self.config_file else {
            return;
        };
        match serve_settings::read_kokoro(path) {
            Ok(settings) => {
                *self.settings.lock() = settings;
                *self.settings_error.lock() = None;
            }
            Err(why) => *self.settings_error.lock() = Some(why),
        }
    }

    /// Saves new settings. Whether Kokoro has to start again to apply them.
    pub fn save(&self, settings: KokoroSettings) -> Result<bool, String> {
        if let Some(path) = &self.config_file {
            serve_settings::write_kokoro(path, &settings)?;
        }
        let old = std::mem::replace(&mut *self.settings.lock(), settings.clone());
        // the voice and the speech limits take effect at once
        let runs_as = |s: &KokoroSettings| (s.command.clone(), s.threads);
        Ok(runs_as(&old) != runs_as(&settings))
    }

    /// What the Settings page shows.
    pub async fn status(&self) -> Status {
        let settings = self.settings();
        let mut status = Status {
            available: self.is_managed(),
            reason: None,
            url: self.url(),
            settings: settings.clone(),
            settings_error: self.settings_error.lock().clone(),
            config_file: self.config_file.clone(),
            log: self.supervisor.log_file().to_owned(),
            command: None,
            command_error: None,
            state: None,
            applied: None,
            error: None,
        };
        let target = match &self.mode {
            Mode::Managed(target) => target,
            Mode::External(_) => {
                status.state = Some(ServeState::External);
                return status;
            }
            Mode::Off(why) => {
                status.reason = Some(why.clone());
                return status;
            }
        };
        match settings.program() {
            Some(program) => match crate::commands::find(&program) {
                Ok(path) => status.command = Some(path),
                Err(why) => status.command_error = Some(why),
            },
            None => status.command_error = Some(self.no_command()),
        }
        let applied = self.supervisor.with_started(|started| *started == settings);
        let error = self.supervisor.failure();
        let started = self.supervisor.state();
        let answers = started.is_none() && answers(&target.addresses).await;
        let mut state = ServeState::of(started, error.is_some(), answers);
        // its port answers before it does: it runs once its voice list answers, asked here too,
        // so Settings sees it run without waiting for something to be spoken
        if state == ServeState::Running && !self.answered.load(Ordering::Relaxed) {
            let url = self.url().unwrap_or_default();
            if self.voices_answer(&url).await {
                self.answered.store(true, Ordering::Relaxed);
            } else {
                state = ServeState::Starting;
            }
        }
        status.state = Some(state);
        status.applied = Some(applied.unwrap_or(false));
        status.error = Some(error.filter(|_| state == ServeState::Failed));
        status
    }

    fn no_command(&self) -> String {
        format!(
            "Nektar has no command to start Kokoro with. Set it in {}.",
            crate::config_only::place("command under [kokoro_server]", self.config_file.as_deref())
        )
    }

    /// Starts Kokoro as nektar starts: if the settings say to and give its command.
    pub async fn start_at_launch(&self) {
        let settings = self.settings();
        if !settings.start || settings.command.is_none() || !self.is_managed() {
            self.launching.store(false, Ordering::Relaxed);
            return;
        }
        let _busy = self.busy.lock().await;
        self.launching.store(false, Ordering::Relaxed);
        if let Err(StartError::Failed(why)) = self.start().await {
            tracing::warn!("{why}");
        }
    }

    /// Starts Kokoro again with the saved settings; starts it, if it doesn't run.
    pub async fn restart(&self) -> Result<(), StartError> {
        let _busy = self.busy.lock().await;
        self.supervisor.stop().await;
        self.start().await
    }

    /// Stops Kokoro, if nektar started it.
    pub async fn stop(&self) {
        let _busy = self.busy.lock().await;
        self.supervisor.stop().await;
    }

    /// Asks Kokoro to stop, if nektar started it, without waiting: for when nektar can't.
    pub fn stop_now(&self) {
        self.supervisor.stop_now();
    }

    async fn start(&self) -> Result<(), StartError> {
        let target = match &self.mode {
            Mode::Managed(target) => target,
            Mode::External(url) => {
                return Err(StartError::Unavailable(format!(
                    "Kokoro at {url} was started outside Nektar, so Nektar leaves it alone."
                )));
            }
            Mode::Off(why) => return Err(StartError::Unavailable(why.clone())),
        };
        if self.supervisor.state().is_some() {
            return Ok(());
        }
        if answers(&target.addresses).await {
            return Err(StartError::Running);
        }
        let settings = self.settings();
        let failed = |why: String| {
            self.supervisor.fail(why.clone());
            StartError::Failed(why)
        };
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
        self.answered.store(false, Ordering::Relaxed);
        self.supervisor
            .start(command, target.addresses.clone(), settings)
            .map_err(StartError::Failed)
    }

    /// Where to ask Kokoro, once it answers: one started elsewhere at once, one nektar started
    /// once its voice list answers (up to two minutes after its start). Why not, when it won't.
    pub async fn ready(&self) -> Result<String, String> {
        let url = match &self.mode {
            Mode::External(url) => return Ok(url.clone()),
            Mode::Off(why) => {
                return Err(format!("Speech is off: {why}"));
            }
            Mode::Managed(_) => self.url().unwrap_or_default(),
        };
        if self.answered.load(Ordering::Relaxed) && self.supervisor.state().is_some() {
            return Ok(url);
        }
        // the start at launch, or a restart, under way
        let since = Instant::now();
        while self.launching.load(Ordering::Relaxed) && since.elapsed() < START_TIMEOUT {
            sleep(Duration::from_millis(50)).await;
        }
        drop(self.busy.lock().await);
        loop {
            if self.supervisor.state().is_none() {
                return Err(self.trouble());
            }
            if self.voices_answer(&url).await {
                self.answered.store(true, Ordering::Relaxed);
                return Ok(url);
            }
            if since.elapsed() > START_TIMEOUT {
                return Err("Kokoro didn't answer within two minutes of its start.".into());
            }
            sleep(POLL).await;
        }
    }

    /// Why speech can't be had now, without waiting: off, or a Kokoro nektar runs that has
    /// stopped. None while it runs, starts, or is started elsewhere.
    pub fn unavailable(&self) -> Option<String> {
        match &self.mode {
            Mode::External(_) => None,
            Mode::Off(why) => Some(format!("Speech is off: {why}")),
            Mode::Managed(_) => {
                let starting =
                    self.launching.load(Ordering::Relaxed) || self.busy.try_lock().is_err();
                (!starting && self.supervisor.state().is_none()).then(|| self.trouble())
            }
        }
    }

    async fn voices_answer(&self, url: &str) -> bool {
        let asked = self
            .client
            .get(format!("{url}/v1/audio/voices"))
            .timeout(Duration::from_secs(2))
            .send()
            .await;
        asked.is_ok_and(|response| response.status().is_success())
    }

    /// Why the Kokoro nektar runs doesn't answer.
    fn trouble(&self) -> String {
        let settings = "Settings → Speech";
        match self.supervisor.failure() {
            Some(failure) => {
                let first = failure.lines().next().unwrap_or_default().to_owned();
                format!("{first} {settings} has more.")
            }
            None if self.settings().command.is_none() => self.no_command(),
            None => format!("Kokoro isn't running. Start it in {settings}."),
        }
    }
}

#[cfg(test)]
mod tests {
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
}
