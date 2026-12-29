//! What each test starts: a Nektar of its own on a folder and a port of its own, set as its
//! [`Options`] say, in front of a stand-in FLM.

use super::*;

/// A catalog and a models folder where hauhau and qwen3:0.6b are installed, and the 27b is half
/// downloaded.
fn write_catalog(dir: &Path) -> (PathBuf, PathBuf) {
    let list = dir.join("model_list.json");
    fs::write(&list, fake_flm::catalog().to_string()).unwrap();
    let models = dir.join("models");
    for name in [
        "Qwen3.6-35B-A3B-Hauhau-NPU2",
        "Qwen3-0.6B-NPU2",
        "Qwen3.6-27B_gpuep",
    ] {
        fs::create_dir_all(models.join(name)).unwrap();
        fs::write(models.join(name).join("config.json"), "{}").unwrap();
    }
    fs::write(models.join("Qwen3.6-27B_gpuep/weights.bin.part"), "partial").unwrap();
    (list, models)
}

pub(super) struct Nektar {
    pub(super) server: Running,
    pub(super) flm: FakeFlm,
    pub(super) dir: TempDir,
    config: Config,
}

impl Nektar {
    /// Ends the server where it is, as a crash would, and starts it again on the same data.
    pub(super) async fn restart(self) -> Self {
        let Self {
            server,
            flm,
            dir,
            config,
        } = self;
        drop(server);
        let server = nektar_server::start(config.clone()).await.unwrap();
        Self {
            server,
            flm,
            dir,
            config,
        }
    }

    pub(super) fn port(&self) -> u16 {
        self.server.addr.port()
    }
}

/// How a test's nektar differs from the default.
#[derive(Default)]
pub(super) struct Options {
    /// the skills that come with Nektar are listed; off by default, so a test's skills are
    /// those it adds
    pub(super) builtin_skills: bool,
    pub(super) ctx: u64,
    pub(super) all_models: bool,
    /// the `flm` command; by default one that doesn't exist, so the files on disk decide
    pub(super) flm_bin: Option<String>,
    /// FLM's address; by default the stand-in's
    pub(super) flm_url: Option<String>,
    /// llama.cpp's server; by default none
    pub(super) llama_url: Option<String>,
    /// Kokoro's server; by default none
    pub(super) kokoro_url: Option<String>,
    /// the built page; by default `static/` in the test's folder
    pub(super) static_dir: Option<PathBuf>,
    /// a SearXNG instance for web search
    pub(super) searx: Option<String>,
    /// the stand-in `flm` command (fake-flm-cli), over the test's catalog and models
    pub(super) flm_cli: bool,
    /// start flm serve when it isn't running
    pub(super) start_flm: bool,
    /// start llama-server
    pub(super) start_llama: bool,
    /// start Kokoro
    pub(super) start_kokoro: bool,
    /// the config file's text
    pub(super) config_file: Option<&'static str>,
    /// Hugging Face; by default an address where nothing answers
    pub(super) hf_url: Option<String>,
    /// an OpenAI-compatible API elsewhere, and its key, as the environment gives them
    pub(super) remote_url: Option<String>,
    pub(super) remote_key: Option<String>,
    /// RunPod; by default an address where nothing answers
    pub(super) runpod_url: Option<String>,
    /// NVIDIA's NVML library; by default none
    pub(super) nvml: Option<String>,
    /// names besides this machine's own that nektar answers to
    pub(super) allowed_hosts: Vec<String>,
    /// the key FLM asks for (NEKTAR_API_KEY); by default none
    pub(super) flm_key: Option<&'static str>,
    /// the address served on; by default loopback
    pub(super) listen: Option<IpAddr>,
    /// DuckDuckGo's result pages; by default none, so no test asks the real one
    pub(super) duckduckgo: Vec<String>,
    /// the podman command; by default none, so no test runs the real one
    pub(super) podman: Option<PathBuf>,
    /// a CA certificate those clones trust: the stand-in git host's
    pub(super) git_ca: Option<PathBuf>,
    /// the registries packages are installed from; by default nowhere, so no test asks the
    /// real ones
    pub(super) registries: Option<nektar_server::Registries>,
    /// a CA certificate the package managers trust: the stand-in registry's
    pub(super) registry_ca: Option<PathBuf>,
    /// names the pages and files the model fetches are at, past the public-address check: the
    /// stand-in web servers
    pub(super) web_resolve: Vec<(String, std::net::SocketAddr)>,
    /// the geocoders and Wikipedia the map tool asks: by default nowhere that answers
    pub(super) map_services: Option<nektar_server::MapServices>,
}

