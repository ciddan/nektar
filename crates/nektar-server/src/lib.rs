//! nektar's server: serves the chat page and passes its API calls on to the model runners,
//! FastFlowLM's `flm serve` and llama.cpp's `llama-server`, so the page and the API share one
//! origin.
//!
//! Besides passing requests through, it fills the gaps FLM 1.0.14 leaves for the page: request
//! fields in FLM's names, `/v1/models` narrowed to installed models, and `/health` and
//! `/profile`, which FLM doesn't have.
//!
//! It listens on loopback only. Adapted from colibri's `ui/server.py`
//! (<https://github.com/JustVugg/colibri>, Apache-2.0), by way of nektar's Python server.

mod answers;
mod app_pictures;
mod apps;
mod catalog;
mod chat;
mod chat_bin;
mod chat_folders;
mod child;
mod comfy;
mod commands;
mod config_only;
mod disk_use;
mod downloads;
mod ecosystems;
mod fetch;
pub(crate) mod fetch_cache;
mod fetch_proxy;
mod flm;
mod flm_serve;
mod fs_util;
mod gguf;
mod gpu;
mod guards;
mod hf;
mod http;
mod json;
mod kokoro_serve;
mod launch;
mod library;
mod llama;
mod llama_models;
mod llama_options;
mod llama_serve;
mod load_log;
mod managed;
mod manifests;
mod memory_routes;
mod model_facts;
mod models;
mod net;
mod num;
mod nvml;
mod packages;
mod page;
mod page_cache;
mod page_limits;
#[cfg(test)]
mod page_types;
mod paths;
mod podman;
#[cfg(test)]
mod podman_calls;
mod preview;
mod prompt_parts;
mod pull_progress;
mod pulls;
pub(crate) mod reasoning;
mod remote;
mod removal;
mod repos;
mod responses;
mod routes;
mod runner;
mod runpod;
mod sampling;
mod sandbox;
mod scratch;
mod serve_settings;
#[cfg(test)]
mod service_errors;
mod speech;
mod store;
mod store_images;
mod store_routes;
mod supervisor;
mod system;
pub mod telemetry;
mod training;
mod turns;
mod upstream;
mod web;
mod workflow_fill;
mod xrt;
mod zip;

use std::io;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};
use std::num::NonZeroU64;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use tokio::net::TcpListener;
use tokio::task::JoinHandle;

pub use catalog::{BUILTIN_MODEL_LIST, FlmPaths, default_model_lists, default_models_dirs};
pub use fetch::Registries;
#[doc(hidden)]
pub use supervisor::PORTS;
pub use web::MapServices;

#[derive(Clone)]
pub struct Config {
    /// 0 takes a free port
    pub port: u16,
    /// the address served on: loopback by default. Another lets other machines call the routes
    /// any program may (`/v1/`, `/health`, ...), under a name `allowed_hosts` lists; the page's own
    /// routes still answer only callers on this machine. `0.0.0.0` takes loopback too.
    pub listen: IpAddr,
    /// FLM's address, `http://127.0.0.1:52625` by default
    pub flm_url: String,
    /// llama.cpp's `llama-server` started elsewhere, a router or a plain server; none: the one
    /// nektar starts, or the one the config file names, or FLM only
    pub llama_url: Option<String>,
    /// Kokoro, the speech model's server, started elsewhere; none: the one nektar starts, if
    /// any
    pub kokoro_url: Option<String>,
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
    /// serve the page from this directory instead of the default assets
    pub static_dir: Option<PathBuf>,
    /// a SearXNG instance for web search; empty: DuckDuckGo
    pub searx: String,
    /// DuckDuckGo's result pages, tried in turn: its own, unless the tests name a stand-in
    pub duckduckgo: Vec<String>,
    /// start `flm serve` when it isn't running, as the settings say (the desktop app does)
    pub start_flm: bool,
    /// start llama.cpp's `llama-server`, as the settings say (the desktop app does)
    pub start_llama: bool,
    /// start Kokoro, as the settings say (the desktop app does)
    pub start_kokoro: bool,
    /// nektar's config file, with the settings flm serve starts with; none: the settings last
    /// only while nektar runs
    pub config_file: Option<PathBuf>,
    /// where the output of an flm serve nektar starts goes
    pub flm_log: PathBuf,
    /// where the output of a llama-server nektar starts goes
    pub llama_log: PathBuf,
    /// where the output of a Kokoro nektar starts goes
    pub kokoro_log: PathBuf,
    /// nektar's registry of llama.cpp's models, a folder per model, when the settings name no
    /// other
    pub llama_store: PathBuf,
    /// the router's presets, written from the registry
    pub llama_presets: PathBuf,
    /// where Linux lists the GPUs, `/sys/class/drm`, for `/health`'s GPU numbers
    pub drm_dir: PathBuf,
    /// NVIDIA's NVML library, `libnvidia-ml.so.1`, read before `drm_dir`; none: not read
    pub nvml: Option<String>,
    /// names besides this machine's own that nektar answers to, lower case: a reverse proxy's,
    /// such as `nektar.example.dev`, which forwards to it from this machine
    pub allowed_hosts: Vec<String>,
    /// Hugging Face, where llama.cpp's models are downloaded from, or a stand-in
    pub hf_url: String,
    /// a Hugging Face access token, for gated and private repositories
    pub hf_token: Option<String>,
    /// an OpenAI-compatible API elsewhere, in place of the one the config file names
    pub remote_url: Option<String>,
    /// its key, in place of the one beside the config file
    pub remote_key: Option<String>,
    /// RunPod's API, which rents GPUs, or a stand-in
    pub runpod_url: String,
    /// how often a pod rented there is looked at: short in the tests
    pub runpod_every: Duration,
    /// Nektar's data: the page's database and its pictures, and llama.cpp's models unless
    /// `llama_store` names another folder
    pub data_dir: PathBuf,
    /// the podman command, which runs the sandbox; none: not installed
    pub podman: Option<PathBuf>,
    /// a CA certificate those clones trust in place of the system's, when they are from a git
    /// host of the user's own (Settings): a server's own there, or the tests'
    pub git_ca: Option<PathBuf>,
    /// the registries packages are installed from: the public ones, or the tests' stand-ins
    pub registries: fetch::Registries,
    /// a CA certificate the package managers trust besides the public ones: a mirror's, or the
    /// tests' stand-in registry's
    pub registry_ca: Option<PathBuf>,
    /// list the skills that come with Nektar (store/builtin_skills.rs)
    pub builtin_skills: bool,
    /// names the pages the model opens and the files it downloads may be at, past the check
    /// that keeps them to public addresses, each at an address of its own: the tests' stand-in
    /// web servers. Nothing else sets it.
    pub web_resolve: Vec<(String, std::net::SocketAddr)>,
    /// the geocoders and Wikipedia, which the map tool asks: the public ones, unless the tests
    /// name their stand-ins
    pub map_services: MapServices,
    /// how long a turn waits before each more try at a model call that failed for now
    /// (turns/again.rs): short in the tests
    pub retry_waits: Vec<Duration>,
}

