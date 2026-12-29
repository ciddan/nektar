//! `flm serve`, which nektar starts when it isn't running, if the user's settings say so. Only
//! the desktop app (or the server with `--start-flm`) does this.
//!
//! nektar stops only an `flm serve` it started itself: one the user started keeps running when
//! nektar quits, and nektar won't restart it. [`Supervisor`] runs the process.

use std::path::PathBuf;
use std::time::Duration;

use parking_lot::Mutex;
use serde::Serialize;
use ts_rs::TS;
use url::Url;

use crate::library::ModelLibrary;
use crate::serve_settings::{self, ServeSettings};
use crate::supervisor::{Ready, ServeState, StartError, Supervisor, Target, answers};

pub struct FlmServe {
    /// where flm serve answers, when nektar may start it there; why not, when not
    target: Result<Target, String>,
    /// nektar's config file; none: the settings last only while nektar runs
    config_file: Option<PathBuf>,
    settings: Mutex<ServeSettings>,
    /// why the config file couldn't be read, when it was last
    settings_error: Mutex<Option<String>>,
    supervisor: Supervisor<Started>,
    /// one start, restart or stop at a time
    busy: tokio::sync::Mutex<()>,
}

/// What the flm serve nektar started stands for.
struct Started {
    settings: ServeSettings,
    /// started without the settings' model, to free its memory for llama.cpp
    emptied: bool,
    /// a request for one of its models went to it since it started
    used: bool,
}

/// flm serve as nektar sees it, for Settings. Only the desktop app, or the server with
/// `--start-flm`, starts it.
#[derive(Serialize, TS)]
#[ts(rename = "ServeStatus")]
pub struct Status {
    /// nektar can start flm serve
    pub available: bool,
    /// why it can't, when it can't
    #[serde(skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub reason: Option<String>,
    pub settings: ServeSettings,
    /// why the config file couldn't be read
    pub settings_error: Option<String>,
    /// where the output of an flm serve nektar starts goes
    pub log: PathBuf,
    /// where it stands, when nektar can start it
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
    /// the installed models, to load one at start
    #[serde(skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub models: Option<Vec<String>>,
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
            settings: Mutex::new(settings),
            settings_error: Mutex::new(settings_error),
            supervisor: Supervisor::new("flm serve", log_file),
            busy: tokio::sync::Mutex::new(()),
        }
    }

    pub fn settings(&self) -> ServeSettings {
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
        match serve_settings::read(path) {
            Ok(settings) => {
                *self.settings.lock() = settings;
                *self.settings_error.lock() = None;
            }
            Err(why) => *self.settings_error.lock() = Some(why),
        }
    }

    /// Saves new settings. They apply the next time nektar starts flm serve.
    pub fn save(&self, settings: ServeSettings) -> Result<(), String> {
        if let Some(path) = &self.config_file {
            serve_settings::write(path, &settings)?;
        }
        *self.settings.lock() = settings;
        Ok(())
    }

    /// The context length the running flm serve was started with, when nektar started it with
    /// one.
    pub fn ctx_len(&self) -> Option<u32> {
        self.supervisor
            .with_started(|started| started.settings.ctx_len)
            .flatten()
    }

    /// What the Settings page shows: whether nektar can start flm serve, whether it runs and
    /// who started it, and the settings.
    pub async fn status(&self) -> Status {
        let settings = self.settings();
        let mut status = Status {
            available: self.target.is_ok(),
            reason: None,
            settings: settings.clone(),
            settings_error: self.settings_error.lock().clone(),
            log: self.supervisor.log_file().to_owned(),
            state: None,
            applied: None,
            error: None,
            models: None,
        };
        let target = match &self.target {
            Ok(target) => target,
            Err(why) => {
                status.reason = Some(why.clone());
                return status;
            }
        };
        let applied = self
            .supervisor
            .with_started(|started| started.settings == settings);
        let error = self.supervisor.failure();
        let started = self.supervisor.state();
        let answers = started.is_none() && answers(&target.addresses).await;
        let state = ServeState::of(started, error.is_some(), answers);
        status.state = Some(state);
        status.applied = Some(applied.unwrap_or(false));
        status.error = Some(error.filter(|_| state == ServeState::Failed));
        status
    }

    /// Starts flm serve as nektar starts: if the settings say to, and it isn't running.
    pub async fn start_at_launch(&self, library: &ModelLibrary) {
        if !self.settings().start || self.target.is_err() {
            return;
        }
        let _busy = self.busy.lock().await;
        if let Err(StartError::Failed(why)) = self.start(library).await {
            tracing::warn!("{why}");
        }
    }

    /// Starts flm serve again with the saved settings, if nektar started it; starts it, if
    /// nothing runs.
    pub async fn restart(&self, library: &ModelLibrary) -> Result<(), StartError> {
        let _busy = self.busy.lock().await;
        self.supervisor.stop().await;
        self.start(library).await
    }

    /// Whether the flm serve nektar started holds a model in memory: one its settings load at
    /// start, or one asked for since. None when nektar didn't start the one that runs.
    pub fn holds_model(&self) -> Option<bool> {
        self.supervisor.with_started(|started| {
            started.used || (started.settings.model.is_some() && !started.emptied)
        })
    }

    /// Waits, up to `limit`, for an flm serve nektar is starting to answer on its port.
    pub async fn wait_ready(&self, limit: Duration) {
        self.supervisor.wait_ready(limit).await;
    }

    /// Notes that a request for one of FLM's models is going to it.
    pub fn mark_used(&self) {
        self.supervisor.with_started(|started| started.used = true);
    }

    /// Starts the flm serve nektar started again without a model, so it holds only FLM's small
    /// stand-in, and its model's memory is free. It loads a model again when one is asked for.
    pub async fn empty(&self, library: &ModelLibrary) -> Result<(), StartError> {
        let _busy = self.busy.lock().await;
        if self.supervisor.state().is_none() {
            return Ok(());
        }
        self.supervisor.stop().await;
        self.start_as(library, true).await
    }

    /// Stops flm serve, if nektar started it.
    pub async fn stop(&self) {
        let _busy = self.busy.lock().await;
        self.supervisor.stop().await;
    }

    /// Asks flm serve to stop, if nektar started it, without waiting: for when nektar can't.
    pub fn stop_now(&self) {
        self.supervisor.stop_now();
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
        if self.supervisor.state().is_some() {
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
        let args = started_with.args(target.port);
        let args: Vec<&str> = args.iter().map(String::as_str).collect();
        let started = Started {
            settings,
            emptied,
            used: false,
        };
        self.supervisor
            .start(
                library.command(&args),
                Ready::Port(target.addresses.clone()),
                started,
            )
            .map_err(StartError::Failed)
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
}
