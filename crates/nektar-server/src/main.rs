use std::net::IpAddr;
use std::path::PathBuf;

use clap::Parser;
use nektar_server::{BUILTIN_MODEL_LIST, Config, default_models_dirs};

/// nektar's server: the chat page, and its API in front of FastFlowLM's `flm serve` and, if
/// given, llama.cpp's `llama-server`.
///
/// Without a flag, each setting comes from the environment, as in the app: NEKTAR_PORT,
/// NEKTAR_LISTEN, NEKTAR_BACKEND, NEKTAR_LLAMA_URL, NEKTAR_KOKORO_URL, NEKTAR_FLM_BIN, NEKTAR_SEARX, NEKTAR_STATIC,
/// NEKTAR_API_KEY, NEKTAR_DATA, NEKTAR_REMOTE_URL and NEKTAR_REMOTE_KEY, and FLM's own
/// FLM_CONFIG_PATH and FLM_MODEL_PATH.
#[derive(Parser)]
#[command(version)]
struct Args {
    /// Where chats, pictures, prompts and page settings live, and llama.cpp's models unless
    /// NEKTAR_LLAMA_MODELS names their folder (default: $XDG_DATA_HOME/nektar; in a debug build,
    /// .dev-data in the checkout).
    #[arg(long, value_name = "DIR")]
    data_dir: Option<PathBuf>,

    /// The port to serve on (default: 8790); 0 takes a free one, named in the startup line.
    #[arg(long)]
    port: Option<u16>,

    /// The address to serve on (default: 127.0.0.1, this machine only). Another lets other
    /// machines use the API (/v1/, /health, ...) under a name --allow-host gives, such as the
    /// address itself; the page's own routes still answer only this machine. 0.0.0.0 serves every
    /// interface, loopback included. Callers from elsewhere bring an app's key (Settings → Apps)
    /// as Authorization: Bearer nk_...
    #[arg(long, value_name = "ADDR")]
    listen: Option<IpAddr>,

    /// FastFlowLM's server, flm serve (default: http://127.0.0.1:52625).
    #[arg(long = "backend", visible_alias = "flm", value_name = "URL")]
    backend: Option<String>,

    /// llama.cpp's llama-server, started elsewhere: best a router (--models-preset or
    /// --models-dir), whose models are listed beside FLM's. Nektar leaves it alone (default:
    /// [llama_server] url in nektar's config file, else the one --start-llama starts, else none).
    #[arg(long = "llama-url", value_name = "URL")]
    llama_url: Option<String>,

    /// Kokoro's server for speech, started elsewhere: Kokoro-FastAPI or Kokoros, whose
    /// /v1/audio/speech Nektar's own speaks through (default: [kokoro_server] url in nektar's
    /// config file, else the one --start-kokoro starts, else none).
    #[arg(long = "kokoro-url", value_name = "URL")]
    kokoro_url: Option<String>,

    /// An OpenAI-compatible API elsewhere, such as https://api.openai.com/v1 or a vLLM server's
    /// http://host:8000/v1, whose models are listed beside the others. Its key comes from
    /// NEKTAR_REMOTE_KEY, else from Settings (default: [remote_api] url in nektar's config file).
    #[arg(long = "remote-url", value_name = "URL")]
    remote_url: Option<String>,

    /// A name besides this machine's own that nektar answers to, repeatable: a reverse proxy's
    /// on this machine, such as nektar.example.dev, for the page and the API from elsewhere
    /// (default: NEKTAR_ALLOW_HOSTS, comma separated).
    #[arg(long = "allow-host", value_name = "NAME")]
    allow_hosts: Vec<String>,