/// FLM's address when nothing names another.
pub const DEFAULT_FLM_URL: &str = "http://127.0.0.1:52625";
/// The port when nothing names another.
pub const DEFAULT_PORT: u16 = 8790;
/// The address served on when nothing names another: this machine only.
pub const DEFAULT_LISTEN: IpAddr = IpAddr::V4(Ipv4Addr::LOCALHOST);

impl Config {
    /// The configuration the environment gives, with the defaults for the rest:
    ///
    /// - `NEKTAR_PORT` (8790), `NEKTAR_BACKEND` (FLM's address), `NEKTAR_API_KEY`
    /// - `NEKTAR_LISTEN`, the address to serve on (127.0.0.1): `0.0.0.0` for every interface
    /// - `NEKTAR_LLAMA_URL`, llama.cpp's `llama-server` (none)
    /// - `NEKTAR_KOKORO_URL`, Kokoro's server, for speech (none); the log of one nektar starts
    ///   goes to `$XDG_STATE_HOME/nektar/kokoro.log`
    /// - `NEKTAR_FLM_BIN` (`flm`), `FLM_CONFIG_PATH` and `FLM_MODEL_PATH`, as FLM reads them
    /// - `NEKTAR_DATA`, Nektar's data folder: the page's database, its pictures, and llama.cpp's
    ///   models. The installed app's is `$XDG_DATA_HOME/nektar`; a debug build's is `.dev-data` in
    ///   the checkout it was built from, so developing never touches the installed app's chats.
    ///   A debug build still shares the installed app's llama.cpp models, which are large to
    ///   download twice.
    /// - `NEKTAR_SEARX` (none: DuckDuckGo), `NEKTAR_STATIC` (optional page directory override)
    /// - `NEKTAR_DUCKDUCKGO`, DuckDuckGo's result pages, comma separated, for the tests
    /// - `NEKTAR_CONFIG`, the config file (`$XDG_CONFIG_HOME/nektar/config.toml`); the logs of
    ///   flm serve and llama-server go to `$XDG_STATE_HOME/nektar/flm-serve.log` and
    ///   `llama-server.log`
    /// - `NEKTAR_LLAMA_MODELS`, the registry of llama.cpp's models when the config file names no
    ///   other (`models` in the data folder); the router's presets are written to
    ///   `$XDG_STATE_HOME/nektar/llama-models.ini`
    /// - `NEKTAR_ALLOW_HOSTS`, names besides this machine's own that nektar answers to, comma
    ///   separated, for a reverse proxy on this machine (none)
    /// - `NEKTAR_DRM_DIR`, where the GPUs are listed (`/sys/class/drm`), for the tests
    /// - `NEKTAR_HF_URL`, Hugging Face's address (`https://huggingface.co`), for the tests, and
    ///   `HF_TOKEN`, an access token for gated and private repositories
    /// - `NEKTAR_REMOTE_URL` and `NEKTAR_REMOTE_KEY`, an OpenAI-compatible API elsewhere and its
    ///   key, in place of those the config file and Settings name
    /// - `NEKTAR_RUNPOD_URL`, RunPod's API (`https://api.runpod.io/v2`), for the tests
    /// - `NEKTAR_RUNPOD_EVERY_MS`, how often a rented pod is looked at (every 10 seconds), for
    ///   the tests
    /// - `NEKTAR_PODMAN`, the podman command the sandbox runs in (`podman` on PATH; empty: none)
    /// - `NEKTAR_GIT_CA`, a CA certificate the clones from the user's own git hosts trust (none);
    ///   Settings' "Repository a clone may be" sets how large a clone may be, and "Packages a chat
    ///   may have" and "Download cache" how much installed packages may take
    /// - `NEKTAR_NPM_REGISTRY`, `NEKTAR_JSR_URL`, `NEKTAR_JSR_NPM_REGISTRY` and
    ///   `NEKTAR_PYPI_INDEX`, the registries those packages come from, for the tests (npm's,
    ///   JSR's, JSR's for npm and PyPI's), and `NEKTAR_REGISTRY_CA`,
    ///   a CA certificate their package managers trust (none)
    /// - `NEKTAR_BUILTIN_SKILLS`, `0` to list none of the skills that come with Nektar, as the
    ///   tests do (they're listed)
    ///
    /// An unset or empty variable takes the default; a port that isn't a number is an error.
    pub fn from_env() -> Result<Self, String> {
        Self::from_env_with_default_port(DEFAULT_PORT)
    }