pub(super) async fn nektar_with(options: Options) -> Nektar {
    nektar_server::PORTS.get_or_init(|| fake_flm::held_port);
    let flm = FakeFlm::start(0).await.unwrap();
    flm.set_delay(Duration::from_millis(50));
    let dir = tempfile::tempdir().unwrap();
    let (list, models) = write_catalog(dir.path());
    let (flm_bin, flm_paths) = if options.flm_cli {
        let paths = FlmPaths {
            config: Some(list.clone()),
            model_root: Some(dir.path().to_owned()),
        };
        (Some(fake_flm_cli().display().to_string()), paths)
    } else {
        (options.flm_bin, FlmPaths::default())
    };
    let config = Config {
        port: 0,
        listen: options.listen.unwrap_or(nektar_server::DEFAULT_LISTEN),
        flm_url: options.flm_url.unwrap_or_else(|| flm.url()),
        llama_url: options.llama_url,
        kokoro_url: options.kokoro_url,
        model_lists: vec![list],
        models_dirs: vec![models],
        flm_bin: flm_bin.unwrap_or_else(|| dir.path().join("no-flm").display().to_string()),
        flm_paths,
        ctx: options.ctx,
        all_models: options.all_models,
        api_key: options.flm_key.unwrap_or_default().to_owned(),
        static_dir: Some(
            options
                .static_dir
                .unwrap_or_else(|| dir.path().join("static")),
        ),
        searx: options.searx.unwrap_or_default(),
        duckduckgo: options.duckduckgo,
        start_flm: options.start_flm,
        start_llama: options.start_llama,
        start_kokoro: options.start_kokoro,
        config_file: Some(dir.path().join("config.toml")),
        flm_log: dir.path().join("flm-serve.log"),
        llama_log: dir.path().join("llama-server.log"),
        kokoro_log: dir.path().join("kokoro.log"),
        llama_store: dir.path().join("llama-store"),
        llama_presets: dir.path().join("llama-models.ini"),
        drm_dir: dir.path().join("drm"),
        nvml: options.nvml,
        allowed_hosts: options.allowed_hosts,
        hf_url: options
            .hf_url
            .unwrap_or_else(|| "http://127.0.0.1:9".to_owned()),
        hf_token: None,
        remote_url: options.remote_url,
        remote_key: options.remote_key,
        runpod_url: options
            .runpod_url
            .unwrap_or_else(|| "http://127.0.0.1:9/v2".to_owned()),
        runpod_every: Duration::from_millis(20),
        data_dir: dir.path().join("data"),
        podman: options.podman,
        git_ca: options.git_ca,
        registries: options
            .registries
            .unwrap_or_else(|| nektar_server::Registries {
                npm: "https://127.0.0.1:9/npm/".to_owned(),
                jsr: "https://127.0.0.1:9/jsr/".to_owned(),
                jsr_npm: "https://127.0.0.1:9/jsr-npm/".to_owned(),
                pypi: "https://127.0.0.1:9/pypi/simple".to_owned(),
            }),
        registry_ca: options.registry_ca,
        builtin_skills: options.builtin_skills,
        web_resolve: options.web_resolve,
        map_services: options
            .map_services
            .unwrap_or_else(|| nektar_server::MapServices {
                nominatim: "http://127.0.0.1:9".to_owned(),
                photon: "http://127.0.0.1:9".to_owned(),
                wikipedia: "http://127.0.0.1:9/{lang}".to_owned(),
                nominatim_every: Duration::ZERO,
            }),
        retry_waits: vec![Duration::from_millis(10); 3],
    };
    if let Some(text) = options.config_file {
        fs::write(dir.path().join("config.toml"), text).unwrap();
    }
    let server = nektar_server::start(config.clone()).await.unwrap();
    Nektar {
        server,
        flm,
        dir,
        config,
    }
}

/// The stand-in `flm` command, built once.
pub(super) fn fake_flm_cli() -> PathBuf {
    static PATH: OnceLock<PathBuf> = OnceLock::new();
    PATH.get_or_init(|| fake_bin("fake-flm-cli")).clone()
}

/// The stand-in `llama-server` command, built once.
pub(super) fn fake_llama_server() -> PathBuf {
    static PATH: OnceLock<PathBuf> = OnceLock::new();
    PATH.get_or_init(|| fake_bin("fake-llama-server")).clone()
}

/// One of the fake-flm crate's commands, built.
fn fake_bin(name: &str) -> PathBuf {
    let output = std::process::Command::new(env!("CARGO"))
        .args([
            "build",
            "--quiet",
            "--message-format=json",
            "-p",
            "fake-flm",
            "--bin",
            name,
        ])
        .output()
        .expect("cargo runs");
    assert!(output.status.success(), "{name} builds");
    // cargo names what it built, among its other messages
    String::from_utf8_lossy(&output.stdout)
        .lines()
        .filter_map(|line| serde_json::from_str::<Value>(line).ok())
        .find_map(|message| {
            let built = message["target"]["name"] == name;
            built
                .then(|| message["executable"].as_str().map(PathBuf::from))
                .flatten()
        })
        .unwrap_or_else(|| panic!("cargo names {name}"))
}

pub(super) async fn nektar() -> Nektar {
    nektar_with(Options::default()).await
}

/// An address on this machine where nothing answers.
pub(super) fn nowhere() -> String {
    format!("http://127.0.0.1:{}", fake_flm::held_port().unwrap())
}

pub(super) async fn answers(url: &str) -> bool {
    let address = url.trim_start_matches("http://");
    TcpStream::connect(address).await.is_ok()
}

/// The config file, as it is.
pub(super) fn config_text(nektar: &Nektar) -> String {
    fs::read_to_string(nektar.dir.path().join("config.toml")).unwrap()
}

/// The stand-in `kokoro` command, built once.
pub(super) fn fake_kokoro() -> PathBuf {
    static PATH: OnceLock<PathBuf> = OnceLock::new();
    PATH.get_or_init(|| fake_bin("fake-kokoro")).clone()
}