    /// An FLM catalog (model_list.json), repeatable; later ones override earlier ones.
    #[arg(long = "model-list", value_name = "PATH",
          long_help = format!("An FLM catalog (model_list.json), repeatable; later ones override earlier ones. \
                               Default: {BUILTIN_MODEL_LIST}, then $FLM_CONFIG_PATH."))]
    model_lists: Vec<PathBuf>,

    /// Where FLM keeps model folders, repeatable (default: $FLM_MODEL_PATH, else ~/.config/flm/models).
    #[arg(long = "models-dir", value_name = "DIR")]
    models_dirs: Vec<PathBuf>,

    /// The local FastFlowLM command (default: flm).
    #[arg(long = "flm-bin", value_name = "PATH")]
    flm_bin: Option<String>,

    /// The context size flm serve was started with (--ctx-len), to show it (default: the model's
    /// catalog default).
    #[arg(long, default_value_t = 0)]
    ctx: u64,

    /// List every catalog model, not only installed ones (choosing one makes FLM download it).
    #[arg(long)]
    all_models: bool,

    /// A SearXNG instance for web search (default: DuckDuckGo's HTML results).
    #[arg(long, value_name = "URL")]
    searx: Option<String>,

    /// Start flm serve when it isn't running, with the settings in nektar's config file
    /// (~/.config/nektar/config.toml), and stop it on exit. The desktop app does this.
    #[arg(long)]
    start_flm: bool,

    /// Start llama.cpp's llama-server as a router with Nektar's models, with the settings in
    /// nektar's config file, and stop it on exit. The desktop app does this.
    #[arg(long)]
    start_llama: bool,

    /// Start Kokoro, the speech model's server, with the command line in nektar's config file
    /// ([kokoro_server] command), and stop it on exit. The desktop app does this.
    #[arg(long)]
    start_kokoro: bool,

    /// Serve the page from this directory (default: web/dist in debug, embedded in release).
    #[arg(long = "static", value_name = "DIR")]
    static_dir: Option<PathBuf>,
}

#[tokio::main]
async fn main() {
    let args = Args::parse();
    let config = Config::from_env();
    // logging, and telemetry if the config file turns it on
    let telemetry =
        nektar_server::telemetry::init(config.as_ref().ok().and_then(|c| c.config_file.as_deref()));
    let mut config = config.unwrap_or_else(|error| {
        tracing::error!("{error}");
        std::process::exit(2);
    });
    if let Some(port) = args.port {
        config.port = port;
    }
    if let Some(listen) = args.listen {
        config.listen = listen;
    }
    if let Some(backend) = args.backend {
        config.flm_url = backend;
    }
    if args.llama_url.is_some() {
        config.llama_url = args.llama_url;
    }
    if args.kokoro_url.is_some() {
        config.kokoro_url = args.kokoro_url;
    }
    if args.remote_url.is_some() {
        config.remote_url = args.remote_url;
    }
    if !args.allow_hosts.is_empty() {
        config.allowed_hosts =
            nektar_server::allowed_hosts(args.allow_hosts.iter().map(String::as_str));
    }
    if !args.model_lists.is_empty() {
        config.models_dirs = default_models_dirs(&args.model_lists, &config.flm_paths);
        config.model_lists = args.model_lists;
    }
    if !args.models_dirs.is_empty() {
        config.models_dirs = args.models_dirs;
    }
    if let Some(flm_bin) = args.flm_bin {
        config.flm_bin = flm_bin;
    }
    if let Some(searx) = args.searx {
        config.searx = searx;
    }
    if args.static_dir.is_some() {
        config.static_dir = args.static_dir;
    }
    if let Some(data_dir) = args.data_dir {
        config.set_data_dir(data_dir);
    }
    config.ctx = args.ctx;
    config.all_models = args.all_models;
    config.start_flm = args.start_flm;
    config.start_llama = args.start_llama;
    config.start_kokoro = args.start_kokoro;

    let flm_url = config.flm_url.clone();
    let llama = config
        .llama_url
        .as_ref()
        .map_or(String::new(), |url| format!("; llama-server: {url}"));
    let remote = config
        .remote_url
        .as_ref()
        .map_or(String::new(), |url| format!("; remote API: {url}"));
    let catalogs: Vec<String> = config
        .model_lists
        .iter()
        .map(|p| p.display().to_string())
        .collect();
    let mut server = match nektar_server::start(config).await {
        Ok(server) => server,
        Err(error) => {
            tracing::error!("could not start: {error}");
            std::process::exit(1);
        }
    };
    // on stdout, as ever: the address is read from it (web/e2e/backend.ts)
    println!(
        "nektar: {}  (flm serve: {flm_url}{llama}{remote}; catalog: {})",
        server.url(),
        catalogs.join(", ")
    );

    tokio::select! {
        result = server.wait() => {
            if let Err(error) = result {
                tracing::error!("{error}");
                server.shutdown().await;
                std::process::exit(1);
            }
        }
        () = stop_requested() => server.shutdown().await,
    }
    telemetry.shutdown().await;
}

/// Ctrl-C, or SIGTERM from whoever started the server.
async fn stop_requested() {
    let mut terminate = tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate())
        .expect("a SIGTERM handler");
    tokio::select! {
        _ = tokio::signal::ctrl_c() => {}
        _ = terminate.recv() => {}
    }
}
