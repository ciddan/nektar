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
mod models;
mod page;
mod pull_progress;
mod pulls;
mod removal;
mod responses;
mod routes;
mod system;
mod upstream;
mod web;

use std::io;
use std::net::{Ipv4Addr, SocketAddr};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use tokio::net::TcpListener;
use tokio::task::JoinHandle;

pub use catalog::{BUILTIN_MODEL_LIST, FlmPaths, default_model_lists, default_models_dirs};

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
    /// the catalog and model root the `flm` command uses
    pub flm_paths: FlmPaths,
    /// the context size `flm serve` was started with; 0: the model's catalog default
    pub ctx: u64,
    /// list every catalog model, not only installed ones
    pub all_models: bool,
    /// FLM's API key, added to the page's requests; empty: none
    pub api_key: String,
    /// the built page
    pub static_dir: PathBuf,
    /// a SearXNG instance for web search; empty: DuckDuckGo
    pub searx: String,
}

/// What the routes share.
pub struct App {
    config: Config,
    upstream: upstream::Upstream,
    catalog: catalog::Catalog,
    library: library::ModelLibrary,
    activity: flm::Activity,
    web: web::WebSearch,
    removal: removal::Removal,
    pulls: pulls::Pulls,
    /// the port this server answers on
    port: u16,
    flm_usage: system::FlmUsage,
    /// the page's session cookie, which stands for FLM's API key
    session_token: String,
}

/// A server answering in the background. Dropped, it stops, and so does a download.
pub struct Running {
    pub addr: SocketAddr,
    app: Arc<App>,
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

    /// Stops a download, and waits a moment for it to end.
    pub async fn shutdown(self) {
        self.app.pulls.close();
        self.app.pulls.wait_idle(Duration::from_secs(5)).await;
    }
}

impl Drop for Running {
    fn drop(&mut self) {
        self.app.pulls.close();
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
        library: library::ModelLibrary::new(config.flm_bin.clone(), config.flm_paths.clone()),
        activity: flm::Activity::default(),
        web: web::WebSearch::new(config.searx.clone()),
        removal: removal::Removal::default(),
        pulls: pulls::Pulls::default(),
        flm_usage: system::FlmUsage::default(),
        session_token: new_session_token(),
        port: addr.port(),
        config,
    });
    let service = routes::router(app.clone()).into_make_service_with_connect_info::<SocketAddr>();
    let task = tokio::spawn(async move { axum::serve(listener, service).await });
    Ok(Running { addr, app, task })
}

fn new_session_token() -> String {
    random_hex(64)
}

/// `digits` random hex digits, for ids and tokens.
fn random_hex(digits: usize) -> String {
    (0..digits)
        .map(|_| char::from_digit(u32::from(rand::random::<u8>() & 15), 16).expect("a hex digit"))
        .collect()
}