    /// Reads the same environment with a caller-specific default port.
    pub fn from_env_with_default_port(default_port: u16) -> Result<Self, String> {
        let var = |name: &str| std::env::var(name).ok().filter(|v| !v.trim().is_empty());
        let port = parsed(
            var("NEKTAR_PORT"),
            default_port,
            "NEKTAR_PORT is not a port",
        )?;
        let listen = parsed(
            var("NEKTAR_LISTEN"),
            DEFAULT_LISTEN,
            "NEKTAR_LISTEN is not an IP address",
        )?;
        let public = fetch::Registries::default();
        let registries = fetch::Registries {
            npm: var("NEKTAR_NPM_REGISTRY").unwrap_or(public.npm),
            jsr: var("NEKTAR_JSR_URL").unwrap_or(public.jsr),
            jsr_npm: var("NEKTAR_JSR_NPM_REGISTRY").unwrap_or(public.jsr_npm),
            pypi: var("NEKTAR_PYPI_INDEX").unwrap_or(public.pypi),
        };
        let flm_paths = FlmPaths::from_env();
        let model_lists = default_model_lists(&flm_paths);
        let models_dirs = default_models_dirs(&model_lists, &flm_paths);
        let dev_data = cfg!(debug_assertions).then(dev_data_dir);
        let installed_data = xdg_dir("XDG_DATA_HOME", ".local/share").map(|dir| dir.join("nektar"));
        let DataFolders {
            data_dir,
            models_dir,
        } = data_folders(
            var("NEKTAR_DATA").map(PathBuf::from),
            dev_data,
            installed_data,
        )
        .ok_or("Set NEKTAR_DATA, XDG_DATA_HOME or HOME to locate Nektar's data.")?;
        let state_dir = xdg_dir("XDG_STATE_HOME", ".local/state")
            .unwrap_or_else(std::env::temp_dir)
            .join("nektar");
        Ok(Self {
            port,
            listen,
            flm_url: var("NEKTAR_BACKEND").unwrap_or_else(|| DEFAULT_FLM_URL.to_owned()),
            llama_url: var("NEKTAR_LLAMA_URL"),
            kokoro_url: var("NEKTAR_KOKORO_URL"),
            model_lists,
            models_dirs,
            flm_bin: var("NEKTAR_FLM_BIN").unwrap_or_else(|| "flm".to_owned()),
            flm_paths,
            ctx: 0,
            all_models: false,
            api_key: var("NEKTAR_API_KEY").unwrap_or_default(),
            static_dir: var("NEKTAR_STATIC").map(PathBuf::from),
            searx: var("NEKTAR_SEARX").unwrap_or_default(),
            duckduckgo: var("NEKTAR_DUCKDUCKGO").map_or_else(
                || web::DUCKDUCKGO_PAGES.map(str::to_owned).to_vec(),
                |pages| pages.split(',').map(|p| p.trim().to_owned()).collect(),
            ),
            start_flm: false,
            start_llama: false,
            start_kokoro: false,
            config_file: var("NEKTAR_CONFIG").map(PathBuf::from).or_else(|| {
                xdg_dir("XDG_CONFIG_HOME", ".config").map(|dir| dir.join("nektar/config.toml"))
            }),
            flm_log: state_dir.join("flm-serve.log"),
            llama_log: state_dir.join("llama-server.log"),
            kokoro_log: state_dir.join("kokoro.log"),
            llama_store: var("NEKTAR_LLAMA_MODELS").map_or(models_dir, PathBuf::from),
            llama_presets: state_dir.join("llama-models.ini"),
            drm_dir: var("NEKTAR_DRM_DIR").map_or_else(|| "/sys/class/drm".into(), PathBuf::from),
            allowed_hosts: var("NEKTAR_ALLOW_HOSTS")
                .map(|names| allowed_hosts(names.split(',')))
                .unwrap_or_default(),
            // empty: don't read NVIDIA's GPUs
            nvml: match std::env::var("NEKTAR_NVML") {
                Ok(name) if name.is_empty() => None,
                Ok(name) => Some(name),
                Err(_) => Some(system::NVML.to_owned()),
            },
            hf_url: var("NEKTAR_HF_URL").unwrap_or_else(|| hf::HUGGING_FACE.to_owned()),
            hf_token: var("HF_TOKEN"),
            remote_url: var("NEKTAR_REMOTE_URL"),
            remote_key: var("NEKTAR_REMOTE_KEY"),
            runpod_url: var("NEKTAR_RUNPOD_URL").unwrap_or_else(|| runpod::RUNPOD.to_owned()),
            runpod_every: runpod_every(var("NEKTAR_RUNPOD_EVERY_MS"))?,
            data_dir,
            // empty: none
            podman: match std::env::var("NEKTAR_PODMAN") {
                Ok(path) if path.trim().is_empty() => None,
                Ok(path) => Some(PathBuf::from(path)),
                Err(_) => on_path("podman"),
            },
            git_ca: var("NEKTAR_GIT_CA").map(PathBuf::from),
            registries,
            registry_ca: var("NEKTAR_REGISTRY_CA").map(PathBuf::from),
            builtin_skills: var("NEKTAR_BUILTIN_SKILLS").is_none_or(|on| on.trim() != "0"),
            web_resolve: Vec::new(),
            map_services: MapServices::default(),
            retry_waits: turns::again::WAITS.to_vec(),
        })
    }
}

