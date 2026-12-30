//! In place of `nektar_server` where the server doesn't run (anything but Linux): what the app
//! uses of it, with no server ever started. The app opens on another machine's (remote.rs).

use std::convert::Infallible;
use std::io;
use std::path::PathBuf;

/// The settings the app reads or sets.
#[expect(dead_code, reason = "no server reads them")]
pub struct Config {
    pub port: u16,
    pub config_file: Option<PathBuf>,
    pub start_flm: bool,
    pub start_llama: bool,
    pub start_kokoro: bool,
}

impl Config {
    pub fn from_env_with_default_port(_port: u16) -> Result<Self, String> {
        Err(crate::NO_SERVER.to_owned())
    }
}

/// A running server, which there never is.
pub struct Running(Infallible);

impl Running {
    pub fn url(&self) -> String {
        match self.0 {}
    }

    pub async fn shutdown(self) {
        match self.0 {}
    }
}

pub async fn start(_config: Config) -> io::Result<Running> {
    Err(io::Error::new(io::ErrorKind::Unsupported, crate::NO_SERVER))
}

pub mod telemetry {
    use std::path::Path;

    /// As the server's.
    pub const LOCAL: &str = "nektar::local";

    /// No logs or telemetry are kept: what stops the app, it says in a dialog.
    pub struct Telemetry;

    impl Telemetry {
        pub async fn shutdown(self) {}
    }

    pub fn init(_config_file: Option<&Path>) -> Telemetry {
        Telemetry
    }
}
