//! nektar's server: serves the chat page and passes its API calls on to FastFlowLM's
//! `flm serve`, so the page and the API share one origin.
//!
//! Besides passing requests through, it fills the gaps FLM 1.0.14 leaves for the page: request
//! fields in FLM's names, `/v1/models` narrowed to installed models, and `/health` and
//! `/profile`, which FLM doesn't have.
//!
//! It listens on loopback only. Adapted from colibri's `ui/server.py`
//! (<https://github.com/JustVugg/colibri>, Apache-2.0), by way of nektar's Python server.

mod catalog;
mod chat;
mod flm;
mod guards;
mod json;
mod library;
mod page;
mod routes;
mod system;
mod upstream;

use std::io;
use std::net::{Ipv4Addr, SocketAddr};
use std::path::PathBuf;
use std::sync::Arc;

use tokio::net::TcpListener;
use tokio::task::JoinHandle;

pub use catalog::{BUILTIN_MODEL_LIST, default_model_lists, default_models_dirs};

pub struct Config {
    /// 0 takes a free port
    pub port: u16,
    /// FLM's address, `http://127.0.0.1:52625` by default
    pub flm_url: String,
    /// FLM catalogs (`model_list.json`); a later one overrides an earlier one
    pub model_lists: Vec<PathBuf>,
    /// where FLM keeps model folders
    pub models_dirs: Vec<PathBuf>,
    /// the `flm` command
    pub flm_bin: String,
    /// the context size `flm serve` was started with; 0: the model's catalog default
    pub ctx: u64,
    /// list every catalog model, not only installed ones
    pub all_models: bool,
    /// FLM's API key, added to the page's requests; empty: none
    pub api_key: String,
    /// the built page
    pub static_dir: PathBuf,
}

/// What the routes share.
pub struct App {
    config: Config,
    upstream: upstream::Upstream,
    catalog: catalog::Catalog,
    library: library::ModelLibrary,
    activity: flm::Activity,
    flm_usage: system::FlmUsage,
    /// the page's session cookie, which stands for FLM's API key
    session_token: String,
}

/// A server answering in the background.
pub struct Running {
    pub addr: SocketAddr,
    task: JoinHandle<io::Result<()>>,
}

impl Running {
    pub fn url(&self) -> String {
        format!("http://{}", self.addr)
    }

    /// Serves until the server fails.
    pub async fn wait(&mut self) -> io::Result<()> {
        (&mut self.task).await.map_err(io::Error::other)?
    }
}

impl Drop for Running {
    fn drop(&mut self) {
        self.task.abort();
    }
}

/// Binds the port on loopback and starts answering.
pub async fn start(config: Config) -> io::Result<Running> {
    let upstream = upstream::Upstream::new(&config.flm_url).map_err(io::Error::other)?;
    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, config.port)).await?;
    let addr = listener.local_addr()?;
    let app = Arc::new(App {
        upstream,
        catalog: catalog::Catalog::new(config.model_lists.clone(), config.models_dirs.clone()),
        library: library::ModelLibrary::new(config.flm_bin.clone()),
        activity: flm::Activity::default(),
        flm_usage: system::FlmUsage::default(),
        session_token: new_session_token(),
        config,
    });
    let service = routes::router(app).into_make_service_with_connect_info::<SocketAddr>();
    let task = tokio::spawn(async move { axum::serve(listener, service).await });
    Ok(Running { addr, task })
}

fn new_session_token() -> String {
    let bytes: [u8; 32] = rand::random();
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}