/// Host names as nektar compares them: trimmed, lower case, without a port or a trailing dot,
/// and without the empty ones.
pub fn allowed_hosts<'a>(names: impl IntoIterator<Item = &'a str>) -> Vec<String> {
    names
        .into_iter()
        .map(|name| guards::host_name(name).trim_end_matches('.').to_owned())
        .filter(|name| !name.is_empty())
        .collect()
}

impl Config {
    /// The GPU models run on, as now.
    pub fn gpu(&self) -> Option<system::Gpu> {
        system::gpu(&self.drm_dir, self.nvml.as_deref())
    }

    /// Puts Nektar's data in `dir`, as NEKTAR_DATA does: llama.cpp's models go with it unless
    /// NEKTAR_LLAMA_MODELS names their folder.
    pub fn set_data_dir(&mut self, dir: PathBuf) {
        let named_models = std::env::var("NEKTAR_LLAMA_MODELS").is_ok_and(|v| !v.trim().is_empty());
        if !named_models {
            self.llama_store = dir.join("models");
        }
        self.data_dir = dir;
    }
}

#[derive(Debug, PartialEq)]
struct DataFolders {
    data_dir: PathBuf,
    /// llama.cpp's models, unless NEKTAR_LLAMA_MODELS names their folder
    models_dir: PathBuf,
}

/// Where Nektar keeps its data: the folder NEKTAR_DATA `named`, with its models; else a debug
/// build's `dev` folder, which shares the installed app's models; else the `installed` app's.
fn data_folders(
    named: Option<PathBuf>,
    dev: Option<PathBuf>,
    installed: Option<PathBuf>,
) -> Option<DataFolders> {
    let own = |dir: PathBuf| DataFolders {
        models_dir: dir.join("models"),
        data_dir: dir,
    };
    match (named, dev, installed) {
        (Some(dir), _, _) => Some(own(dir)),
        (None, Some(dev), Some(installed)) => Some(DataFolders {
            data_dir: dev,
            models_dir: installed.join("models"),
        }),
        (None, dev, installed) => dev.or(installed).map(own),
    }
}

/// A debug build's data folder: `.dev-data` in the checkout it was built from.
fn dev_data_dir() -> PathBuf {
    // this crate is crates/nektar-server in the checkout
    let checkout = Path::new(env!("CARGO_MANIFEST_DIR")).ancestors().nth(2);
    checkout
        .expect("the crate is in a checkout")
        .join(".dev-data")
}

/// The command `name` in a folder of PATH.
fn on_path(name: &str) -> Option<PathBuf> {
    let folders = std::env::var_os("PATH")?;
    std::env::split_paths(&folders)
        .map(|folder| folder.join(name))
        .find(|path| path.is_file())
}

/// How often a rented pod is looked at, from the milliseconds the environment gives: never 0,
/// which would ask RunPod without a pause.
fn runpod_every(ms: Option<String>) -> Result<Duration, String> {
    if ms.is_none() {
        return Ok(runpod::EVERY);
    }
    let refusal = "NEKTAR_RUNPOD_EVERY_MS is not a whole number of milliseconds, 1 or more";
    parsed(ms, NonZeroU64::MIN, refusal).map(|ms| Duration::from_millis(ms.get()))
}

