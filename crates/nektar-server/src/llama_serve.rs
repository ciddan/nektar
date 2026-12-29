//! llama.cpp's `llama-server`, as a router, which nektar starts with its presets, on a free
//! loopback port, if the user's settings say so. Only the desktop app (or the server with
//! `--start-llama`) does this.
//!
//! A router started elsewhere (`--llama-url`, `NEKTAR_LLAMA_URL` or `[llama_server] url`) is
//! used as it is and left alone. A router reads its own options only when it starts, so nektar
//! starts the one it runs again after its settings change, once no reply is in flight. It reads
//! the models' presets again when asked (`/models?reload=1`). [`Supervisor`] runs the process.

use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime};

use parking_lot::Mutex;
use serde::Serialize;
use tokio::process::Command;
use tokio::time::{sleep, timeout};
use ts_rs::TS;

use crate::App;
use crate::llama_models::LlamaModels;
use crate::llama_options::Options;
use crate::serve_settings::{self, LlamaSettings};
use crate::supervisor::{Ready, ServeState, StartError, Supervisor, Target, answers, free_port};

/// How long a router nektar is starting may take to answer.
const START_TIMEOUT: Duration = Duration::from_secs(30);
/// How long a restart waits for the replies in flight before it goes ahead anyway.
const BUSY_LIMIT: Duration = Duration::from_secs(300);
/// How often a restart checks on the replies in flight.
const POLL: Duration = Duration::from_millis(250);
/// How long `llama-server --help` may take.
const HELP_TIMEOUT: Duration = Duration::from_secs(10);

/// How nektar reaches llama-server.
enum Mode {
    /// nektar starts it, on this port
    Managed(Target),
    /// it was started elsewhere, at this address
    External(String),
    /// nektar has none: why
    Off(String),
}

pub struct LlamaServe {
    mode: Mode,
    /// nektar's config file; none: the settings last only while nektar runs
    config_file: Option<PathBuf>,
    settings: Mutex<LlamaSettings>,
    /// why the config file couldn't be read, when it was last
    settings_error: Mutex<Option<String>>,
    /// the models folder when the settings name none
    default_models_dir: PathBuf,
    supervisor: Supervisor<LlamaSettings>,
    /// one start, restart or stop at a time
    busy: tokio::sync::Mutex<()>,
    /// the options the command's `--help` listed, for the command and its modification time
    options: Mutex<Option<(PathBuf, SystemTime, Arc<Options>)>>,
    /// where the router keeps a model's prompt cache while ComfyUI has the GPU
    /// (`--slot-save-path`, see [`crate::runner`])
    slot_dir: PathBuf,
}

/// llama-server as nektar sees it, for Settings. Only the desktop app, or the server with
/// `--start-llama`, starts it.
#[derive(Serialize, TS)]
#[ts(rename = "LlamaServeStatus")]
pub struct Status {
    /// nektar runs llama-server
    pub available: bool,
    /// why it doesn't, when it doesn't and none was started elsewhere
    #[serde(skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub reason: Option<String>,
    /// where nektar reaches it
    pub url: Option<String>,
    pub settings: LlamaSettings,
    /// why the config file couldn't be read
    pub settings_error: Option<String>,
    /// the config file, which alone sets the command and the arguments that could start
    /// programs or reach for files
    pub config_file: Option<PathBuf>,
    /// where the output of a llama-server nektar starts goes
    pub log: PathBuf,
    pub models_dir: PathBuf,
    pub default_models_dir: PathBuf,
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

impl LlamaServe {
    /// `enabled`: nektar may start llama-server. `external`: a router started elsewhere, which
    /// wins over the settings' and over starting one.
    pub fn new(
        enabled: bool,
        external: Option<String>,
        config_file: Option<PathBuf>,
        log_file: PathBuf,
        default_models_dir: PathBuf,
        slot_dir: PathBuf,
    ) -> Self {
        let (settings, settings_error) = match &config_file {
            Some(path) => match serve_settings::read_llama(path) {
                Ok(settings) => (settings, None),
                Err(why) => (LlamaSettings::default(), Some(why)),
            },
            None => (LlamaSettings::default(), None),
        };
        let mode = match external.or_else(|| settings.url.clone()) {
            Some(url) => Mode::External(url),
            None if enabled => match free_port() {
                Ok(port) => Mode::Managed(Target::loopback(port)),
                Err(e) => Mode::Off(format!("Nektar found no free port for llama-server: {e}")),
            },
            None => Mode::Off(
                "Nektar starts llama-server only in the desktop app, or with --start-llama.".into(),
            ),
        };
        Self {
            mode,
            config_file,
            settings: Mutex::new(settings),
            settings_error: Mutex::new(settings_error),
            default_models_dir,
            supervisor: Supervisor::new("llama-server", log_file),
            busy: tokio::sync::Mutex::new(()),
            options: Mutex::new(None),
            slot_dir,
        }
    }

