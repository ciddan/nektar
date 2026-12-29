//! `flm serve`, which nektar starts when it isn't running, if the user's settings say so. Only
//! the desktop app (or the server with `--start-flm`) does this.
//!
//! nektar stops only an `flm serve` it started itself: one the user started keeps running when
//! nektar quits, and nektar won't restart it. [`Managed`] starts and stops the one it does.

use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use serde::Serialize;
use ts_rs::TS;
use url::Url;

use crate::library::ModelLibrary;
use crate::managed::{Managed, Mode, Place, Table};
use crate::serve_settings::{self, ServeSettings};
use crate::supervisor::{Ready, ServeState, StartError, Target};

pub struct FlmServe {
    managed: Managed<ServeSettings, Started>,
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
        let mode = if enabled {
            target(flm_url).map_or_else(Mode::Off, |at| Mode::Managed(Arc::new(Place::Fixed(at))))
        } else {
            Mode::not_enabled("flm serve", "--start-flm")
        };
        let table = Table {
            read: serve_settings::read,
            write: serve_settings::write,
            at_launch: |settings: &ServeSettings| settings.start,
        };
        Self {
            managed: Managed::new("flm serve", table, config_file, log_file, |_| mode),
        }
    }

    pub fn settings(&self) -> ServeSettings {
        self.managed.settings()
    }

    /// Takes up the config file again ([`Managed::read_again`]).
    pub fn read_again(&self) {
        self.managed.read_again();
    }

    /// Saves new settings. They apply the next time nektar starts flm serve.
    pub fn save(&self, settings: ServeSettings) -> Result<(), String> {
        self.managed.save(settings).map(drop)
    }

    /// The context length the running flm serve was started with, when nektar started it with
    /// one.
    pub fn ctx_len(&self) -> Option<u32> {
        self.managed
            .supervisor
            .with_started(|started| started.settings.ctx_len)
            .flatten()
    }

    /// What the Settings page shows: whether nektar can start flm serve, whether it runs and
    /// who started it, and the settings.
    pub async fn status(&self) -> Status {
        let settings = self.settings();
        // read with the settings, before the wait for the port: the card is of one moment
        let settings_error = self.managed.settings_error();
        let standing = self
            .managed
            .standing(|started| started.settings == settings)
            .await;
        Status {
            available: self.managed.is_managed(),
            reason: standing.reason,
            settings,
            settings_error,
            log: self.managed.supervisor.log_file().to_owned(),
            state: standing.state,
            applied: standing.applied,
            error: standing.error,
            models: None,
        }
    }

    /// Starts flm serve as nektar starts: if the settings say to, and it isn't running.
    pub async fn start_at_launch(&self, library: &ModelLibrary) {
        self.managed.launch(self.start(library)).await;
    }

    /// Starts flm serve again with the saved settings, if nektar started it; starts it, if
    /// nothing runs.
    pub async fn restart(&self, library: &ModelLibrary) -> Result<(), StartError> {
        self.managed.restart(self.start(library)).await
    }

    /// Whether the flm serve nektar started holds a model in memory: one its settings load at
    /// start, or one asked for since. None when nektar didn't start the one that runs.
    pub fn holds_model(&self) -> Option<bool> {
        self.managed.supervisor.with_started(|started| {
            started.used || (started.settings.model.is_some() && !started.emptied)
        })
    }

    /// Waits, up to `limit`, for an flm serve nektar is starting to answer on its port
    /// ([`Managed::wait_ready`]).
    pub async fn wait_ready(&self, limit: Duration) {
        self.managed.wait_ready(limit).await;
    }

    /// Notes that a request for one of FLM's models is going to it.
    pub fn mark_used(&self) {
        self.managed
            .supervisor
            .with_started(|started| started.used = true);
    }

    /// Starts the flm serve nektar started again without a model, so it holds only FLM's small
    /// stand-in, and its model's memory is free. It loads a model again when one is asked for.
    pub async fn empty(&self, library: &ModelLibrary) -> Result<(), StartError> {
        self.managed
            .restart_running(self.start_as(library, true))
            .await
    }

    /// Stops flm serve, if nektar started it.
    pub async fn stop(&self) {
        self.managed.stop().await;
    }

    /// Asks flm serve to stop, if nektar started it, without waiting: for when nektar can't.
    pub fn stop_now(&self) {
        self.managed.supervisor.stop_now();
    }

    async fn start(&self, library: &ModelLibrary) -> Result<(), StartError> {
        self.start_as(library, false).await
    }

    /// Starts flm serve with the settings; `emptied`: without their model.
    async fn start_as(&self, library: &ModelLibrary, emptied: bool) -> Result<(), StartError> {
        let Some(target) = self.managed.to_start().await? else {
            return Ok(());
        };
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
        let ready = Ready::Port(target.addresses);
        self.managed.run(library.command(&args), ready, started)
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