/// An environment variable's value read as a `T`, or `default` when it's unset; `refusal` says
/// what's wrong with one that doesn't read.
fn parsed<T: std::str::FromStr>(
    value: Option<String>,
    default: T,
    refusal: &str,
) -> Result<T, String> {
    value.map_or(Ok(default), |value| {
        value
            .trim()
            .parse()
            .map_err(|_| format!("{refusal}: {value:?}"))
    })
}

/// An XDG base directory: the variable's, else HOME's `default`.
fn xdg_dir(variable: &str, default: &str) -> Option<PathBuf> {
    let set = std::env::var_os(variable).map(PathBuf::from);
    // the spec says to ignore a relative path
    set.filter(|dir| dir.is_absolute())
        .or_else(|| std::env::var_os("HOME").map(|home| PathBuf::from(home).join(default)))
}

/// What the routes share.
pub struct App {
    config: Config,
    /// FLM's flm serve
    upstream: Arc<upstream::Upstream>,
    /// which runner has a model, and llama.cpp's server
    runners: runner::Runners,
    /// the GPU, as llama.cpp's replies share it with ComfyUI
    gpu: gpu::Gpu,
    /// ComfyUI, which runs the workflows skills carry
    comfy: comfy::Comfy,
    catalog: catalog::Catalog,
    library: library::ModelLibrary,
    activity: flm::Activity,
    web: web::WebSearch,
    /// each model's sampling settings
    sampling: sampling::ModelSampling,
    removal: removal::Removal,
    /// the slot of the model downloads, FLM's and Hugging Face's
    downloads: downloads::Downloads,
    /// where llama.cpp's models are downloaded from
    hf: hf::Hub,
    flm_serve: flm_serve::FlmServe,
    llama_serve: llama_serve::LlamaServe,
    /// Kokoro, which speaks
    kokoro_serve: kokoro_serve::KokoroServe,
    /// the texts being spoken, one piece at a time
    speech: speech::Speech,
    /// llama.cpp's models, as nektar registered them
    llama_models: llama_models::LlamaModels,
    /// the reasoning levels found of llama.cpp's models
    llama_caps: reasoning::LlamaCaps,
    /// the port this server answers on
    port: u16,
    flm_usage: system::FlmUsage,
    /// the page's session cookie, which stands for FLM's API key
    session_token: String,
    store: store::Store,
    turns: turns::Turns,
    /// pictures ComfyUI makes in the background, for a turn that is over
    jobs: turns::jobs::Jobs,
    /// the notes of trainings that came into chats
    arrived: turns::notes::Arrived,
    /// workflows other apps run (see [`apps`])
    app_runs: apps::Runs,
    /// pictures other apps give those workflows
    app_pictures: app_pictures::AppPictures,
    /// where the chat's model runs code
    sandbox: Arc<sandbox::Sandbox>,
    /// the git repositories cloned for that code, each conversation's
    repos: repos::Repos,
    /// the packages installed for that code, each conversation's
    packages: packages::Packages,
    /// the pods rented from RunPod to train on
    pods: runpod::watch::Pods,
    /// the code's own working files (`/work/scratch`), each conversation's
    scratch: scratch::Scratch,
    /// when Nominatim was last asked where a place is, to ask it at most once a second
    geocoded: tokio::sync::Mutex<Option<std::time::Instant>>,
    /// the time, as the bin reads it
    clock: chat_bin::Clock,
    /// the data folder's sizes as last measured, for Settings' "Disk use"
    disk_use: disk_use::Measured,
}

impl App {
    /// The runner that has `model` (see [`runner::Runners::runner_for`]), once a llama-server
    /// nektar is starting answers.
    async fn runner_for(&self, model: Option<&str>) -> runner::Runner {
        self.llama_serve.wait_ready().await;
        self.runners.runner_for(model).await
    }

    /// The stores that keep a folder for each chat: what is done with all of a chat's, as it is
    /// forked or deleted for good, goes through here.
    fn chat_stores(&self) -> [&dyn chat_folders::ChatStore; 3] {
        [&self.repos, &self.packages, &self.scratch]
    }

    /// ComfyUI's address, as the settings have it: where skills' workflows run.
    fn comfy_address(&self) -> Option<String> {
        self.llama_serve.settings().comfyui
    }

    /// The preview method ComfyUI's jobs ask for, as the settings have it; none to leave it to
    /// ComfyUI's own.
    fn comfy_previews(&self) -> Option<String> {
        self.llama_serve
            .settings()
            .comfyui_preview_method()
            .map(str::to_owned)
    }

    /// ComfyUI shares the GPU side by side with the chat model, as the settings have it: it
    /// makes pictures while the chat goes on (see [`turns::jobs`]).
    fn comfy_side_by_side(&self) -> bool {
        let settings = self.llama_serve.settings();
        settings.comfyui.is_some() && !settings.hand_over
    }

