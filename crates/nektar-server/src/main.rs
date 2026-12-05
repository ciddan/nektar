use std::path::PathBuf;

use clap::Parser;
use nektar_server::{
    BUILTIN_MODEL_LIST, Config, FlmPaths, default_model_lists, default_models_dirs,
};

/// nektar's server: the chat page, and its API in front of FastFlowLM's `flm serve`.
#[derive(Parser)]
#[command(version)]
struct Args {
    /// The port to serve on; 0 takes a free one, named in the startup line.
    #[arg(long, default_value_t = 8790)]
    port: u16,

    /// FastFlowLM's server, flm serve.
    #[arg(
        long = "backend",
        visible_alias = "flm",
        env = "NEKTAR_BACKEND",
        default_value = "http://127.0.0.1:52625"
    )]
    backend: String,

    /// An FLM catalog (model_list.json), repeatable; later ones override earlier ones.
    #[arg(long = "model-list", value_name = "PATH",
          long_help = format!("An FLM catalog (model_list.json), repeatable; later ones override earlier ones. \
                               Default: {BUILTIN_MODEL_LIST}, then $FLM_CONFIG_PATH."))]
    model_lists: Vec<PathBuf>,

    /// Where FLM keeps model folders, repeatable (default: $FLM_MODEL_PATH, else ~/.config/flm/models).
    #[arg(long = "models-dir", value_name = "DIR")]
    models_dirs: Vec<PathBuf>,

    /// The local FastFlowLM command.
    #[arg(
        long = "flm-bin",
        value_name = "PATH",
        env = "NEKTAR_FLM_BIN",
        default_value = "flm"
    )]
    flm_bin: String,

    /// The context size flm serve was started with (--ctx-len), to show it (default: the model's
    /// catalog default).
    #[arg(long, default_value_t = 0)]
    ctx: u64,

    /// List every catalog model, not only installed ones (choosing one makes FLM download it).
    #[arg(long)]
    all_models: bool,

    /// A SearXNG instance for web search (default: DuckDuckGo's HTML results).
    #[arg(long, value_name = "URL", env = "NEKTAR_SEARX", default_value = "")]
    searx: String,

    /// The built page (web/, `pnpm build`).
    #[arg(long = "static", value_name = "DIR", env = "NEKTAR_STATIC")]
    static_dir: Option<PathBuf>,
}

#[tokio::main]
async fn main() {
    let args = Args::parse();
    let flm_paths = FlmPaths::from_env();
    let model_lists = if args.model_lists.is_empty() {
        default_model_lists(&flm_paths)
    } else {
        args.model_lists
    };
    let models_dirs = if args.models_dirs.is_empty() {
        default_models_dirs(&model_lists, &flm_paths)
    } else {
        args.models_dirs
    };
    let catalogs: Vec<String> = model_lists
        .iter()
        .map(|p| p.display().to_string())
        .collect();
    let config = Config {
        port: args.port,
        flm_url: args.backend.clone(),
        model_lists,
        models_dirs,
        flm_bin: args.flm_bin,
        flm_paths,
        ctx: args.ctx,
        all_models: args.all_models,
        api_key: std::env::var("NEKTAR_API_KEY").unwrap_or_default(),
        searx: args.searx,
        // Where `pnpm build` puts the page.
        static_dir: args.static_dir.unwrap_or_else(|| {
            PathBuf::from(concat!(env!("CARGO_MANIFEST_DIR"), "/../../nektar/static"))
        }),
    };

    let mut server = match nektar_server::start(config).await {
        Ok(server) => server,
        Err(error) => {
            eprintln!("nektar: could not start: {error}");
            std::process::exit(1);
        }
    };
    println!(
        "nektar: {}  (flm serve: {}; catalog: {})",
        server.url(),
        args.backend,
        catalogs.join(", ")
    );

    tokio::select! {
        result = server.wait() => {
            if let Err(error) = result {
                eprintln!("nektar: {error}");
                std::process::exit(1);
            }
        }
        () = stop_requested() => server.shutdown().await,
    }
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