    /// The folder the router nektar runs keeps slots in, when it runs one.
    pub fn slot_dir(&self) -> Option<PathBuf> {
        self.is_managed().then(|| self.slot_dir.clone())
    }

    /// The router's log, when nektar runs it.
    pub fn log_file(&self) -> Option<PathBuf> {
        self.is_managed()
            .then(|| self.supervisor.log_file().to_owned())
    }

    /// Where nektar reaches llama-server, when it has one.
    pub fn url(&self) -> Option<String> {
        match &self.mode {
            Mode::Managed(target) => Some(format!("http://127.0.0.1:{}", target.port)),
            Mode::External(url) => Some(url.clone()),
            Mode::Off(_) => None,
        }
    }

    /// nektar starts llama-server, rather than using one started elsewhere.
    pub fn is_managed(&self) -> bool {
        matches!(self.mode, Mode::Managed(_))
    }

    pub fn settings(&self) -> LlamaSettings {
        self.settings.lock().clone()
    }

    /// Takes up the config file again, before a start the page asks for: what only the file may
    /// set (the command, and the arguments that could run or write something) is edited
    /// there, and this is how it's applied without quitting nektar. A file that can't be read
    /// leaves the settings as they are, and says why.
    pub fn read_again(&self) {
        let Some(path) = &self.config_file else {
            return;
        };
        match serve_settings::read_llama(path) {
            Ok(settings) => {
                *self.settings.lock() = settings;
                *self.settings_error.lock() = None;
            }
            Err(why) => *self.settings_error.lock() = Some(why),
        }
    }

    /// Where nektar keeps its llama.cpp models: the settings' folder, else the default.
    pub fn models_dir(&self) -> PathBuf {
        self.settings()
            .models_dir
            .map_or_else(|| self.default_models_dir.clone(), PathBuf::from)
    }

    /// Saves new settings. Whether the router has to start again to apply them.
    pub fn save(&self, settings: LlamaSettings) -> Result<bool, String> {
        if let Some(path) = &self.config_file {
            serve_settings::write_llama(path, &settings)?;
        }
        let old = std::mem::replace(&mut *self.settings.lock(), settings.clone());
        // whether to start it with nektar, and the address of one started elsewhere, which is
        // read at start, change nothing now
        let runs_as = |s: &LlamaSettings| {
            (
                s.command.clone(),
                s.models_dir.clone(),
                s.idle_minutes,
                s.extra_args.clone(),
            )
        };
        Ok(runs_as(&old) != runs_as(&settings))
    }

    /// What the Settings page shows: whether nektar runs llama-server, whether it runs, the
    /// command it runs, and the settings.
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
            models_dir: self.models_dir(),
            default_models_dir: self.default_models_dir.clone(),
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
        match crate::commands::find(settings.command()) {
            Ok(path) => status.command = Some(path),
            Err(why) => status.command_error = Some(why),
        }
        let applied = self.supervisor.with_started(|started| *started == settings);
        let error = self.supervisor.failure();
        let started = self.supervisor.state();
        let answers = started.is_none() && answers(&target.addresses).await;
        let state = ServeState::of(started, error.is_some(), answers);
        status.state = Some(state);
        status.applied = Some(applied.unwrap_or(false));
        status.error = Some(error.filter(|_| state == ServeState::Failed));
        status
    }

    /// Why the router nektar runs doesn't answer, for the Models page: None when it should.
    pub fn trouble(&self) -> Option<String> {
        if !self.is_managed() {
            return None;
        }
        let settings = "Settings → llama.cpp";
        match (self.supervisor.state(), self.supervisor.failure()) {
            (Some(_), _) => None,
            (None, Some(failure)) => {
                let first = failure.lines().next().unwrap_or_default().to_owned();
                Some(format!("{first} {settings} has more."))
            }
            (None, None) => Some(format!(
                "llama-server isn't running. Start it in {settings}."
            )),
        }
    }

    /// Starts llama-server as nektar starts: if the settings say to.
    pub async fn start_at_launch(&self, models: &LlamaModels) {
        if !self.settings().start || !self.is_managed() {
            return;
        }
        let _busy = self.busy.lock().await;
        if let Err(StartError::Failed(why)) = self.start(models).await {
            tracing::warn!("{why}");
        }
    }

    /// Starts llama-server again with the saved settings and presets; starts it, if it doesn't
    /// run. [`reload`] waits for the replies in flight first.
    pub async fn restart(&self, models: &LlamaModels) -> Result<(), StartError> {
        let _busy = self.busy.lock().await;
        self.supervisor.stop().await;
        self.start(models).await
    }

    /// Waits for a router nektar is starting, or starting again, to answer.
    pub async fn wait_ready(&self) {
        let waiting = async {
            // a restart under way
            drop(self.busy.lock().await);
            self.supervisor.wait_ready(START_TIMEOUT).await;
        };
        let _ = timeout(START_TIMEOUT, waiting).await;
    }