    /// ComfyUI's address, when llama.cpp's models hand the GPU over to it and back, as the
    /// settings say; none when they share it side by side.
    fn hands_over_to(&self) -> Option<String> {
        let settings = self.llama_serve.settings();
        settings.comfyui.filter(|_| settings.hand_over)
    }

    /// A reply's share of the GPU, for one from llama.cpp that hands it over, once ComfyUI has no
    /// work (see [`gpu`]). When the reply's model has to load, ComfyUI frees its models first.
    async fn share_gpu(
        &self,
        runner: runner::Runner,
        model: Option<&str>,
    ) -> Option<gpu::GpuShare> {
        if runner != runner::Runner::Llama {
            return None;
        }
        let comfy = self.hands_over_to()?;
        // waits for ComfyUI's work, if it has the GPU, and has it free its models for a load
        let span = tracing::info_span!("take back the GPU");
        let taken = async {
            let share = self.gpu.share(&self.comfy, &comfy).await;
            if self.runners.will_load(runner, model).await {
                self.comfy.free(&comfy).await;
            }
            share
        };
        Some(tracing::Instrument::instrument(taken, span).await)
    }

    /// Whether ComfyUI has the GPU now, so a reply from llama.cpp would wait for it.
    async fn comfy_has_gpu(&self, runner: runner::Runner) -> bool {
        match self.hands_over_to() {
            Some(comfy) if runner == runner::Runner::Llama => self.comfy.is_busy(&comfy).await,
            _ => false,
        }
    }

    /// Makes room for `model` on `runner` (see [`runner::Runners::prepare`]), its share of the
    /// GPU first, to hold while the reply streams. Answers how long the load took, in seconds,
    /// and the share.
    async fn prepare(
        &self,
        runner: runner::Runner,
        model: Option<&str>,
    ) -> Result<(f64, Option<gpu::GpuShare>), String> {
        let share = self.share_gpu(runner, model).await;
        let load_s = self.runners.prepare(self, runner, model).await?;
        Ok((load_s, share))
    }

    /// Where a request for one of `runner`'s models goes.
    fn upstream_for(&self, runner: runner::Runner) -> Arc<upstream::Upstream> {
        let other = match runner {
            runner::Runner::Flm => None,
            runner::Runner::Llama => self.runners.llama_upstream(),
            runner::Runner::Remote => self.runners.remote().map(|r| r.upstream.clone()),
        };
        other.unwrap_or_else(|| self.upstream.clone())
    }
}

/// A server answering in the background. Dropped, it stops, and so does a download.
pub struct Running {
    pub addr: SocketAddr,
    app: Arc<App>,
    task: JoinHandle<io::Result<()>>,
    /// tends the pods rented from RunPod, those of the run before too
    pods: JoinHandle<()>,
}

impl Running {
    /// Where this machine reaches it: on loopback when it serves every interface.
    pub fn url(&self) -> String {
        let ip = match self.addr.ip() {
            IpAddr::V4(ip) if ip.is_unspecified() => IpAddr::V4(Ipv4Addr::LOCALHOST),
            IpAddr::V6(ip) if ip.is_unspecified() => IpAddr::V6(Ipv6Addr::LOCALHOST),
            ip => ip,
        };
        format!("http://{}", SocketAddr::new(ip, self.addr.port()))
    }

    /// Moves the bin's clock on by `time`, as if it had passed: for tests, which don't wait days
    /// for a chat to leave the bin.
    #[doc(hidden)]
    pub fn pass_time(&self, time: Duration) {
        self.app.clock.pass(time);
    }

    /// Whether no turn runs, nor one that has ended is still at its last work, such as naming its
    /// conversation: for tests, which can't see that from outside.
    #[doc(hidden)]
    pub fn is_idle(&self) -> bool {
        self.app.turns.idle()
    }

    /// Has whatever the server writes to its store wait, as long as what this answers is kept: for
    /// tests of what comes meanwhile. Nothing gives up for it, however long that is.
    #[doc(hidden)]
    pub fn hold_writes(&self) -> store::WritesHeld<'_> {
        self.app.store.hold_writes()
    }

    /// Serves until the server fails.
    pub async fn wait(&mut self) -> io::Result<()> {
        (&mut self.task).await.map_err(io::Error::other)?
    }

    /// Stops a download, and flm serve and llama-server if nektar started them, and waits a
    /// moment for them to end.
    pub async fn shutdown(self) {
        self.app.downloads.close();
        tokio::join!(
            self.app.downloads.wait_idle(Duration::from_secs(5)),
            self.app.flm_serve.stop(),
            self.app.llama_serve.stop(),
            self.app.kokoro_serve.stop(),
            // the answers going on end here: their containers go with them
            self.app.sandbox.shut_down(),
        );
    }
}

impl Drop for Running {
    fn drop(&mut self) {
        self.app.downloads.close();
        self.app.flm_serve.stop_now();
        self.app.llama_serve.stop_now();
        self.app.kokoro_serve.stop_now();
        self.pods.abort();
        self.task.abort();
    }
}

