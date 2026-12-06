//! llama.cpp's `llama-server`, as a router, which nektar starts with its presets, on a free
//! loopback port, if the user's settings say so. Only the desktop app (or the server with
//! `--start-llama`) does this.
//!
//! A router started elsewhere (`--llama-url`, `NEKTAR_LLAMA_URL` or `[llama_server] url`) is
//! used as it is and left alone. A router reads its own options only when it starts, so nektar
//! starts the one it runs again after its settings change, once no reply is in flight. It reads
//! the models' presets again when asked (`/models?reload=1`). [`Supervisor`] runs the process.

use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime};

use serde_json::{Value, json};
use tokio::process::Command;
use tokio::time::{sleep, timeout};

use crate::App;
use crate::llama_models::LlamaModels;
use crate::llama_options::Options;
use crate::serve_settings::{self, LlamaSettings};
use crate::supervisor::{StartError, State, Supervisor, Target, answers, free_port};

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
    /// why the config file couldn't be read, at start
    settings_error: Option<String>,
    /// the models folder when the settings name none
    default_models_dir: PathBuf,
    supervisor: Supervisor<LlamaSettings>,
    /// one start, restart or stop at a time
    busy: tokio::sync::Mutex<()>,
    /// the options the command's `--help` listed, for the command and its modification time
    options: Mutex<Option<(PathBuf, SystemTime, Arc<Options>)>>,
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
            settings_error,
            default_models_dir,
            supervisor: Supervisor::new("llama-server", log_file),
            busy: tokio::sync::Mutex::new(()),
            options: Mutex::new(None),
        }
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
        self.settings.lock().unwrap().clone()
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
        let old = std::mem::replace(&mut *self.settings.lock().unwrap(), settings.clone());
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
    pub async fn status(&self) -> Value {
        let settings = self.settings();
        let mut status = json!({
            "available": self.is_managed(),
            "url": self.url(),
            "settings": settings,
            "settings_error": self.settings_error,
            "log": self.supervisor.log_file(),
            "models_dir": self.models_dir(),
            "default_models_dir": self.default_models_dir,
        });
        let target = match &self.mode {
            Mode::Managed(target) => target,
            Mode::External(_) => {
                status["state"] = json!("external");
                return status;
            }
            Mode::Off(why) => {
                status["reason"] = json!(why);
                return status;
            }
        };
        match find_command(settings.command()) {
            Ok(path) => status["command"] = json!(path),
            Err(why) => status["command_error"] = json!(why),
        }
        let applied = self.supervisor.with_started(|started| *started == settings);
        let error = self.supervisor.failure();
        let state = match self.supervisor.state() {
            Some(State::Running) => "running",
            Some(State::Starting) => "starting",
            None if answers(&target.addresses).await => "external",
            None if error.is_some() => "failed",
            None => "stopped",
        };
        status["state"] = json!(state);
        status["applied"] = json!(applied.unwrap_or(false));
        status["error"] = json!(if state == "failed" { error } else { None });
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
            eprintln!("nektar: {why}");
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
        let path = find_command(&command)?;
        let modified = path
            .metadata()
            .and_then(|m| m.modified())
            .map_err(|e| format!("Couldn't read {}: {e}", path.display()))?;
        if let Some((known, when, options)) = &*self.options.lock().unwrap()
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
        *self.options.lock().unwrap() = Some((path, modified, options.clone()));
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
        let program = find_command(settings.command()).map_err(failed)?;
        models.write_presets().map_err(failed)?;
        let mut command = Command::new(program);
        command.args(settings.args(target.port, models.presets()));
        self.supervisor
            .start(command, target.addresses.clone(), settings)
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
                return serve.restart(&app.llama_models).await;
            }
        }
        sleep(POLL).await;
    }
}

/// Where `command` is: the file it names, or the first in PATH.
fn find_command(command: &str) -> Result<PathBuf, String> {
    let runnable = |path: &Path| {
        path.metadata()
            .is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
    };
    if command.contains('/') {
        let path = PathBuf::from(command);
        return if runnable(&path) {
            Ok(path)
        } else {
            Err(format!("{command} isn't a program on this computer."))
        };
    }
    std::env::var_os("PATH")
        .iter()
        .flat_map(std::env::split_paths)
        .map(|dir| dir.join(command))
        .find(|path| runnable(path))
        .ok_or_else(|| {
            format!("{command} isn't installed, or isn't on PATH. Set the command's full path.")
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_command_is_found_on_path_or_where_it_says() {
        let sh = find_command("sh").unwrap();
        assert!(sh.is_absolute() && sh.ends_with("sh"), "{sh:?}");
        assert_eq!(find_command(sh.to_str().unwrap()).unwrap(), sh);
        assert!(
            find_command("no-such-llama-server")
                .unwrap_err()
                .contains("isn't on PATH")
        );
        let dir = tempfile::tempdir().unwrap();
        let plain = dir.path().join("llama-server");
        std::fs::write(&plain, "").unwrap();
        assert!(
            find_command(plain.to_str().unwrap())
                .unwrap_err()
                .contains("isn't a program")
        );
    }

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