    /// Stops llama-server, if nektar started it.
    pub async fn stop(&self) {
        let _busy = self.busy.lock().await;
        self.supervisor.stop().await;
    }

    /// Asks llama-server to stop, if nektar started it, without waiting: for when nektar can't.
    pub fn stop_now(&self) {
        self.supervisor.stop_now();
    }

    /// The options the settings' llama-server knows, as its `--help` lists them; read again
    /// when the command or its file changes.
    pub async fn options(&self) -> Result<Arc<Options>, String> {
        let command = self.settings().command().to_owned();
        let path = crate::commands::find(&command)?;
        let modified = path
            .metadata()
            .and_then(|m| m.modified())
            .map_err(|e| format!("Couldn't read {}: {e}", path.display()))?;
        if let Some((known, when, options)) = &*self.options.lock()
            && *known == path
            && *when == modified
        {
            return Ok(options.clone());
        }
        let help = Command::new(&path)
            .arg("--help")
            .kill_on_drop(true)
            .output();
        let output = timeout(HELP_TIMEOUT, help)
            .await
            .map_err(|_| format!("{command} --help didn't finish."))?
            .map_err(|e| format!("Couldn't run {command} --help: {e}"))?;
        let options = Options::from_help(&String::from_utf8_lossy(&output.stdout));
        if options.is_empty() {
            return Err(format!("{command} --help listed no options."));
        }
        let options = Arc::new(options);
        *self.options.lock() = Some((path, modified, options.clone()));
        Ok(options)
    }

    async fn start(&self, models: &LlamaModels) -> Result<(), StartError> {
        let target = match &self.mode {
            Mode::Managed(target) => target,
            Mode::External(url) => {
                return Err(StartError::Unavailable(format!(
                    "llama-server at {url} was started outside Nektar, so Nektar leaves it alone."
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
        let program = crate::commands::find(settings.command()).map_err(failed)?;
        models
            .write_presets()
            .map_err(|why| failed(why.to_string()))?;
        let mut command = Command::new(program);
        command.args(settings.args(target.port, models.presets()));
        // a folder for the prompt cache across a hand-over, when it can keep one there and the
        // extra arguments don't name their own
        let keeps_slots = self
            .options()
            .await
            .is_ok_and(|options| options.knows("--slot-save-path"));
        if keeps_slots
            && !settings.extra_args.contains("--slot-save-path")
            && std::fs::create_dir_all(&self.slot_dir).is_ok()
        {
            command.arg("--slot-save-path").arg(&self.slot_dir);
        }
        self.supervisor
            .start(command, Ready::Port(target.addresses.clone()), settings)
            .map_err(StartError::Failed)
    }
}

/// Starts the router nektar runs again, so it reads the presets and settings anew, once no
/// reply is in flight (or after five minutes of them). `even_stopped`: start it if it doesn't
/// run, whatever the settings say; else only if they say to start it with nektar.
pub async fn reload(app: &App, even_stopped: bool) -> Result<(), StartError> {
    let serve = &app.llama_serve;
    if !serve.is_managed()
        || !(even_stopped || serve.settings().start || serve.supervisor.state().is_some())
    {
        return Ok(());
    }
    let since = Instant::now();
    loop {
        let waited_enough = since.elapsed() > BUSY_LIMIT;
        if app.removal.in_flight() == 0 || waited_enough {
            // and no request starts on a runner meanwhile
            let _switches = app.runners.hold().await;
            if app.removal.in_flight() == 0 || waited_enough {
                // its settings may have changed what a kept prompt cache fits
                app.runners.forget_slot(None);
                return serve.restart(&app.llama_models).await;
            }
        }
        sleep(POLL).await;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_router_started_elsewhere_wins() {
        let dir = tempfile::tempdir().unwrap();
        let config = dir.path().join("config.toml");
        std::fs::write(
            &config,
            "[llama_server]\nurl = \"http://127.0.0.1:18080\"\n",
        )
        .unwrap();
        let log = dir.path().join("llama-server.log");
        let models = dir.path().join("models");
        let new = |enabled, external: Option<&str>| {
            LlamaServe::new(
                enabled,
                external.map(str::to_owned),
                Some(config.clone()),
                log.clone(),
                models.clone(),
                dir.path().join("slots"),
            )
        };

        let configured = new(true, None);
        assert!(!configured.is_managed());
        assert_eq!(configured.url().as_deref(), Some("http://127.0.0.1:18080"));
        let given = new(true, Some("http://127.0.0.1:9"));
        assert_eq!(given.url().as_deref(), Some("http://127.0.0.1:9"));

        std::fs::remove_file(&config).unwrap();
        let managed = new(true, None);
        assert!(managed.is_managed());
        assert!(managed.url().unwrap().starts_with("http://127.0.0.1:"));
        assert_eq!(managed.models_dir(), models);
        let off = new(false, None);
        assert_eq!(off.url(), None);
    }
}