/// Binds the port on loopback and starts answering; starts flm serve and llama-server, if it
/// should.
#[expect(
    clippy::too_many_lines,
    reason = "the app's parts made one after another, in the order they depend on each other"
)]
pub async fn start(config: Config) -> io::Result<Running> {
    let upstream = upstream::Upstream::new(&config.flm_url, "flm serve")
        .map(Arc::new)
        .map_err(io::Error::other)?;
    let llama_serve = llama_serve::LlamaServe::new(
        config.start_llama,
        config.llama_url.clone(),
        config.config_file.clone(),
        config.llama_log.clone(),
        config.llama_store.clone(),
        config.data_dir.join("llama-slots"),
    );
    let remote = remote::Remote::from_config(&config).unwrap_or_else(|why| {
        tracing::warn!("no remote API: {why}");
        None
    });
    let runners = runner::Runners::new(
        llama_serve.upstream().map_err(io::Error::other)?,
        remote,
        llama_serve.slot_dir(),
        llama_serve.log_file(),
    );
    let listener = TcpListener::bind((config.listen, config.port)).await?;
    let addr = listener.local_addr()?;
    let data_dir = config.data_dir.clone();
    let builtin_skills = config.builtin_skills;
    let (store, search_choices, sampling) = tokio::task::spawn_blocking(move || {
        let store = store::Store::open(&data_dir)
            .map_err(|error| {
                io::Error::other(format!(
                    "opening Nektar data in {}: {error}",
                    data_dir.display()
                ))
            })?
            .with_builtin_skills(builtin_skills);
        let search_choices = store.search_choices().unwrap_or_else(|error| {
            tracing::warn!("could not read the web search settings: {error}");
            store::SearchChoices::default()
        });
        let sampling = store.sampling().unwrap_or_else(|error| {
            tracing::warn!("could not read the models' sampling settings: {error}");
            sampling::ByModel::default()
        });
        Ok::<_, io::Error>((store, search_choices, sampling))
    })
    .await
    .map_err(io::Error::other)??;
    let web = web::WebSearch::new(
        config.searx.clone(),
        config.duckduckgo.clone(),
        &config.web_resolve,
    );
    web.set_choices(search_choices);
    let app = Arc::new(App {
        upstream,
        runners,
        catalog: catalog::Catalog::new(config.model_lists.clone(), config.models_dirs.clone()),
        library: library::ModelLibrary::new(config.flm_bin.clone(), config.flm_paths.clone()),
        activity: flm::Activity::default(),
        web,
        sampling: sampling::ModelSampling::new(sampling),
        gpu: gpu::Gpu::default(),
        comfy: comfy::Comfy::default(),
        removal: removal::Removal::default(),
        downloads: downloads::Downloads::default(),
        hf: hf::Hub::new(&config.hf_url, config.hf_token.clone()),
        flm_serve: flm_serve::FlmServe::new(
            config.start_flm,
            &config.flm_url,
            config.config_file.clone(),
            config.flm_log.clone(),
        ),
        llama_models: llama_models::LlamaModels::new(
            llama_serve.models_dir(),
            config.llama_presets.clone(),
        ),
        llama_caps: reasoning::LlamaCaps::new(&config.data_dir),
        llama_serve,
        kokoro_serve: kokoro_serve::KokoroServe::new(
            config.start_kokoro,
            config.kokoro_url.clone(),
            config.config_file.clone(),
            config.kokoro_log.clone(),
        ),
        speech: speech::Speech::default(),
        flm_usage: system::FlmUsage::default(),
        session_token: new_session_token(),
        store,
        turns: turns::Turns::default(),
        jobs: turns::jobs::Jobs::default(),
        arrived: turns::notes::Arrived::default(),
        app_runs: apps::Runs::default(),
        app_pictures: app_pictures::AppPictures::new(config.data_dir.join("app-pictures")),
        sandbox: Arc::new(sandbox::Sandbox::new(
            config.podman.clone(),
            config.data_dir.join("sandbox"),
        )),
        repos: repos::Repos::new(config.data_dir.join("repos"), config.git_ca.clone()),
        packages: packages(&config),
        pods: runpod::watch::Pods::default(),
        scratch: scratch::Scratch::new(config.data_dir.join("scratch")),
        geocoded: tokio::sync::Mutex::new(None),
        clock: chat_bin::Clock::default(),
        disk_use: disk_use::Measured::default(),
        port: addr.port(),
        config,
    });
    let service = routes::router(app.clone()).into_make_service_with_connect_info::<SocketAddr>();
    let task = tokio::spawn(async move { axum::serve(listener, service).await });
    start_at_launch(&app);
    // the presets, for a router started by hand to read
    if app.runners.llama().is_some()
        && !app.llama_serve.is_managed()
        && !app.llama_models.presets_current()
        && let Err(why) = app.llama_models.write_presets()
    {
        tracing::warn!("{why}");
    }
    let pods = runpod::watch::watch(&app);
    Ok(Running {
        addr,
        app,
        task,
        pods,
    })
}

/// Where packages for the sandbox's code are kept, and how they are installed: with the
/// sandbox's label, so the containers a server left are removed with its own.
fn packages(config: &Config) -> packages::Packages {
    let fetcher = fetch::Fetcher::new(
        config.podman.clone(),
        sandbox::label_for(&config.data_dir.join("sandbox")),
        config.data_dir.join("package-cache"),
        config.registries.clone(),
    )
    .trusting(config.registry_ca.clone());
    packages::Packages::new(
        config.data_dir.join("packages"),
        fetcher,
        config.registries.clone(),
    )
}

/// Starts flm serve and llama-server, if nektar is to, and clears away the sandbox's
/// containers and the clones and installs half made that a run before this one left, the chats
/// whose days in the bin are up, and the pictures apps gave that were kept long enough: each in
/// its own time, while the server answers.
fn start_at_launch(app: &Arc<App>) {
    chat_bin::watch(app);
    app_pictures::watch(app);
    let starting = app.clone();
    launch::once("starting flm serve", async move {
        starting.flm_serve.start_at_launch(&starting.library).await;
    });
    let starting = app.clone();
    launch::once("clearing away the sandbox's containers", async move {
        starting.sandbox.clean_up().await;
    });
    let starting = app.clone();
    launch::once_blocking(
        "clearing away what the chats' folders were left half made",
        move || {
            for store in starting.chat_stores() {
                store.clean_up();
            }
        },
    );
    let starting = app.clone();
    launch::once("starting llama-server", async move {
        starting.llama_serve.start_at_launch(&starting).await;
    });
    let starting = app.clone();
    launch::once("starting Kokoro", async move {
        starting.kokoro_serve.start_at_launch().await;
    });
}

fn new_session_token() -> String {
    random_hex(64)
}

/// `digits` random hex digits, for ids and tokens. The session token is one, and it is what
/// tells the page from any other caller: `rand::random` draws from a generator made for
/// secrets, seeded by the system, and whatever replaces it here must be one too.
pub(crate) fn random_hex(digits: usize) -> String {
    (0..digits)
        .map(|_| char::from_digit(u32::from(rand::random::<u8>() & 15), 16).expect("a hex digit"))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn how_often_a_pod_is_looked_at_is_read_or_refused() {
        let every = |value: &str| runpod_every(Some(value.to_owned()));
        assert_eq!(runpod_every(None), Ok(runpod::EVERY));
        assert_eq!(every(" 250 "), Ok(Duration::from_millis(250)));
        for refused in ["0", "soon", "-5", "2.5"] {
            assert_eq!(
                every(refused),
                Err(format!(
                    "NEKTAR_RUNPOD_EVERY_MS is not a whole number of milliseconds, 1 or more: \
                     {refused:?}"
                ))
            );
        }
    }

    #[test]
    fn a_listen_address_is_read_or_refused() {
        let listen = |value: Option<&str>| {
            parsed(value.map(str::to_owned), DEFAULT_LISTEN, "not an address")
        };
        assert_eq!(listen(None), Ok(IpAddr::V4(Ipv4Addr::LOCALHOST)));
        assert_eq!(
            listen(Some(" 0.0.0.0 ")),
            Ok(IpAddr::V4(Ipv4Addr::UNSPECIFIED))
        );
        assert_eq!(listen(Some("::")), Ok(IpAddr::V6(Ipv6Addr::UNSPECIFIED)));
        assert_eq!(
            listen(Some("192.168.50.22")),
            Ok(IpAddr::V4(Ipv4Addr::new(192, 168, 50, 22)))
        );
        assert_eq!(
            listen(Some("lan")),
            Err("not an address: \"lan\"".to_owned())
        );
    }

    #[test]
    fn a_debug_build_keeps_its_data_apart_from_the_installed_app_s() {
        let folders = |named: Option<&str>, dev: Option<&str>, installed: Option<&str>| {
            data_folders(
                named.map(PathBuf::from),
                dev.map(PathBuf::from),
                installed.map(PathBuf::from),
            )
            .map(|f| (f.data_dir, f.models_dir))
        };
        let at = |data: &str, models: &str| Some((PathBuf::from(data), PathBuf::from(models)));
        let installed = Some("/home/me/.local/share/nektar");
        // the installed app
        assert_eq!(
            folders(None, None, installed),
            at(
                "/home/me/.local/share/nektar",
                "/home/me/.local/share/nektar/models"
            )
        );
        // a debug build: its own data, the installed app's models
        assert_eq!(
            folders(None, Some("/src/nektar/.dev-data"), installed),
            at(
                "/src/nektar/.dev-data",
                "/home/me/.local/share/nektar/models"
            )
        );
        assert_eq!(
            folders(None, Some("/src/nektar/.dev-data"), None),
            at("/src/nektar/.dev-data", "/src/nektar/.dev-data/models")
        );
        // NEKTAR_DATA wins, and its models go with it
        assert_eq!(
            folders(Some("/tmp/test"), Some("/src/nektar/.dev-data"), installed),
            at("/tmp/test", "/tmp/test/models")
        );
        assert_eq!(folders(None, None, None), None);
    }
}
