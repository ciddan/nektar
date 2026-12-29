//! nektar's server in front of a stand-in `flm serve` (the fake-flm crate).
#![allow(
    clippy::too_many_lines,
    reason = "a test tells one story from its start to its end"
)]

use std::fs;
use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::path::{Path, PathBuf};
use std::sync::OnceLock;
use std::time::Duration;

use fake_flm::{
    Create, FakeFlm, FakeHf, FakeLlama, FakeOpenAi, FakeRunPod, FakeToolkit, Fault, HF_COMMIT,
    OPENAI_KEY, RUNPOD_KEY, RUNPOD_TEMPLATE, prompt_count,
};
use nektar_server::{Config, FlmPaths, Running};
use serde_json::{Value, json};
use tempfile::TempDir;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;

#[path = "server/bin_leftovers.rs"]
mod bin_leftovers;
#[path = "server/checkpoint_notes.rs"]
mod checkpoint_notes;
#[path = "server/download_snapshots.rs"]
mod download_snapshots;
#[path = "server/forked_folders.rs"]
mod forked_folders;
#[path = "server/manifest_in_folder.rs"]
mod manifest_in_folder;
#[path = "server/memories.rs"]
mod memories;
#[path = "server/odd_arguments.rs"]
mod odd_arguments;
#[path = "server/one_download.rs"]
mod one_download;
#[path = "server/packages_later.rs"]
mod packages_later;
#[path = "server/pictures_handed_on.rs"]
mod pictures_handed_on;
#[path = "server/queue_kept.rs"]
mod queue_kept;
#[path = "server/round_limits.rs"]
mod round_limits;
#[path = "server/runner_cards.rs"]
mod runner_cards;
#[path = "server/runpod_config.rs"]
mod runpod_config;
#[path = "server/runpod_limits.rs"]
mod runpod_limits;
#[path = "server/save_lora.rs"]
mod save_lora;
#[path = "server/searx_status.rs"]
mod searx_status;
#[path = "server/service_errors.rs"]
mod service_errors;
#[path = "server/settings_merge.rs"]
mod settings_merge;
#[path = "server/spent_tools.rs"]
mod spent_tools;
#[path = "server/starts.rs"]
mod starts;
#[path = "server/steered_outside.rs"]
mod steered_outside;
#[path = "server/tool_limits.rs"]
mod tool_limits;
#[path = "server/tool_rounds.rs"]
mod tool_rounds;
#[path = "server/tools_offered.rs"]
mod tools_offered;
#[path = "server/training_outlook.rs"]
mod training_outlook;
#[path = "server/training_samples.rs"]
mod training_samples;
#[path = "server/turn_start.rs"]
mod turn_start;
#[path = "server/unknown_statuses.rs"]
mod unknown_statuses;
#[path = "server/waiting.rs"]
mod waiting;
#[path = "server/whole_requests.rs"]
mod whole_requests;

use memories::without_memories;
use waiting::{PATIENCE, comes_to_rest, eventually, found_if, in_time, never_within};

// ------------------------------------------------------------------ setup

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

struct Nektar {
    server: Running,
    flm: FakeFlm,
    dir: TempDir,
    config: Config,
}

impl Nektar {
    /// Ends the server where it is, as a crash would, and starts it again on the same data.
    async fn restart(self) -> Self {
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

    fn port(&self) -> u16 {
        self.server.addr.port()
    }
}

/// How a test's nektar differs from the default.
#[derive(Default)]
struct Options {
    /// the skills that come with Nektar are listed; off by default, so a test's skills are
    /// those it adds
    builtin_skills: bool,
    ctx: u64,
    all_models: bool,
    /// the `flm` command; by default one that doesn't exist, so the files on disk decide
    flm_bin: Option<String>,
    /// FLM's address; by default the stand-in's
    flm_url: Option<String>,
    /// llama.cpp's server; by default none
    llama_url: Option<String>,
    /// Kokoro's server; by default none
    kokoro_url: Option<String>,
    /// the built page; by default `static/` in the test's folder
    static_dir: Option<PathBuf>,
    /// a SearXNG instance for web search
    searx: Option<String>,
    /// the stand-in `flm` command (fake-flm-cli), over the test's catalog and models
    flm_cli: bool,
    /// start flm serve when it isn't running
    start_flm: bool,
    /// start llama-server
    start_llama: bool,
    /// start Kokoro
    start_kokoro: bool,
    /// the config file's text
    config_file: Option<&'static str>,
    /// Hugging Face; by default an address where nothing answers
    hf_url: Option<String>,
    /// an OpenAI-compatible API elsewhere, and its key, as the environment gives them
    remote_url: Option<String>,
    remote_key: Option<String>,
    /// RunPod; by default an address where nothing answers
    runpod_url: Option<String>,
    /// NVIDIA's NVML library; by default none
    nvml: Option<String>,
    /// names besides this machine's own that nektar answers to
    allowed_hosts: Vec<String>,
    /// the key FLM asks for (NEKTAR_API_KEY); by default none
    flm_key: Option<&'static str>,
    /// the address served on; by default loopback
    listen: Option<IpAddr>,
    /// DuckDuckGo's result pages; by default none, so no test asks the real one
    duckduckgo: Vec<String>,
    /// the podman command; by default none, so no test runs the real one
    podman: Option<PathBuf>,
    /// a CA certificate those clones trust: the stand-in git host's
    git_ca: Option<PathBuf>,
    /// the registries packages are installed from; by default nowhere, so no test asks the
    /// real ones
    registries: Option<nektar_server::Registries>,
    /// a CA certificate the package managers trust: the stand-in registry's
    registry_ca: Option<PathBuf>,
    /// names the pages and files the model fetches are at, past the public-address check: the
    /// stand-in web servers
    web_resolve: Vec<(String, std::net::SocketAddr)>,
    /// the geocoders and Wikipedia the map tool asks: by default nowhere that answers
    map_services: Option<nektar_server::MapServices>,
}

async fn nektar_with(options: Options) -> Nektar {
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
fn fake_flm_cli() -> PathBuf {
    static PATH: OnceLock<PathBuf> = OnceLock::new();
    PATH.get_or_init(|| fake_bin("fake-flm-cli")).clone()
}

/// The stand-in `llama-server` command, built once.
fn fake_llama_server() -> PathBuf {
    static PATH: OnceLock<PathBuf> = OnceLock::new();
    PATH.get_or_init(|| fake_bin("fake-llama-server")).clone()
}

/// The stand-in NVML library (fake-nvml), built once.
fn fake_nvml() -> PathBuf {
    static PATH: OnceLock<PathBuf> = OnceLock::new();
    PATH.get_or_init(|| {
        let output = std::process::Command::new(env!("CARGO"))
            .args([
                "build",
                "--quiet",
                "--message-format=json",
                "-p",
                "fake-nvml",
            ])
            .output()
            .expect("cargo runs");
        assert!(output.status.success(), "fake-nvml builds");
        String::from_utf8_lossy(&output.stdout)
            .lines()
            .filter_map(|line| serde_json::from_str::<Value>(line).ok())
            .filter(|message| message["target"]["name"] == "fake_nvml")
            .find_map(|message| {
                let files = message["filenames"].as_array()?.clone();
                files
                    .iter()
                    .filter_map(Value::as_str)
                    .find(|file| file.ends_with(".so"))
                    .map(PathBuf::from)
            })
            .expect("cargo names the library")
    })
    .clone()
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

async fn nektar() -> Nektar {
    nektar_with(Options::default()).await
}

/// A stand-in for the built page, so the tests don't depend on `pnpm build`.
fn build_page(dir: &Path) -> Vec<(&'static str, &'static [u8])> {
    let files: Vec<(&str, &[u8])> = vec![
        (
            "index.html",
            b"<!DOCTYPE html><html><body>nektar</body></html>",
        ),
        ("assets/app-1a2b.js", b"console.log(1)"),
    ];
    for (path, bytes) in &files {
        let file = dir.join("static").join(path);
        fs::create_dir_all(file.parent().unwrap()).unwrap();
        fs::write(file, bytes).unwrap();
    }
    files
}

// ------------------------------------------------------------------ HTTP, by hand
// By hand, so a test can send what a browser or an attacker would: any Host, any path.

struct Reply {
    status: u16,
    headers: Vec<(String, String)>,
    body: Vec<u8>,
}

impl Reply {
    fn json(&self) -> Value {
        serde_json::from_slice(&self.body)
            .unwrap_or_else(|e| panic!("{e}: {}", String::from_utf8_lossy(&self.body)))
    }

    fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .iter()
            .find(|(n, _)| n.eq_ignore_ascii_case(name))
            .map(|(_, v)| v.as_str())
    }

    fn text(&self) -> String {
        String::from_utf8_lossy(&self.body).into_owned()
    }
}

fn request_bytes(
    port: u16,
    method: &str,
    path: &str,
    body: Option<&[u8]>,
    headers: &[(&str, &str)],
) -> Vec<u8> {
    let mut head = format!("{method} {path} HTTP/1.1\r\n");
    if !headers
        .iter()
        .any(|(name, _)| name.eq_ignore_ascii_case("host"))
    {
        head += &format!("Host: 127.0.0.1:{port}\r\n");
    }
    for (name, value) in headers {
        head += &format!("{name}: {value}\r\n");
    }
    if let Some(body) = body {
        if !headers
            .iter()
            .any(|(name, _)| name.eq_ignore_ascii_case("content-type"))
        {
            head += "Content-Type: application/json\r\n";
        }
        head += &format!("Content-Length: {}\r\n", body.len());
    }
    head += "Connection: close\r\n\r\n";
    let mut bytes = head.into_bytes();
    bytes.extend_from_slice(body.unwrap_or_default());
    bytes
}

async fn call(
    nektar: &Nektar,
    method: &str,
    path: &str,
    body: Option<Value>,
    headers: &[(&str, &str)],
) -> Reply {
    let body = body.map(|b| b.to_string().into_bytes());
    call_raw(nektar, method, path, body.as_deref(), headers).await
}

async fn call_raw(
    nektar: &Nektar,
    method: &str,
    path: &str,
    body: Option<&[u8]>,
    headers: &[(&str, &str)],
) -> Reply {
    call_at(nektar.server.addr, method, path, body, headers).await
}

/// A request to `addr`, which may be another of the server's addresses than the one it gives.
async fn call_at(
    addr: SocketAddr,
    method: &str,
    path: &str,
    body: Option<&[u8]>,
    headers: &[(&str, &str)],
) -> Reply {
    let stream = sent(addr, method, path, body, headers).await;
    in_time(format!("{method} {path}"), answer_on(stream)).await
}

/// A request to `addr`, sent whole on a connection of its own: its answer is still to be read.
async fn sent(
    addr: SocketAddr,
    method: &str,
    path: &str,
    body: Option<&[u8]>,
    headers: &[(&str, &str)],
) -> TcpStream {
    let mut stream = TcpStream::connect(addr).await.unwrap();
    let request = request_bytes(addr.port(), method, path, body, headers);
    stream.write_all(&request).await.unwrap();
    stream
}

/// The answer that comes on `stream`, to its end.
async fn answer_on(mut stream: TcpStream) -> Reply {
    let mut raw = Vec::new();
    stream.read_to_end(&mut raw).await.unwrap();

    let split = raw
        .windows(4)
        .position(|w| w == b"\r\n\r\n")
        .expect("a complete head");
    let head = String::from_utf8_lossy(&raw[..split]).into_owned();
    let mut lines = head.split("\r\n");
    let status = lines
        .next()
        .unwrap()
        .split(' ')
        .nth(1)
        .unwrap()
        .parse()
        .unwrap();
    let headers: Vec<(String, String)> = lines
        .filter_map(|line| line.split_once(':'))
        .map(|(name, value)| (name.trim().to_owned(), value.trim().to_owned()))
        .collect();
    let mut reply = Reply {
        status,
        headers,
        body: raw[split + 4..].to_vec(),
    };
    if reply
        .header("transfer-encoding")
        .is_some_and(|te| te.eq_ignore_ascii_case("chunked"))
    {
        reply.body = dechunk(&reply.body);
    }
    reply
}

fn dechunk(mut raw: &[u8]) -> Vec<u8> {
    let mut body = Vec::new();
    loop {
        let line_end = raw
            .windows(2)
            .position(|w| w == b"\r\n")
            .expect("a chunk size");
        let size = usize::from_str_radix(std::str::from_utf8(&raw[..line_end]).unwrap().trim(), 16)
            .unwrap();
        if size == 0 {
            return body;
        }
        let start = line_end + 2;
        body.extend_from_slice(&raw[start..start + size]);
        raw = &raw[start + size + 2..];
    }
}

fn chat_body(text: &str) -> Value {
    json!({"model": "qwen3:0.6b", "messages": [{"role": "user", "content": text}],
           "temperature": 0.7, "stream": true})
}

fn with(mut body: Value, fields: Value) -> Value {
    body.as_object_mut()
        .unwrap()
        .extend(fields.as_object().unwrap().clone());
    body
}

fn sse_events(reply: &Reply) -> Vec<Value> {
    reply
        .text()
        .lines()
        .filter_map(|line| line.strip_prefix("data: "))
        .filter(|data| *data != "[DONE]")
        .map(|data| serde_json::from_str(data).unwrap())
        .collect()
}

/// The client can finish reading a reply before the server has recorded the turn.
async fn recorded_turns(nektar: &Nektar) -> Vec<Value> {
    eventually("a turn is recorded", async || {
        let profile = call(nektar, "GET", "/profile", None, &[]).await.json();
        let turns = profile["turns"].as_array().cloned();
        turns.filter(|t| !t.is_empty())
    })
    .await
}

// ------------------------------------------------------------------ /health

#[tokio::test]
async fn health_answers_when_flm_does() {
    let nektar = nektar().await;
    let reply = call(&nektar, "GET", "/health", None, &[]).await;
    assert_eq!(reply.status, 200);
    let health = reply.json();
    assert_eq!(health["arch"], "FastFlowLM");
    assert_eq!(health["kv_slots"], 1);
    assert_eq!(health["context_compaction"], false);
    assert_eq!(health["scheduler"]["capacity"], 1);
    assert!(health["system"]["ram_total_gb"].as_f64().unwrap() > 0.0);
    assert!(
        health["system"].get("gpu_busy_pct").is_none(),
        "no GPU listed"
    );

    // the GPU, as the amdgpu driver lists it
    let device = nektar.dir.path().join("drm/card1/device");
    fs::create_dir_all(&device).unwrap();
    for (file, text) in [
        ("gpu_busy_percent", "37"),
        ("mem_info_gtt_used", "12884901888"),
        ("mem_info_gtt_total", "25769803776"),
    ] {
        fs::write(device.join(file), text).unwrap();
    }
    let health = call(&nektar, "GET", "/health", None, &[]).await.json();
    assert_eq!(health["system"]["gpu_busy_pct"], 37.0);
    assert_eq!(health["system"]["gpu_mem_gb"], 12.0);
    assert_eq!(health["system"]["gpu_mem_total_gb"], 24.0);
    assert_eq!(health["system"]["gpu_own_memory"], false);
}

#[tokio::test]
async fn an_nvidia_card_is_the_gpu_even_beside_one_that_draws_the_screen() {
    let nektar = nektar_with(Options {
        nvml: Some(fake_nvml().display().to_string()),
        ..Options::default()
    })
    .await;
    // the processor's own graphics, as amdgpu lists them, drawing the screen
    let device = nektar.dir.path().join("drm/card0/device");
    fs::create_dir_all(&device).unwrap();
    for (file, text) in [
        ("gpu_busy_percent", "5"),
        ("mem_info_gtt_total", "33000000000"),
        ("mem_info_vram_total", "500000000"),
    ] {
        fs::write(device.join(file), text).unwrap();
    }

    // the card, through the stand-in NVML: 3 GB of its own 16 in use, 42% busy
    let health = call(&nektar, "GET", "/health", None, &[]).await.json();
    assert_eq!(health["system"]["gpu_busy_pct"], 42.0);
    assert_eq!(health["system"]["gpu_mem_gb"], 3.0);
    assert_eq!(health["system"]["gpu_mem_total_gb"], 16.0);
    assert_eq!(health["system"]["gpu_own_memory"], true);

    let listing = call(&nektar, "GET", "/llama/models", None, &PAGE).await;
    assert_eq!(listing.status, 200);
    let listing = listing.json();
    assert_eq!(listing["gpu_memory"], (16u64 << 30) as f64);
    assert_eq!(listing["gpu_own_memory"], true);
    assert!(listing["ram"].as_f64().unwrap() > 0.0);
}

#[tokio::test]
async fn health_is_502_when_flm_is_down() {
    let nektar = nektar_with(Options {
        flm_url: Some(nowhere()),
        ..Options::default()
    })
    .await;
    let reply = call(&nektar, "GET", "/health", None, &[]).await;
    assert_eq!(reply.status, 502);
    assert!(
        reply.json()["error"]["message"]
            .as_str()
            .unwrap()
            .contains("not reachable")
    );
}

#[tokio::test]
async fn health_context_follows_the_chosen_model() {
    let nektar = nektar().await;
    call(
        &nektar,
        "POST",
        "/v1/chat/completions",
        Some(chat_body("hi")),
        &[],
    )
    .await;
    assert_eq!(
        call(&nektar, "GET", "/health", None, &[]).await.json()["context_tokens"],
        8192
    );
}

#[tokio::test]
async fn ctx_option_overrides_the_catalog() {
    let nektar = nektar_with(Options {
        ctx: 65536,
        ..Options::default()
    })
    .await;
    assert_eq!(
        call(&nektar, "GET", "/health", None, &[]).await.json()["context_tokens"],
        65536
    );
}

// ------------------------------------------------------------------ /v1/models

fn model_ids(reply: &Reply) -> Vec<String> {
    reply.json()["data"]
        .as_array()
        .unwrap()
        .iter()
        .map(|m| m["id"].as_str().unwrap().to_owned())
        .collect()
}

#[tokio::test]
async fn models_lists_only_installed_ones() {
    let nektar = nektar().await;
    let reply = call(&nektar, "GET", "/v1/models", None, &[]).await;
    assert_eq!(reply.status, 200);
    assert_eq!(model_ids(&reply), ["qwen3.6-hauhau:35b-a3b", "qwen3:0.6b"]);
}

#[tokio::test]
async fn models_lift_input_modalities() {
    let nektar = nektar().await;
    let data = call(&nektar, "GET", "/v1/models", None, &[]).await.json()["data"].clone();
    assert_eq!(data[0]["input_modalities"], json!(["text", "image"]));
    assert_eq!(data[1]["input_modalities"], json!(["text"]));
}

#[tokio::test]
async fn all_models_option_lists_everything() {
    let nektar = nektar_with(Options {
        all_models: true,
        ..Options::default()
    })
    .await;
    assert_eq!(
        model_ids(&call(&nektar, "GET", "/v1/models", None, &[]).await).len(),
        3
    );
}

// ------------------------------------------------------------------ chat

#[tokio::test]
async fn chat_request_is_translated() {
    let nektar = nektar().await;
    let body = with(
        chat_body("hi"),
        json!({"enable_thinking": false, "max_completion_tokens": 256, "cache_slot": 2,
               "context_compaction": "auto"}),
    );
    let reply = call(
        &nektar,
        "POST",
        "/v1/chat/completions",
        Some(body.clone()),
        &[],
    )
    .await;
    assert_eq!(reply.status, 200);
    let sent = nektar.flm.last().unwrap();
    assert_eq!(sent["think"], false);
    assert!(sent.get("enable_thinking").is_none());
    assert_eq!(sent["max_tokens"], 256);
    assert!(sent.get("max_completion_tokens").is_none());
    assert!(sent.get("cache_slot").is_none() && sent.get("context_compaction").is_none());
    assert_eq!(sent["stream_options"]["include_usage"], true);
    assert_eq!(sent["messages"], body["messages"]);
    assert_eq!(sent["temperature"], 0.7);
}

#[tokio::test]
async fn chat_streams_reasoning_content_and_usage() {
    let nektar = nektar().await;
    let body = with(chat_body("hi"), json!({"enable_thinking": true}));
    let reply = call(&nektar, "POST", "/v1/chat/completions", Some(body), &[]).await;
    assert_eq!(reply.status, 200);
    let events = sse_events(&reply);
    let deltas: Vec<&Value> = events
        .iter()
        .filter_map(|e| e["choices"].as_array().and_then(|c| c.first()))
        .map(|choice| &choice["delta"])
        .collect();
    assert_eq!(deltas[0]["reasoning_content"], "Let me think.");
    let content: String = deltas
        .iter()
        .filter_map(|d| d["content"].as_str())
        .collect();
    assert_eq!(content, "Hello there!");
    assert_eq!(events.last().unwrap()["usage"]["decoding_speed_tps"], 15.0);
    assert!(reply.text().trim_end().ends_with("data: [DONE]"));
}

/// A turn's request on the side, its conversation's title, is counted but not recorded, so the
/// Monitor's turns stay the chat's. Only nektar can say so: a caller's header doesn't.
#[tokio::test]
async fn a_request_on_the_side_is_counted_but_not_recorded() {
    let nektar = nektar().await;
    let events = whole_turn(
        &nektar,
        turn_request(
            "chat",
            question("q1", None, "Hi"),
            "r1",
            json!({"model": "qwen3:0.6b"}),
        ),
    )
    .await;
    assert_eq!(events.last().unwrap()["type"], "title");
    let completed = async |wanted: u64| {
        eventually(format!("{wanted} requests completed"), async || {
            let health = call(&nektar, "GET", "/health", None, &[]).await.json();
            let completed = health["scheduler"]["completed"].as_u64().unwrap_or(0);
            found_if(completed == wanted, completed)
        })
        .await
    };
    // the reply and the title were asked for, and the reply is the turn
    assert_eq!(completed(2).await, 2);
    let turns = call(&nektar, "GET", "/profile", None, &[]).await.json()["turns"].clone();
    assert_eq!(turns.as_array().unwrap().len(), 1, "{turns}");

    let aside = [("X-Nektar-Aside", "1")];
    call(
        &nektar,
        "POST",
        "/v1/chat/completions",
        Some(chat_body("a title")),
        &aside,
    )
    .await;
    assert_eq!(completed(3).await, 3);
    let turns = call(&nektar, "GET", "/profile", None, &[]).await.json()["turns"].clone();
    assert_eq!(turns.as_array().unwrap().len(), 2, "{turns}");
}

#[tokio::test]
async fn chat_turn_is_recorded_for_profile() {
    let nektar = nektar().await;
    call(
        &nektar,
        "POST",
        "/v1/chat/completions",
        Some(chat_body("hi")),
        &[],
    )
    .await;
    let turns = recorded_turns(&nektar).await;
    assert_eq!(turns.len(), 1);
    let turn = &turns[0];
    assert_eq!(turn["model"], "qwen3:0.6b");
    assert_eq!(
        (
            turn["prompt_tokens"].as_u64(),
            turn["completion_tokens"].as_u64()
        ),
        (Some(42), Some(3))
    );
    assert_eq!(
        (turn["load_s"].as_f64(), turn["prefill_s"].as_f64()),
        (Some(0.5), Some(0.25))
    );
    assert_eq!(turn["decode_s"], 0.2);
    assert_eq!(
        (turn["prefill_tps"].as_f64(), turn["decode_tps"].as_f64()),
        (Some(168.0), Some(15.0))
    );
    assert_eq!(turn["prefix_cache"]["lookup"], "hit");
    assert_eq!(turn["cached_tokens"], 30);
    assert!(turn["wall_s"].as_f64().unwrap() > 0.0);
    let health = call(&nektar, "GET", "/health", None, &[]).await.json();
    assert_eq!(health["scheduler"]["completed"], 1);
}

#[tokio::test]
async fn non_streaming_chat_is_recorded_too() {
    let nektar = nektar().await;
    let body = with(chat_body("hi"), json!({"stream": false}));
    let reply = call(&nektar, "POST", "/v1/chat/completions", Some(body), &[]).await;
    assert_eq!(reply.status, 200);
    assert_eq!(
        reply.json()["choices"][0]["message"]["content"],
        "Hello there"
    );
    assert_eq!(recorded_turns(&nektar).await[0]["prompt_tokens"], 42);
}

#[tokio::test]
async fn bad_chat_body_is_400() {
    let nektar = nektar().await;
    let reply = call_raw(
        &nektar,
        "POST",
        "/v1/chat/completions",
        Some(b"[1, 2]"),
        &[],
    )
    .await;
    assert_eq!(reply.status, 400);
}

#[tokio::test]
async fn stopping_a_reply_closes_the_upstream_connection() {
    let nektar = nektar().await;
    nektar.flm.set_delay(Duration::from_millis(20));
    let _held = nektar.flm.hold_answer(100);
    let body = chat_body("please be slow").to_string();
    let mut stream = TcpStream::connect(nektar.server.addr).await.unwrap();
    stream
        .write_all(&request_bytes(
            nektar.port(),
            "POST",
            "/v1/chat/completions",
            Some(body.as_bytes()),
            &[],
        ))
        .await
        .unwrap();
    let mut received = Vec::new();
    let mut buffer = [0; 65536];
    while String::from_utf8_lossy(&received)
        .matches("\"content\"")
        .count()
        < 3
    {
        let n = stream.read(&mut buffer).await.unwrap();
        assert!(n > 0, "the reply ended early");
        received.extend_from_slice(&buffer[..n]);
    }
    // a reset, as a browser's abort sends
    stream.set_zero_linger().unwrap();
    drop(stream);

    assert!(
        nektar.flm.stream_ended(PATIENCE).await,
        "FLM kept streaming after the page went away"
    );
    assert_eq!(nektar.flm.disconnects(), 1);
    let scheduler = eventually("the request is counted as cancelled", async || {
        let health = call(&nektar, "GET", "/health", None, &[]).await.json();
        let scheduler = health["scheduler"].clone();
        found_if(scheduler["cancelled"] == 1, scheduler)
    })
    .await;
    assert_eq!(scheduler["active"], 0);
}

// ------------------------------------------------------------------ other routes and guards

#[tokio::test]
async fn api_ps_is_passed_through() {
    let nektar = nektar().await;
    call(
        &nektar,
        "POST",
        "/v1/chat/completions",
        Some(chat_body("hi")),
        &[],
    )
    .await;
    let reply = call(&nektar, "GET", "/api/ps", None, &[]).await;
    assert_eq!(reply.status, 200);
    assert_eq!(reply.json()["models"][0]["name"], "qwen3:0.6b");
}

#[tokio::test]
async fn other_flm_api_routes_are_not_reachable() {
    let nektar = nektar().await;
    let reply = call(
        &nektar,
        "POST",
        "/api/pull",
        Some(json!({"model": "qwen3:8b"})),
        &[],
    )
    .await;
    assert_eq!(reply.status, 405);
}

#[tokio::test]
async fn foreign_origin_is_refused() {
    let nektar = nektar().await;
    let headers = [("Origin", "http://evil.example")];
    let reply = call(
        &nektar,
        "POST",
        "/v1/chat/completions",
        Some(chat_body("hi")),
        &headers,
    )
    .await;
    assert_eq!(reply.status, 403);
    assert!(nektar.flm.last().is_none());
}

#[tokio::test]
async fn the_page_own_origin_is_accepted() {
    let nektar = nektar().await;
    let origin = format!("http://localhost:{}", nektar.port());
    let headers = [("Origin", origin.as_str())];
    let reply = call(
        &nektar,
        "POST",
        "/v1/chat/completions",
        Some(chat_body("hi")),
        &headers,
    )
    .await;
    assert_eq!(reply.status, 200);
}

#[tokio::test]
async fn rebound_host_name_is_refused() {
    let nektar = nektar().await;
    let reply = call(
        &nektar,
        "GET",
        "/health",
        None,
        &[("Host", "evil.example:80")],
    )
    .await;
    assert_eq!(reply.status, 403);
}

#[tokio::test]
async fn page_is_served() {
    let nektar = nektar().await;
    let files = build_page(nektar.dir.path());
    let reply = call(&nektar, "GET", "/", None, &[]).await;
    assert_eq!(reply.status, 200);
    assert_eq!(reply.body, files[0].1);
}

#[tokio::test]
async fn built_assets_are_kept_and_the_page_is_not() {
    let nektar = nektar().await;
    build_page(nektar.dir.path());
    for (path, caching) in [("/", "no-store"), ("/assets/app-1a2b.js", "immutable")] {
        let reply = call(&nektar, "GET", path, None, &[]).await;
        assert_eq!(reply.status, 200, "{path}");
        assert!(
            reply.header("cache-control").unwrap().contains(caching),
            "{path}"
        );
    }
}

#[tokio::test]
async fn the_page_cant_be_framed_and_its_files_arent_guessed_at() {
    let nektar = nektar().await;
    build_page(nektar.dir.path());
    let page = call(&nektar, "GET", "/", None, &[]).await;
    let policy = page.header("content-security-policy").unwrap();
    for rule in [
        "frame-ancestors 'none'",
        "object-src 'none'",
        "base-uri 'none'",
    ] {
        assert!(policy.contains(rule), "{rule} in {policy}");
    }
    assert_eq!(page.header("referrer-policy").unwrap(), "no-referrer");
    for path in ["/", "/assets/app-1a2b.js"] {
        let reply = call(&nektar, "GET", path, None, &[]).await;
        assert_eq!(
            reply.header("x-content-type-options").unwrap(),
            "nosniff",
            "{path}"
        );
    }
}

/// The routes behind `require_page` take what the page sends, and nothing less: every request
/// needs the page's address and its header, a read too, and a change a JSON body as well,
/// whichever route it is. Another site's `<img src>` can't read the answer, but without the
/// header a read would still make the server act: search the web, look up Hugging Face, or
/// fetch FLM's catalog again.
#[tokio::test]
async fn every_page_only_route_is_closed_to_others() {
    let nektar = nektar().await;
    let rebound = [("Host", "evil.example"), ("X-Nektar-UI", "1")];
    let reads = [
        "/web/providers",
        "/web/status",
        "/web/search?q=nektar",
        "/web/page?url=http://127.0.0.1:9/",
        "/sandbox",
        "/flm/models",
        "/flm/models?refresh=1",
        "/flm/pull",
        "/flm/pull?id=x",
        "/flm/remove?model=qwen3:0.6b",
        "/flm/serve",
        "/models/sampling",
        "/remote",
        "/runpod",
        "/runpod/account",
        "/runpod/pods",
        "/trainings",
        "/llama/serve",
        "/llama/models",
        "/llama/files",
        "/llama/hf?repo=a/b",
        "/llama/pull",
        "/llama/pull?id=x",
    ];
    for path in reads {
        let reply = call(&nektar, "GET", path, None, &rebound).await;
        assert_eq!(reply.status, 403, "GET {path} under another name");
        for method in ["GET", "HEAD"] {
            let reply = call(&nektar, method, path, None, &[]).await;
            assert_eq!(
                reply.status, 403,
                "{method} {path} without the page's header"
            );
        }
    }
    let changes = [
        "/web/providers",
        "/sandbox/build",
        "/flm/pull",
        "/flm/remove",
        "/flm/serve/settings",
        "/flm/serve/restart",
        "/remote/settings",
        "/runpod/settings",
        "/runpod/pods",
        "/runpod/pods/x/end",
        "/trainings",
        "/trainings/x/stop",
        "/llama/serve/settings",
        "/llama/serve/restart",
        "/llama/models/add",
        "/llama/models/remove",
        "/llama/models/options",
        "/llama/pull",
    ];
    for path in changes {
        // a JSON body, as `call` sends it, but not the page's header
        let reply = call(&nektar, "POST", path, Some(json!({})), &[]).await;
        assert_eq!(reply.status, 403, "POST {path} without the page's header");
        // the header, but a form's body, which another site can send without asking
        let form = [("X-Nektar-UI", "1"), ("Content-Type", "text/plain")];
        let reply = call_raw(&nektar, "POST", path, Some(b"{}"), &form).await;
        assert_eq!(reply.status, 403, "POST {path} without a JSON body");
    }
    for path in ["/flm/pull?id=x", "/llama/pull?id=x"] {
        let reply = call(&nektar, "DELETE", path, None, &[]).await;
        assert_eq!(reply.status, 403, "DELETE {path} without the page's header");
    }
    // and the page itself is let in: refused, if at all, for what it asked
    let reply = call(&nektar, "GET", "/sandbox", None, &PAGE).await;
    assert_eq!(reply.status, 200);
    let reply = call(&nektar, "POST", "/flm/pull", Some(json!({})), &PAGE).await;
    assert_eq!(reply.status, 400, "{}", reply.text());
}

#[tokio::test]
async fn an_unbuilt_page_says_how_to_build_it() {
    let nektar = nektar().await;
    let reply = call(&nektar, "GET", "/", None, &[]).await;
    assert_eq!(reply.status, 503);
    assert!(reply.text().contains("pnpm --dir web build"));
    // the API still answers
    assert_eq!(call(&nektar, "GET", "/health", None, &[]).await.status, 200);
}

#[tokio::test]
async fn static_files_cannot_escape_their_folder() {
    let nektar = nektar().await;
    build_page(nektar.dir.path());
    fs::write(nektar.dir.path().join("secret.txt"), "secret").unwrap();
    for path in [
        "/../secret.txt",
        "/assets/../../secret.txt",
        "/%2e%2e/secret.txt",
    ] {
        assert_eq!(
            call(&nektar, "GET", path, None, &[]).await.status,
            404,
            "{path}"
        );
    }
}

// ------------------------------------------------------------------ the GPU, shared with ComfyUI

/// A stand-in ComfyUI: its queue, busy or not, and the GPU memory its models hold, which
/// `POST /free` gives back.
#[derive(Clone, Default)]
struct FakeComfy {
    state: std::sync::Arc<std::sync::Mutex<ComfyState>>,
    url: String,
}

#[derive(Default)]
struct ComfyState {
    busy: bool,
    /// how often its queue was asked for
    asked: usize,
    vram: u64,
    frees: usize,
    /// the jobs queued, as sent
    prompts: Vec<Value>,
    /// a job queued stays in the queue
    hold: bool,
    /// the websocket tells the last job's node and steps
    progress: bool,
    /// the picture it makes is a large one
    large: bool,
    /// what was taken off the queue, and interrupted
    deleted: Vec<Value>,
    interrupted: Vec<Value>,
    /// the pictures put in its input folder: the form's fields, and the file's name and bytes
    uploads: Vec<(Value, String, Vec<u8>)>,
    /// LoraManager's list of LoRAs, when it has LoraManager; and what the list was asked
    loras: Option<Vec<Value>>,
    lora_asks: Vec<String>,
    /// LoRA files added to those it has from the start, and how often /object_info was asked
    added_loras: Vec<String>,
    info_asks: usize,
}

/// The LoRA files the stand-in ComfyUI has, as its LoRA loader lists them.
const COMFY_LORAS: [&str; 4] = [
    "krea 2/style/FieldHush_SoloLoRA_Kr2v1.safetensors",
    "krea 2/fictional/CrunchyBanana_Character_Jenny2.safetensors",
    "ZiT/ZIMAGE_jenny_zit.safetensors",
    "mystery_jenny.safetensors",
];

/// What LoraManager says of those LoRAs: two for Krea 2, one for another base model, and one
/// whose base model it doesn't know; and one the stand-in ComfyUI doesn't have.
fn lora_manager_list() -> Vec<Value> {
    vec![
        json!({"file_name": "FieldHush_SoloLoRA_Kr2v1", "model_name": "FieldHush SoloLoRA",
               "base_model": "Krea 2", "folder": "krea 2/style", "tags": ["illustration", "style"],
               "civitai": {"trainedWords": ["FieldHush style"]}, "notes": "", "usage_tips": "{}",
               "exclude": false}),
        json!({"file_name": "CrunchyBanana_Character_Jenny2",
               "model_name": "[KREA2] Fictional Character - Jenny", "base_model": "Krea 2",
               "folder": "krea 2/fictional", "tags": ["woman", "character"],
               "civitai": {"trainedWords": ["woman"]}, "notes": "Best in close ups.",
               "usage_tips": "{\"strength\": 0.8}", "exclude": false}),
        json!({"file_name": "ZIMAGE_jenny_zit", "model_name": "Jenny ZIT",
               "base_model": "ZImageTurbo", "folder": "ZiT", "tags": ["character"],
               "civitai": {}, "notes": "", "usage_tips": "{}", "exclude": false}),
        json!({"file_name": "mystery_jenny", "model_name": "mystery_jenny",
               "base_model": "Unknown", "folder": "", "tags": [], "civitai": {}, "notes": "",
               "usage_tips": "{}", "exclude": false}),
        json!({"file_name": "Jenny_gone_krea2", "model_name": "Jenny, deleted",
               "base_model": "Krea 2", "folder": "", "tags": [], "civitai": {}, "notes": "",
               "usage_tips": "{}", "exclude": false}),
    ]
}

/// A page of LoraManager's list, as `query` asks: those of its base models whose name, title
/// (or tags, with search_tags) have each word searched for.
fn lora_manager_page(loras: &[Value], query: &str) -> Value {
    let url = reqwest::Url::parse(&format!("http://comfy/?{query}")).unwrap();
    let pairs: Vec<(String, String)> = url.query_pairs().into_owned().collect();
    let asked = |key: &str| pairs.iter().find(|(k, _)| k == key).map(|(_, v)| v.clone());
    let bases: Vec<&String> = pairs
        .iter()
        .filter(|(k, _)| k == "base_model")
        .map(|(_, v)| v)
        .collect();
    let search = asked("search").unwrap_or_default().to_lowercase();
    let tags = asked("search_tags").as_deref() == Some("true");
    let found: Vec<Value> = loras
        .iter()
        .filter(|lora| bases.is_empty() || bases.iter().any(|b| lora["base_model"] == b.as_str()))
        .filter(|lora| {
            let mut text = format!("{} {}", lora["file_name"], lora["model_name"]);
            if tags {
                text.push_str(&lora["tags"].to_string());
            }
            let text = text.to_lowercase();
            search.split_whitespace().all(|word| text.contains(word))
        })
        .cloned()
        .collect();
    json!({"items": found, "total": found.len(), "page": 1, "page_size": 100, "total_pages": 1})
}

/// A PNG of 64×48, for its size to be read.
fn png_picture() -> Vec<u8> {
    let mut png = std::io::Cursor::new(Vec::new());
    image::RgbaImage::new(64, 48)
        .write_to(&mut png, image::ImageFormat::Png)
        .unwrap();
    png.into_inner()
}

/// A noisy PNG of 1600×900, megabytes as ComfyUI's are.
fn large_picture() -> Vec<u8> {
    let mut seed = 9u32;
    let noisy = image::RgbImage::from_fn(1600, 900, |_, _| {
        seed = seed.wrapping_mul(1_103_515_245).wrapping_add(12345);
        let [a, b, c, _] = seed.to_le_bytes();
        image::Rgb([a, b, c])
    });
    let mut png = std::io::Cursor::new(Vec::new());
    noisy.write_to(&mut png, image::ImageFormat::Png).unwrap();
    png.into_inner()
}

impl FakeComfy {
    async fn start() -> (Self, tokio::task::JoinHandle<()>) {
        use axum::extract::State;
        use axum::routing::{get, post};
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let comfy = Self {
            url: format!("http://{}", listener.local_addr().unwrap()),
            ..Self::default()
        };
        let app = axum::Router::new()
            .route(
                "/queue",
                get(|State(comfy): State<Self>| async move {
                    let mut state = comfy.state.lock().unwrap();
                    state.asked += 1;
                    let running = if state.busy {
                        json!([[0, "a-prompt", {}, {}, []]])
                    } else {
                        json!([])
                    };
                    // a job taken off the queue is no longer listed
                    let taken_off = |id: &str| {
                        state.deleted.iter().any(|body| {
                            body["delete"].as_array().is_some_and(|ids| ids.iter().any(|d| d == id))
                        })
                    };
                    let pending: Vec<Value> = if state.hold {
                        (1..=state.prompts.len())
                            .map(|n| format!("job-{n}"))
                            .filter(|id| !taken_off(id))
                            .enumerate()
                            .map(|(n, id)| json!([n + 1, id, {}, {}, []]))
                            .collect()
                    } else {
                        Vec::new()
                    };
                    axum::Json(json!({"queue_running": running, "queue_pending": pending}))
                })
                .post(|State(comfy): State<Self>, body: String| async move {
                    let body: Value = serde_json::from_str(&body).unwrap();
                    comfy.state.lock().unwrap().deleted.push(body);
                }),
            )
            .route(
                "/prompt",
                post(|State(comfy): State<Self>, body: String| async move {
                    let mut state = comfy.state.lock().unwrap();
                    state.prompts.push(serde_json::from_str(&body).unwrap());
                    axum::Json(json!({"prompt_id": format!("job-{}", state.prompts.len())}))
                }),
            )
            .route(
                "/history/{id}",
                get(|State(comfy): State<Self>, axum::extract::Path(id): axum::extract::Path<String>| async move {
                    if comfy.state.lock().unwrap().hold {
                        return axum::Json(json!({}));
                    }
                    let images = json!([{"filename": "nektar_00001_.png", "subfolder": "", "type": "output"}]);
                    let mut history = serde_json::Map::new();
                    history.insert(id, json!({"status": {"status_str": "success", "completed": true},
                                              "outputs": {"9": {"images": images}}}));
                    axum::Json(Value::Object(history))
                }),
            )
            .route(
                "/view",
                get(|State(comfy): State<Self>| async move {
                    let large = comfy.state.lock().unwrap().large;
                    if large { large_picture() } else { png_picture() }
                }),
            )
            .route(
                "/upload/image",
                post(|State(comfy): State<Self>, mut form: axum::extract::Multipart| async move {
                    let mut fields = serde_json::Map::new();
                    let (mut name, mut bytes) = (String::new(), Vec::new());
                    while let Some(field) = form.next_field().await.unwrap() {
                        let key = field.name().unwrap_or_default().to_owned();
                        if key == "image" {
                            name = field.file_name().unwrap_or_default().to_owned();
                            bytes = field.bytes().await.unwrap().to_vec();
                        } else {
                            fields.insert(key, json!(field.text().await.unwrap()));
                        }
                    }
                    let answer = json!({"name": name, "subfolder": fields["subfolder"], "type": "input"});
                    comfy.state.lock().unwrap().uploads.push((Value::Object(fields), name, bytes));
                    axum::Json(answer)
                }),
            )
            .route(
                "/ws",
                get(|ws: axum::extract::ws::WebSocketUpgrade, State(comfy): State<Self>| async move {
                    ws.on_upgrade(move |socket| comfy.tell_progress(socket))
                }),
            )
            .route(
                "/interrupt",
                post(|State(comfy): State<Self>, body: String| async move {
                    let body: Value = serde_json::from_str(&body).unwrap();
                    comfy.state.lock().unwrap().interrupted.push(body);
                }),
            )
            .route(
                "/free",
                post(|State(comfy): State<Self>| async move {
                    let mut state = comfy.state.lock().unwrap();
                    state.frees += 1;
                    state.vram = 0;
                }),
            )
            .route(
                "/object_info",
                get(|State(comfy): State<Self>| async move {
                    let mut state = comfy.state.lock().unwrap();
                    state.info_asks += 1;
                    let mut loras: Vec<&str> = COMFY_LORAS.to_vec();
                    loras.extend(state.added_loras.iter().map(String::as_str));
                    axum::Json(json!({
                        "CLIPTextEncode": {"input": {"required": {
                            "text": ["STRING", {"multiline": true}], "clip": ["CLIP"]}}},
                        "SaveImage": {"input": {"required": {"images": ["IMAGE"]}}},
                        "LoadImage": {"input": {"required": {
                            "image": [["example.png"], {"image_upload": true}]}}},
                        "ImageStitch": {"input": {"required": {"image1": ["IMAGE"]},
                                                  "optional": {"image2": ["IMAGE"]}}},
                        "LoraLoader": {"input": {"required": {"lora_name": [loras]}}},
                        "Lora Stacker (LoraManager)": {"input": {"required": {
                            "text": ["AUTOCOMPLETE_TEXT_LORAS", {}]}}},
                    }))
                }),
            )
            .route(
                "/api/lm/loras/list",
                get(|State(comfy): State<Self>, axum::extract::RawQuery(query): axum::extract::RawQuery| async move {
                    let query = query.unwrap_or_default();
                    let mut state = comfy.state.lock().unwrap();
                    state.lora_asks.push(query.clone());
                    match &state.loras {
                        Some(loras) => Ok(axum::Json(lora_manager_page(loras, &query))),
                        None => Err(axum::http::StatusCode::NOT_FOUND),
                    }
                }),
            )
            .route(
                "/system_stats",
                get(|State(comfy): State<Self>| async move {
                    let vram = comfy.state.lock().unwrap().vram;
                    axum::Json(json!({"devices": [{"name": "cuda:0", "torch_vram_total": vram}]}))
                }),
            )
            .with_state(comfy.clone());
        let task = tokio::spawn(async move {
            axum::serve(listener, app).await.unwrap();
        });
        (comfy, task)
    }

    /// Once `progress` is set and a job is queued: that the job is on node 6, and 3 of its 20
    /// steps are done.
    async fn tell_progress(self, mut socket: axum::extract::ws::WebSocket) {
        use axum::extract::ws::Message;
        let job = loop {
            let jobs = {
                let state = self.state.lock().unwrap();
                state.prompts.len() * usize::from(state.progress)
            };
            if jobs > 0 {
                break format!("job-{jobs}");
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        };
        for message in [
            json!({"type": "executing", "data": {"node": "6", "prompt_id": job}}),
            json!({"type": "progress", "data": {"value": 3, "max": 20, "node": "6", "prompt_id": job}}),
        ] {
            let _ = socket.send(Message::Text(message.to_string().into())).await;
        }
        while let Some(Ok(_)) = socket.recv().await {}
    }

    fn set_busy(&self, busy: bool, vram: u64) {
        let mut state = self.state.lock().unwrap();
        state.busy = busy;
        state.vram = vram;
    }

    fn frees(&self) -> usize {
        self.state.lock().unwrap().frees
    }

    /// How often it was asked for its queue.
    fn asked(&self) -> usize {
        self.state.lock().unwrap().asked
    }
}

/// A nektar with llama.cpp and ComfyUI sharing the GPU, as `sharing` (the config's lines) says.
async fn nektar_sharing_the_gpu(sharing: &str) -> (Nektar, FakeLlama, FakeComfy) {
    let (comfy, _task) = FakeComfy::start().await;
    let config = format!("[llama_server]\ncomfyui = \"{}\"\n{sharing}", comfy.url);
    let (nektar, llama) = nektar_with_llama(Options {
        config_file: Some(Box::leak(config.into_boxed_str())),
        ..Options::default()
    })
    .await;
    (nektar, llama, comfy)
}

#[tokio::test]
async fn handing_over_a_chat_waits_for_comfyui_s_work_then_frees_its_models() {
    let (nektar, llama, comfy) = nektar_sharing_the_gpu("hand_over = true\n").await;
    comfy.set_busy(true, 8 << 30);
    let (reply, ()) = tokio::join!(
        call(
            &nektar,
            "POST",
            "/v1/chat/completions",
            Some(llama_chat("gemma-4-26b-a4b")),
            &[],
        ),
        async {
            // the chat has asked for its work, and asked again
            eventually("ComfyUI is asked again", async || comfy.asked() >= 4).await;
            assert!(llama.loads().is_empty(), "no load while ComfyUI works");
            assert_eq!(comfy.frees(), 0);
            comfy.set_busy(false, 8 << 30);
        }
    );
    assert_eq!(reply.status, 200, "{}", reply.text());
    assert_eq!(content_of(&reply), "Hello from llama");
    let states: Vec<Value> = sse_events(&reply)
        .iter()
        .filter(|event| event["object"] == "nektar.load")
        .map(|event| event["state"].clone())
        .collect();
    assert_eq!(states, ["waiting", "loading", "loaded"]);
    assert_eq!(sse_events(&reply)[0]["for"], "ComfyUI");
    assert_eq!(comfy.frees(), 1, "ComfyUI freed its models before the load");
    assert_eq!(llama.loads(), ["gemma-4-26b-a4b"]);

    // loaded, and ComfyUI idle: the next chat neither waits nor frees anything
    let reply = call(
        &nektar,
        "POST",
        "/v1/chat/completions",
        Some(llama_chat("gemma-4-26b-a4b")),
        &[],
    )
    .await;
    assert_eq!(content_of(&reply), "Hello from llama");
    assert_eq!(comfy.frees(), 1);
}

#[tokio::test]
async fn handing_over_comfyui_gets_the_gpu_once_the_reply_being_written_ends() {
    let (nektar, llama, _comfy) = nektar_sharing_the_gpu("hand_over = true\n").await;
    llama.set_loaded("gemma-4-26b-a4b");
    llama.set_reply_pause(Duration::from_millis(200));
    let (chat_ended, (freed, free_ended)) = tokio::join!(
        async {
            let reply = call(
                &nektar,
                "POST",
                "/v1/chat/completions",
                Some(llama_chat("gemma-4-26b-a4b")),
                &[],
            )
            .await;
            assert_eq!(content_of(&reply), "Hello from llama");
            std::time::Instant::now()
        },
        async {
            // once the reply is on its way
            eventually("llama.cpp is asked", async || !llama.requests().is_empty()).await;
            let freed = call(&nektar, "POST", "/gpu/free", None, &[]).await;
            (freed, std::time::Instant::now())
        }
    );
    assert_eq!(freed.status, 200, "{}", freed.text());
    assert_eq!(freed.json(), json!({"freed": true}));
    assert!(free_ended >= chat_ended, "the reply ended first");
    assert_eq!(llama.unloads(), ["gemma-4-26b-a4b"]);
    assert!(llama.loaded().is_empty());
}

#[tokio::test]
async fn side_by_side_neither_waits_for_the_other() {
    let (nektar, llama, comfy) = nektar_sharing_the_gpu("").await;
    comfy.set_busy(true, 8 << 30);
    let reply = call(
        &nektar,
        "POST",
        "/v1/chat/completions",
        Some(llama_chat("gemma-4-26b-a4b")),
        &[],
    )
    .await;
    assert_eq!(content_of(&reply), "Hello from llama");
    assert!(
        sse_events(&reply)
            .iter()
            .all(|event| event["state"] != "waiting"),
        "{}",
        reply.text()
    );
    assert_eq!(comfy.frees(), 0);

    let freed = call(&nektar, "POST", "/gpu/free", None, &[]).await;
    assert_eq!(freed.json(), json!({"freed": false}));
    assert!(llama.unloads().is_empty());
    assert_eq!(llama.loaded(), ["gemma-4-26b-a4b"]);
}

/// A page that is left sends its last saves at once: the older one of an entry, still on its way,
/// mustn't end after the newer.
#[tokio::test]
async fn saves_of_one_entry_are_made_in_the_order_they_came() {
    let nektar = nektar().await;
    let save = async |name: String| {
        let skill = json!({"name": name, "description": "", "text": "x".repeat(200_000),
                           "updated": 1, "files": []});
        let skill = skill.to_string().into_bytes();
        let path = "/store/skills/one";
        sent(nektar.server.addr, "PUT", path, Some(&skill), &PAGE).await
    };
    for round in 0..10 {
        let mut saves = Vec::new();
        for n in 0..6 {
            // each as soon as the one before it is sent, which is still being saved
            saves.push(save(format!("round {round}, save {n}")).await);
        }
        for saved in saves {
            let saved = in_time("a save", answer_on(saved)).await;
            assert_eq!(saved.status, 204, "{}", saved.text());
        }
        let skills = call(&nektar, "GET", "/store/skills", None, &PAGE)
            .await
            .json();
        assert_eq!(skills[0]["name"], format!("round {round}, save 5"));
    }
}

// ------------------------------------------------------------------ web search

/// A stand-in SearXNG: healthy, with one answer, a duplicate result and a non-web link. Its
/// general engines are bing and brave. It keeps the query strings of the searches it is sent.
/// Searched for pictures (`engines=bing+images`), it finds three, with their thumbnails at
/// `pics.test`, which it serves itself: a PNG, one too large to keep, and a page. For "gallery"
/// it finds eight, of which the first and the fourth have no thumbnail. Yahoo, asked alone,
/// doesn't answer.
async fn fake_searx() -> (
    String,
    tokio::task::JoinHandle<()>,
    std::sync::Arc<std::sync::Mutex<Vec<String>>>,
) {
    use axum::routing::get;
    let searches = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
    let seen = searches.clone();
    let app = axum::Router::new()
        .route("/healthz", get(|| async { "OK" }))
        .route(
            "/config",
            get(|| async {
                axum::Json(json!({"engines": [
                    {"name": "brave", "categories": ["general", "web"], "enabled": true},
                    {"name": "bing", "categories": ["general", "web"], "enabled": true},
                    {"name": "bing images", "categories": ["images"], "enabled": true},
                    {"name": "yahoo", "categories": ["general"], "enabled": false},
                ]}))
            }),
        )
        .route(
            "/thumb/{name}",
            get(|axum::extract::Path(name): axum::extract::Path<String>| async move {
                use axum::http::header::CONTENT_TYPE;
                match name.as_str() {
                    "castle.png" => ([(CONTENT_TYPE, "image/png")], png_picture()),
                    // a picture each, by its number
                    name if name.starts_with("gallery") => {
                        let mut picture = png_picture();
                        picture.extend(name.as_bytes());
                        ([(CONTENT_TYPE, "image/png")], picture)
                    }
                    "huge.jpg" => ([(CONTENT_TYPE, "image/jpeg")], vec![0xff; 2 << 20]),
                    _ => ([(CONTENT_TYPE, "text/html")], b"<html>not a picture</html>".to_vec()),
                }
            }),
        )
        .route(
            "/search",
            get(move |uri: axum::http::Uri, headers: axum::http::HeaderMap| async move {
                let query = uri.query().unwrap_or("").to_owned();
                seen.lock().unwrap().push(query.clone());
                if query.contains("engines=bing+images") {
                    let port = headers
                        .get(axum::http::header::HOST)
                        .and_then(|h| h.to_str().ok())
                        .and_then(|h| h.rsplit(':').next())
                        .unwrap_or_default()
                        .to_owned();
                    let thumb = |name: &str| format!("http://pics.test:{port}/thumb/{name}");
                    if query.contains("q=gallery") {
                        let picture = |n: usize| {
                            let name = if n == 1 || n == 4 { "page.html".to_owned() } else { format!("gallery{n}.png") };
                            json!({"title": format!("Picture {n}"), "url": "https://example.com/gallery",
                                   "img_src": format!("https://example.com/{n}.png"),
                                   "thumbnail_src": thumb(&name), "engine": "bing images"})
                        };
                        return axum::Json(json!({
                            "results": (1..=8).map(picture).collect::<Vec<_>>(),
                            "unresponsive_engines": [],
                        }));
                    }
                    return axum::Json(json!({
                        "results": [
                            {"title": "Kalmar  slott", "url": "https://example.com/kalmar",
                             "img_src": "https://example.com/kalmar.jpg", "thumbnail_src": thumb("castle.png"),
                             "resolution": "1600 x 1067", "img_format": "jpeg", "engine": "bing images"},
                            {"title": "Too large", "url": "https://example.com/huge",
                             "img_src": "https://example.com/huge.jpg", "thumbnail_src": thumb("huge.jpg"),
                             "engine": "bing images"},
                            {"title": "A page", "url": "https://example.com/page",
                             "img_src": "https://example.com/page.jpg", "thumbnail_src": thumb("page.html"),
                             "engine": "bing images"},
                        ],
                        "unresponsive_engines": [],
                    }));
                }
                // more results than one page of Nektar's: 1 to 8, then 7 to 14, then no more
                if query.contains("q=many") {
                    let numbers = match query.split("pageno=").nth(1) {
                        None => 1..=8,
                        Some("2") => 7..=14,
                        Some(_) => return axum::Json(json!({"results": [], "unresponsive_engines": []})),
                    };
                    let result = |n| json!({"title": format!("Result {n}"), "content": "",
                                            "url": format!("https://example.com/{n}"), "engine": "brave"});
                    return axum::Json(json!({
                        "results": numbers.map(result).collect::<Vec<_>>(),
                        "answers": ["42"],
                        "unresponsive_engines": [],
                    }));
                }
                if query.ends_with("engines=yahoo") {
                    return axum::Json(json!({
                        "results": [],
                        "unresponsive_engines": [["yahoo", "too many requests"]],
                    }));
                }
                axum::Json(json!({
                    "results": [
                        {"title": "First  <b>result</b>", "url": "https://example.com/a",
                         "content": "About   a", "engine": "brave", "publishedDate": "2026-11-30T08:00:00"},
                        {"title": "Again", "url": "https://example.com/a", "content": "", "engine": "bing"},
                        {"title": "Mail", "url": "mailto:someone@example.com", "content": "", "engine": "bing"},
                        {"title": "Second", "url": "https://example.org/b", "content": "About b", "engine": "bing"},
                    ],
                    "answers": ["42", {"answer": "forty-two"}, "more"],
                    "unresponsive_engines": [["duckduckgo", "CAPTCHA"]],
                }))
            }),
        );
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    let task = tokio::spawn(async move {
        axum::serve(listener, app).await.unwrap();
    });
    (url, task, searches)
}

/// A stand-in SearXNG whose thumbnails are at `pics.test`, and Nektar asking it: its address
/// and the searches it was sent.
async fn searching_pictures() -> (
    Nektar,
    tokio::task::JoinHandle<()>,
    std::sync::Arc<std::sync::Mutex<Vec<String>>>,
) {
    let (searx, task, searches) = fake_searx().await;
    let address: std::net::SocketAddr = searx.trim_start_matches("http://").parse().unwrap();
    let nektar = nektar_with(Options {
        searx: Some(searx),
        web_resolve: vec![("pics.test".to_owned(), address)],
        ..Options::default()
    })
    .await;
    (nektar, task, searches)
}

#[tokio::test]
async fn an_image_search_keeps_the_thumbnails_with_the_chat_and_the_model_may_look_at_them() {
    use sha2::Digest as _;
    let (nektar, _task, searches) = searching_pictures().await;
    let castle = hex::encode(sha2::Sha256::digest(png_picture()));
    let id = &castle[..8];
    let flm = &nektar.flm;
    flm.call_tool("search", json!({"query": "Kalmar slott", "kind": "images"}));
    flm.call_tool("view_image", json!({"picture": id}));
    flm.call_tool("view_image", json!({"picture": "ffffffff"}));
    // a model that sees pictures, without the sandbox
    let settings = json!({"model": "qwen3.6-hauhau:35b-a3b", "web": true});
    let start = turn_request(
        "chat",
        question("q1", None, "Show me Kalmar slott"),
        "r1",
        settings,
    );
    let started = call(&nektar, "POST", "/turns", Some(start), &PAGE).await;
    assert_eq!(started.status, 200, "{}", started.text());
    let reply = finished_reply(&nektar, "chat", "r1").await;

    // SearXNG asked for pictures, with safe search and the engines named
    let asked = searches.lock().unwrap().clone();
    let images = asked
        .iter()
        .find(|q| q.contains("engines=bing+images"))
        .unwrap();
    assert!(images.contains("safesearch=1"), "{images}");
    // with the category, SearXNG would ask every image engine it has on besides those named
    assert!(!images.contains("categories="), "{images}");

    // one picture kept: the others' thumbnails were too large, or no picture
    let steps = reply["steps"].as_array().unwrap();
    let search = &steps[0];
    assert_eq!(
        (&search["kind"], &search["state"]),
        (&json!("imagesearch"), &json!("ok")),
        "{search}"
    );
    assert_eq!(
        search["pictures"],
        json!([{"id": id, "title": "Kalmar slott", "page": "https://example.com/kalmar",
                "image": "https://example.com/kalmar.jpg", "size": [1600, 1067],
                "engine": "bing images", "thumb": castle}])
    );
    let kept = call(
        &nektar,
        "GET",
        &format!("/store/attachments/{castle}"),
        None,
        &PAGE,
    )
    .await;
    assert_eq!(kept.status, 200);

    // the model looked at it by its id; an id no search gave is refused
    assert_eq!(steps[1]["kind"], "view");
    assert_eq!(steps[1]["state"], "ok", "{}", steps[1]);
    assert_eq!(steps[1]["picture"], id);
    assert_eq!(steps[1]["title"], "Kalmar slott");
    assert_eq!(steps[1]["hash"], castle);
    assert_eq!(steps[2]["state"], "err");

    let told = tool_answers(&nektar);
    assert!(
        told[0].starts_with(&format!(
            "Image search \"Kalmar slott\": 1 picture, shown to the user as a grid in your reply. \
             You have their titles, not the pictures.\n{id}: Kalmar slott (1600×1067), on \
             https://example.com/kalmar; picture https://example.com/kalmar.jpg\nTo look at some \
             of them yourself, call view_image with an id"
        )),
        "{}",
        told[0]
    );
    assert!(
        told[1].starts_with(&format!(
            "picture {id} (\"Kalmar slott\") (64×48), shown to you"
        )),
        "{}",
        told[1]
    );
    assert!(
        told[2].starts_with(
            "Error: No picture an image search found in this chat has the id ffffffff"
        ),
        "{}",
        told[2]
    );
    // the tools: search with its kind, and view_image for the pictures found alone
    let tools = last_with_tools(&nektar)["tools"].clone();
    let tool = |name: &str| {
        tools
            .as_array()
            .unwrap()
            .iter()
            .find(|t| t["function"]["name"] == name)
            .cloned()
            .unwrap()
    };
    assert_eq!(
        tool("search")["function"]["parameters"]["properties"]["kind"]["enum"],
        json!(["web", "images"])
    );
    assert_eq!(
        tool("view_image")["function"]["parameters"]["required"],
        json!(["picture"])
    );
    // the picture it looked at went to it after the round
    let sent = last_with_tools(&nektar).to_string();
    assert!(
        sent.contains("data:image/png;base64,"),
        "the picture wasn't sent"
    );

    // a later answer may look at it again, by the same id
    flm.call_tool("view_image", json!({"picture": id}));
    let settings = json!({"model": "qwen3.6-hauhau:35b-a3b", "web": true});
    let start = turn_request(
        "chat",
        question("q2", Some("r1"), "Look again"),
        "r2",
        settings,
    );
    let started = call(&nektar, "POST", "/turns", Some(start), &PAGE).await;
    assert_eq!(started.status, 200, "{}", started.text());
    let again = finished_reply(&nektar, "chat", "r2").await;
    assert_eq!(again["steps"][0]["state"], "ok", "{again}");
    let told = tool_answers(&nektar);
    assert!(
        told.iter()
            .any(|t| t.contains("1 picture, shown to the user as a grid then")),
        "{told:?}"
    );

    // the thumbnail goes with the chat
    let deleted = call(&nektar, "DELETE", "/store/conversations/chat", None, &PAGE).await;
    assert_eq!(deleted.status, 204, "{}", deleted.text());
    let gone = call(
        &nektar,
        "GET",
        &format!("/store/attachments/{castle}"),
        None,
        &PAGE,
    )
    .await;
    assert_eq!(gone.status, 404);
}

#[tokio::test]
async fn search_has_no_kind_without_searxng_and_a_model_that_can_t_see_isn_t_offered_view_image() {
    let (searxng, _task, _searches) = searching_pictures().await;
    // turned off: an image search says so
    let saved = call(
        &searxng,
        "POST",
        "/web/providers",
        Some(json!({"off": ["searxng/bing images"], "on": []})),
        &PAGE,
    )
    .await;
    assert_eq!(saved.status, 200, "{}", saved.text());
    let listed = saved.json()["searxng"]["imageEngines"].clone();
    assert_eq!(
        listed,
        json!([{"name": "bing images", "group": "Image search", "on": false, "default": true, "named": false}])
    );
    searxng
        .flm
        .call_tool("search", json!({"query": "Kalmar", "kind": "images"}));
    let reply = asked_with_web(&searxng, "q1", None, "r1").await;
    assert_eq!(reply["steps"][0]["state"], "err");
    assert_eq!(
        reply["steps"][0]["err"],
        "no image search engine is turned on in Settings"
    );
    // the model in asked_with_web can't see pictures
    let tools = last_with_tools(&searxng)["tools"].to_string();
    assert!(tools.contains("\"images\""), "{tools}");
    assert!(!tools.contains("view_image"), "{tools}");

    // without SearXNG: DuckDuckGo searches pages alone
    let plain = nektar().await;
    plain
        .flm
        .call_tool("search", json!({"query": "Kalmar", "kind": "images"}));
    let reply = asked_with_web(&plain, "q1", None, "r1").await;
    assert_eq!(reply["steps"][0]["kind"], "imagesearch");
    assert!(
        reply["steps"][0]["err"]
            .as_str()
            .unwrap()
            .starts_with("searching for pictures needs SearXNG")
    );
    let tools = last_with_tools(&plain)["tools"].to_string();
    assert!(!tools.contains("\"kind\""), "{tools}");
}

#[tokio::test]
async fn the_model_may_name_one_of_the_search_engines_turned_on() {
    let (nektar, _task, searches) = searching_pictures().await;
    let flm = &nektar.flm;
    flm.call_tool("search", json!({"query": "one", "engine": "Brave"}));
    // an engine for pictures finds them, though the call doesn't say so
    flm.call_tool("search", json!({"query": "two", "engine": "bing images"}));
    // yahoo is off
    flm.call_tool("search", json!({"query": "three", "engine": "yahoo"}));
    let reply = asked_with_web(&nektar, "q1", None, "r1").await;
    let steps = reply["steps"].as_array().unwrap();
    assert_eq!(steps[0]["kind"], "search");
    assert_eq!(steps[0]["engine"], "Brave");
    assert_eq!(steps[0]["state"], "ok", "{}", steps[0]);
    assert_eq!(steps[1]["kind"], "imagesearch");
    assert_eq!(steps[1]["engine"], "bing images");
    assert_eq!(steps[1]["state"], "ok", "{}", steps[1]);
    assert_eq!(steps[2]["state"], "err");
    assert_eq!(
        steps[2]["err"],
        "no search engine named \"yahoo\" is turned on: those for pages are bing, brave"
    );
    let asked = searches.lock().unwrap().clone();
    assert_eq!(asked.len(), 2, "{asked:?}");
    assert!(asked[0].ends_with("engines=brave"), "{asked:?}");
    assert!(asked[1].ends_with("engines=bing+images"), "{asked:?}");
    let engine = |nektar: &Nektar| {
        let tools = last_with_tools(nektar)["tools"].clone();
        let search = tools.as_array().unwrap().iter();
        let mut search = search.filter(|t| t["function"]["name"] == "search");
        search.next().unwrap()["function"]["parameters"]["properties"]["engine"].clone()
    };
    assert_eq!(
        engine(&nektar)["enum"],
        json!(["bing", "brave", "bing images"])
    );

    // Settings' switches are those offered, and one that doesn't answer says why
    let choices = json!({"off": ["searxng/bing", "searxng/bing images"], "on": ["searxng/yahoo"]});
    let saved = call(&nektar, "POST", "/web/providers", Some(choices), &PAGE).await;
    assert_eq!(saved.status, 200, "{}", saved.text());
    flm.call_tool("search", json!({"query": "four", "engine": "yahoo"}));
    let reply = asked_with_web(&nektar, "q2", Some("r1"), "r2").await;
    assert_eq!(
        reply["steps"][0]["err"],
        "yahoo didn't answer: too many requests"
    );
    assert_eq!(engine(&nektar)["enum"], json!(["brave", "yahoo"]));

    // without SearXNG there are none to name
    let plain = self::nektar().await;
    plain
        .flm
        .call_tool("search", json!({"query": "five", "engine": "brave"}));
    let reply = asked_with_web(&plain, "q1", None, "r1").await;
    assert_eq!(
        reply["steps"][0]["err"],
        "choosing a search engine needs SearXNG, and it doesn't answer"
    );
    assert!(engine(&plain).is_null());
}

#[tokio::test]
async fn an_engine_asked_only_when_named_is_left_out_of_the_other_searches() {
    let (nektar, _task, searches) = searching_pictures().await;
    let choose = async |choices: Value| {
        let saved = call(&nektar, "POST", "/web/providers", Some(choices), &PAGE).await;
        assert_eq!(saved.status, 200, "{}", saved.text());
        saved.json()
    };
    let named = json!(["searxng/yahoo", "searxng/bing", "searxng/bing images"]);
    let saved = choose(json!({"off": [], "on": ["searxng/yahoo"], "named": named})).await;
    assert_eq!(saved["named"], named);
    assert_eq!(
        saved["searxng"]["engines"][0],
        json!({"name": "bing", "on": true, "default": true, "named": true})
    );
    assert_eq!(saved["searxng"]["imageEngines"][0]["named"], true);

    let flm = &nektar.flm;
    flm.call_tool("search", json!({"query": "one"}));
    flm.call_tool("search", json!({"query": "two", "engine": "bing"}));
    flm.call_tool("search", json!({"query": "three", "kind": "images"}));
    let reply = asked_with_web(&nektar, "q1", None, "r1").await;
    let steps = reply["steps"].as_array().unwrap();
    assert_eq!(steps[0]["state"], "ok", "{}", steps[0]);
    assert_eq!(steps[1]["state"], "ok", "{}", steps[1]);
    assert_eq!(
        steps[2]["err"],
        "every image search engine on is asked only when named: bing images"
    );
    let asked = searches.lock().unwrap().clone();
    assert_eq!(asked.len(), 2, "{asked:?}");
    assert!(asked[0].ends_with("engines=brave"), "{asked:?}");
    assert!(asked[1].ends_with("engines=bing"), "{asked:?}");
    // the model is told which they are
    let tools = last_with_tools(&nektar)["tools"].to_string();
    assert!(
        tools.contains("and only then: bing, yahoo, bing images."),
        "{tools}"
    );

    // named, but turned off: off
    choose(json!({"off": ["searxng/bing"], "on": [], "named": ["searxng/bing"]})).await;
    flm.call_tool("search", json!({"query": "four", "engine": "bing"}));
    let reply = asked_with_web(&nektar, "q2", Some("r1"), "r2").await;
    assert_eq!(
        reply["steps"][0]["err"],
        "no search engine named \"bing\" is turned on: those for pages are brave"
    );

    // DuckDuckGo asked directly has no name to ask it by
    let wrong = json!({"off": [], "named": ["duckduckgo"]});
    let refused = call(&nektar, "POST", "/web/providers", Some(wrong), &PAGE).await;
    assert_eq!(refused.status, 400);
}

#[tokio::test]
async fn an_image_search_finds_as_many_as_the_model_asks_for() {
    let (nektar, _task, searches) = searching_pictures().await;
    let settings = json!({"imageResults": 4});
    let saved = call(&nektar, "PUT", "/store/settings", Some(settings), &PAGE).await;
    assert_eq!(saved.status, 204, "{}", saved.text());
    let flm = &nektar.flm;
    let gallery = |more: Value| {
        let mut args = json!({"query": "gallery", "kind": "images"});
        args.as_object_mut()
            .unwrap()
            .extend(more.as_object().unwrap().clone());
        args
    };
    flm.call_tool("search", gallery(json!({"count": 2})));
    flm.call_tool("search", gallery(json!({"count": "2", "page": 2})));
    flm.call_tool("search", gallery(json!({"count": 30})));
    let reply = asked_with_web(&nektar, "q1", None, "r1").await;
    let steps = reply["steps"].as_array().unwrap();
    let titles = |step: &Value| -> Vec<String> {
        let pictures = step["pictures"].as_array().unwrap().iter();
        pictures
            .map(|p| p["title"].as_str().unwrap().to_owned())
            .collect()
    };
    // the next ones stand in for those with no thumbnail, and the second page goes on after them
    assert_eq!(titles(&steps[0]), ["Picture 2", "Picture 3"]);
    assert_eq!(titles(&steps[1]), ["Picture 5", "Picture 6"]);
    assert_eq!(
        (&steps[0]["count"], &steps[1]["count"]),
        (&json!(2), &json!(2))
    );
    // no more than Settings has
    assert_eq!(steps[2]["count"], 4);
    assert_eq!(
        titles(&steps[2]),
        ["Picture 2", "Picture 3", "Picture 5", "Picture 6"]
    );
    let told = tool_answers(&nektar);
    assert!(
        told[0].contains("2 pictures, shown to the user"),
        "{}",
        told[0]
    );
    // SearXNG's one page had them all
    assert_eq!(searches.lock().unwrap().len(), 2);
    let tools = last_with_tools(&nektar)["tools"].to_string();
    assert!(
        tools.contains("how many pictures to find and show, 1 to 4"),
        "{tools}"
    );

    // one that doesn't say asks for as many as Settings has, less those with no thumbnail
    flm.call_tool("search", gallery(json!({"query": "gallery again"})));
    let reply = asked_with_web(&nektar, "q2", Some("r1"), "r2").await;
    assert_eq!(reply["steps"][0].get("count"), None);
    assert_eq!(titles(&reply["steps"][0]), ["Picture 2", "Picture 3"]);
}

#[tokio::test]
async fn the_model_may_ask_for_more_pages_of_a_search() {
    let (nektar, _task, searches) = searching_pictures().await;
    let flm = &nektar.flm;
    flm.call_tool("search", json!({"query": "many"}));
    flm.call_tool("search", json!({"query": "many", "page": 2}));
    // a number written as text is one all the same
    flm.call_tool("search", json!({"query": "many", "page": "3"}));
    let reply = asked_with_web(&nektar, "q1", None, "r1").await;
    let steps = reply["steps"].as_array().unwrap();
    // the first page is kept as a search always was
    assert_eq!(steps[0].get("page"), None);
    assert_eq!(steps[1]["page"], 2);
    assert_eq!(steps[2]["page"], 3);
    // each result once: those left over from SearXNG's first page before its second's
    assert_eq!(steps[0]["results"], json!([1, 2, 3, 4, 5, 6]));
    assert_eq!(steps[1]["results"], json!([7, 8, 9, 10, 11, 12]));
    assert_eq!(steps[2]["results"], json!([13, 14]));
    let sources = reply["sources"].as_array().unwrap();
    let named: Vec<_> = sources
        .iter()
        .map(|s| s["title"].as_str().unwrap())
        .collect();
    let wanted: Vec<String> = (1..=14).map(|n| format!("Result {n}")).collect();
    assert_eq!(named, wanted);
    let told = tool_answers(&nektar);
    assert!(told[0].starts_with("Direct answer: 42\n\nResults for \"many\":\n\n[1] Result 1"));
    assert!(told[1].starts_with("Results for \"many\", page 2:\n\n[7] Result 7"));
    let asked = searches.lock().unwrap().clone();
    assert_eq!(asked.len(), 3, "{asked:?}");
    assert!(!asked[0].contains("pageno="), "{asked:?}");
    assert!(asked[1].ends_with("pageno=2"), "{asked:?}");
    assert!(asked[2].ends_with("pageno=3"), "{asked:?}");

    // past the last page, or the most there are; and pictures have pages too
    flm.call_tool("search", json!({"query": "many", "page": 4}));
    flm.call_tool("search", json!({"query": "many", "page": 11}));
    flm.call_tool(
        "search",
        json!({"query": "Kalmar", "kind": "images", "page": 2}),
    );
    let reply = asked_with_web(&nektar, "q2", Some("r1"), "r2").await;
    let steps = reply["steps"].as_array().unwrap();
    assert_eq!(
        (&steps[0]["state"], &steps[0]["results"]),
        (&json!("ok"), &json!([]))
    );
    assert_eq!(steps[1]["err"], "a search has pages 1 to 10, not 11");
    assert_eq!(
        (&steps[2]["kind"], &steps[2]["page"]),
        (&json!("imagesearch"), &json!(2))
    );
    assert_eq!(
        (&steps[2]["state"], &steps[2]["pictures"]),
        (&json!("ok"), &json!([]))
    );
    let told = tool_answers(&nektar).join("\n");
    assert!(
        told.contains("No more results for \"many\": page 4 is past the last."),
        "{told}"
    );
    assert!(
        told.contains("Image search \"Kalmar\", page 2: no more pictures"),
        "{told}"
    );

    // DuckDuckGo's page is read once: what it had and wasn't shown is all the more there is
    let (duckduckgo, asked, _task) = fake_duckduckgo(false).await;
    let plain = nektar_with(Options {
        duckduckgo,
        ..Options::default()
    })
    .await;
    plain.flm.call_tool("search", json!({"query": "a"}));
    plain
        .flm
        .call_tool("search", json!({"query": "a", "page": 2}));
    let reply = asked_with_web(&plain, "q1", None, "r1").await;
    assert_eq!(reply["steps"][0]["results"], json!([1]));
    assert_eq!(reply["steps"][1]["state"], "ok");
    assert_eq!(reply["steps"][1]["results"], json!([]));
    assert_eq!(asked.load(std::sync::atomic::Ordering::SeqCst), 1);
}

#[tokio::test]
async fn web_search_uses_searxng_when_it_answers() {
    let (searx, _task, _searches) = fake_searx().await;
    let nektar = nektar_with(Options {
        searx: Some(searx),
        ..Options::default()
    })
    .await;

    let status = call(&nektar, "GET", "/web/status", None, &PAGE).await;
    assert_eq!(status.status, 200);
    assert_eq!(status.json(), json!({"search": true, "engine": "searxng"}));

    let found = call(&nektar, "GET", "/web/search?q=the+answer&n=5", None, &PAGE).await;
    assert_eq!(found.status, 200);
    let found = found.json();
    assert_eq!(found["q"], "the answer");
    assert_eq!(found["answers"], json!(["42", "forty-two"]));
    let urls: Vec<&str> = found["results"]
        .as_array()
        .unwrap()
        .iter()
        .map(|r| r["url"].as_str().unwrap())
        .collect();
    assert_eq!(urls, ["https://example.com/a", "https://example.org/b"]);
    assert_eq!(found["results"][0]["date"], "2026-11-30");
    assert_eq!(found["results"][1]["date"], Value::Null);
}

#[tokio::test]
async fn settings_list_the_search_engines_and_turn_them_off_one_by_one() {
    let (searx, _task, searches) = fake_searx().await;
    let nektar = nektar_with(Options {
        searx: Some(searx.clone()),
        ..Options::default()
    })
    .await;
    let providers = call(&nektar, "GET", "/web/providers", None, &PAGE)
        .await
        .json();
    assert_eq!(
        providers["searxng"],
        json!({"address": searx, "answers": true, "engines": [
            {"name": "bing", "on": true, "default": true, "named": false},
            {"name": "brave", "on": true, "default": true, "named": false},
            {"name": "yahoo", "on": false, "default": false, "named": false},
        ], "imageEngines": [
            {"name": "bing images", "group": "Image search", "on": true, "default": true, "named": false},
        ]})
    );
    assert_eq!(providers["duckduckgo"], json!({"on": true, "paused": null}));
    assert_eq!(providers["using"], "searxng");
    assert_eq!(providers["last"], Value::Null);

    // all engines on: SearXNG chooses
    call(&nektar, "GET", "/web/search?q=one", None, &PAGE).await;
    assert!(!searches.lock().unwrap()[0].contains("engines="));
    let last = call(&nektar, "GET", "/web/providers", None, &PAGE)
        .await
        .json()["last"]
        .clone();
    assert_eq!(last["provider"], "searxng");
    assert_eq!(last["engines"], json!({"bing": 3, "brave": 1}));
    assert_eq!(
        last["unresponsive"],
        json!([{"name": "duckduckgo", "reason": "CAPTCHA"}])
    );

    let off = json!({"off": ["searxng/bing"]});
    let saved = call(&nektar, "POST", "/web/providers", Some(off), &PAGE).await;
    assert_eq!(saved.status, 200);
    assert_eq!(
        saved.json()["searxng"]["engines"][0],
        json!({"name": "bing", "on": false, "default": true, "named": false})
    );
    assert_eq!(saved.json()["off"], json!(["searxng/bing"]));
    call(&nektar, "GET", "/web/search?q=two", None, &PAGE).await;
    assert!(searches.lock().unwrap()[1].ends_with("engines=brave"));

    // an engine SearXNG has off itself, turned on: asked by name
    let choices = json!({"off": ["searxng/bing"], "on": ["searxng/yahoo"]});
    let saved = call(&nektar, "POST", "/web/providers", Some(choices), &PAGE).await;
    assert_eq!(
        saved.json()["searxng"]["engines"][2],
        json!({"name": "yahoo", "on": true, "default": false, "named": false})
    );
    assert_eq!(saved.json()["on"], json!(["searxng/yahoo"]));
    call(&nektar, "GET", "/web/search?q=three", None, &PAGE).await;
    assert!(searches.lock().unwrap()[2].ends_with("engines=brave%2Cyahoo"));

    // every engine off, and DuckDuckGo: nothing to search with
    let off = json!({"off": ["searxng/bing", "searxng/brave", "duckduckgo"]});
    call(&nektar, "POST", "/web/providers", Some(off), &PAGE).await;
    assert_eq!(
        call(&nektar, "GET", "/web/status", None, &PAGE)
            .await
            .json(),
        json!({"search": false, "engine": null})
    );
    let refused = call(&nektar, "GET", "/web/search?q=four", None, &PAGE).await;
    assert_eq!(refused.status, 502);
    assert!(
        refused.json()["error"]
            .as_str()
            .unwrap()
            .contains("Settings")
    );
    assert_eq!(searches.lock().unwrap().len(), 3);
}

#[tokio::test]
async fn the_same_search_again_soon_gets_the_results_found_before() {
    let (searx, _task, searches) = fake_searx().await;
    let nektar = nektar_with(Options {
        searx: Some(searx),
        ..Options::default()
    })
    .await;
    let search = |path: &'static str| call(&nektar, "GET", path, None, &PAGE);
    let first = search("/web/search?q=the+answer&n=5").await.json();
    assert_eq!(first["results"].as_array().unwrap().len(), 2);
    // the same words, whatever their case and spacing
    let again = search("/web/search?q=The++ANSWER+&n=5").await.json();
    assert_eq!(again["results"], first["results"]);
    assert_eq!(searches.lock().unwrap().len(), 1);

    // another query, or another number of results, is searched for
    search("/web/search?q=another&n=5").await;
    search("/web/search?q=the+answer&n=3").await;
    assert_eq!(searches.lock().unwrap().len(), 3);

    // a change of engines in Settings: found again with them
    let off = json!({"off": ["searxng/bing"]});
    call(&nektar, "POST", "/web/providers", Some(off), &PAGE).await;
    search("/web/search?q=the+answer&n=5").await;
    assert_eq!(searches.lock().unwrap().len(), 4);
}

#[tokio::test]
async fn turning_search_providers_off_is_for_the_page_only_and_checked() {
    let nektar = nektar().await;
    let off = json!({"off": ["duckduckgo"]});
    let page_change = [PAGE[0], ("Content-Type", "application/json")];
    assert_eq!(
        call(&nektar, "POST", "/web/providers", Some(off.clone()), &[])
            .await
            .status,
        403
    );
    let wrong = [
        json!({"off": ["google"]}),
        json!({"off": "duckduckgo"}),
        json!({}),
        json!({"off": [], "on": ["duckduckgo"]}),
    ];
    for wrong in wrong {
        let answer = call(&nektar, "POST", "/web/providers", Some(wrong), &page_change).await;
        assert_eq!(answer.status, 400);
    }
    let saved = call(&nektar, "POST", "/web/providers", Some(off), &page_change).await;
    assert_eq!(saved.json()["duckduckgo"]["on"], false);
    assert_eq!(saved.json()["searxng"], Value::Null);
    assert_eq!(saved.json()["using"], Value::Null);
}

/// A stand-in DuckDuckGo at `{url}/html/` and `{url}/lite/`: results, or only its bot check.
/// It counts the searches it is sent.
async fn fake_duckduckgo(
    bot_check: bool,
) -> (
    Vec<String>,
    std::sync::Arc<std::sync::atomic::AtomicUsize>,
    tokio::task::JoinHandle<()>,
) {
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};

    use axum::http::StatusCode;
    use axum::response::Html;
    use axum::routing::post;
    let searches = Arc::new(AtomicUsize::new(0));
    let counted = searches.clone();
    let answer = move || {
        let counted = counted.clone();
        async move {
            counted.fetch_add(1, Ordering::SeqCst);
            if bot_check {
                let page =
                    r#"<div class="anomaly-modal">Unfortunately, bots use DuckDuckGo too.</div>"#;
                (StatusCode::ACCEPTED, Html(page))
            } else {
                let page = r##"<div class="result">
                    <a class="result__a" href="//duckduckgo.com/l/?uddg=https%3A%2F%2Fexample.com%2Fa">A result</a>
                    <a class="result__snippet" href="#">About a</a></div>"##;
                (StatusCode::OK, Html(page))
            }
        }
    };
    let app = axum::Router::new()
        .route("/html/", post(answer.clone()))
        .route("/lite/", post(answer));
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    let task = tokio::spawn(async move {
        axum::serve(listener, app).await.unwrap();
    });
    (
        vec![format!("{url}/html/"), format!("{url}/lite/")],
        searches,
        task,
    )
}

#[tokio::test]
async fn web_search_reads_duckduckgo_without_searxng() {
    let (pages, searches, _task) = fake_duckduckgo(false).await;
    let nektar = nektar_with(Options {
        duckduckgo: pages,
        ..Options::default()
    })
    .await;
    let found = call(&nektar, "GET", "/web/search?q=a&n=5", None, &PAGE).await;
    assert_eq!(found.status, 200, "{}", found.text());
    assert_eq!(found.json()["results"][0]["url"], "https://example.com/a");
    assert_eq!(found.json()["results"][0]["snippet"], "About a");
    assert_eq!(searches.load(std::sync::atomic::Ordering::SeqCst), 1);
}

#[tokio::test]
async fn a_search_the_user_stops_is_saved_stopped() {
    // a search engine that takes the request and never answers
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let held = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
    let taken = held.clone();
    tokio::spawn(async move {
        while let Ok((socket, _)) = listener.accept().await {
            taken.lock().unwrap().push(socket);
        }
    });
    let nektar = nektar_with(Options {
        duckduckgo: vec![format!("http://127.0.0.1:{port}/html/")],
        ..Options::default()
    })
    .await;
    nektar
        .flm
        .call_tool("search", json!({"query": "hummingbirds"}));
    let settings = json!({"model": "qwen3:0.6b", "web": true});
    let start = turn_request("chat", question("q1", None, "Search."), "r1", settings);
    let started = call(&nektar, "POST", "/turns", Some(start), &PAGE).await;
    assert_eq!(started.status, 200, "{}", started.text());
    let turn = started.json()["turn"].as_str().unwrap().to_owned();
    let asked = async || !held.lock().unwrap().is_empty();
    eventually("the search engine is asked", asked).await;

    let stopped = call(&nektar, "POST", &format!("/turns/{turn}/stop"), None, &PAGE).await;
    assert_eq!(stopped.status, 204);
    let reply = finished_reply(&nektar, "chat", "r1").await;
    assert_eq!(reply["finish"], "aborted");
    let step = &reply["steps"][0];
    assert_eq!(
        (&step["kind"], &step["q"], &step["state"]),
        (&json!("search"), &json!("hummingbirds"), &json!("stopped")),
        "{step}"
    );
    assert_eq!(reply["content"], "");
    all_quiet(&nektar).await;

    // the next question's request has the search, though the reply said nothing
    let settings = json!({"model": "qwen3:0.6b"});
    let asked = question("q2", Some("r1"), "What did you look for?");
    let start = turn_request("chat", asked, "r2", settings.clone());
    let started = call(&nektar, "POST", "/turns", Some(start), &PAGE).await;
    assert_eq!(started.status, 200, "{}", started.text());
    finished_reply(&nektar, "chat", "r2").await;
    all_quiet(&nektar).await;
    let asked_with = |last: &str| {
        let sent = nektar.flm.requests();
        let messages = sent
            .iter()
            .filter_map(|r| r["messages"].as_array())
            .rfind(|m| {
                let text = m.last().and_then(|m| m["content"].as_str());
                text.is_some_and(|text| text.starts_with(last))
            });
        messages.expect("the request was sent").clone()
    };
    let stopped_search = |sent: &[Value]| {
        let at = sent.iter().position(|m| m["role"] == "tool").unwrap();
        let call = &sent[at - 1]["tool_calls"][0]["function"];
        assert_eq!(call["name"], "search");
        assert_eq!(call["arguments"], r#"{"query":"hummingbirds"}"#);
        assert_eq!(sent[at]["content"], "The user stopped it.");
        assert_eq!(sent[at + 1]["role"], "user", "{sent:?}");
    };
    stopped_search(&asked_with("What did you look for?"));

    // and so does a summary's
    let start = turn_request(
        "chat",
        question("q3", Some("r2"), "And now?"),
        "r3",
        settings,
    );
    let started = call(&nektar, "POST", "/turns", Some(start), &PAGE).await;
    assert_eq!(started.status, 200, "{}", started.text());
    finished_reply(&nektar, "chat", "r3").await;
    all_quiet(&nektar).await;
    let compact = summary_request("chat", "compact", None);
    let started = call(&nektar, "POST", "/turns", Some(compact), &PAGE).await;
    assert_eq!(started.status, 200, "{}", started.text());
    all_quiet(&nektar).await;
    stopped_search(&asked_with("Summarize the conversation so far"));
}

#[tokio::test]
async fn after_duckduckgos_bot_check_search_is_off_for_a_while() {
    let (pages, searches, _task) = fake_duckduckgo(true).await;
    let nektar = nektar_with(Options {
        duckduckgo: pages,
        ..Options::default()
    })
    .await;
    // both pages are asked, and both answer with the bot check
    let first = call(&nektar, "GET", "/web/search?q=a", None, &PAGE).await;
    assert_eq!(first.status, 502);
    let error = first.json()["error"].as_str().unwrap().to_owned();
    assert!(error.contains("bot check"), "{error}");
    assert!(error.contains("web search is off for 5 minutes"), "{error}");
    assert_eq!(searches.load(std::sync::atomic::Ordering::SeqCst), 2);

    // the next search doesn't ask again
    let second = call(&nektar, "GET", "/web/search?q=b", None, &PAGE).await;
    assert_eq!(second.status, 502);
    assert!(
        second.json()["error"]
            .as_str()
            .unwrap()
            .contains("web search is off")
    );
    assert_eq!(searches.load(std::sync::atomic::Ordering::SeqCst), 2);
}

#[tokio::test]
async fn web_search_without_searxng_is_duckduckgo() {
    let nektar = nektar().await;
    let status = call(&nektar, "GET", "/web/status", None, &PAGE).await;
    assert_eq!(status.json()["engine"], "duckduckgo");
}

#[tokio::test]
async fn web_search_wants_a_query_and_numbers() {
    let nektar = nektar().await;
    for path in [
        "/web/search?q=++",
        "/web/search?q=x&n=many",
        "/web/page?url=x&max=lots",
    ] {
        let reply = call(&nektar, "GET", path, None, &PAGE).await;
        assert_eq!(reply.status, 400, "{path}");
        assert!(reply.json()["error"].is_string(), "{path}");
    }
    let reply = call(&nektar, "GET", "/web/elsewhere", None, &PAGE).await;
    assert_eq!(reply.status, 404);
}

#[tokio::test]
async fn web_page_refuses_this_machine_and_the_local_network() {
    let nektar = nektar().await;
    let own = format!("http://127.0.0.1:{}/health", nektar.port());
    for address in [
        own.as_str(),
        "http://localhost:8790/",
        "http://192.168.1.1/",
        "http://[::1]/",
        "http://169.254.169.254/latest/meta-data/",
        "file:///etc/passwd",
    ] {
        let path = format!(
            "/web/page?url={}",
            percent_encoding::utf8_percent_encode(address, percent_encoding::NON_ALPHANUMERIC)
        );
        let reply = call(&nektar, "GET", &path, None, &PAGE).await;
        assert_eq!(reply.status, 400, "{address}: {}", reply.text());
    }
}

#[tokio::test]
async fn web_search_is_only_for_the_page() {
    let nektar = nektar().await;
    let port = nektar.port();
    let other_port = format!("127.0.0.1:{}", port + 1);
    let foreign_origin = format!("http://127.0.0.1:{}", port + 1);
    let cases: [&[(&str, &str)]; 4] = [
        &[("Host", "evil.example"), ("X-Nektar-UI", "1")],
        &[("Host", other_port.as_str()), ("X-Nektar-UI", "1")],
        &[("Origin", foreign_origin.as_str()), ("X-Nektar-UI", "1")],
        &[],
    ];
    for headers in cases {
        let reply = call(&nektar, "GET", "/web/status", None, headers).await;
        assert_eq!(reply.status, 403, "{headers:?}");
    }
    let reply = call(
        &nektar,
        "GET",
        "/web/status",
        None,
        &[("Host", &format!("localhost:{port}")), ("X-Nektar-UI", "1")],
    )
    .await;
    assert_eq!(reply.status, 200);
}

#[tokio::test]
async fn a_name_the_config_allows_reaches_the_page_and_the_api_as_a_proxy_forwards_it() {
    let nektar = nektar_with(Options {
        allowed_hosts: vec!["nektar.example.dev".to_owned()],
        ..Options::default()
    })
    .await;
    // as a reverse proxy on this machine forwards the page's requests: over https, port 443
    let proxied = [
        ("Host", "nektar.example.dev"),
        ("Origin", "https://nektar.example.dev"),
        ("X-Nektar-UI", "1"),
    ];
    let reply = call(&nektar, "GET", "/store/settings", None, &proxied).await;
    assert_eq!(reply.status, 200, "{}", reply.text());
    let reply = call(&nektar, "GET", "/web/status", None, &proxied).await;
    assert_eq!(reply.status, 200);
    let reply = call(&nektar, "GET", "/v1/models", None, &proxied).await;
    assert_eq!(reply.status, 200);
    // the page itself (not built in the tests: 503, not refused)
    let page = call(&nektar, "GET", "/", None, &[("Host", "nektar.example.dev")]).await;
    assert_ne!(page.status, 403);

    // another name, another site's page, or the allowed name under another one, still not
    let refused: [&[(&str, &str)]; 4] = [
        &[("Host", "evil.example"), ("X-Nektar-UI", "1")],
        &[
            ("Host", "nektar.example.dev"),
            ("Origin", "https://evil.example"),
            ("X-Nektar-UI", "1"),
        ],
        &[
            ("Host", "nektar.example.dev.evil.example"),
            ("X-Nektar-UI", "1"),
        ],
        &[
            ("Host", "nektar.example.dev"),
            ("Origin", "https://nektar.example.dev:8443"),
            ("X-Nektar-UI", "1"),
        ],
    ];
    for headers in refused {
        let reply = call(&nektar, "GET", "/store/settings", None, headers).await;
        assert_eq!(reply.status, 403, "{headers:?}");
    }
    let reply = call(
        &nektar,
        "GET",
        "/v1/models",
        None,
        &[("Host", "evil.example")],
    )
    .await;
    assert_eq!(reply.status, 403);
    let chat = json!({"model": "qwen3:0.6b", "messages": [{"role": "user", "content": "hi"}]});
    let reply = call(
        &nektar,
        "POST",
        "/v1/chat/completions",
        Some(chat),
        &[
            ("Host", "nektar.example.dev"),
            ("Origin", "https://evil.example"),
        ],
    )
    .await;
    assert_eq!(reply.status, 403);

    // without the setting, the name is refused as any other
    let plain = nektar_with(Options::default()).await;
    let reply = call(&plain, "GET", "/store/settings", None, &proxied).await;
    assert_eq!(reply.status, 403);
}

/// An address of this machine's other than loopback, which a test can call it at as another
/// machine would; none where there's no route out. Nothing is sent: a UDP socket only picks the
/// address it would send from.
fn own_address() -> Option<IpAddr> {
    let socket = std::net::UdpSocket::bind((Ipv4Addr::UNSPECIFIED, 0)).ok()?;
    socket.connect(("192.0.2.1", 9)).ok()?;
    let ip = socket.local_addr().ok()?.ip();
    (!ip.is_loopback() && !ip.is_unspecified()).then_some(ip)
}

#[tokio::test]
async fn served_on_every_interface_other_machines_reach_the_api_but_not_the_page_s_routes() {
    let own = own_address();
    let nektar = nektar_with(Options {
        listen: Some(Ipv4Addr::UNSPECIFIED.into()),
        allowed_hosts: own.iter().map(ToString::to_string).collect(),
        ..Options::default()
    })
    .await;
    // this machine still has all of it, on loopback, where the server says it is
    let url = nektar.server.url();
    assert!(url.starts_with("http://127.0.0.1:"), "{url}");
    let reply = call(
        &nektar,
        "GET",
        "/store/settings",
        None,
        &[("X-Nektar-UI", "1")],
    )
    .await;
    assert_eq!(reply.status, 200);

    let Some(ip) = own else {
        eprintln!("no address but loopback: another machine's calls aren't tried");
        return;
    };
    let at = SocketAddr::new(ip, nektar.port());
    let host = at.to_string();
    // from another machine, with an app's key only
    let reply = call_at(at, "GET", "/v1/models", None, &[("Host", &host)]).await;
    assert_eq!(reply.status, 401, "{}", reply.text());
    let reply = call_at(at, "GET", "/health", None, &[("Host", &host)]).await;
    assert_eq!(reply.status, 401);
    let auth = bearer(&nektar, "Phone", &[]).await;
    let keyed = [("Host", host.as_str()), ("Authorization", auth.as_str())];
    let reply = call_at(at, "GET", "/v1/models", None, &keyed).await;
    assert_eq!(reply.status, 200, "{}", reply.text());
    let reply = call_at(at, "GET", "/health", None, &keyed).await;
    assert_ne!(reply.status, 401);
    // the page's routes, under the allowed name and with the page's header: still not
    for path in ["/store/settings", "/web/status"] {
        let reply = call_at(
            at,
            "GET",
            path,
            None,
            &[("Host", &host), ("X-Nektar-UI", "1")],
        )
        .await;
        assert_eq!(reply.status, 403, "{path}");
    }
    // a name the config doesn't allow, as on loopback
    let reply = call_at(at, "GET", "/v1/models", None, &[("Host", "evil.example")]).await;
    assert_eq!(reply.status, 403);

    // by default nothing answers there
    let plain = nektar_with(Options::default()).await;
    assert!(TcpStream::connect((ip, plain.port())).await.is_err());
}

#[tokio::test]
async fn the_page_is_remote_under_a_name_the_config_allows_and_local_under_this_machine_s_own() {
    let nektar = nektar_with(Options {
        allowed_hosts: vec!["nektar.example.dev".to_owned()],
        ..Options::default()
    })
    .await;
    build_page(nektar.dir.path());
    let proxied = [("Host", "nektar.example.dev")];
    let own_name = format!("localhost:{}", nektar.port());
    let own = [("Host", own_name.as_str())];

    // what the desktop app asks before it opens a window on a server elsewhere, as the page
    let as_page = [("Host", "nektar.example.dev"), ("X-Nektar-UI", "1")];
    let reply = call(&nektar, "GET", "/server", None, &as_page).await;
    assert_eq!(reply.status, 200, "{}", reply.text());
    // through the proxy, anything else needs an app's key
    assert_eq!(
        call(&nektar, "GET", "/server", None, &proxied).await.status,
        401
    );
    assert_eq!(reply.json()["place"], "remote");
    assert!(reply.json()["hostname"].is_string());
    for headers in [&own[..], &[]] {
        let reply = call(&nektar, "GET", "/server", None, headers).await;
        assert_eq!(reply.json()["place"], "local", "{headers:?}");
    }
    let reply = call(&nektar, "GET", "/server", None, &[("Host", "evil.example")]).await;
    assert_eq!(reply.status, 403);

    // the page says so itself, before any script runs, so the bird is blue from the start
    let page = call(&nektar, "GET", "/", None, &proxied).await;
    assert!(
        page.text().contains("<html data-place=\"remote\""),
        "{}",
        page.text()
    );
    for headers in [&own[..], &[]] {
        let page = call(&nektar, "GET", "/", None, headers).await;
        assert!(!page.text().contains("data-place"), "{headers:?}");
    }
}

// ------------------------------------------------------------------ the Responses API

#[tokio::test]
async fn responses_stream_as_responses_events() {
    let nektar = nektar().await;
    let body = json!({
        "model": "qwen3:0.6b", "instructions": "Be brief.", "stream": true,
        "input": [{"type": "message", "role": "user", "content": [{"type": "input_text", "text": "hi"}]}],
        "tools": [{"type": "custom", "name": "apply_patch", "description": "Patch."}],
    });
    let reply = call(&nektar, "POST", "/v1/responses", Some(body), &[]).await;
    assert_eq!(reply.status, 200, "{}", reply.text());
    assert_eq!(reply.header("content-type"), Some("text/event-stream"));
    let events = sse_events(&reply);
    let kinds: Vec<&str> = events.iter().map(|e| e["type"].as_str().unwrap()).collect();
    assert_eq!(kinds.first(), Some(&"response.created"));
    assert_eq!(kinds.last(), Some(&"response.completed"));
    let response = &events.last().unwrap()["response"];
    assert_eq!(response["output"][0]["summary"][0]["text"], "Let me think.");
    assert_eq!(response["output"][1]["content"][0]["text"], "Hello there!");
    assert!(response["usage"]["total_tokens"].as_u64().unwrap() > 0);

    // FLM got a chat request.
    let sent = nektar.flm.last().unwrap();
    assert_eq!(
        sent["messages"][0],
        json!({"role": "system", "content": "Be brief."})
    );
    assert_eq!(
        sent["messages"][1],
        json!({"role": "user", "content": "hi"})
    );
    assert_eq!(sent["tools"][0]["function"]["name"], "apply_patch");
    assert_eq!(sent["stream_options"]["include_usage"], true);
}

#[tokio::test]
async fn responses_without_streaming_answer_one_response() {
    let nektar = nektar().await;
    let body = json!({"model": "qwen3:0.6b", "input": "hi"});
    let reply = call(&nektar, "POST", "/v1/responses", Some(body), &[]).await;
    assert_eq!(reply.status, 200);
    let response = reply.json();
    assert_eq!(response["object"], "response");
    assert_eq!(response["status"], "completed");
    assert_eq!(response["model"], "qwen3:0.6b");
    assert_eq!(response["output"][1]["content"][0]["text"], "Hello there!");
}

#[tokio::test]
async fn responses_refuse_what_is_not_a_request() {
    let nektar = nektar().await;
    let empty = call_raw(&nektar, "POST", "/v1/responses", Some(b""), &[]).await;
    assert_eq!(empty.status, 400);
    for body in [&b"not json"[..], b"[1, 2]"] {
        let reply = call_raw(&nektar, "POST", "/v1/responses", Some(body), &[]).await;
        assert_eq!(reply.status, 400);
        assert_eq!(reply.json()["error"]["type"], "invalid_request_error");
    }
    assert!(nektar.flm.last().is_none());

    let down = nektar_with(Options {
        flm_url: Some("http://127.0.0.1:9".into()),
        ..Options::default()
    })
    .await;
    let reply = call(
        &down,
        "POST",
        "/v1/responses",
        Some(json!({"input": "hi"})),
        &[],
    )
    .await;
    assert_eq!(reply.status, 502);
    assert_eq!(reply.json()["error"]["type"], "server_error");
}

#[tokio::test]
async fn codex_going_away_stops_flm() {
    let nektar = nektar().await;
    nektar.flm.set_delay(Duration::from_millis(20));
    let _held = nektar.flm.hold_answer(100);
    let body =
        json!({"model": "qwen3:0.6b", "input": "please be slow", "stream": true}).to_string();
    let mut stream = TcpStream::connect(nektar.server.addr).await.unwrap();
    stream
        .write_all(&request_bytes(
            nektar.port(),
            "POST",
            "/v1/responses",
            Some(body.as_bytes()),
            &[],
        ))
        .await
        .unwrap();
    let mut received = Vec::new();
    let mut buffer = [0; 65536];
    while String::from_utf8_lossy(&received)
        .matches("output_text.delta")
        .count()
        < 3
    {
        let n = stream.read(&mut buffer).await.unwrap();
        assert!(n > 0, "the reply ended early");
        received.extend_from_slice(&buffer[..n]);
    }
    stream.set_zero_linger().unwrap();
    drop(stream);
    assert!(
        nektar.flm.stream_ended(PATIENCE).await,
        "FLM kept streaming after Codex went away"
    );
    assert_eq!(nektar.flm.disconnects(), 1);
}

// ------------------------------------------------------------------ the Models section

const PULL_MODEL: &str = "qwen3.6-oga-hipep:27b";
const REMOVE_MODEL: &str = "qwen3:0.6b";
const PAGE: [(&str, &str); 1] = [("X-Nektar-UI", "1")];

/// Makes an app in Settings, offers it these skills, and gives its key as an Authorization
/// header's value: `Bearer nk_...`.
async fn bearer(nektar: &Nektar, name: &str, skills: &[&str]) -> String {
    let made = call(
        nektar,
        "POST",
        "/store/apps",
        Some(json!({"name": name})),
        &PAGE,
    )
    .await;
    assert_eq!(made.status, 200, "{}", made.text());
    let made = made.json();
    let id = made["app"]["id"].as_str().unwrap().to_owned();
    for skill in skills {
        // what's offered already stays: the page sends the whole list
        let listed = call(nektar, "GET", "/store/apps", None, &PAGE).await.json();
        let mut apps: Vec<Value> = listed
            .as_array()
            .unwrap()
            .iter()
            .filter(|app| app["skills"].as_array().unwrap().contains(&json!(skill)))
            .map(|app| app["id"].clone())
            .collect();
        apps.push(json!(id));
        let path = format!("/store/skills/{skill}/apps");
        let offered = call(nektar, "PUT", &path, Some(json!({"apps": apps})), &PAGE).await;
        assert_eq!(offered.status, 204, "{}", offered.text());
    }
    format!("Bearer {}", made["key"].as_str().unwrap())
}

async fn nektar_with_cli() -> Nektar {
    nektar_with(Options {
        flm_cli: true,
        ..Options::default()
    })
    .await
}

impl Nektar {
    fn models_dir(&self) -> PathBuf {
        self.dir.path().join("models")
    }

    /// Has FLM's removal of the small model wait until the file answered is taken away, which is
    /// there once it has begun.
    fn hold_removal(&self) -> PathBuf {
        let sign = self.dir.path().join("removing");
        self.edit_catalog(|models| models["qwen3"]["0.6b"]["fake_remove_held"] = json!(sign));
        sign
    }

    /// Changes the catalog: `change` gets its "models".
    fn edit_catalog(&self, change: impl FnOnce(&mut Value)) {
        let path = self.dir.path().join("model_list.json");
        let mut data: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
        change(&mut data["models"]);
        fs::write(&path, data.to_string()).unwrap();
    }

    async fn picker(&self) -> Vec<String> {
        let models = call(self, "GET", "/v1/models", None, &[]).await.json();
        models["data"]
            .as_array()
            .unwrap()
            .iter()
            .map(|m| m["id"].as_str().unwrap().to_owned())
            .collect()
    }

    async fn library_model(&self, tag: &str) -> Value {
        let listing = call(self, "GET", "/flm/models", None, &PAGE).await.json();
        listing["models"]
            .as_array()
            .unwrap()
            .iter()
            .find(|m| m["tag"] == tag)
            .unwrap()
            .clone()
    }

    async fn start_pull(&self) -> Value {
        let reply = call(
            self,
            "POST",
            "/flm/pull",
            Some(json!({"model": PULL_MODEL})),
            &PAGE,
        )
        .await;
        assert_eq!(reply.status, 202, "{}", reply.text());
        reply.json()
    }

    /// A download's snapshots, until it ends.
    async fn follow_pull(&self, job: &Value) -> Vec<Value> {
        let path = format!("/flm/pull?id={}", job["id"].as_str().unwrap());
        let reply = call(self, "GET", &path, None, &PAGE).await;
        assert_eq!(reply.status, 200);
        sse_events(&reply)
    }

    async fn remove(&self, body: Value) -> Reply {
        call(self, "POST", "/flm/remove", Some(body), &PAGE).await
    }
}

#[tokio::test]
async fn model_library_joins_ready_on_disk_and_loaded_states() {
    let nektar = nektar_with_cli().await;
    let body = with(chat_body("hi"), json!({"stream": false}));
    call(&nektar, "POST", "/v1/chat/completions", Some(body), &[]).await;
    let listing = call(&nektar, "GET", "/flm/models", None, &PAGE).await;
    assert_eq!(listing.status, 200);
    let listing = listing.json();
    assert_eq!(listing["cli_error"], Value::Null);
    assert_eq!(listing["loaded_known"], true);
    let qwen = nektar.library_model("qwen3:0.6b").await;
    assert_eq!(
        (&qwen["installed"], &qwen["loaded"], &qwen["on_disk"]),
        (&json!(true), &json!(true), &json!(true))
    );
    let partial = nektar.library_model(PULL_MODEL).await;
    assert_eq!(partial["vision"], true);
    assert_eq!(partial["on_disk"], true);
    assert_eq!(partial["installed"], false);
    assert_eq!(partial["disk_bytes"], "{}partial".len());
    assert_eq!(listing["disk_bytes"], "{}{}{}partial".len());
    assert!(listing["free_bytes"].as_u64().unwrap() > 0);
    assert_eq!(listing["pull"], Value::Null);
    assert_eq!(listing["pull_error"], Value::Null);
}

#[tokio::test]
async fn chat_picker_uses_the_cli_readiness() {
    let nektar = nektar_with_cli().await;
    // The files are all there, but for a newer FLM: the command says it isn't ready.
    let config = nektar.models_dir().join("Qwen3-0.6B-NPU2/config.json");
    fs::write(config, r#"{"flm_version": "1.0.15"}"#).unwrap();
    assert_eq!(nektar.picker().await, ["qwen3.6-hauhau:35b-a3b"]);
    let qwen = nektar.library_model("qwen3:0.6b").await;
    assert_eq!(qwen["installed"], false);
    assert_eq!(
        qwen["availability_error"],
        "The downloaded config targets FastFlowLM 1.0.15. This installation runs 1.0.14."
    );
}

#[tokio::test]
async fn model_library_shows_the_catalog_when_cli_is_missing() {
    let nektar = nektar().await;
    let listing = call(&nektar, "GET", "/flm/models", None, &PAGE).await;
    assert_eq!(listing.status, 200);
    let listing = listing.json();
    assert!(listing["cli_error"].as_str().unwrap().contains("no-flm"));
    assert!(
        listing["models"]
            .as_array()
            .unwrap()
            .iter()
            .all(|m| m["installed"].is_null())
    );
    assert_eq!(
        nektar.picker().await,
        ["qwen3.6-hauhau:35b-a3b", "qwen3:0.6b"]
    );
}

#[tokio::test]
async fn model_routes_are_only_for_the_page() {
    let nektar = nektar_with_cli().await;
    for headers in [
        [("Host", "example.com"), ("X-Nektar-UI", "1")],
        [("Origin", "https://example.com"), ("X-Nektar-UI", "1")],
    ] {
        for path in ["/flm/models", "/flm/pull", "/flm/remove?model=qwen3%3A0.6b"] {
            assert_eq!(
                call(&nektar, "GET", path, None, &headers).await.status,
                403,
                "{path}"
            );
        }
    }
    let pull = json!({"model": PULL_MODEL});
    assert_eq!(
        call(&nektar, "POST", "/flm/pull", Some(pull.clone()), &[])
            .await
            .status,
        403
    );
    assert_eq!(
        call(&nektar, "DELETE", "/flm/pull?id=missing", None, &[])
            .await
            .status,
        403
    );
    let wrong_type = call_raw(
        &nektar,
        "POST",
        "/flm/pull",
        None,
        &[
            ("X-Nektar-UI", "1"),
            ("Content-Type", "text/plain"),
            ("Content-Length", "0"),
        ],
    )
    .await;
    assert_eq!(wrong_type.status, 403);
    let remove = json!({"model": REMOVE_MODEL});
    assert_eq!(
        call(&nektar, "POST", "/flm/remove", Some(remove.clone()), &[])
            .await
            .status,
        403
    );
    let foreign = [("X-Nektar-UI", "1"), ("Origin", "https://example.com")];
    assert_eq!(
        call(&nektar, "POST", "/flm/remove", Some(remove), &foreign)
            .await
            .status,
        403
    );

    // From the page, but not a model.
    let flag = call(
        &nektar,
        "POST",
        "/flm/pull",
        Some(json!({"model": "--help"})),
        &PAGE,
    )
    .await;
    assert_eq!(flag.status, 404);
    let nothing = call(
        &nektar,
        "POST",
        "/flm/pull",
        Some(json!({"tag": "x"})),
        &PAGE,
    )
    .await;
    assert_eq!(nothing.status, 400);
    assert_eq!(
        call(&nektar, "GET", "/flm/pull", None, &PAGE).await.json(),
        Value::Null
    );
    assert!(nektar.models_dir().join("Qwen3-0.6B-NPU2").is_dir());
}

#[tokio::test]
async fn model_pull_reports_progress_and_updates_picker() {
    let nektar = nektar_with_cli().await;
    let job = nektar.start_pull().await;
    assert_eq!(job["phase"], "downloading");
    let listing = call(&nektar, "GET", "/flm/models", None, &PAGE)
        .await
        .json();
    assert_eq!(listing["pull"]["id"], job["id"]);
    let again = call(
        &nektar,
        "POST",
        "/flm/pull",
        Some(json!({"model": PULL_MODEL})),
        &PAGE,
    )
    .await;
    assert_eq!(again.status, 409);
    assert!(!nektar.picker().await.contains(&PULL_MODEL.to_owned()));

    let events = nektar.follow_pull(&job).await;
    let started = job["bytes_done"].as_u64().unwrap();
    assert!(events.iter().any(|e| {
        let (done, total) = (e["bytes_done"].as_u64().unwrap(), e["bytes_total"].as_u64());
        total.is_some_and(|total| started < done && done < total)
    }));
    assert!(events.iter().all(
        |e| e["bytes_total"].is_null() || e["bytes_done"].as_u64() <= e["bytes_total"].as_u64()
    ));
    let last = events.last().unwrap();
    assert_eq!(last["phase"], "done");
    assert_eq!(last["bytes_done"], 147456);
    assert_eq!(last["bytes_total"], 147456);
    assert!(nektar.picker().await.contains(&PULL_MODEL.to_owned()));
}

#[tokio::test]
async fn model_pull_stop_keeps_the_partial_files_and_a_stale_stop_is_refused() {
    let nektar = nektar_with_cli().await;
    let job = nektar.start_pull().await;
    let path = format!("/flm/pull?id={}", job["id"].as_str().unwrap());
    assert_eq!(
        call(&nektar, "DELETE", &path, None, &PAGE).await.status,
        202
    );
    assert_eq!(
        nektar.follow_pull(&job).await.last().unwrap()["phase"],
        "cancelled"
    );
    assert!(
        nektar
            .models_dir()
            .join("Qwen3.6-27B_gpuep/weights.bin.part")
            .is_file()
    );
    assert!(!nektar.picker().await.contains(&PULL_MODEL.to_owned()));

    let retry = nektar.start_pull().await;
    assert_ne!(retry["id"], job["id"]);
    assert!(retry["bytes_done"].as_u64() >= job["bytes_done"].as_u64());
    assert_eq!(
        call(&nektar, "DELETE", &path, None, &PAGE).await.status,
        404
    );
    assert_eq!(
        nektar.follow_pull(&retry).await.last().unwrap()["phase"],
        "done"
    );
}

#[tokio::test]
async fn model_pull_counts_the_missing_base() {
    let nektar = nektar_with_cli().await;
    nektar.edit_catalog(|models| {
        let target = models["qwen3.6-oga-hipep"]["27b"].clone();
        models["qwen-base"] = json!({"27b": with(target, json!({"name": "Qwen-Base"}))});
        models["qwen3.6-oga-hipep"]["27b"]["base_model"] = json!("qwen-base:27b");
    });
    let job = nektar.start_pull().await;
    let events = nektar.follow_pull(&job).await;
    assert!(
        events
            .iter()
            .any(|e| e["bytes_done"].as_u64() > Some(0) && e["bytes_total"].is_null())
    );
    let last = events.last().unwrap();
    assert_eq!(last["phase"], "done");
    assert_eq!(last["bytes_done"], 294914);
    assert_eq!(last["bytes_total"], 294914);
}

#[tokio::test]
async fn model_pull_reports_incompatibility_when_flm_refuses_the_new_config() {
    let nektar = nektar_with_cli().await;
    nektar.edit_catalog(|models| {
        let target = &mut models["qwen3.6-oga-hipep"]["27b"];
        target["files"] = json!(["config.json"]);
        target["fake_config_version"] = json!("1.0.15");
    });
    fs::remove_file(nektar.models_dir().join("Qwen3.6-27B_gpuep/config.json")).unwrap();
    let job = nektar.start_pull().await;
    let last = nektar.follow_pull(&job).await.pop().unwrap();
    assert_eq!(last["phase"], "incompatible");
    assert!(
        last["message"]
            .as_str()
            .unwrap()
            .contains("downloaded config targets FastFlowLM 1.0.15")
    );
    let model = nektar.library_model(PULL_MODEL).await;
    assert_eq!(model["installed"], false);
    assert_eq!(model["availability_error"], last["message"]);
    let again = call(
        &nektar,
        "POST",
        "/flm/pull",
        Some(json!({"model": PULL_MODEL})),
        &PAGE,
    )
    .await;
    assert_eq!(again.status, 409);
    assert!(!nektar.picker().await.contains(&PULL_MODEL.to_owned()));
}

#[tokio::test]
async fn model_pull_needs_a_fresh_inventory_when_flm_list_fails() {
    let nektar = nektar_with_cli().await;
    nektar.edit_catalog(|models| {
        let target = &mut models["qwen3.6-oga-hipep"]["27b"];
        target["files"] = json!(["config.json"]);
        target["fake_inventory_unavailable"] = json!(true);
    });
    fs::remove_file(nektar.models_dir().join("Qwen3.6-27B_gpuep/config.json")).unwrap();
    let job = nektar.start_pull().await;
    assert_eq!(
        nektar.follow_pull(&job).await.last().unwrap()["phase"],
        "unconfirmed"
    );
    assert!(!nektar.picker().await.contains(&PULL_MODEL.to_owned()));

    fs::remove_file(nektar.models_dir().join(".inventory-unavailable")).unwrap();
    let refreshed = call(&nektar, "GET", "/flm/models?refresh=1", None, &PAGE)
        .await
        .json();
    let model = refreshed["models"]
        .as_array()
        .unwrap()
        .iter()
        .find(|m| m["tag"] == PULL_MODEL)
        .unwrap()
        .clone();
    assert_eq!(model["installed"], true);
    assert!(nektar.picker().await.contains(&PULL_MODEL.to_owned()));
}

#[tokio::test]
async fn model_pull_needs_the_model_ready_after_flm_exits_0() {
    let nektar = nektar_with_cli().await;
    nektar.edit_catalog(|models| {
        models["qwen3.6-oga-hipep"]["27b"]["fake_pull_unready"] = json!(true)
    });
    let job = nektar.start_pull().await;
    let last = nektar.follow_pull(&job).await.pop().unwrap();
    assert_eq!(last["phase"], "failed");
    let message = last["message"].as_str().unwrap();
    assert!(
        message.contains("did not report this model as ready"),
        "{message}"
    );
    assert!(
        message.contains("the file was left incomplete"),
        "{message}"
    );
}

#[tokio::test]
async fn model_pull_keeps_the_integrity_error_in_the_failure() {
    let nektar = nektar_with_cli().await;
    nektar.edit_catalog(|models| {
        models["qwen3.6-oga-hipep"]["27b"]["fake_pull_failure"] = json!(true)
    });
    let folder = nektar.models_dir().join("Qwen3.6-27B_gpuep");
    fs::remove_file(folder.join("config.json")).unwrap();
    fs::remove_file(folder.join("weights.bin.part")).unwrap();
    let job = nektar.start_pull().await;
    let last = nektar.follow_pull(&job).await.pop().unwrap();
    assert_eq!(last["phase"], "failed");
    let message = last["message"].as_str().unwrap();
    assert!(
        message
            .lines()
            .next()
            .unwrap()
            .contains("expected size or hash"),
        "{message}"
    );
    assert!(
        message.contains("[FLM]  Downloaded file size or hash did not match."),
        "{message}"
    );
    assert_eq!(nektar.library_model(PULL_MODEL).await["on_disk"], false);
}

#[tokio::test]
async fn model_removal_names_shared_and_dependent_models_and_keeps_dependants() {
    let nektar = nektar_with_cli().await;
    nektar.edit_catalog(|models| {
        let base = models["qwen3"]["0.6b"].clone();
        models["qwen-shared"] = json!({"0.6b": base.clone()});
        let draft = with(
            base,
            json!({"name": "Qwen-Draft", "base_model": "qwen3:0.6b"}),
        );
        models["qwen-draft"] = json!({"0.6b": draft});
    });
    let draft = nektar.models_dir().join("Qwen-Draft");
    fs::create_dir(&draft).unwrap();
    fs::write(draft.join("config.json"), "{}").unwrap();
    nektar.flm.set_loaded(Some("qwen-shared:0.6b"));

    let preview = call(
        &nektar,
        "GET",
        "/flm/remove?model=qwen3%3A0.6b",
        None,
        &PAGE,
    )
    .await;
    assert_eq!(preview.status, 200, "{}", preview.text());
    let preview = preview.json();
    assert_eq!(
        preview,
        json!({"disk_bytes": 2, "shared": ["qwen-shared:0.6b"], "dependants": ["qwen-draft:0.6b"],
               "loaded": ["qwen-shared:0.6b"]})
    );
    assert_eq!(
        nektar.remove(json!({"model": REMOVE_MODEL})).await.status,
        409
    );
    let confirmed =
        json!({"model": REMOVE_MODEL, "affected_models": ["qwen-shared:0.6b", "qwen-draft:0.6b"]});
    assert_eq!(nektar.remove(confirmed.clone()).await.status, 409);
    let removed = nektar
        .remove(with(confirmed, json!({"loaded": true})))
        .await;
    assert_eq!(removed.status, 200, "{}", removed.text());
    assert_eq!(
        removed.json()["affected"],
        json!(["qwen-draft:0.6b", "qwen-shared:0.6b", "qwen3:0.6b"])
    );
    assert!(!nektar.models_dir().join("Qwen3-0.6B-NPU2").exists());
    assert_eq!(fs::read_to_string(draft.join("config.json")).unwrap(), "{}");
    assert!(!nektar.picker().await.contains(&REMOVE_MODEL.to_owned()));
}

#[tokio::test]
async fn model_removal_refuses_a_chat_or_responses_in_flight() {
    let nektar = nektar_with_cli().await;
    nektar.flm.set_delay(Duration::from_millis(20));
    let requests = [
        ("/v1/chat/completions", chat_body("slow reply")),
        (
            "/v1/responses",
            json!({"model": "qwen3:0.6b", "input": "slow reply", "stream": true}),
        ),
    ];
    for (path, body) in requests {
        let _held = nektar.flm.hold_answer(1);
        let body = body.to_string();
        let mut stream = TcpStream::connect(nektar.server.addr).await.unwrap();
        stream
            .write_all(&request_bytes(
                nektar.port(),
                "POST",
                path,
                Some(body.as_bytes()),
                &[],
            ))
            .await
            .unwrap();
        let mut head = [0; 12];
        stream.read_exact(&mut head).await.unwrap();
        assert_eq!(&head, b"HTTP/1.1 200", "{path}");

        let refused = nektar
            .remove(json!({"model": REMOVE_MODEL, "loaded": true}))
            .await;
        assert_eq!(refused.status, 409, "{path}");
        assert!(
            nektar
                .models_dir()
                .join("Qwen3-0.6B-NPU2/config.json")
                .is_file()
        );
        stream.set_zero_linger().unwrap();
    }
}

#[tokio::test]
async fn model_removal_refuses_new_replies_while_it_runs() {
    let nektar = nektar_with_cli().await;
    let held = nektar.hold_removal();
    let removing = tokio::spawn({
        let port = nektar.port();
        let addr = nektar.server.addr;
        async move {
            let body = json!({"model": REMOVE_MODEL}).to_string();
            let mut stream = TcpStream::connect(addr).await.unwrap();
            stream
                .write_all(&request_bytes(
                    port,
                    "POST",
                    "/flm/remove",
                    Some(body.as_bytes()),
                    &PAGE,
                ))
                .await
                .unwrap();
            let mut raw = Vec::new();
            stream.read_to_end(&mut raw).await.unwrap();
            String::from_utf8_lossy(&raw).into_owned()
        }
    });
    eventually("the removal has begun", async || held.exists()).await;
    let pull = call(
        &nektar,
        "POST",
        "/flm/pull",
        Some(json!({"model": PULL_MODEL})),
        &PAGE,
    )
    .await;
    assert_eq!(pull.status, 409);
    let namespaced = with(chat_body("hi"), json!({"model": "namespace/qwen3"}));
    assert_eq!(
        call(
            &nektar,
            "POST",
            "/v1/chat/completions",
            Some(namespaced),
            &[]
        )
        .await
        .status,
        409
    );
    let responses = json!({"model": "qwen3:0.6b", "input": "hello"});
    assert_eq!(
        call(&nektar, "POST", "/v1/responses", Some(responses), &[])
            .await
            .status,
        409
    );
    let other = with(
        chat_body("hi"),
        json!({"model": "qwen3.6-hauhau:35b-a3b", "stream": false}),
    );
    assert_eq!(
        call(&nektar, "POST", "/v1/chat/completions", Some(other), &[])
            .await
            .status,
        200
    );
    fs::remove_file(&held).unwrap();
    let answer = removing.await.unwrap();
    assert!(answer.starts_with("HTTP/1.1 200"), "{answer}");
}

#[tokio::test]
async fn model_removal_refuses_a_loaded_model_while_flm_is_busy() {
    let nektar = nektar_with_cli().await;
    nektar.flm.set_loaded(Some(REMOVE_MODEL));
    nektar.flm.set_npu_active(1);
    let refused = nektar
        .remove(json!({"model": REMOVE_MODEL, "loaded": true}))
        .await;
    assert_eq!(refused.status, 409);
    assert!(refused.json()["error"].as_str().unwrap().contains("busy"));
}

#[tokio::test]
async fn model_removal_reports_a_folder_left_behind() {
    let nektar = nektar_with_cli().await;
    nektar.edit_catalog(|models| models["qwen3"]["0.6b"]["fake_remove_failure"] = json!(true));
    let failed = nektar.remove(json!({"model": REMOVE_MODEL})).await;
    assert_eq!(failed.status, 502);
    assert!(
        failed.json()["error"]
            .as_str()
            .unwrap()
            .contains("Failed to remove model directory")
    );
    assert!(
        nektar
            .models_dir()
            .join("Qwen3-0.6B-NPU2/config.json")
            .is_file()
    );
}

// ------------------------------------------------------------------ flm serve

/// An address on this machine where nothing answers.
fn nowhere() -> String {
    format!("http://127.0.0.1:{}", fake_flm::held_port().unwrap())
}

/// A nektar that starts flm serve (the stand-in) at `flm_url`, with `config` in its config file.
async fn nektar_starting_flm(flm_url: String, config: Option<&'static str>) -> Nektar {
    nektar_with(Options {
        flm_cli: true,
        start_flm: true,
        flm_url: Some(flm_url),
        config_file: config,
        ..Options::default()
    })
    .await
}

impl Nektar {
    async fn serve_status(&self) -> Value {
        let reply = call(self, "GET", "/flm/serve", None, &PAGE).await;
        assert_eq!(reply.status, 200, "{}", reply.text());
        reply.json()
    }

    /// flm serve's status, once it's in `state`.
    async fn serve_state(&self, state: &str) -> Value {
        eventually(format!("flm serve is {state}"), async || {
            let status = self.serve_status().await;
            found_if(status["state"] == state, status)
        })
        .await
    }

    fn serve_log(&self) -> String {
        fs::read_to_string(self.dir.path().join("flm-serve.log")).unwrap_or_default()
    }
}

async fn answers(url: &str) -> bool {
    let address = url.trim_start_matches("http://");
    TcpStream::connect(address).await.is_ok()
}

#[tokio::test]
async fn starts_flm_serve_with_the_settings_and_stops_it_on_exit() {
    let flm_url = nowhere();
    let config = "[flm_serve]\nmodel = \"qwen3:0.6b\"\nctx_len = 4096\npower_mode = \"turbo\"\n";
    let nektar = nektar_starting_flm(flm_url.clone(), Some(config)).await;
    let status = nektar.serve_state("running").await;
    assert_eq!(status["applied"], true);
    assert_eq!(status["settings"]["ctx_len"], 4096);
    assert_eq!(
        status["models"],
        json!(["qwen3.6-hauhau:35b-a3b", "qwen3:0.6b"])
    );
    let port = flm_url.rsplit(':').next().unwrap();
    assert!(
        nektar.serve_log().contains(&format!(
            "serve qwen3:0.6b --port {port} --ctx-len 4096 --pmode turbo"
        )),
        "{}",
        nektar.serve_log()
    );
    // the chat reaches it, and /health tells the context it was started with
    let health = call(&nektar, "GET", "/health", None, &[]).await;
    assert_eq!(health.status, 200);
    assert_eq!(health.json()["context_tokens"], 4096);

    let Nektar { server, dir, .. } = nektar;
    server.shutdown().await;
    assert!(!answers(&flm_url).await);
    assert!(
        fs::read_to_string(dir.path().join("flm-serve.log"))
            .unwrap()
            .ends_with("[FLM]  Stopped\n")
    );
}

#[tokio::test]
async fn leaves_an_flm_serve_it_did_not_start() {
    let nektar = nektar_with(Options {
        flm_cli: true,
        start_flm: true,
        ..Options::default()
    })
    .await;
    let flm_url = nektar.flm.url();
    let status = nektar.serve_state("external").await;
    assert_eq!(status["applied"], false);
    let restart = call(
        &nektar,
        "POST",
        "/flm/serve/restart",
        Some(json!({})),
        &PAGE,
    )
    .await;
    assert_eq!(restart.status, 409);
    assert!(
        restart.json()["error"]
            .as_str()
            .unwrap()
            .contains("started outside Nektar")
    );
    assert_eq!(nektar.serve_log(), "");

    let Nektar { server, flm, .. } = nektar;
    server.shutdown().await;
    assert!(answers(&flm_url).await);
    drop(flm);
}

#[tokio::test]
async fn new_settings_are_saved_and_a_restart_applies_them() {
    let nektar = nektar_starting_flm(nowhere(), None).await;
    nektar.serve_state("running").await;
    let settings = json!({"start": true, "model": null, "ctx_len": 8192, "power_mode": "balanced",
                          "extra_args": "--prefix-slots 4"});
    let saved = call(
        &nektar,
        "POST",
        "/flm/serve/settings",
        Some(settings),
        &PAGE,
    )
    .await;
    assert_eq!(saved.status, 200, "{}", saved.text());
    assert_eq!(saved.json()["applied"], false);
    let file = fs::read_to_string(nektar.dir.path().join("config.toml")).unwrap();
    assert!(file.contains("ctx_len = 8192"), "{file}");

    let restart = call(
        &nektar,
        "POST",
        "/flm/serve/restart",
        Some(json!({})),
        &PAGE,
    )
    .await;
    assert_eq!(restart.status, 200, "{}", restart.text());
    let status = nektar.serve_state("running").await;
    assert_eq!(status["applied"], true);
    assert!(
        nektar
            .serve_log()
            .contains("--ctx-len 8192 --pmode balanced --prefix-slots 4")
    );

    let wrong = json!({"extra_args": "--port 1"});
    let refused = call(&nektar, "POST", "/flm/serve/settings", Some(wrong), &PAGE).await;
    assert_eq!(refused.status, 400);
}

#[tokio::test]
async fn a_failed_start_says_why() {
    let config = "[flm_serve]\nextra_args = \"--fake-fail\"\n";
    let nektar = nektar_starting_flm(nowhere(), Some(config)).await;
    let status = nektar.serve_state("failed").await;
    let error = status["error"].as_str().unwrap();
    assert!(
        error.starts_with("flm serve stopped (exit status: 1)."),
        "{error}"
    );
    assert!(error.ends_with("[FLM]  Error: the NPU is busy"), "{error}");
}

#[tokio::test]
async fn flm_serve_waits_when_its_settings_say_so() {
    let nektar = nektar_starting_flm(nowhere(), Some("[flm_serve]\nstart = false\n")).await;
    let started = async || nektar.serve_status().await["state"] != "stopped";
    never_within("flm serve is started", Duration::from_millis(300), started).await;
    assert_eq!(nektar.serve_status().await["state"], "stopped");
    // the page's button starts it
    let start = call(
        &nektar,
        "POST",
        "/flm/serve/restart",
        Some(json!({})),
        &PAGE,
    )
    .await;
    assert_eq!(start.status, 200, "{}", start.text());
    nektar.serve_state("running").await;
}

#[tokio::test]
async fn flm_serve_is_the_page_s_to_manage_and_only_where_it_may_be() {
    let nektar = nektar_with_cli().await;
    let status = nektar.serve_status().await;
    assert_eq!(status["available"], false);
    assert!(status["reason"].as_str().unwrap().contains("--start-flm"));
    let restart = call(
        &nektar,
        "POST",
        "/flm/serve/restart",
        Some(json!({})),
        &PAGE,
    )
    .await;
    assert_eq!(restart.status, 409);

    let foreign = [("Host", "example.com")];
    assert_eq!(
        call(&nektar, "GET", "/flm/serve", None, &foreign)
            .await
            .status,
        403
    );
    for path in ["/flm/serve/settings", "/flm/serve/restart"] {
        let reply = call(&nektar, "POST", path, Some(json!({})), &[]).await;
        assert_eq!(reply.status, 403, "{path}");
    }
}

// ------------------------------------------------------------------ llama.cpp

/// A nektar with the stand-in llama.cpp router beside the stand-in FLM.
async fn nektar_with_llama(options: Options) -> (Nektar, FakeLlama) {
    let llama = FakeLlama::start(0).await.unwrap();
    let nektar = nektar_with(Options {
        llama_url: Some(llama.url()),
        ..options
    })
    .await;
    (nektar, llama)
}

fn llama_chat(model: &str) -> Value {
    json!({"model": model, "messages": [{"role": "user", "content": "hi"}],
           "enable_thinking": false, "max_completion_tokens": 64, "stream": true,
           "stream_options": {"include_usage": true}})
}

fn content_of(reply: &Reply) -> String {
    sse_events(reply)
        .iter()
        .filter_map(|event| {
            event
                .pointer("/choices/0/delta/content")?
                .as_str()
                .map(str::to_owned)
        })
        .collect()
}

#[tokio::test]
async fn a_llama_turns_parts_are_counted_by_its_models_tokenizer_when_asked_for() {
    let (nektar, llama) = nektar_with_llama(Options::default()).await;
    let mut chat = llama_chat("gemma-4-26b-a4b");
    chat["messages"] = json!([
        {"role": "system", "content": "Be brief, please."},
        {"role": "user", "content": "hi there"},
    ]);
    let reply = call(&nektar, "POST", "/v1/chat/completions", Some(chat), &[]).await;
    assert_eq!(reply.status, 200, "{}", reply.text());
    // nothing counted until the turn is asked for
    let counted = async || !llama.tokenized().is_empty();
    never_within("its parts are counted", Duration::from_millis(50), counted).await;

    let profile =
        || async { call(&nektar, "GET", "/profile", None, &[]).await.json()["turns"].clone() };
    let turns = profile().await;
    let last = turns.as_array().unwrap().last().unwrap();
    assert_eq!(last["parts_counted"], true, "{last}");
    // a token a word, as the stand-in counts
    assert_eq!(last["parts"]["system"], 3);
    assert_eq!(last["parts"]["messages"], 2);
    assert_eq!(last["parts"]["tools"], 0);
    assert_eq!(last["pictures"], 0);
    assert!(
        last.get("text_tokens").is_none(),
        "no pictures to tell apart"
    );
    assert_eq!(llama.tokenized(), ["Be brief, please.", "hi there"]);
    assert!(llama.input_counted().is_empty());

    // counted once
    assert_eq!(profile().await, turns);
    assert_eq!(llama.tokenized().len(), 2);
}

#[tokio::test]
async fn a_llama_turns_pictures_are_told_from_its_template_by_counting_it_again_without_them() {
    let (nektar, llama) = nektar_with_llama(Options::default()).await;
    let picture = "data:image/png;base64,cG5n";
    let mut chat = llama_chat("gemma-4-26b-a4b");
    chat["messages"] = json!([{"role": "user", "content": [
        {"type": "text", "text": "what is this"},
        {"type": "image_url", "image_url": {"url": picture}},
    ]}]);
    let reply = call(&nektar, "POST", "/v1/chat/completions", Some(chat), &[]).await;
    assert_eq!(reply.status, 200, "{}", reply.text());

    let turns = call(&nektar, "GET", "/profile", None, &[]).await.json()["turns"].clone();
    let last = turns.as_array().unwrap().last().unwrap();
    assert_eq!(last["parts"]["messages"], 3);
    assert_eq!(
        last["parts"]["files"], 0,
        "the tokenizer doesn't count pictures"
    );
    assert_eq!(last["pictures"], 1);
    // the one message's 3 template tokens and its 3 words, counted again without the picture
    assert_eq!(last["text_tokens"], 6);
    let counted = llama.input_counted();
    assert_eq!(counted.len(), 1);
    assert_eq!(counted[0]["model"], "gemma-4-26b-a4b");
    assert_eq!(
        counted[0]["messages"][0]["content"],
        json!([{"type": "text", "text": "what is this"}])
    );
    assert!(counted[0].get("stream").is_none());
}

#[tokio::test]
async fn an_flm_turns_parts_stay_a_guess() {
    let nektar = nektar().await;
    let chat = json!({"model": "qwen3:0.6b", "stream": true,
                      "messages": [{"role": "user", "content": "hi there"}]});
    let reply = call(&nektar, "POST", "/v1/chat/completions", Some(chat), &[]).await;
    assert_eq!(reply.status, 200, "{}", reply.text());
    let turns = call(&nektar, "GET", "/profile", None, &[]).await.json()["turns"].clone();
    let last = turns.as_array().unwrap().last().unwrap().clone();
    assert_eq!(
        last["parts"]["messages"], 3,
        "8 characters, at three to a token"
    );
    assert!(last.get("parts_counted").is_none());
}

#[tokio::test]
async fn models_lists_both_runners_with_what_each_model_runs_with() {
    let (nektar, _llama) = nektar_with_llama(Options::default()).await;
    let reply = call(&nektar, "GET", "/v1/models", None, &[]).await;
    assert_eq!(reply.status, 200);
    let list = reply.json();
    let models = list["data"].as_array().unwrap();
    let ids: Vec<&str> = models.iter().map(|m| m["id"].as_str().unwrap()).collect();
    assert_eq!(
        ids,
        [
            "qwen3.6-hauhau:35b-a3b",
            "qwen3:0.6b",
            "gemma-4-26b-a4b",
            "qwen3-4b",
            "broken"
        ]
    );
    let model = |id: &str| models.iter().find(|m| m["id"] == id).unwrap();
    assert_eq!(model("qwen3:0.6b")["runner"], "flm");
    let gemma = model("gemma-4-26b-a4b");
    assert_eq!(gemma["owned_by"], "llama.cpp");
    assert_eq!(gemma["runner"], "llama.cpp");
    assert_eq!(gemma["input_modalities"], json!(["text", "image"]));
    assert_eq!(
        gemma["context_length"], 8192,
        "the preset's, not the trained 262144"
    );
    assert_eq!(gemma["loaded"], false);
    assert!(gemma.get("status").is_none());
    assert!(model("qwen3-4b").get("context_length").is_none());
}

#[tokio::test]
async fn a_chat_for_a_llama_model_loads_it_there_and_records_its_timings() {
    let (nektar, llama) = nektar_with_llama(Options::default()).await;
    let reply = call(
        &nektar,
        "POST",
        "/v1/chat/completions",
        Some(llama_chat("gemma-4-26b-a4b")),
        &[],
    )
    .await;
    assert_eq!(reply.status, 200, "{}", reply.text());
    assert_eq!(content_of(&reply), "Hello from llama");
    assert_eq!(llama.loads(), ["gemma-4-26b-a4b"]);
    assert!(nektar.flm.requests().is_empty(), "FLM wasn't asked");

    // the reply began with the load, so the page could say so
    let events = sse_events(&reply);
    assert_eq!(
        events[0],
        json!({"object": "nektar.load", "model": "gemma-4-26b-a4b", "state": "loading"})
    );
    assert_eq!(events[1]["object"], "nektar.load");
    assert_eq!(events[1]["state"], "loaded");
    assert!(
        events[1]["load_s"].as_f64().unwrap() >= 0.25,
        "{}",
        events[1]
    );

    let sent = llama.requests().pop().unwrap();
    assert_eq!(
        sent["chat_template_kwargs"],
        json!({"enable_thinking": false})
    );
    assert_eq!(sent["max_tokens"], 64);
    assert!(sent.get("think").is_none() && sent.get("enable_thinking").is_none());

    let turns = recorded_turns(&nektar).await;
    let turn = &turns[0];
    assert_eq!(turn["runner"], "llama.cpp");
    assert_eq!(turn["model"], "gemma-4-26b-a4b");
    assert!(turn["load_s"].as_f64().unwrap() >= 0.25, "{turn}");
    assert_eq!(turn["prefill_s"], 0.25);
    assert_eq!(turn["decode_s"], 0.2);
    assert_eq!(turn["decode_tps"], 15.0);
    assert_eq!(turn["prompt_tokens"], 42);
    assert_eq!(turn["cached_tokens"], 30);
    assert_eq!(turn["draft_tokens"], 4);
    assert_eq!(turn["draft_accepted"], 3);

    let health = call(&nektar, "GET", "/health", None, &[]).await.json();
    assert_eq!(health["arch"], "llama.cpp");
    assert_eq!(health["runner"], "llama.cpp");
    assert_eq!(health["model"], "gemma-4-26b-a4b");
    assert_eq!(health["context_tokens"], 8192);
    assert_eq!(
        health["runners"],
        json!({"flm": true, "llama.cpp": true, "remote": null})
    );

    // loaded now: the next chat doesn't load it again
    let reply = call(
        &nektar,
        "POST",
        "/v1/chat/completions",
        Some(llama_chat("gemma-4-26b-a4b")),
        &[],
    )
    .await;
    assert_eq!(reply.status, 200);
    assert_eq!(llama.loads(), ["gemma-4-26b-a4b"]);
    assert!(
        sse_events(&reply)
            .iter()
            .all(|event| event["object"] != "nektar.load"),
        "no load, no load events: {}",
        reply.text()
    );
}

#[tokio::test]
async fn one_model_stays_in_memory_across_the_runners() {
    let (nektar, llama) = nektar_with_llama(Options::default()).await;
    let ask = async |model: &str| {
        let reply = call(
            &nektar,
            "POST",
            "/v1/chat/completions",
            Some(llama_chat(model)),
            &[],
        )
        .await;
        assert_eq!(reply.status, 200, "{model}: {}", reply.text());
    };
    ask("gemma-4-26b-a4b").await;
    // another of llama.cpp's models takes the first one's place
    ask("qwen3-4b").await;
    assert_eq!(llama.unloads(), ["gemma-4-26b-a4b"]);
    assert_eq!(llama.loaded(), ["qwen3-4b"]);
    // one of FLM's frees llama.cpp's
    ask("qwen3:0.6b").await;
    assert_eq!(llama.unloads(), ["gemma-4-26b-a4b", "qwen3-4b"]);
    assert!(llama.loaded().is_empty());
    assert_eq!(nektar.flm.requests().len(), 1);
    // and the next of FLM's doesn't ask llama.cpp again
    ask("qwen3:0.6b").await;
    assert_eq!(llama.unloads().len(), 2);
}

#[tokio::test]
async fn each_listed_model_says_what_it_can_do_about_reasoning() {
    let (nektar, llama) = nektar_with_llama(Options::default()).await;
    let caps_of = async |id: &str| {
        let list = call(&nektar, "GET", "/v1/models", None, &[]).await.json();
        let model = list["data"]
            .as_array()
            .unwrap()
            .iter()
            .find(|m| m["id"] == id)
            .cloned();
        model.unwrap_or_else(|| panic!("{id} isn't listed: {list}"))["reasoning"].clone()
    };
    // FLM's: from the catalog, on and off for Qwen 3; none said: it doesn't reason
    let qwen = caps_of("qwen3:0.6b").await;
    assert_eq!(
        (
            qwen["kind"].clone(),
            qwen["levels"].clone(),
            qwen["off"].clone()
        ),
        (json!("levels"), json!([]), json!(true))
    );
    assert_eq!(caps_of("qwen3.6-hauhau:35b-a3b").await["kind"], "none");

    // llama.cpp's, before it has loaded: its header says nothing of thinking here
    llama.set_template_caps(
        "qwen3-4b",
        json!({"reasoning_effort_levels": ["low", "high", "xhigh"],
               "reasoning_effort_rejected": ["minimal", "medium", "max"]}),
        Some("high"),
    );
    assert_eq!(caps_of("qwen3-4b").await["kind"], "none");
    assert!(llama.props_asked().is_empty(), "{:?}", llama.props_asked());
    // loaded: its template's levels, and the one it uses when sent none
    llama.set_loaded("qwen3-4b");
    let caps = caps_of("qwen3-4b").await;
    assert_eq!(caps["levels"], json!(["low", "high", "xhigh"]));
    assert_eq!(
        (caps["default"].clone(), caps["via"].clone()),
        (json!("high"), json!("native"))
    );
    // asked once per server
    caps_of("qwen3-4b").await;
    assert_eq!(llama.props_asked(), ["qwen3-4b"]);
}

#[tokio::test]
async fn a_model_llama_cpp_had_loaded_before_is_freed_for_flm() {
    let (nektar, llama) = nektar_with_llama(Options::default()).await;
    llama.set_loaded("qwen3-4b");
    let reply = call(
        &nektar,
        "POST",
        "/v1/chat/completions",
        Some(chat_body("hi")),
        &[],
    )
    .await;
    assert_eq!(reply.status, 200);
    assert_eq!(llama.unloads(), ["qwen3-4b"]);
}

#[tokio::test]
async fn a_failed_load_is_a_502_that_says_why() {
    let (nektar, _llama) = nektar_with_llama(Options::default()).await;
    let mut body = llama_chat("broken");
    body["stream"] = json!(false);
    let reply = call(&nektar, "POST", "/v1/chat/completions", Some(body), &[]).await;
    assert_eq!(reply.status, 502);
    let error = reply.json()["error"].to_string();
    assert!(
        error.contains(
            "couldn't load broken (exit code 1). Nektar didn't start this llama-server, \
             so its log is wherever it runs."
        ),
        "{error}"
    );
}

#[tokio::test]
async fn a_failed_load_in_a_streamed_reply_is_an_error_event() {
    let (nektar, llama) = nektar_with_llama(Options::default()).await;
    let reply = call(
        &nektar,
        "POST",
        "/v1/chat/completions",
        Some(llama_chat("broken")),
        &[],
    )
    .await;
    // the reply had begun, with the load
    assert_eq!(reply.status, 200);
    let events = sse_events(&reply);
    assert_eq!(events.len(), 2, "{}", reply.text());
    assert_eq!(events[0]["state"], "loading");
    let error = events[1]["error"]["message"].as_str().unwrap();
    assert!(
        error.contains("couldn't load broken (exit code 1)"),
        "{error}"
    );
    assert!(
        llama.requests().is_empty(),
        "no chat for a model not loaded"
    );
}

#[tokio::test]
async fn with_flm_down_llama_cpp_s_models_are_the_list() {
    let (nektar, _llama) = nektar_with_llama(Options {
        flm_url: Some(nowhere()),
        ..Options::default()
    })
    .await;
    let health = call(&nektar, "GET", "/health", None, &[]).await;
    assert_eq!(health.status, 200, "{}", health.text());
    assert_eq!(
        health.json()["runners"],
        json!({"flm": false, "llama.cpp": true, "remote": null})
    );
    let models = call(&nektar, "GET", "/v1/models", None, &[]).await;
    assert_eq!(models.status, 200);
    assert_eq!(
        model_ids(&models),
        ["gemma-4-26b-a4b", "qwen3-4b", "broken"]
    );
}

#[tokio::test]
async fn responses_go_to_the_model_s_runner() {
    let (nektar, llama) = nektar_with_llama(Options::default()).await;
    let body = json!({"model": "qwen3-4b", "input": "hi", "stream": false});
    let reply = call(&nektar, "POST", "/v1/responses", Some(body), &[]).await;
    assert_eq!(reply.status, 200, "{}", reply.text());
    assert_eq!(llama.requests().len(), 1);
    assert!(nektar.flm.requests().is_empty());
}

#[tokio::test]
async fn the_flm_serve_nektar_started_gives_up_its_model_for_llama_cpp() {
    let flm_url = nowhere();
    let (nektar, llama) = nektar_with_llama(Options {
        flm_cli: true,
        start_flm: true,
        flm_url: Some(flm_url.clone()),
        config_file: Some("[flm_serve]\nmodel = \"qwen3:0.6b\"\n"),
        ..Options::default()
    })
    .await;
    nektar.serve_state("running").await;
    let port = flm_url.rsplit(':').next().unwrap();
    assert!(
        nektar
            .serve_log()
            .contains(&format!("serve qwen3:0.6b --port {port}"))
    );

    let reply = call(
        &nektar,
        "POST",
        "/v1/chat/completions",
        Some(llama_chat("gemma-4-26b-a4b")),
        &[],
    )
    .await;
    assert_eq!(reply.status, 200, "{}", reply.text());
    // started again without its model; its settings stand
    let log = nektar.serve_log();
    assert!(
        log.starts_with(&format!("[FLM]  serve --port {port}")),
        "{log}"
    );
    let status = nektar.serve_status().await;
    assert_eq!(status["applied"], true);
    assert_eq!(status["settings"]["model"], "qwen3:0.6b");

    // one of FLM's models goes to it once it answers, and frees llama.cpp's
    let reply = call(
        &nektar,
        "POST",
        "/v1/chat/completions",
        Some(chat_body("hi")),
        &[],
    )
    .await;
    assert_eq!(reply.status, 200, "{}", reply.text());
    assert_eq!(llama.unloads(), ["gemma-4-26b-a4b"]);
    // having been asked for a model, it holds one again: the next llama.cpp chat empties it
    let reply = call(
        &nektar,
        "POST",
        "/v1/chat/completions",
        Some(llama_chat("qwen3-4b")),
        &[],
    )
    .await;
    assert_eq!(reply.status, 200);
    nektar.serve_state("running").await;
    nektar.server.shutdown().await;
}

// ---- llama.cpp's registry

/// A GGUF file's start: a header saying its architecture and name, and no tensors.
fn write_gguf(path: &Path, architecture: &str, name: &str) {
    let mut bytes = b"GGUF".to_vec();
    bytes.extend(3u32.to_le_bytes());
    bytes.extend(0u64.to_le_bytes());
    bytes.extend(2u64.to_le_bytes());
    for (key, value) in [
        ("general.architecture", architecture),
        ("general.name", name),
    ] {
        bytes.extend((key.len() as u64).to_le_bytes());
        bytes.extend(key.as_bytes());
        bytes.extend(8u32.to_le_bytes());
        bytes.extend((value.len() as u64).to_le_bytes());
        bytes.extend(value.as_bytes());
    }
    fs::write(path, bytes).unwrap();
}

impl Nektar {
    /// A folder of GGUF files: a model, its projector and an MTP draft.
    fn gguf_folder(&self) -> PathBuf {
        let folder = self.dir.path().join("gguf");
        fs::create_dir_all(&folder).unwrap();
        write_gguf(
            &folder.join("gemma-4-26B-A4B-it-Q4_K_M.gguf"),
            "gemma4",
            "Gemma 4 26B A4B",
        );
        write_gguf(
            &folder.join("mmproj-gemma-4-BF16.gguf"),
            "clip",
            "Gemma 4 projector",
        );
        write_gguf(
            &folder.join("mtp-gemma-4.gguf"),
            "gemma4-assistant",
            "Gemma 4 draft",
        );
        folder
    }

    async fn add_llama_model(&self, body: Value) -> Reply {
        call(self, "POST", "/llama/models/add", Some(body), &PAGE).await
    }
}

#[tokio::test]
async fn files_on_this_computer_are_registered_and_given_to_the_router() {
    let (nektar, _llama) = nektar_with_llama(Options::default()).await;
    let folder = nektar.gguf_folder();
    let model = folder.join("gemma-4-26B-A4B-it-Q4_K_M.gguf");
    let projector = folder.join("mmproj-gemma-4-BF16.gguf");
    let reply = nektar
        .add_llama_model(json!({
            "id": "gemma-4-26b-a4b", "model": model, "projector": projector,
            "draft": folder.join("mtp-gemma-4.gguf"),
        }))
        .await;
    assert_eq!(reply.status, 200, "{}", reply.text());
    assert_eq!(reply.json()["model"]["name"], "Gemma 4 26B A4B");

    let presets = fs::read_to_string(nektar.dir.path().join("llama-models.ini")).unwrap();
    assert!(
        presets.contains(&format!(
            "[gemma-4-26b-a4b]\nmodel = {}\nmmproj = {}\nctx-size = 16384\n",
            model.display(),
            projector.display()
        )),
        "{presets}"
    );

    let listing = call(&nektar, "GET", "/llama/models", None, &PAGE)
        .await
        .json();
    assert_eq!(listing["configured"], true);
    assert_eq!(listing["presets_current"], true);
    let models = listing["models"].as_array().unwrap();
    assert_eq!(models.len(), 1);
    assert_eq!(models[0]["id"], "gemma-4-26b-a4b");
    assert_eq!(models[0]["installed"], true);
    assert_eq!(models[0]["in_router"], true, "the stand-in router lists it");
    assert_eq!(models[0]["loaded"], false);
    assert_eq!(models[0]["source"], json!({"kind": "local"}));
    let roles: Vec<&Value> = models[0]["files"]
        .as_array()
        .unwrap()
        .iter()
        .map(|f| &f["role"])
        .collect();
    assert_eq!(
        roles,
        [&json!("model"), &json!("projector"), &json!("draft")]
    );
    // the router's models nektar didn't register
    let others: Vec<&Value> = listing["router_models"]
        .as_array()
        .unwrap()
        .iter()
        .map(|m| &m["id"])
        .collect();
    assert_eq!(others, [&json!("qwen3-4b"), &json!("broken")]);

    // the API's list gives it the name it was registered under
    let api = call(&nektar, "GET", "/v1/models", None, &[]).await.json();
    let gemma = api["data"]
        .as_array()
        .unwrap()
        .iter()
        .find(|m| m["id"] == "gemma-4-26b-a4b")
        .unwrap();
    assert_eq!(gemma["name"], "Gemma 4 26B A4B");
}

#[tokio::test]
async fn adding_a_llama_model_is_for_the_page_and_refuses_flm_s_names() {
    let (nektar, _llama) = nektar_with_llama(Options::default()).await;
    let model = nektar.gguf_folder().join("gemma-4-26B-A4B-it-Q4_K_M.gguf");
    let body = json!({"id": "gemma", "model": model});
    let elsewhere = call(&nektar, "POST", "/llama/models/add", Some(body), &[]).await;
    assert_eq!(elsewhere.status, 403);

    let reply = nektar
        .add_llama_model(json!({"id": "qwen3:0.6b", "model": model}))
        .await;
    assert_eq!(reply.status, 400);
    assert!(
        reply
            .text()
            .contains("FastFlowLM has a model called qwen3:0.6b"),
        "{}",
        reply.text()
    );
    let reply = nektar
        .add_llama_model(json!({"id": "x", "model": "/nowhere/x.gguf"}))
        .await;
    assert_eq!(reply.status, 400);
    assert!(
        reply.text().contains("Couldn't read /nowhere/x.gguf"),
        "{}",
        reply.text()
    );
    let listing = call(&nektar, "GET", "/llama/models", None, &PAGE)
        .await
        .json();
    assert_eq!(listing["models"], json!([]));
}

#[tokio::test]
async fn removing_a_llama_model_frees_it_and_keeps_its_files() {
    let (nektar, llama) = nektar_with_llama(Options::default()).await;
    let model = nektar.gguf_folder().join("gemma-4-26B-A4B-it-Q4_K_M.gguf");
    let reply = nektar
        .add_llama_model(json!({"id": "gemma-4-26b-a4b", "model": model}))
        .await;
    assert_eq!(reply.status, 200);
    llama.set_loaded("gemma-4-26b-a4b");

    let body = json!({"id": "gemma-4-26b-a4b"});
    let reply = call(
        &nektar,
        "POST",
        "/llama/models/remove",
        Some(body.clone()),
        &PAGE,
    )
    .await;
    assert_eq!(reply.status, 200, "{}", reply.text());
    assert_eq!(llama.unloads(), ["gemma-4-26b-a4b"]);
    assert!(model.exists(), "the file stays where it is");
    let presets = fs::read_to_string(nektar.dir.path().join("llama-models.ini")).unwrap();
    assert!(!presets.contains("[gemma-4-26b-a4b]"));
    let listing = call(&nektar, "GET", "/llama/models", None, &PAGE)
        .await
        .json();
    assert_eq!(listing["models"], json!([]));

    let again = call(&nektar, "POST", "/llama/models/remove", Some(body), &PAGE).await;
    assert_eq!(again.status, 404);
}

#[tokio::test]
async fn a_folder_s_gguf_files_are_listed_with_what_they_look_like() {
    let (nektar, _llama) = nektar_with_llama(Options::default()).await;
    let folder = nektar.gguf_folder();
    fs::create_dir(folder.join("more")).unwrap();
    let path = format!("/llama/files?dir={}", folder.display());
    let reply = call(&nektar, "GET", &path, None, &PAGE).await;
    assert_eq!(reply.status, 200, "{}", reply.text());
    let listing = reply.json();
    assert_eq!(listing["dirs"], json!(["more"]));
    let files: Vec<(&str, &str, &str)> = listing["files"]
        .as_array()
        .unwrap()
        .iter()
        .map(|f| {
            (
                f["name"].as_str().unwrap(),
                f["role"].as_str().unwrap(),
                f["suggested_id"].as_str().unwrap(),
            )
        })
        .collect();
    assert_eq!(
        files,
        [
            (
                "gemma-4-26B-A4B-it-Q4_K_M.gguf",
                "model",
                "gemma-4-26b-a4b-it-q4_k_m"
            ),
            (
                "mmproj-gemma-4-BF16.gguf",
                "projector",
                "mmproj-gemma-4-bf16"
            ),
            ("mtp-gemma-4.gguf", "draft", "mtp-gemma-4"),
        ]
    );
    let relative = call(&nektar, "GET", "/llama/files?dir=gguf", None, &PAGE).await;
    assert_eq!(relative.status, 400);
    let elsewhere = call(&nektar, "GET", &path, None, &[]).await;
    assert_eq!(
        elsewhere.status, 403,
        "GETs too: it lists this computer's files"
    );
}

// ---- the llama-server nektar runs

/// A nektar that starts llama-server (the stand-in), with `settings` in its config file's
/// `[llama_server]` table, after the command.
async fn nektar_starting_llama(settings: &str) -> Nektar {
    let config = format!(
        "[llama_server]\ncommand = \"{}\"\n{settings}",
        fake_llama_server().display()
    );
    nektar_with(Options {
        start_llama: true,
        config_file: Some(Box::leak(config.into_boxed_str())),
        ..Options::default()
    })
    .await
}

impl Nektar {
    async fn llama_serve_status(&self) -> Value {
        let reply = call(self, "GET", "/llama/serve", None, &PAGE).await;
        assert_eq!(reply.status, 200, "{}", reply.text());
        reply.json()
    }

    /// llama-server's status, once it's in `state`.
    async fn llama_serve_state(&self, state: &str) -> Value {
        eventually(format!("llama-server is {state}"), async || {
            let status = self.llama_serve_status().await;
            found_if(status["state"] == state, status)
        })
        .await
    }

    fn llama_log(&self) -> String {
        fs::read_to_string(self.dir.path().join("llama-server.log")).unwrap_or_default()
    }

    async fn llama_listing(&self) -> Value {
        call(self, "GET", "/llama/models", None, &PAGE).await.json()
    }
}

#[tokio::test]
async fn a_model_that_fails_to_load_says_why_as_the_router_s_log_does() {
    let nektar = nektar_starting_llama("").await;
    nektar.llama_serve_state("running").await;
    // the stand-in can't load "broken": it runs out of memory, and logs it
    let model = nektar.gguf_folder().join("gemma-4-26B-A4B-it-Q4_K_M.gguf");
    let reply = nektar
        .add_llama_model(json!({"id": "broken", "model": model}))
        .await;
    assert_eq!(reply.status, 200, "{}", reply.text());
    let log = nektar.dir.path().join("llama-server.log");
    let expected = format!(
        "llama-server couldn't load broken (exit code 1):\n\
         ggml_backend_cuda_buffer_type_alloc_buffer: allocating 9000.00 MiB on device 0: \
         cudaMalloc failed: out of memory\n\
         alloc_tensor_range: failed to allocate CUDA0 buffer of size 9437184000\n\
         llama_model_load: error loading model: unable to allocate CUDA0 buffer\n\
         The full log is in {}",
        log.display()
    );

    let mut body = llama_chat("broken");
    body["stream"] = json!(false);
    let reply = call(&nektar, "POST", "/v1/chat/completions", Some(body), &[]).await;
    assert_eq!(reply.status, 502, "{}", reply.text());
    assert_eq!(reply.json()["error"]["message"], expected.as_str());

    // and in a streamed reply, from the load after it
    let reply = call(
        &nektar,
        "POST",
        "/v1/chat/completions",
        Some(llama_chat("broken")),
        &[],
    )
    .await;
    let events = sse_events(&reply);
    assert_eq!(
        events.last().unwrap()["error"]["message"],
        expected.as_str()
    );
}

#[tokio::test]
async fn starts_llama_server_with_the_presets_and_stops_it_on_exit() {
    let nektar = nektar_starting_llama("idle_minutes = 5\nextra_args = \"-ngl 99\"\n").await;
    let status = nektar.llama_serve_state("running").await;
    assert_eq!(status["available"], true);
    assert_eq!(status["applied"], true);
    assert_eq!(status["command"], json!(fake_llama_server()));
    let url = status["url"].as_str().unwrap().to_owned();
    let port = url.rsplit(':').next().unwrap();
    let presets = nektar.dir.path().join("llama-models.ini");
    assert!(
        nektar.llama_log().contains(&format!(
            "started with --models-preset {} --models-max 1 --no-models-autoload \
             --host 127.0.0.1 --port {port} --sleep-idle-seconds 300 -ngl 99 \
             --slot-save-path {}",
            presets.display(),
            nektar.dir.path().join("data/llama-slots").display()
        )),
        "{}",
        nektar.llama_log()
    );
    assert_eq!(nektar.llama_listing().await["managed"], true);

    // a model added is given to the router, which starts again to read it
    let model = nektar.gguf_folder().join("gemma-4-26B-A4B-it-Q4_K_M.gguf");
    let reply = nektar
        .add_llama_model(json!({"id": "gemma-4-26b-a4b", "model": model}))
        .await;
    assert_eq!(reply.status, 200, "{}", reply.text());
    let listing = nektar.llama_listing().await;
    assert_eq!(listing["router_error"], Value::Null);
    assert_eq!(listing["models"][0]["in_router"], true, "{listing}");
    assert_eq!(listing["router_models"], json!([]));

    let reply = call(
        &nektar,
        "POST",
        "/v1/chat/completions",
        Some(llama_chat("gemma-4-26b-a4b")),
        &[],
    )
    .await;
    assert_eq!(reply.status, 200, "{}", reply.text());
    assert!(!content_of(&reply).is_empty());

    // removed, it's gone from the router too
    let body = json!({"id": "gemma-4-26b-a4b"});
    let reply = call(&nektar, "POST", "/llama/models/remove", Some(body), &PAGE).await;
    assert_eq!(reply.status, 200, "{}", reply.text());
    let api = call(&nektar, "GET", "/v1/models", None, &[]).await;
    assert!(!model_ids(&api).contains(&"gemma-4-26b-a4b".to_owned()));

    nektar.server.shutdown().await;
    assert!(!answers(&url).await);
}

#[tokio::test]
async fn a_model_s_run_options_go_into_its_preset_and_the_router_reads_them() {
    let nektar = nektar_starting_llama("").await;
    nektar.llama_serve_state("running").await;
    let folder = nektar.gguf_folder();
    let reply = nektar
        .add_llama_model(json!({
            "id": "gemma", "model": folder.join("gemma-4-26B-A4B-it-Q4_K_M.gguf"),
            "draft": folder.join("mtp-gemma-4.gguf"),
        }))
        .await;
    assert_eq!(reply.status, 200, "{}", reply.text());
    // read by the router without starting it again
    let started = |log: &str| log.matches("started with").count();
    assert_eq!(started(&nektar.llama_log()), 1);
    let listing = nektar.llama_listing().await;
    assert_eq!(listing["models"][0]["in_router"], true, "{listing}");
    assert_eq!(
        listing["models"][0]["options"],
        json!({"context": 16384, "kv_cache": "f16", "device": "gpu", "speculative": false,
               "extra": [], "extra_args": ""})
    );

    // loaded, so the new options unload it
    let reply = call(
        &nektar,
        "POST",
        "/v1/chat/completions",
        Some(llama_chat("gemma")),
        &[],
    )
    .await;
    assert_eq!(reply.status, 200, "{}", reply.text());
    let set = |options: Value| {
        let mut body = json!({"id": "gemma", "context": 8192, "kv_cache": "q8_0",
                              "device": "cpu", "speculative": true, "extra_args": ""});
        body.as_object_mut()
            .unwrap()
            .extend(options.as_object().unwrap().clone());
        call(&nektar, "POST", "/llama/models/options", Some(body), &PAGE)
    };
    let reply = set(json!({"extra_args": "--temp=0.6 -ngl 99 --no-jinja"})).await;
    assert_eq!(reply.status, 200, "{}", reply.text());
    assert_eq!(
        reply.json()["model"]["options"]["extra_args"],
        "--temp 0.6 -ngl 99 --no-jinja"
    );
    let presets = fs::read_to_string(nektar.dir.path().join("llama-models.ini")).unwrap();
    let section = format!(
        "[gemma]\nmodel = {}\nctx-size = 8192\ncache-type-k = q8_0\ncache-type-v = q8_0\n\
         device = none\nspec-type = draft-mtp\nspec-draft-model = {}\ntemp = 0.6\nngl = 99\n\
         no-jinja = true\n",
        folder.join("gemma-4-26B-A4B-it-Q4_K_M.gguf").display(),
        folder.join("mtp-gemma-4.gguf").display(),
    );
    assert!(presets.ends_with(&section), "{presets}");
    let api = call(&nektar, "GET", "/v1/models", None, &[]).await.json();
    let gemma = api["data"]
        .as_array()
        .unwrap()
        .iter()
        .find(|m| m["id"] == "gemma")
        .unwrap()
        .clone();
    assert_eq!(
        gemma["context_length"], 8192,
        "the router's preset: {gemma}"
    );
    assert_eq!(gemma["loaded"], false, "unloaded for its new preset");
    assert_eq!(started(&nektar.llama_log()), 1);

    // refused, and nothing changes
    for (options, why) in [
        (json!({"extra_args": "--top-z 3"}), "no option --top-z"),
        (json!({"extra_args": "-c 4096"}), "context size above"),
        (
            json!({"extra_args": "--port 1"}),
            "how it talks to llama-server",
        ),
        (json!({"context": 100}), "between 512"),
        // what only the config file may set, for the router and so for every model
        (
            json!({"extra_args": "--temp 0.6 --log-file /tmp/x"}),
            "--log-file can't be set here: it names a file",
        ),
        (
            json!({"extra_args": "--tools all"}),
            "--tools can't be set here: it has the runner start programs",
        ),
        (
            json!({"extra_args": "--mcp-servers-json {}"}),
            "extra_args under [llama_server]",
        ),
    ] {
        let reply = set(options).await;
        assert_eq!(reply.status, 400, "{}", reply.text());
        assert!(reply.text().contains(why), "{}", reply.text());
    }
    assert_eq!(
        fs::read_to_string(nektar.dir.path().join("llama-models.ini")).unwrap(),
        presets
    );
    let body = json!({"id": "nobody", "context": 8192, "kv_cache": "f16", "device": "gpu",
                      "speculative": false});
    let reply = call(
        &nektar,
        "POST",
        "/llama/models/options",
        Some(body.clone()),
        &PAGE,
    )
    .await;
    assert_eq!(reply.status, 404);
    let reply = call(&nektar, "POST", "/llama/models/options", Some(body), &[]).await;
    assert_eq!(reply.status, 403, "the page's only");
    let body = json!({"id": "gemma", "context": 8192, "kv_cache": "q2", "device": "gpu",
                      "speculative": false});
    let reply = call(&nektar, "POST", "/llama/models/options", Some(body), &PAGE).await;
    assert_eq!(reply.status, 400);
    nektar.server.shutdown().await;
}

#[tokio::test]
async fn new_llama_settings_start_it_again_and_move_the_models() {
    let nektar = nektar_starting_llama("").await;
    let status = nektar.llama_serve_state("running").await;
    assert!(!nektar.llama_log().contains("--sleep-idle-seconds"));

    let mut settings = status["settings"].clone();
    settings["idle_minutes"] = json!(2);
    settings["extra_args"] = json!("--flash-attn on");
    let saved = call(
        &nektar,
        "POST",
        "/llama/serve/settings",
        Some(settings.clone()),
        &PAGE,
    )
    .await;
    assert_eq!(saved.status, 200, "{}", saved.text());
    nektar.llama_serve_state("running").await;
    let log = nektar.llama_log();
    assert!(
        log.contains("--sleep-idle-seconds 120 --flash-attn on"),
        "{log}"
    );
    let file = fs::read_to_string(nektar.dir.path().join("config.toml")).unwrap();
    assert!(file.contains("idle_minutes = 2"), "{file}");

    // another models folder lists the models there
    let model = nektar.gguf_folder().join("gemma-4-26B-A4B-it-Q4_K_M.gguf");
    let reply = nektar
        .add_llama_model(json!({"id": "gemma-4-26b-a4b", "model": model}))
        .await;
    assert_eq!(reply.status, 200);
    let elsewhere = nektar.dir.path().join("other-models");
    settings["models_dir"] = json!(elsewhere);
    let saved = call(
        &nektar,
        "POST",
        "/llama/serve/settings",
        Some(settings.clone()),
        &PAGE,
    )
    .await;
    assert_eq!(saved.status, 200, "{}", saved.text());
    assert_eq!(saved.json()["models_dir"], json!(elsewhere));
    let listing = nektar.llama_listing().await;
    assert_eq!(listing["store"], json!(elsewhere));
    assert_eq!(listing["models"], json!([]));

    for (field, wrong) in [
        ("extra_args", json!("--port 1")),
        ("models_dir", json!("relative")),
    ] {
        let mut settings = settings.clone();
        settings[field] = wrong;
        let refused = call(
            &nektar,
            "POST",
            "/llama/serve/settings",
            Some(settings),
            &PAGE,
        )
        .await;
        assert_eq!(refused.status, 400, "{field}");
    }
}

#[tokio::test]
async fn a_llama_server_that_fails_or_isn_t_there_says_why() {
    let nektar = nektar_starting_llama("extra_args = \"--fake-fail\"\n").await;
    let status = nektar.llama_serve_state("failed").await;
    let error = status["error"].as_str().unwrap();
    assert!(
        error.starts_with("llama-server stopped (exit status: 1)."),
        "{error}"
    );
    assert!(error.ends_with("failing, as asked"), "{error}");
    let listing = nektar.llama_listing().await;
    let trouble = listing["router_error"].as_str().unwrap();
    assert!(trouble.contains("Settings → llama.cpp"), "{trouble}");

    let nektar = nektar_with(Options {
        start_llama: true,
        config_file: Some("[llama_server]\ncommand = \"/nowhere/no-llama-server\"\n"),
        ..Options::default()
    })
    .await;
    let status = nektar.llama_serve_state("failed").await;
    assert!(
        status["command_error"]
            .as_str()
            .unwrap()
            .contains("isn't a program"),
        "{status}"
    );
    // the rest of nektar works
    let reply = call(&nektar, "GET", "/v1/models", None, &[]).await;
    assert_eq!(reply.status, 200);
}

/// The config file, as it is.
fn config_text(nektar: &Nektar) -> String {
    fs::read_to_string(nektar.dir.path().join("config.toml")).unwrap()
}

#[tokio::test]
async fn the_command_and_what_could_run_or_write_are_the_config_file_s_to_set() {
    let nektar = nektar_starting_llama(
        "idle_minutes = 30\nextra_args = \"-ngl 99 --log-file /tmp/nektar-test.log\"\n",
    )
    .await;
    nektar.llama_serve_state("running").await;
    let command = json!(fake_llama_server());
    let save = |settings: Value| {
        call(
            &nektar,
            "POST",
            "/llama/serve/settings",
            Some(settings),
            &PAGE,
        )
    };
    let as_saved = config_text;
    let started = |log: &str| log.matches("started with").count();

    // another command is refused, whatever else is sent, and nothing is saved or started
    let before = as_saved(&nektar);
    for other in [json!("/bin/sh"), json!(null), json!("")] {
        let reply = save(json!({"command": other, "idle_minutes": 5})).await;
        assert_eq!(reply.status, 400, "{}", reply.text());
        let why = reply.json()["error"]["message"]
            .as_str()
            .unwrap()
            .to_owned();
        assert!(
            why.starts_with("The llama-server command can't be set here"),
            "{why}"
        );
        assert!(
            why.contains("config.toml, as command under [llama_server]"),
            "{why}"
        );
    }
    assert_eq!(as_saved(&nektar), before);
    assert_eq!(started(&nektar.llama_log()), 1);

    // so are arguments that have llama-server run programs, or name a place of the caller's
    for (extra_args, why) in [
        (
            "-ngl 99 --log-file /home/me/.bashrc",
            "--log-file can't be set here",
        ),
        ("--log-file=/tmp/other.log", "--log-file can't be set here"),
        ("--tools all", "--tools can't be set here"),
        (
            "--mcp-servers-json '{\"a\": {\"command\": \"sh\"}}'",
            "--mcp-servers-json can't",
        ),
        (
            "--video-ffmpeg-dir /tmp/bin",
            "--video-ffmpeg-dir can't be set here",
        ),
        ("--agent", "--agent can't be set here"),
        (
            "--some-new-option /etc/passwd",
            "--some-new-option can't be set here",
        ),
    ] {
        let reply = save(json!({"idle_minutes": 30, "extra_args": extra_args})).await;
        assert_eq!(reply.status, 400, "{extra_args}: {}", reply.text());
        let text = reply.text();
        assert!(text.contains(why), "{text}");
        assert!(text.contains("extra_args under [llama_server]"), "{text}");
    }
    assert_eq!(as_saved(&nektar), before);
    assert_eq!(started(&nektar.llama_log()), 1);

    // the parameters around them are Settings' to set, with the command named as it is or
    // not at all, and a model's own files among them
    let reply = save(json!({
        "command": command,
        "idle_minutes": 10,
        "extra_args": "--log-file /tmp/nektar-test.log -ngl 20 --threads 8 --lora /models/a.gguf",
    }))
    .await;
    assert_eq!(reply.status, 200, "{}", reply.text());
    let status = reply.json();
    assert_eq!(status["settings"]["command"], command);
    assert_eq!(status["settings"]["idle_minutes"], 10);
    assert_eq!(
        status["config_file"],
        json!(nektar.dir.path().join("config.toml"))
    );
    let reply = save(json!({"extra_args": "-ngl 20 --log-file=/tmp/nektar-test.log"})).await;
    assert_eq!(reply.status, 200, "{}", reply.text());
    assert_eq!(
        reply.json()["settings"]["command"],
        command,
        "kept, unnamed"
    );
    let file = as_saved(&nektar);
    assert!(
        file.contains(&format!("command = {command}")),
        "the command stays in {file}"
    );

    // one of the file's can be taken away here, and then not put back
    let reply = save(json!({"extra_args": "-ngl 20"})).await;
    assert_eq!(reply.status, 200, "{}", reply.text());
    let file = as_saved(&nektar);
    assert!(file.contains("extra_args = \"-ngl 20\"\n"), "{file}");
    let reply = save(json!({"extra_args": "-ngl 20 --log-file /tmp/nektar-test.log"})).await;
    assert_eq!(reply.status, 400, "{}", reply.text());

    // the file says so instead, and a start from Settings takes it up
    let config = format!(
        "[llama_server]\ncommand = \"{}\"\nextra_args = \"-ngl 5 --log-file /tmp/nektar-test.log\"\n",
        fake_llama_server().display()
    );
    fs::write(nektar.dir.path().join("config.toml"), config).unwrap();
    let restart = call(
        &nektar,
        "POST",
        "/llama/serve/restart",
        Some(json!({})),
        &PAGE,
    )
    .await;
    assert_eq!(restart.status, 200, "{}", restart.text());
    let status = nektar.llama_serve_state("running").await;
    assert_eq!(
        status["settings"]["extra_args"],
        "-ngl 5 --log-file /tmp/nektar-test.log"
    );
    let log = nektar.llama_log();
    assert!(
        log.contains("-ngl 5 --log-file /tmp/nektar-test.log"),
        "{log}"
    );

    // a command set there isn't undone by a save from Settings before that start
    let other = nektar.dir.path().join("another-llama-server");
    let config = format!("[llama_server]\ncommand = \"{}\"\n", other.display());
    fs::write(nektar.dir.path().join("config.toml"), config).unwrap();
    let reply = save(json!({"command": command, "idle_minutes": 20})).await;
    assert_eq!(
        reply.status,
        400,
        "the page's is the old one: {}",
        reply.text()
    );
    let reply = save(json!({"idle_minutes": 20})).await;
    assert_eq!(reply.status, 200, "{}", reply.text());
    assert_eq!(reply.json()["settings"]["command"], json!(other));
    let file = as_saved(&nektar);
    assert!(
        file.contains("another-llama-server") && file.contains("idle_minutes = 20"),
        "{file}"
    );
    let config = format!(
        "[llama_server]\ncommand = \"{}\"\nextra_args = \"-ngl 5 --log-file /tmp/nektar-test.log\"\n",
        fake_llama_server().display()
    );
    fs::write(nektar.dir.path().join("config.toml"), config).unwrap();
    let restart = call(
        &nektar,
        "POST",
        "/llama/serve/restart",
        Some(json!({})),
        &PAGE,
    )
    .await;
    assert_eq!(restart.status, 200, "{}", restart.text());
    nektar.llama_serve_state("running").await;

    // a file that can no longer be read leaves the settings, and says why
    fs::write(nektar.dir.path().join("config.toml"), "[llama_server\n").unwrap();
    let restart = call(
        &nektar,
        "POST",
        "/llama/serve/restart",
        Some(json!({})),
        &PAGE,
    )
    .await;
    assert_eq!(restart.status, 200, "{}", restart.text());
    let status = restart.json();
    assert!(status["settings_error"].is_string(), "{status}");
    assert_eq!(
        status["settings"]["extra_args"],
        "-ngl 5 --log-file /tmp/nektar-test.log"
    );
}

#[tokio::test]
async fn flm_serve_s_arguments_that_name_a_place_are_the_config_file_s_too() {
    let nektar = nektar_starting_flm(
        nowhere(),
        Some("[flm_serve]\nextra_args = \"--prefix-slots 4 --socket /run/flm.sock\"\n"),
    )
    .await;
    let save = |extra_args: &str| {
        call(
            &nektar,
            "POST",
            "/flm/serve/settings",
            Some(json!({"extra_args": extra_args})),
            &PAGE,
        )
    };
    for extra_args in [
        "--prefix-slots 4 --socket /tmp/other.sock",
        "--log-file flm.log",
        "--run-script x",
        "--cors https://example.com",
    ] {
        let reply = save(extra_args).await;
        assert_eq!(reply.status, 400, "{extra_args}: {}", reply.text());
        let text = reply.text();
        assert!(text.contains("can't be set here"), "{text}");
        assert!(text.contains("extra_args under [flm_serve]"), "{text}");
    }
    let file = config_text(&nektar);
    assert!(
        file.contains("extra_args = \"--prefix-slots 4 --socket /run/flm.sock\""),
        "{file}"
    );
    for extra_args in [
        "--prefix-slots 16 --socket /run/flm.sock --cors 1",
        "--prefix-slots 16",
    ] {
        let reply = save(extra_args).await;
        assert_eq!(reply.status, 200, "{extra_args}: {}", reply.text());
        assert_eq!(reply.json()["settings"]["extra_args"], extra_args);
    }
}

#[tokio::test]
async fn llama_server_waits_when_its_settings_say_so() {
    let nektar = nektar_starting_llama("start = false\n").await;
    let started = async || nektar.llama_serve_status().await["state"] != "stopped";
    never_within(
        "llama-server is started",
        Duration::from_millis(300),
        started,
    )
    .await;
    assert_eq!(nektar.llama_serve_status().await["state"], "stopped");
    let trouble = nektar.llama_listing().await["router_error"].clone();
    assert!(
        trouble.as_str().unwrap().contains("isn't running"),
        "{trouble}"
    );
    // the page's button starts it
    let start = call(
        &nektar,
        "POST",
        "/llama/serve/restart",
        Some(json!({})),
        &PAGE,
    )
    .await;
    assert_eq!(start.status, 200, "{}", start.text());
    nektar.llama_serve_state("running").await;
}

#[tokio::test]
async fn llama_server_is_the_page_s_to_manage_and_only_where_it_may_be() {
    let nektar = nektar().await;
    let status = nektar.llama_serve_status().await;
    assert_eq!(status["available"], false);
    assert!(status["reason"].as_str().unwrap().contains("--start-llama"));
    let restart = call(
        &nektar,
        "POST",
        "/llama/serve/restart",
        Some(json!({})),
        &PAGE,
    )
    .await;
    assert_eq!(restart.status, 409);

    let foreign = [("Host", "example.com")];
    let reply = call(&nektar, "GET", "/llama/serve", None, &foreign).await;
    assert_eq!(reply.status, 403);
    for path in ["/llama/serve/settings", "/llama/serve/restart"] {
        let reply = call(&nektar, "POST", path, Some(json!({})), &[]).await;
        assert_eq!(reply.status, 403, "{path}");
    }

    // one started elsewhere is used, and left alone
    let (nektar, llama) = nektar_with_llama(Options {
        start_llama: true,
        ..Options::default()
    })
    .await;
    let status = nektar.llama_serve_status().await;
    assert_eq!(status["state"], "external");
    assert_eq!(status["url"], json!(llama.url()));
    let restart = call(
        &nektar,
        "POST",
        "/llama/serve/restart",
        Some(json!({})),
        &PAGE,
    )
    .await;
    assert_eq!(restart.status, 409);
    assert!(
        restart.json()["error"]["message"]
            .as_str()
            .unwrap()
            .contains("outside Nektar")
    );
    assert_eq!(nektar.llama_log(), "");
}

#[tokio::test]
async fn a_sleeping_llama_model_is_loaded_again_and_timed() {
    let (nektar, llama) = nektar_with_llama(Options::default()).await;
    llama.set_loaded("qwen3-4b");
    llama.set_sleeping("qwen3-4b");
    let reply = call(
        &nektar,
        "POST",
        "/v1/chat/completions",
        Some(llama_chat("qwen3-4b")),
        &[],
    )
    .await;
    assert_eq!(reply.status, 200, "{}", reply.text());
    assert_eq!(llama.unloads(), ["qwen3-4b"]);
    assert_eq!(llama.loads(), ["qwen3-4b"]);
    let loading = sse_events(&reply)
        .into_iter()
        .any(|event| event["object"] == "nektar.load");
    assert!(loading, "the page is told it loads");
}

#[tokio::test]
async fn the_servers_nektar_started_stop_when_it_is_killed() {
    let dir = tempfile::tempdir().unwrap();
    let config = dir.path().join("config.toml");
    let settings = format!(
        "[llama_server]\ncommand = \"{}\"\n",
        fake_llama_server().display()
    );
    fs::write(&config, settings).unwrap();
    let mut nektar = tokio::process::Command::new(env!("CARGO_BIN_EXE_nektar-server"))
        .args(["--port", "0", "--backend", &nowhere(), "--start-llama"])
        .env("NEKTAR_CONFIG", &config)
        .env("XDG_STATE_HOME", dir.path().join("state"))
        .env("NEKTAR_DATA", dir.path().join("data"))
        .env("NEKTAR_LLAMA_MODELS", dir.path().join("store"))
        .env_remove("NEKTAR_LLAMA_URL")
        .stdout(std::process::Stdio::piped())
        .kill_on_drop(true)
        .spawn()
        .unwrap();
    let mut out = nektar.stdout.take().unwrap();
    let mut said = Vec::new();
    let url = loop {
        let mut piece = [0u8; 256];
        let n = out.read(&mut piece).await.unwrap();
        assert!(
            n > 0,
            "nektar-server said: {}",
            String::from_utf8_lossy(&said)
        );
        said.extend(&piece[..n]);
        let text = String::from_utf8_lossy(&said);
        if let Some(rest) = text.strip_prefix("nektar: ")
            && let Some(url) = rest.split_whitespace().next()
            && text.contains('\n')
        {
            break url.to_owned();
        }
    };

    let client = reqwest::Client::new();
    let router = eventually("the router runs", async || {
        let body = client
            .get(format!("{url}/llama/serve"))
            .header("X-Nektar-UI", "1")
            .send()
            .await
            .unwrap()
            .bytes()
            .await
            .unwrap();
        let status: Value = serde_json::from_slice(&body).unwrap();
        found_if(status["state"] == "running", status)
    })
    .await;
    let router = router["url"].as_str().unwrap();
    assert!(answers(router).await, "the router runs");

    // killed outright: nektar can't stop it, but the router hears of it
    nektar.start_kill().unwrap();
    nektar.wait().await.unwrap();
    eventually("the router ends with nektar", async || {
        !answers(router).await
    })
    .await;
}

// ---- llama.cpp's models from Hugging Face

/// A repository on the stand-in Hugging Face, `unsloth/tiny-GGUF`: two quantizations of a
/// model, a projector, an MTP draft in a folder, and a README. Each GGUF is a header and 64 KiB.
fn hf_repo(root: &Path) -> PathBuf {
    let repo = root.join("unsloth/tiny-GGUF");
    fs::create_dir_all(repo.join("MTP")).unwrap();
    for (file, architecture, name) in [
        ("tiny-Q4_K_M.gguf", "llama", "Tiny"),
        ("tiny-Q8_0.gguf", "llama", "Tiny"),
        ("mmproj-BF16.gguf", "clip", "Tiny projector"),
        ("MTP/mtp-tiny.gguf", "llama-assistant", "Tiny draft"),
    ] {
        let path = repo.join(file);
        write_gguf(&path, architecture, name);
        let mut bytes = fs::read(&path).unwrap();
        let padding = if file.contains("Q8") { 128 } else { 64 } << 10;
        bytes.extend(std::iter::repeat_n(7u8, padding));
        fs::write(&path, bytes).unwrap();
    }
    fs::write(repo.join("README.md"), "# Tiny").unwrap();
    repo
}

async fn nektar_with_hf(hf: &FakeHf) -> Nektar {
    nektar_with(Options {
        hf_url: Some(hf.url()),
        ..Options::default()
    })
    .await
}

impl Nektar {
    /// The last Hugging Face download, once it has ended.
    async fn pull_ended(&self) -> Value {
        eventually("the download ends", async || {
            let pull = call(self, "GET", "/llama/pull", None, &PAGE).await.json();
            let goes_on = ["downloading", "verifying", "cancelling"];
            let ended = !goes_on.iter().any(|phase| pull["phase"] == *phase);
            found_if(ended, pull)
        })
        .await
    }

    fn tiny_pull(&self, id: &str) -> Value {
        json!({
            "repo": "unsloth/tiny-GGUF", "revision": HF_COMMIT, "id": id,
            "model": ["tiny-Q4_K_M.gguf"], "projector": "mmproj-BF16.gguf",
            "draft": "MTP/mtp-tiny.gguf",
        })
    }
}

#[tokio::test]
async fn a_repository_s_files_are_listed_grouped() {
    let root = tempfile::tempdir().unwrap();
    hf_repo(root.path());
    let hf = FakeHf::start(0, root.path().to_owned()).await.unwrap();
    let nektar = nektar_with_hf(&hf).await;

    let path = "/llama/hf?repo=https://huggingface.co/unsloth/tiny-GGUF/tree/main";
    let reply = call(&nektar, "GET", path, None, &PAGE).await;
    assert_eq!(reply.status, 200, "{}", reply.text());
    let repo = reply.json();
    assert_eq!(repo["repo"], "unsloth/tiny-GGUF");
    assert_eq!(repo["revision"], HF_COMMIT);
    assert_eq!(repo["suggested_id"], "tiny");
    let labels: Vec<&str> = repo["quantizations"]
        .as_array()
        .unwrap()
        .iter()
        .map(|q| q["label"].as_str().unwrap())
        .collect();
    assert_eq!(labels, ["Q4_K_M", "Q8_0"]);
    assert_eq!(repo["projectors"][0]["path"], "mmproj-BF16.gguf");
    assert_eq!(repo["drafts"][0]["path"], "MTP/mtp-tiny.gguf");
    assert_eq!(
        repo["quantizations"][0]["files"][0]["sha256"]
            .as_str()
            .unwrap()
            .len(),
        64
    );
    assert!(repo["disk_free"].as_u64().is_some_and(|n| n > 0));

    let missing = call(
        &nektar,
        "GET",
        "/llama/hf?repo=someone/nothing",
        None,
        &PAGE,
    )
    .await;
    assert_eq!(missing.status, 404);
    assert!(missing.text().contains("HF_TOKEN"), "{}", missing.text());
    let wrong = call(&nektar, "GET", "/llama/hf?repo=nothing", None, &PAGE).await;
    assert_eq!(wrong.status, 400);
}

#[tokio::test]
async fn a_download_continues_after_a_broken_connection_and_installs_the_model() {
    let root = tempfile::tempdir().unwrap();
    hf_repo(root.path());
    let hf = FakeHf::start(0, root.path().to_owned()).await.unwrap();
    hf.break_after(10_000);
    let nektar = nektar_with_hf(&hf).await;

    let reply = call(
        &nektar,
        "POST",
        "/llama/pull",
        Some(nektar.tiny_pull("tiny")),
        &PAGE,
    )
    .await;
    assert_eq!(reply.status, 202, "{}", reply.text());
    assert_eq!(reply.json()["phase"], "downloading");
    let pull = nektar.pull_ended().await;
    assert_eq!(pull["phase"], "done", "{pull}");
    assert_eq!(pull["bytes_done"], pull["bytes_total"]);

    // each file broke off once, and went on from where it stopped
    let downloads = hf.downloads();
    let model = "unsloth/tiny-GGUF/tiny-Q4_K_M.gguf";
    assert_eq!(
        downloads
            .iter()
            .filter(|(file, _)| file == model)
            .map(|(_, from)| *from)
            .collect::<Vec<_>>(),
        [0, 10_000]
    );

    let listing = nektar.llama_listing().await;
    let tiny = &listing["models"][0];
    assert_eq!(tiny["id"], "tiny");
    assert_eq!(tiny["name"], "Tiny");
    assert_eq!(tiny["installed"], true, "{tiny}");
    assert_eq!(
        tiny["source"],
        json!({"kind": "huggingface", "repo": "unsloth/tiny-GGUF", "revision": HF_COMMIT})
    );
    let store = nektar.dir.path().join("llama-store");
    assert_eq!(
        tiny["files"][0]["path"],
        json!(store.join("tiny/tiny-Q4_K_M.gguf"))
    );
    assert_eq!(
        tiny["files"][2]["path"],
        json!(store.join("tiny/mtp-tiny.gguf"))
    );
    assert_eq!(tiny["files"][2]["architecture"], "llama-assistant");
    assert!(tiny["files"][0]["sha256"].is_string());
    assert!(!store.join("tiny.partial").exists());
    assert!(!store.join("tiny/pull.json").exists());
    let presets = fs::read_to_string(nektar.dir.path().join("llama-models.ini")).unwrap();
    assert!(presets.contains("[tiny]"), "{presets}");

    // the same id again is refused
    let again = call(
        &nektar,
        "POST",
        "/llama/pull",
        Some(nektar.tiny_pull("tiny")),
        &PAGE,
    )
    .await;
    assert_eq!(again.status, 400);
    assert!(again.text().contains("already a model called tiny"));

    // removed, its files go too
    let body = json!({"id": "tiny"});
    let reply = call(&nektar, "POST", "/llama/models/remove", Some(body), &PAGE).await;
    assert_eq!(reply.status, 200, "{}", reply.text());
    assert!(!store.join("tiny").exists());
}

#[tokio::test]
async fn a_file_that_doesn_t_match_its_checksum_is_deleted_and_the_download_fails() {
    let root = tempfile::tempdir().unwrap();
    hf_repo(root.path());
    let hf = FakeHf::start(0, root.path().to_owned()).await.unwrap();
    hf.corrupt("unsloth/tiny-GGUF/mmproj-BF16.gguf");
    let nektar = nektar_with_hf(&hf).await;

    let reply = call(
        &nektar,
        "POST",
        "/llama/pull",
        Some(nektar.tiny_pull("tiny")),
        &PAGE,
    )
    .await;
    assert_eq!(reply.status, 202, "{}", reply.text());
    let pull = nektar.pull_ended().await;
    assert_eq!(pull["phase"], "failed");
    assert!(
        pull["message"]
            .as_str()
            .unwrap()
            .contains("mmproj-BF16.gguf didn't match its checksum"),
        "{pull}"
    );
    let partial = nektar.dir.path().join("llama-store/tiny.partial");
    assert!(
        partial.join("tiny-Q4_K_M.gguf").exists(),
        "kept, to go on from"
    );
    assert!(!partial.join("mmproj-BF16.gguf").exists());
    assert_eq!(nektar.llama_listing().await["models"], json!([]));

    // a file the repository hasn't, and a request from elsewhere, are refused
    let mut wrong = nektar.tiny_pull("other");
    wrong["model"] = json!(["README.md"]);
    let reply = call(&nektar, "POST", "/llama/pull", Some(wrong), &PAGE).await;
    assert_eq!(reply.status, 400);
    assert!(reply.text().contains("isn't a GGUF"));
    let reply = call(
        &nektar,
        "POST",
        "/llama/pull",
        Some(nektar.tiny_pull("other")),
        &[],
    )
    .await;
    assert_eq!(reply.status, 403);
}

// ------------------------------------------------------------------ page storage

#[tokio::test]
async fn store_settings_and_prompts_are_page_only_and_theme_is_in_html() {
    let nektar = nektar().await;
    let path = "/store/settings";
    let origin = format!("http://127.0.0.1:{}", nektar.port());
    let foreign_port = "http://127.0.0.1:1";
    for headers in [
        &[][..],
        &[PAGE[0], ("Origin", "https://example.com")],
        &[PAGE[0], ("Origin", foreign_port)],
        &[PAGE[0], ("Host", "example.com")],
    ] {
        assert_eq!(call(&nektar, "GET", path, None, headers).await.status, 403);
        assert_eq!(
            call(
                &nektar,
                "PUT",
                path,
                Some(json!({"theme": "light"})),
                headers
            )
            .await
            .status,
            403
        );
    }
    let headers = [PAGE[0], ("Origin", &origin)];
    assert_eq!(
        call(&nektar, "GET", path, None, &headers).await.json(),
        json!({})
    );
    let settings = json!({"theme": "light", "monitorTab": "profiling", "temp": 0.6});
    assert_eq!(
        call(&nektar, "PUT", path, Some(settings.clone()), &headers)
            .await
            .status,
        204
    );
    assert_eq!(
        call(&nektar, "GET", path, None, &PAGE).await.json(),
        settings
    );

    let page = nektar.dir.path().join("static");
    fs::create_dir(&page).unwrap();
    fs::write(
        page.join("index.html"),
        r#"<!doctype html><html lang="en" data-theme="dark"><body></body></html>"#,
    )
    .unwrap();
    assert!(
        call(&nektar, "GET", "/", None, &[])
            .await
            .text()
            .contains(r#"data-theme="light""#)
    );

    let prompts = "/store/prompts";
    let prompt = "/store/prompts/p";
    assert_eq!(
        call(&nektar, "GET", prompts, None, &PAGE).await.json(),
        json!([])
    );
    let body = json!({"name": "Short", "text": "Be brief.", "updated": 5});
    assert_eq!(
        call(&nektar, "PUT", prompt, Some(body), &PAGE).await.status,
        204
    );
    assert_eq!(
        call(&nektar, "GET", prompts, None, &PAGE).await.json(),
        // without suggested replies, unless it says
        json!([{"id": "p", "name": "Short", "text": "Be brief.", "updated": 5, "suggest": false, "suggestPrompt": ""}])
    );
    assert_eq!(
        call(&nektar, "DELETE", prompt, None, &PAGE).await.status,
        204
    );
    assert_eq!(
        call(&nektar, "GET", prompts, None, &PAGE).await.json(),
        json!([])
    );

    let skills = "/store/skills";
    let skill = "/store/skills/s";
    assert_eq!(call(&nektar, "GET", skills, None, &[]).await.status, 403);
    let body = json!({"name": "Image prompts", "description": "for an image generator",
                      "text": "Describe the subject, then the light.", "updated": 7});
    assert_eq!(
        call(&nektar, "PUT", skill, Some(body.clone()), &PAGE)
            .await
            .status,
        204
    );
    assert_eq!(
        call(&nektar, "GET", skills, None, &PAGE).await.json(),
        json!([with(body.clone(), json!({"id": "s", "files": []}))])
    );

    // a file it carries: uploaded as any file is, then named with the skill
    let headers = [PAGE[0], ("Content-Type", "application/json")];
    let workflow = br#"{"6": {"class_type": "CLIPTextEncode"}}"#;
    let stored = call_raw(&nektar, "POST", "/store/files", Some(workflow), &headers).await;
    let hash = stored.json()["hash"].as_str().unwrap().to_owned();
    let file = json!({"name": "portrait.json", "hash": hash, "mime": "application/json",
                      "description": "The portrait workflow.\n`prompt` takes tags."});
    let carrying = with(body.clone(), json!({"files": [file], "updated": 8}));
    assert_eq!(
        call(&nektar, "PUT", skill, Some(carrying.clone()), &PAGE)
            .await
            .status,
        204
    );
    let listed = call(&nektar, "GET", skills, None, &PAGE).await.json();
    assert_eq!(listed[0]["files"][0]["size"], workflow.len());
    assert_eq!(listed[0]["files"][0]["description"], file["description"]);
    let bad_name = with(
        carrying,
        json!({"files": [with(file.clone(), json!({"name": "../x"}))]}),
    );
    let refused = call(&nektar, "PUT", skill, Some(bad_name), &PAGE).await;
    assert_eq!(refused.status, 400);
    assert!(refused.json()["error"].as_str().unwrap().contains("slash"));

    assert_eq!(
        call(&nektar, "DELETE", skill, None, &PAGE).await.status,
        204
    );
    assert_eq!(
        call(
            &nektar,
            "GET",
            &format!("/store/attachments/{hash}"),
            None,
            &PAGE
        )
        .await
        .status,
        404,
        "its file went with it"
    );
    assert_eq!(
        call(&nektar, "GET", skills, None, &PAGE).await.json(),
        json!([])
    );
}

/// A zip file's entries, in order, by path: each read through the central directory, checked
/// against its local header and its CRC, and stored as it is (the export compresses nothing).
fn unzip(zip: &[u8]) -> Vec<(String, Vec<u8>)> {
    let u16_at = |at: usize| usize::from(u16::from_le_bytes([zip[at], zip[at + 1]]));
    let u32_at = |at: usize| {
        u32::from_le_bytes(zip[at..at + 4].try_into().unwrap())
            .try_into()
            .unwrap()
    };
    // a CRC-32 worked out bit by bit, apart from the server's table
    let crc32 = |bytes: &[u8]| {
        let mut crc = !0u32;
        for &byte in bytes {
            crc ^= u32::from(byte);
            for _ in 0..8 {
                crc = if crc & 1 == 1 {
                    (crc >> 1) ^ 0xEDB8_8320
                } else {
                    crc >> 1
                };
            }
        }
        !crc
    };
    let end = zip.len() - 22;
    assert_eq!(
        &zip[end..end + 4],
        b"PK\x05\x06",
        "no comment after the directory"
    );
    let count = u16_at(end + 10);
    let mut at: usize = u32_at(end + 16);
    let mut entries = Vec::new();
    for _ in 0..count {
        assert_eq!(&zip[at..at + 4], b"PK\x01\x02");
        assert_eq!(u16_at(at + 8) & 1 << 11, 1 << 11, "a UTF-8 name");
        assert_eq!(u16_at(at + 10), 0, "stored");
        let crc: usize = u32_at(at + 16);
        let size: usize = u32_at(at + 24);
        assert_eq!(u32_at(at + 20), size);
        let name_len = u16_at(at + 28);
        let skip = name_len + u16_at(at + 30) + u16_at(at + 32);
        let name = String::from_utf8(zip[at + 46..at + 46 + name_len].to_vec()).unwrap();
        let local: usize = u32_at(at + 42);
        assert_eq!(&zip[local..local + 4], b"PK\x03\x04");
        assert_eq!(
            &zip[local + 30..local + 30 + u16_at(local + 26)],
            name.as_bytes()
        );
        let data = local + 30 + u16_at(local + 26) + u16_at(local + 28);
        let bytes = zip[data..data + size].to_vec();
        assert_eq!(crc32(&bytes) as usize, crc, "{name}");
        entries.push((name, bytes));
        at += 46 + skip;
    }
    entries
}

#[tokio::test]
async fn a_skill_exports_as_a_zip_of_its_fields_and_files() {
    let nektar = nektar().await;
    let missing = call(&nektar, "GET", "/store/skills/none/export", None, &LINK).await;
    assert_eq!(missing.status, 404);
    assert_eq!(missing.json()["error"], "Skill not found.");

    // a skill with no files: skill.json alone
    let bare = json!({"name": "Image prompts", "description": "for an image generator",
                      "text": "Describe the subject,\nthen the light.", "updated": 1_797_083_131_000_i64});
    call(&nektar, "PUT", "/store/skills/bare", Some(bare), &PAGE).await;
    let export = call(&nektar, "GET", "/store/skills/bare/export", None, &LINK).await;
    assert_eq!(export.status, 200);
    assert_eq!(export.header("content-type"), Some("application/zip"));
    assert_eq!(export.header("cache-control"), Some("no-store"));
    assert_eq!(
        export.header("content-disposition"),
        Some(
            "attachment; filename=\"image-prompts-skill.zip\"; \
             filename*=UTF-8''image%2Dprompts%2Dskill%2Ezip"
        )
    );
    let entries = unzip(&export.body);
    assert_eq!(entries.len(), 1);
    assert_eq!(entries[0].0, "skill.json");
    let manifest: Value = serde_json::from_slice(&entries[0].1).unwrap();
    assert_eq!(
        manifest,
        json!({
            "format": "nektar-skill",
            "version": 1,
            "skill": {"id": "bare", "name": "Image prompts", "description": "for an image generator",
                      "instructions": "Describe the subject,\nthen the light.",
                      "updated": 1_797_083_131_000_i64},
            "files": [],
        })
    );

    // files, two of them binary, with names that need making safe to unzip
    let upload = async |bytes: &[u8], mime: &str| {
        let headers = [PAGE[0], ("Content-Type", mime)];
        let stored = call_raw(&nektar, "POST", "/store/files", Some(bytes), &headers).await;
        stored.json()["hash"].as_str().unwrap().to_owned()
    };
    let carried: [(&str, &[u8], &str, &str); 6] = [
        (
            "portrait.json",
            br#"{"6": {"class_type": "CLIPTextEncode"}}"#,
            "application/json",
            "The portrait workflow.\n`prompt` takes tags.",
        ),
        ("a:b.txt", b"colon", "text/plain", ""),
        ("a?b.txt", b"question", "text/plain", "the second a_b"),
        (
            "CON.txt",
            b"a device's name",
            "text/plain",
            "Windows keeps it",
        ),
        (
            "trailing.",
            &[0, 159, 255, 10, 13],
            "application/octet-stream",
            "binary",
        ),
        ("Größe.png", &[137, 80, 78, 71, 0, 0], "image/png", "größer"),
    ];
    let mut files = Vec::new();
    for (name, bytes, mime, description) in carried {
        let hash = upload(bytes, mime).await;
        files.push(json!({"name": name, "hash": hash, "mime": mime, "description": description}));
    }
    let skill = json!({"name": "Größe & Co.", "description": "", "text": "Use the files.",
                       "updated": 5, "files": files});
    assert_eq!(
        call(&nektar, "PUT", "/store/skills/files", Some(skill), &PAGE)
            .await
            .status,
        204
    );
    let export = call(&nektar, "GET", "/store/skills/files/export", None, &LINK).await;
    assert_eq!(
        export.header("content-disposition"),
        Some(
            "attachment; filename=\"gr-e-co-skill.zip\"; \
             filename*=UTF-8''gr%C3%B6%C3%9Fe%2Dco%2Dskill%2Ezip"
        )
    );
    let entries = unzip(&export.body);
    let paths: Vec<&str> = entries.iter().map(|(path, _)| path.as_str()).collect();
    let safe = [
        "files/portrait.json",
        "files/a_b.txt",
        "files/a_b (2).txt",
        "files/_CON.txt",
        "files/trailing_",
        "files/Größe.png",
    ];
    assert_eq!(paths[0], "skill.json");
    assert_eq!(paths[1..], safe);
    let manifest: Value = serde_json::from_slice(&entries[0].1).unwrap();
    assert_eq!(
        manifest["skill"],
        json!({"id": "files", "name": "Größe & Co.", "description": "",
               "instructions": "Use the files.", "updated": 5})
    );
    let listed = manifest["files"].as_array().unwrap();
    assert_eq!(listed.len(), carried.len());
    for (i, (name, bytes, mime, description)) in carried.iter().enumerate() {
        assert_eq!(
            listed[i],
            json!({"name": name, "path": safe[i], "description": description, "mime": mime,
                   "size": bytes.len(), "sha256": files[i]["hash"]}),
        );
        assert_eq!(entries[i + 1].1, *bytes, "{name}");
    }
}

#[tokio::test]
async fn an_exported_skill_imports_as_a_new_one_with_its_files() {
    let nektar = nektar().await;
    let zip_headers = [PAGE[0], ("Content-Type", "application/zip")];
    let refused = call_raw(&nektar, "POST", "/store/skills", Some(b"PK"), &[]).await;
    assert_eq!(refused.status, 403, "the page's only");
    let refused = call(&nektar, "POST", "/store/skills", Some(json!({})), &PAGE).await;
    assert_eq!(refused.status, 415);
    let refused = call_raw(
        &nektar,
        "POST",
        "/store/skills",
        Some(b"not a zip"),
        &zip_headers,
    )
    .await;
    assert_eq!(refused.status, 400);
    assert_eq!(refused.json()["error"], "The file isn't a zip file.");

    let file_headers = [PAGE[0], ("Content-Type", "image/png")];
    let picture: &[u8] = &[137, 80, 78, 71, 0, 0, 255];
    let stored = call_raw(
        &nektar,
        "POST",
        "/store/files",
        Some(picture),
        &file_headers,
    )
    .await;
    let hash = stored.json()["hash"].as_str().unwrap().to_owned();
    let skill = json!({"name": "Größe", "description": "when it's big", "text": "Scale it.",
                       "updated": 5, "files": [{"name": "a?b.png", "hash": hash,
                       "mime": "image/png", "description": "a reference"}]});
    call(&nektar, "PUT", "/store/skills/big", Some(skill), &PAGE).await;
    let zip = call(&nektar, "GET", "/store/skills/big/export", None, &PAGE)
        .await
        .body;

    let imported = call_raw(&nektar, "POST", "/store/skills", Some(&zip), &zip_headers).await;
    assert_eq!(imported.status, 200);
    let imported = imported.json();
    let id = imported["id"].as_str().unwrap();
    assert_ne!(id, "big");
    assert!(imported["updated"].as_i64().unwrap() > 5, "now");
    assert_eq!(
        imported,
        json!({"id": id, "name": "Größe (imported)", "description": "when it's big",
               "text": "Scale it.", "updated": imported["updated"],
               "files": [{"name": "a?b.png", "hash": hash, "mime": "image/png",
                          "size": picture.len(), "description": "a reference"}]})
    );
    let listed = call(&nektar, "GET", "/store/skills", None, &PAGE)
        .await
        .json();
    assert_eq!(listed[0], imported, "first, as the newest");
    assert_eq!(listed.as_array().unwrap().len(), 2);

    // its files are its own: deleting the skill it came from leaves them
    call(&nektar, "DELETE", "/store/skills/big", None, &PAGE).await;
    let file = call(
        &nektar,
        "GET",
        &format!("/store/attachments/{hash}"),
        None,
        &PAGE,
    )
    .await;
    assert_eq!(file.body, picture);
}

#[tokio::test]
async fn the_files_page_reads_the_files_a_page_at_a_time() {
    let nektar = nektar().await;
    // two chats, Garden and Heron, with a document in each of their questions, a minute apart
    let mut hashes = Vec::new();
    for (chat, title) in [("garden", "Garden"), ("heron", "Heron")] {
        let path = format!("/store/conversations/{chat}");
        let meta = json!({"title": title, "created": 1, "updated": 1});
        assert_eq!(
            call(&nektar, "PUT", &path, Some(meta), &PAGE).await.status,
            204
        );
        for n in 0..4 {
            let name = format!("{chat}-{n}.txt");
            let headers = [PAGE[0], ("Content-Type", "text/plain")];
            let stored = call_raw(
                &nektar,
                "POST",
                "/store/files",
                Some(name.as_bytes()),
                &headers,
            )
            .await;
            let hash = stored.json()["hash"].as_str().unwrap().to_owned();
            let created = if chat == "garden" {
                n * 2 + 1
            } else {
                n * 2 + 2
            } * 60_000;
            let parent = (n > 0).then(|| format!("q{}", n - 1));
            let question = json!({"id": format!("q{n}"), "parent": parent, "created": created,
                                  "role": "user", "content": "notes",
                                  "files": [{"name": name, "mime": "text/plain", "size": 11, "hash": hash}]});
            let at = format!("{path}/messages/q{n}");
            assert_eq!(
                call(&nektar, "PUT", &at, Some(question), &PAGE)
                    .await
                    .status,
                204
            );
            hashes.push((created, hash));
        }
    }
    hashes.sort_by(|a, b| b.cmp(a));
    let newest_first: Vec<String> = hashes.into_iter().map(|(_, hash)| hash).collect();
    let names = |page: &Value| -> Vec<String> {
        page["files"]
            .as_array()
            .unwrap()
            .iter()
            .map(|f| f["hash"].as_str().unwrap().to_owned())
            .collect()
    };

    // only the page reads them
    let first = "/store/files?limit=3";
    assert_eq!(call(&nektar, "GET", first, None, &[]).await.status, 403);
    let page = call(&nektar, "GET", first, None, &PAGE).await;
    assert_eq!(page.status, 200, "{}", page.text());
    let page = page.json();
    assert_eq!(names(&page), newest_first[..3]);
    assert_eq!(
        page["counts"],
        json!({"all": 8, "uploaded": 8, "generated": 0, "downloaded": 0})
    );
    assert_eq!(
        page["size"],
        json!(4 * "garden-0.txt".len() + 4 * "heron-0.txt".len())
    );

    // the next page's first file goes, between the pages: the rest come, each once
    let gone = json!({"hashes": [newest_first[3]]});
    let deleted = call(&nektar, "POST", "/store/files/delete", Some(gone), &PAGE).await;
    assert_eq!(deleted.status, 204, "{}", deleted.text());
    let mut seen = names(&page);
    let mut next = page["next"].as_str().map(str::to_owned);
    while let Some(after) = next {
        let path = format!("/store/files?limit=3&after={after}");
        let page = call(&nektar, "GET", &path, None, &PAGE).await.json();
        assert_eq!(page["counts"]["all"], 7);
        seen.extend(names(&page));
        next = page["next"].as_str().map(str::to_owned);
    }
    let left: Vec<String> = newest_first
        .iter()
        .filter(|hash| **hash != newest_first[3])
        .cloned()
        .collect();
    assert_eq!(seen, left);

    // searched and filtered on the server, whatever the page
    let herons = call(&nektar, "GET", "/store/files?q=HERON&limit=2", None, &PAGE)
        .await
        .json();
    assert_eq!(herons["counts"]["all"], 4);
    assert_eq!(herons["files"].as_array().unwrap().len(), 2);
    assert!(herons["next"].is_string());
    let named = call(&nektar, "GET", "/store/files?q=garden-1", None, &PAGE)
        .await
        .json();
    assert_eq!(named["files"][0]["name"], "garden-1.txt");
    let generated = call(&nektar, "GET", "/store/files?filter=generated", None, &PAGE)
        .await
        .json();
    assert_eq!(generated["files"], json!([]));
    assert_eq!(generated["counts"]["uploaded"], 7);

    // a cursor that names no file's place, or a filter there isn't, is refused
    for path in [
        "/store/files?after=yesterday",
        "/store/files?filter=everything",
    ] {
        assert_eq!(
            call(&nektar, "GET", path, None, &PAGE).await.status,
            400,
            "{path}"
        );
    }
}

#[tokio::test]
async fn disk_use_shows_each_chat_and_each_kind_and_measures_the_folders_again_when_asked() {
    let nektar = nektar().await;
    let data = nektar.dir.path().join("data");
    let blob = vec![9u8; 40_000];
    let hash = upload_file(&nektar, "application/octet-stream", &blob).await;
    for (chat, title) in [("big", "Big"), ("small", "Small")] {
        let path = format!("/store/conversations/{chat}");
        let meta = json!({"title": title, "created": 1, "updated": 1});
        let saved = call(&nektar, "PUT", &path, Some(meta), &PAGE).await;
        assert_eq!(saved.status, 204, "{}", saved.text());
        let mut question = json!({"id": "q1", "parent": null, "created": 1, "role": "user",
                                  "content": "Hello there"});
        if chat == "big" {
            question["files"] = json!([{"name": "blob.bin", "mime": "application/octet-stream",
                        "size": blob.len(), "hash": hash}]);
        }
        let at = format!("{path}/messages/q1");
        let saved = call(&nektar, "PUT", &at, Some(question), &PAGE).await;
        assert_eq!(saved.status, 204, "{}", saved.text());
    }
    // the big chat's cloned repository
    fs::create_dir_all(data.join("repos/big/tools")).unwrap();
    fs::write(data.join("repos/big/tools/README.md"), vec![1u8; 100_000]).unwrap();
    // llama.cpp's models
    fs::create_dir_all(nektar.dir.path().join("llama-store")).unwrap();
    fs::write(
        nektar.dir.path().join("llama-store/tiny.gguf"),
        vec![2u8; 8000],
    )
    .unwrap();

    // only the page reads it
    assert_eq!(
        call(&nektar, "GET", "/store/disk-use", None, &[])
            .await
            .status,
        403
    );
    let shown = call(&nektar, "GET", "/store/disk-use", None, &PAGE).await;
    assert_eq!(shown.status, 200, "{}", shown.text());
    let shown = shown.json();
    assert_eq!(shown["folder"], data.display().to_string());
    let parts = &shown["parts"];
    let part = |name: &str| parts[name].as_u64().unwrap();
    assert!(part("files") >= 40_000, "{parts}");
    assert!(part("repos") >= 100_000, "{parts}");
    assert!(part("models") >= 8000, "{parts}");
    assert!(part("database") > 0, "{parts}");
    let sum: u64 = ["models", "files", "repos", "code", "database", "other"]
        .iter()
        .map(|name| part(name))
        .sum();
    assert_eq!(shown["total"].as_u64().unwrap(), sum);
    let chats = shown["chats"].as_array().unwrap();
    let ids: Vec<&str> = chats.iter().map(|c| c["id"].as_str().unwrap()).collect();
    assert_eq!(ids, ["big", "small"]);
    let big = &chats[0];
    assert_eq!(big["title"], "Big");
    assert_eq!(big["binned"], false);
    assert_eq!(big["files"], 40_000);
    assert!(big["repos"].as_u64().unwrap() >= 100_000, "{big}");
    assert!(big["messages"].as_u64().unwrap() >= "Hello there".len() as u64);
    assert_eq!(chats[1]["files"], 0);
    assert_eq!(chats[1]["repos"], 0);
    let measured = shown["measured"].as_i64().unwrap();

    // scratch files written since: not seen until measured again
    fs::create_dir_all(data.join("scratch/small")).unwrap();
    fs::write(data.join("scratch/small/crop.png"), vec![3u8; 50_000]).unwrap();
    let kept = call(&nektar, "GET", "/store/disk-use", None, &PAGE)
        .await
        .json();
    assert_eq!(kept["measured"].as_i64().unwrap(), measured);
    let small = |shown: &Value| {
        shown["chats"]
            .as_array()
            .unwrap()
            .iter()
            .find(|c| c["id"] == "small")
            .unwrap()["code"]
            .as_u64()
            .unwrap()
    };
    assert_eq!(small(&kept), 0);
    let again = call(&nektar, "GET", "/store/disk-use?again=true", None, &PAGE)
        .await
        .json();
    assert!(small(&again) >= 50_000, "{again}");
    assert!(again["parts"]["code"].as_u64().unwrap() >= 50_000);

    // a chat in the bin is still listed, marked as binned
    let binned = call(
        &nektar,
        "POST",
        "/store/conversations/small/bin",
        None,
        &PAGE,
    )
    .await;
    assert!(binned.status < 300, "{}", binned.text());
    let shown = call(&nektar, "GET", "/store/disk-use", None, &PAGE)
        .await
        .json();
    let small_chat = shown["chats"]
        .as_array()
        .unwrap()
        .iter()
        .find(|c| c["id"] == "small")
        .cloned()
        .unwrap();
    assert_eq!(small_chat["binned"], true);
}

#[tokio::test]
async fn store_conversation_search_edit_delete_and_fork() {
    let nektar = nektar().await;
    let path = "/store/conversations/chat";
    let positions = [
        "/store/conversations/chat/messages/q1",
        "/store/conversations/chat/messages/a1",
        "/store/conversations/chat/messages/q2",
    ];
    let meta =
        json!({"title": "Project notebook", "created": 10, "updated": 10, "promptId": "plain"});
    assert_eq!(
        call(&nektar, "PUT", path, Some(meta), &PAGE).await.status,
        204
    );
    let list = call(
        &nektar,
        "GET",
        "/store/conversations?q=project",
        None,
        &PAGE,
    )
    .await
    .json();
    assert_eq!(list[0]["id"], "chat");
    assert_eq!(list[0]["promptId"], "plain");
    assert!(list[0].get("messages").is_none());

    let user = json!({"id": "q1", "parent": null, "created": 1, "role": "user",
                      "content": "The ratio was 10% at phase_2.",
                      "docs": [{"name": "notes", "text": "extracted document"}]});
    let assistant = json!({"id": "a1", "parent": "q1", "created": 2, "role": "assistant",
                           "content": "Answer", "reasoning": "Thought", "finish": "stop",
                           "stats": {"out": 44}, "sources": [{"url": "https://example.com", "title": "Example"}]});
    let next = json!({"id": "q2", "parent": "a1", "created": 3, "role": "user", "content": "A later turn"});
    for (position, message) in
        positions
            .into_iter()
            .zip([user.clone(), assistant.clone(), next.clone()])
    {
        assert_eq!(
            call(&nektar, "PUT", position, Some(message), &PAGE)
                .await
                .status,
            204
        );
    }
    assert_eq!(
        call(
            &nektar,
            "PATCH",
            positions[1],
            Some(json!({"thinkOpen": true})),
            &PAGE
        )
        .await
        .status,
        204
    );
    let detail = call(&nektar, "GET", path, None, &PAGE).await.json();
    assert_eq!(
        detail["messages"],
        json!([user, with(assistant, json!({"thinkOpen": true})), next])
    );
    assert_eq!(
        call(&nektar, "GET", "/store/conversations?q=10%25", None, &PAGE)
            .await
            .json()[0]["id"],
        "chat"
    );
    assert_eq!(
        call(&nektar, "GET", "/store/conversations?q=phase_", None, &PAGE)
            .await
            .json()[0]["id"],
        "chat"
    );
    assert_eq!(
        call(&nektar, "GET", "/store/conversations?q=%25zzz", None, &PAGE)
            .await
            .json(),
        json!([])
    );
    assert_eq!(
        call(
            &nektar,
            "GET",
            "/store/conversations?q=extracted",
            None,
            &PAGE
        )
        .await
        .json(),
        json!([])
    );

    // an edit leaves the messages after it
    let replacement =
        json!({"id": "a1", "parent": "q1", "created": 2, "role": "assistant", "content": "Edited"});
    assert_eq!(
        call(
            &nektar,
            "PUT",
            positions[1],
            Some(replacement.clone()),
            &PAGE
        )
        .await
        .status,
        204
    );
    let rename =
        json!({"title": "Renamed", "created": 20, "updated": 20, "promptId": null, "leaf": "q2"});
    assert_eq!(
        call(&nektar, "PUT", path, Some(rename), &PAGE).await.status,
        204
    );
    let detail = call(&nektar, "GET", path, None, &PAGE).await.json();
    assert_eq!(detail["title"], "Renamed");
    assert_eq!(detail["created"], 10);
    assert_eq!(detail["promptId"], Value::Null);
    assert_eq!(detail["leaf"], "q2");
    assert_eq!(
        detail["messages"],
        json!([user, replacement.clone(), next.clone()])
    );

    // a fork up to the edited answer, as a new conversation
    let fork = json!({"into": "copy", "title": "Renamed (fork)", "message": "a1", "leaf": "q2", "mode": "to"});
    let copy = call(
        &nektar,
        "POST",
        "/store/conversations/chat/fork",
        Some(fork),
        &PAGE,
    )
    .await;
    assert_eq!(copy.status, 200);
    let copy = copy.json();
    assert_eq!(copy["id"], "copy");
    assert_eq!(copy["leaf"], "a1");
    assert_eq!(copy["messages"], json!([user, replacement]));

    // the answer deleted: the later question follows the first
    assert_eq!(
        call(&nektar, "DELETE", positions[1], None, &PAGE)
            .await
            .status,
        204
    );
    let detail = call(&nektar, "GET", path, None, &PAGE).await.json();
    assert_eq!(
        detail["messages"],
        json!([user, with(next, json!({"parent": "q1"}))])
    );
    assert_eq!(
        call(&nektar, "DELETE", "/store/conversations/copy", None, &PAGE)
            .await
            .status,
        204
    );
    assert_eq!(call(&nektar, "DELETE", path, None, &PAGE).await.status, 204);
    assert_eq!(call(&nektar, "GET", path, None, &PAGE).await.status, 404);
    assert_eq!(
        call(&nektar, "GET", "/store/conversations", None, &PAGE)
            .await
            .json(),
        json!([])
    );
}

#[tokio::test]
async fn a_draft_is_kept_for_the_page_only() {
    let nektar = nektar().await;
    let headers = [PAGE[0], ("Content-Type", "image/jpeg")];
    let upload = call_raw(
        &nektar,
        "POST",
        "/store/attachments",
        Some(b"cat"),
        &headers,
    )
    .await;
    let hash = upload.json()["hash"].as_str().unwrap().to_owned();
    let draft = "/store/drafts/new";
    assert_eq!(call(&nektar, "GET", draft, None, &PAGE).await.status, 404);
    assert_eq!(call(&nektar, "GET", draft, None, &[]).await.status, 403);

    let body = json!({"text": "Half a question", "skill": null,
                      "images": [{"name": "cat.jpg", "hash": hash}], "docs": []});
    assert_eq!(
        call(&nektar, "PUT", draft, Some(body.clone()), &[])
            .await
            .status,
        403
    );
    assert_eq!(
        call(&nektar, "PUT", draft, Some(body.clone()), &PAGE)
            .await
            .status,
        204
    );
    let saved = call(&nektar, "GET", draft, None, &PAGE).await.json();
    assert_eq!(saved["text"], "Half a question");
    assert_eq!(saved["images"], body["images"]);

    let unknown = json!({"text": "x", "images": [{"name": "y", "hash": "0".repeat(64)}]});
    assert_eq!(
        call(&nektar, "PUT", draft, Some(unknown), &PAGE)
            .await
            .status,
        404
    );
    assert_eq!(
        call(&nektar, "DELETE", draft, None, &PAGE).await.status,
        204
    );
    assert_eq!(call(&nektar, "GET", draft, None, &PAGE).await.status, 404);
}

/// The stand-in podman (tests/fake-podman), its state in `state`: a script to run in its place.
fn fake_podman(dir: &Path) -> PathBuf {
    let state = dir.join("podman");
    fs::create_dir_all(&state).unwrap();
    let fake = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fake-podman");
    let script = dir.join("podman.sh");
    fs::write(
        &script,
        format!(
            "#!/bin/sh\nFAKE_PODMAN_DIR='{}' exec '{}' \"$@\"\n",
            state.display(),
            fake.display()
        ),
    )
    .unwrap();
    use std::os::unix::fs::PermissionsExt;
    fs::set_permissions(&script, fs::Permissions::from_mode(0o755)).unwrap();
    script
}

/// Waits until the stand-in podman, its state in `dir`, was called with arguments that begin so.
async fn podman_called(dir: &Path, with: &str) {
    eventually(format!("podman {with}"), async || {
        let log = fs::read_to_string(dir.join("podman/log")).unwrap_or_default();
        found_if(log.lines().any(|call| call.starts_with(with)), log)
    })
    .await;
}

#[tokio::test]
async fn settings_build_the_sandbox_and_follow_the_build() {
    let without = nektar().await;
    let status = call(&without, "GET", "/sandbox", None, &PAGE).await.json();
    assert_eq!(
        (status["podman"].as_bool(), status["image"].as_bool()),
        (Some(false), Some(false))
    );
    let refused = call(&without, "POST", "/sandbox/build", Some(json!({})), &PAGE).await;
    assert_eq!(refused.status, 409);
    assert!(
        refused.json()["error"]
            .as_str()
            .unwrap()
            .contains("Podman isn't installed")
    );

    let dir = tempfile::tempdir().unwrap();
    let nektar = nektar_with(Options {
        podman: Some(fake_podman(dir.path())),
        ..Options::default()
    })
    .await;
    let status = call(&nektar, "GET", "/sandbox", None, &PAGE).await.json();
    assert_eq!(
        (status["podman"].as_bool(), status["image"].as_bool()),
        (Some(true), Some(false))
    );
    assert_eq!(
        call(&nektar, "POST", "/sandbox/build", Some(json!({})), &[])
            .await
            .status,
        403
    );

    let started = call(&nektar, "POST", "/sandbox/build", Some(json!({})), &PAGE).await;
    assert_eq!(started.status, 202);
    let status = eventually("the build ends", async || {
        let status = call(&nektar, "GET", "/sandbox", None, &PAGE).await.json();
        found_if(status["building"] == false, status)
    })
    .await;
    assert_eq!(status["image"], true);
    assert_eq!(status["failed"], Value::Null);
    assert_eq!(
        status["output"].as_array().unwrap().last().unwrap(),
        "COMMIT localhost/nektar-sandbox:4"
    );
    assert!(
        status["inventory"]
            .as_str()
            .unwrap()
            .starts_with("Python 3.13")
    );
}

/// A server with the stand-in podman, its image built, and Settings' "Running code" on.
async fn sandboxed(dir: &Path) -> Nektar {
    let nektar = nektar_with(Options {
        podman: Some(fake_podman(dir)),
        ..Options::default()
    })
    .await;
    fs::write(dir.join("podman/image"), "").unwrap();
    let on = json!({"advancedTools": true});
    let saved = call(&nektar, "PUT", "/store/settings", Some(on), &PAGE).await;
    assert_eq!(saved.status, 204, "{}", saved.text());
    nektar
}

#[tokio::test]
async fn the_model_runs_code_on_the_attached_files_and_the_user_gets_what_it_writes() {
    let dir = tempfile::tempdir().unwrap();
    let nektar = sandboxed(dir.path()).await;
    let headers = [PAGE[0], ("Content-Type", "text/plain")];
    let notes = b"The NPU is fast.";
    let stored = call_raw(&nektar, "POST", "/store/files", Some(notes), &headers).await;
    let hash = stored.json()["hash"].as_str().unwrap().to_owned();
    let mut asked = question("q1", None, "What do my notes say?");
    asked["files"] = json!([{"name": "notes.txt", "hash": hash, "mime": "text/plain", "size": 16}]);
    let code = "print(open('in/notes.txt').read())\nopen('out/answer.txt', 'w').write('42')";
    nektar
        .flm
        .call_tool("run", json!({"language": "python", "code": code}));

    let start = turn_request("chat", asked, "r1", json!({"model": "qwen3:0.6b"}));
    let started = call(&nektar, "POST", "/turns", Some(start), &PAGE).await;
    assert_eq!(started.status, 200, "{}", started.text());
    let reply = finished_reply(&nektar, "chat", "r1").await;
    assert_eq!(reply["finish"], "stop", "{reply}");
    assert_eq!(reply["content"], "Hello there!");
    // where the round of tool calls ended, for the page to draw the work in order: nothing
    // written before the call, then its one step; the answer after
    assert_eq!(
        reply["rounds"],
        json!([{"reasoning": 0, "content": 0, "steps": 1}])
    );
    assert!(reply["stats"]["took"].as_f64().unwrap() > 0.0, "{reply}");

    // the step, for the page
    let step = &reply["steps"][0];
    assert_eq!(
        (
            &step["kind"],
            &step["language"],
            &step["code"],
            &step["state"]
        ),
        (&json!("run"), &json!("python"), &json!(code), &json!("ok")),
        "{step}"
    );
    assert_eq!(step["exit"], 0);
    // and the last line's value, as a notebook shows it: what write answers
    assert_eq!(step["stdout"], "The NPU is fast.\n2\n");
    assert_eq!(step["files"], json!(["answer.txt"]));
    // the file written, in the store, named on the reply
    let file = &reply["files"][0];
    assert_eq!(
        (&file["name"], &file["mime"], &file["size"]),
        (&json!("answer.txt"), &json!("text/plain"), &json!(2))
    );
    let path = format!("/store/attachments/{}", file["hash"].as_str().unwrap());
    assert_eq!(call(&nektar, "GET", &path, None, &PAGE).await.body, b"42");

    // the model: told of the tool, the sandbox and the file, then given what the run printed
    let requests = nektar.flm.requests();
    let first = &requests[0];
    let tool = first["tools"]
        .as_array()
        .unwrap()
        .iter()
        .find(|t| t["function"]["name"] == "run")
        .expect("the run tool offered");
    let description = tool["function"]["description"].as_str().unwrap();
    assert!(description.contains("Python 3.13 (fake), with Pillow."));
    let asked = first["messages"].as_array().unwrap().last().unwrap();
    assert_eq!(
        asked["content"],
        "What do my notes say?\n\n(In /work/in: notes.txt.)"
    );
    let system = first["messages"][0]["content"].as_str().unwrap();
    assert!(system.contains("run tool"), "{system}");
    let answered = requests[1]["messages"].as_array().unwrap().last().unwrap();
    assert_eq!(answered["role"], "tool");
    assert_eq!(
        answered["content"],
        "Exit code 0.\n\nOutput:\nThe NPU is fast.\n2\n\n\nFiles in /work/out: answer.txt (2 bytes, \
         written now).\n\nThe user can download: answer.txt.\n\n19 of 20 runs left in this \
         answer."
    );
    // the turn's folder goes with it, once the conversation is named
    let folder = dir.path().join("data/sandbox/r1");
    eventually("the turn's folder is gone", async || !folder.exists()).await;

    // the next question's code finds the file written, and the model what it ran
    nektar.flm.call_tool(
        "run",
        json!({"language": "bash", "code": "cat in/answer.txt; ls in"}),
    );
    let next = turn_request(
        "chat",
        question("q2", Some("r1"), "And now?"),
        "r2",
        json!({"model": "qwen3:0.6b"}),
    );
    let started = call(&nektar, "POST", "/turns", Some(next), &PAGE).await;
    assert_eq!(started.status, 200, "{}", started.text());
    let reply = finished_reply(&nektar, "chat", "r2").await;
    assert_eq!(reply["steps"][0]["stdout"], "42answer.txt\nnotes.txt\n");
    let sent = nektar
        .flm
        .requests()
        .into_iter()
        .rfind(|r| r["messages"].as_array().unwrap().last().unwrap()["content"] == "And now?")
        .unwrap();
    // the tools as they were, for the model to go on from what it has read: the file written
    // named with the run that wrote it
    assert_eq!(sent["tools"], first["tools"]);
    let messages = sent["messages"].as_array().unwrap();
    let ran = messages
        .iter()
        .position(|m| m["tool_calls"][0]["id"] == "call_step_1_0")
        .expect("the first answer's run, sent again");
    assert_eq!(
        messages[ran]["tool_calls"][0]["function"]["arguments"],
        json!({"language": "python", "code": code}).to_string()
    );
    assert_eq!(
        messages[ran + 1]["content"],
        "Exit code 0.\n\nOutput:\nThe NPU is fast.\n2\n\n\nIt wrote: answer.txt.\n\nLater code \
         finds them in /work/in: answer.txt."
    );
    assert_eq!(messages[ran + 2]["content"], "Hello there!");
}

/// A wide PNG, wider than a picture is shown to a model, in one color: small as a file.
fn wide_png() -> Vec<u8> {
    let mut png = std::io::Cursor::new(Vec::new());
    image::RgbImage::from_pixel(2000, 100, image::Rgb([30, 90, 200]))
        .write_to(&mut png, image::ImageFormat::Png)
        .unwrap();
    png.into_inner()
}

#[tokio::test]
async fn settings_set_how_many_pictures_the_model_may_look_at_in_an_answer() {
    let dir = tempfile::tempdir().unwrap();
    let nektar = sandboxed(dir.path()).await;
    let saved = call(
        &nektar,
        "PUT",
        "/store/settings",
        Some(json!({"codeViews": 1})),
        &PAGE,
    )
    .await;
    assert_eq!(saved.status, 204, "{}", saved.text());
    let photo = png_picture();
    let photo_hash = upload_file(&nektar, "image/png", &photo).await;
    let mut asked = question("q1", None, "Look at my photo twice");
    asked["files"] = json!([{"name": "photo.png", "hash": photo_hash, "mime": "image/png", "size": photo.len()}]);
    let flm = &nektar.flm;
    flm.call_tool("view_image", json!({"path": "photo.png"}));
    flm.call_tool("view_image", json!({"path": "photo.png"}));
    let model = json!({"model": "qwen3.6-hauhau:35b-a3b"});
    whole_turn(&nektar, turn_request("chat", asked, "r1", model)).await;

    let tools = last_with_tools(&nektar)["tools"].to_string();
    assert!(
        tools.contains("At most 1 picture in one answer."),
        "{tools}"
    );
    let answers = tool_answers(&nektar);
    assert!(
        answers[0].ends_with("0 of 1 views left in this answer."),
        "{}",
        answers[0]
    );
    assert_eq!(
        answers[1],
        "Error: At most 1 picture can be viewed in one answer: answer with what you've seen."
    );
}

#[tokio::test]
async fn the_model_looks_at_pictures_in_the_sandbox_that_the_reply_doesn_t_show() {
    use base64::Engine as _;
    let dir = tempfile::tempdir().unwrap();
    let nektar = sandboxed(dir.path()).await;
    let photo = png_picture();
    let photo_hash = upload_file(&nektar, "image/png", &photo).await;
    let mut asked = question("q1", None, "Crop my photo into a banner");
    asked["files"] = json!([{"name": "photo.png", "hash": photo_hash, "mime": "image/png", "size": photo.len()}]);
    // the code writes a banner; the model looks at it, at the user's photo, and at a path
    // the tool doesn't read
    let banner = wide_png();
    let encoded = base64::engine::general_purpose::STANDARD.encode(&banner);
    let code = format!("echo {encoded} | base64 -d > out/banner.png");
    let flm = &nektar.flm;
    flm.call_tool("run", json!({"language": "bash", "code": code}));
    flm.call_tool("view_image", json!({"path": "/work/out/banner.png"}));
    flm.call_tool("view_image", json!({"path": "photo.png"}));
    flm.call_tool("view_image", json!({"path": "/tmp/banner.png"}));
    let model = json!({"model": "qwen3.6-hauhau:35b-a3b"});
    let start = turn_request("chat", asked, "r1", model.clone());
    whole_turn(&nektar, start).await;
    let reply = finished_reply(&nektar, "chat", "r1").await;
    assert_eq!(reply["finish"], "stop", "{reply}");

    // the steps say what it looked at; the reply's files are only what the code wrote
    let files = reply["files"].as_array().unwrap();
    assert_eq!(files.len(), 1, "{files:?}");
    assert_eq!(files[0]["name"], "banner.png");
    let banner_hash = files[0]["hash"].as_str().unwrap();
    let steps = reply["steps"].as_array().unwrap();
    assert_eq!(
        steps[1],
        json!({"kind": "view", "path": "/work/out/banner.png", "state": "ok",
               "size": [2000, 100], "shown": [1280, 64], "hash": banner_hash})
    );
    assert_eq!(
        steps[2],
        json!({"kind": "view", "path": "/work/in/photo.png", "state": "ok", "size": [64, 48],
               "hash": photo_hash})
    );
    assert_eq!(steps[3]["state"], "err");
    assert!(
        steps[3]["err"]
            .as_str()
            .unwrap()
            .contains("save the picture to /work/scratch with run first"),
        "{}",
        steps[3]
    );

    // each round's pictures come after its results, in a message of Nektar's; they stay for
    // the answer's later rounds
    let answers = tool_answers(&nektar);
    assert_eq!(
        answers[1],
        "/work/out/banner.png (2000×100, shown at 1280×64), shown to you in the next message. It \
         isn't added to your reply. 49 of 50 views left in this answer."
    );
    assert!(
        answers[3]
            .starts_with("Error: /tmp/banner.png isn't in /work/scratch, /work/out or /work/in")
    );
    let sent = last_with_tools(&nektar);
    let messages = sent["messages"].as_array().unwrap();
    let shown: Vec<&Value> = messages
        .iter()
        .filter(|m| m["role"] == "user" && m["content"].is_array())
        .collect();
    assert_eq!(shown.len(), 2, "one message for each round that viewed one");
    let parts = shown[0]["content"].as_array().unwrap();
    assert!(
        parts[0]["text"]
            .as_str()
            .unwrap()
            .starts_with("This message is from Nektar, not from the user")
    );
    assert_eq!(
        parts[1]["text"],
        "/work/out/banner.png (2000×100, shown at 1280×64)"
    );
    let url = parts[2]["image_url"]["url"].as_str().unwrap();
    assert!(
        url.starts_with("data:image/jpeg;base64,"),
        "scaled, as JPEG"
    );
    let parts = shown[1]["content"].as_array().unwrap();
    let url = parts[2]["image_url"]["url"].as_str().unwrap();
    let as_sent = base64::engine::general_purpose::STANDARD
        .decode(url.strip_prefix("data:image/png;base64,").unwrap())
        .unwrap();
    assert_eq!(as_sent, photo, "small enough to go as it is");
    let tools: Vec<&str> = sent["tools"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|t| t["function"]["name"].as_str())
        .collect();
    assert!(tools.contains(&"view_image"), "{tools:?}");

    // the next answer is told what was looked at, and not shown it again
    let next = turn_request("chat", question("q2", Some("r1"), "Thanks"), "r2", model);
    whole_turn(&nektar, next).await;
    let sent = nektar.flm.requests().pop().unwrap();
    let messages = sent["messages"].as_array().unwrap();
    let viewed = messages
        .iter()
        .position(|m| m["tool_calls"][0]["id"] == "call_step_1_1")
        .expect("the first answer's view, sent again");
    assert_eq!(
        messages[viewed]["tool_calls"][0]["function"]["arguments"],
        json!({"path": "/work/out/banner.png"}).to_string()
    );
    assert_eq!(
        messages[viewed + 1]["content"],
        "You looked at it in that answer (2000×100). Pictures viewed aren't kept in the \
         conversation: view it again to see it."
    );
    let pictures = messages
        .iter()
        .filter_map(|m| m["content"].as_array())
        .flatten()
        .filter(|part| part["type"] == "image_url")
        .count();
    assert_eq!(
        pictures, 0,
        "the user's photo is a file, not a picture, and none viewed"
    );
}

#[tokio::test]
async fn a_model_that_can_t_see_pictures_isn_t_offered_view_image() {
    let dir = tempfile::tempdir().unwrap();
    let nektar = sandboxed(dir.path()).await;
    let models = [
        ("blind", "qwen3:0.6b", false),
        ("seeing", "qwen3.6-hauhau:35b-a3b", true),
    ];
    for (chat, model, seeing) in models {
        let asked = question("q1", None, "Chart it");
        let start = turn_request(chat, asked, "r1", json!({"model": model}));
        whole_turn(&nektar, start).await;
        let sent = last_with_tools(&nektar);
        let offered: Vec<&str> = sent["tools"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(|t| t["function"]["name"].as_str())
            .collect();
        assert!(offered.contains(&"run"), "{offered:?}");
        assert_eq!(
            offered.contains(&"view_image"),
            seeing,
            "{model}: {offered:?}"
        );
    }
}

/// The stand-in git host (tests/git-server): https on 127.0.0.1, serving the bare repositories
/// in `repos`. Stopped when dropped.
struct GitHost {
    child: std::process::Child,
    port: u16,
    repos: PathBuf,
    /// the certificate the server under test is to trust
    ca: PathBuf,
}

impl GitHost {
    fn start(dir: &Path) -> Self {
        use std::io::BufRead;
        let repos = dir.join("git-host");
        let certificates = dir.join("git-host-certificates");
        fs::create_dir_all(&repos).unwrap();
        let script = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/git-server");
        let mut child = std::process::Command::new(script)
            .arg(&repos)
            .arg(&certificates)
            .stdout(std::process::Stdio::piped())
            .spawn()
            .unwrap();
        let mut line = String::new();
        std::io::BufReader::new(child.stdout.take().unwrap())
            .read_line(&mut line)
            .unwrap();
        let port = line.trim().parse().expect("the git host's port");
        GitHost {
            child,
            port,
            repos,
            ca: certificates.join("cert.pem"),
        }
    }

    fn url(&self, name: &str) -> String {
        format!("https://127.0.0.1:{}/{name}.git", self.port)
    }

    /// The same repository's URL by the name `localhost`, which its certificate has too.
    fn named_url(&self, name: &str) -> String {
        format!("https://localhost:{}/{name}.git", self.port)
    }

    /// A repository with no commits yet.
    fn empty(&self, name: &str) {
        let bare = self.repos.join(format!("{name}.git"));
        let made = std::process::Command::new("git")
            .args(["init", "--quiet", "--bare"])
            .arg(&bare)
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .status()
            .unwrap();
        assert!(made.success());
    }

    /// Has each answer wait a minute, as a host that stalls.
    fn stall(&self) {
        fs::write(self.repos.join("stall"), "").unwrap();
    }

    /// Puts a commit with `files` (each a path and its bytes) on repository `name`'s main
    /// branch, made the first time. Answers the commit.
    fn commit(&self, name: &str, files: &[(&str, &[u8])]) -> String {
        let work = self.repos.join(format!("{name}.work"));
        let bare = self.repos.join(format!("{name}.git"));
        let git = |args: &[&str], dir: &Path| {
            let out = std::process::Command::new("git")
                .args(["-c", "user.name=Test", "-c", "user.email=test@example.com"])
                .args(args)
                .current_dir(dir)
                .env("GIT_CONFIG_GLOBAL", "/dev/null")
                .env("GIT_CONFIG_NOSYSTEM", "1")
                .output()
                .unwrap();
            assert!(
                out.status.success(),
                "git {args:?}: {}",
                String::from_utf8_lossy(&out.stderr)
            );
            String::from_utf8_lossy(&out.stdout).trim().to_owned()
        };
        if !work.exists() {
            fs::create_dir_all(&work).unwrap();
            git(&["init", "--quiet", "--initial-branch=main"], &work);
        }
        for (path, bytes) in files {
            let path = work.join(path);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, bytes).unwrap();
        }
        git(&["add", "--all"], &work);
        git(&["commit", "--quiet", "--message=change"], &work);
        if !bare.exists() {
            git(
                &["clone", "--quiet", "--bare", ".", bare.to_str().unwrap()],
                &work,
            );
        } else {
            git(&["push", "--quiet", bare.to_str().unwrap(), "main"], &work);
        }
        git(&["rev-parse", "HEAD"], &work)
    }

    /// Puts `files` on a new `branch` of repository `name`, from its main branch.
    fn branch(&self, name: &str, branch: &str, files: &[(&str, &[u8])]) {
        let work = self.repos.join(format!("{name}.work"));
        let bare = self.repos.join(format!("{name}.git"));
        let git = |args: &[&str]| {
            let out = std::process::Command::new("git")
                .args(["-c", "user.name=Test", "-c", "user.email=test@example.com"])
                .args(args)
                .current_dir(&work)
                .env("GIT_CONFIG_GLOBAL", "/dev/null")
                .env("GIT_CONFIG_NOSYSTEM", "1")
                .output()
                .unwrap();
            assert!(
                out.status.success(),
                "git {args:?}: {}",
                String::from_utf8_lossy(&out.stderr)
            );
        };
        git(&["checkout", "--quiet", "-b", branch, "main"]);
        for (path, bytes) in files {
            let path = work.join(path);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, bytes).unwrap();
        }
        git(&["add", "--all"]);
        git(&["commit", "--quiet", "--message=branch"]);
        git(&["push", "--quiet", bare.to_str().unwrap(), branch]);
        git(&["checkout", "--quiet", "main"]);
    }
}

impl Drop for GitHost {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

#[tokio::test]
async fn a_file_s_address_is_cloned_at_its_commit_or_its_branch_even_with_a_slash() {
    let dir = tempfile::tempdir().unwrap();
    let host = GitHost::start(dir.path());
    let first = host.commit("tools", &[("README.md", b"Tools, first.")]);
    host.commit("tools", &[("README.md", b"Tools, second.")]);
    host.branch("tools", "release/1.0", &[("docs/x.md", b"Released.")]);
    // the user's own host, its pages written as GitLab writes them
    let own = format!("127.0.0.1:{}", host.port);
    let nektar = cloning(dir.path(), &host, 200, &[&own]).await;
    let page = |rest: &str| format!("https://127.0.0.1:{}/tools/-/blob/{rest}", host.port);
    nektar.flm.call_tool(
        "clone_repo",
        json!({"url": page(&format!("{first}/README.md"))}),
    );
    nektar
        .flm
        .call_tool("clone_repo", json!({"url": page("release/1.0/docs/x.md")}));
    nektar
        .flm
        .call_tool("clone_repo", json!({"url": page("nope/README.md")}));
    let start = turn_request(
        "chat",
        question("q1", None, "Read them."),
        "r1",
        json!({"model": "qwen3:0.6b"}),
    );
    let started = call(&nektar, "POST", "/turns", Some(start), &PAGE).await;
    assert_eq!(started.status, 200, "{}", started.text());
    let reply = finished_reply(&nektar, "chat", "r1").await;
    let steps = reply["steps"].as_array().unwrap();
    let told = tool_answers(&nektar);
    let repo = format!("127.0.0.1:{}/tools", host.port);

    // a permalink: the commit it names, fetched on its own
    assert_eq!(
        (&steps[0]["state"], &steps[0]["ref"], &steps[0]["commit"]),
        (&json!("ok"), &json!(first), &json!(first)),
        "{}",
        steps[0]
    );
    assert!(
        told[0].contains("The file the address named is /work/in/repos/tools/README.md."),
        "{}",
        told[0]
    );
    // a branch with a slash in its name, told from the path by the repository's branches
    assert_eq!(steps[1]["ref"], "release/1.0", "{}", steps[1]);
    assert!(
        told[1].starts_with(&format!("Cloned {repo} (release/1.0) at commit")),
        "{}",
        told[1]
    );
    assert!(
        told[1].contains("The file the address named is /work/in/repos/tools/docs/x.md."),
        "{}",
        told[1]
    );
    // a name that is no branch: the default branch, and the model told so
    assert_eq!(steps[2]["state"], "ok", "{}", steps[2]);
    assert_eq!(steps[2]["ref"], Value::Null);
    assert!(
        told[2].contains(
            "nope in the address isn't a branch or tag of the repository, nor a whole commit \
             hash: its default branch was cloned."
        ),
        "{}",
        told[2]
    );
    assert!(
        told[2].ends_with("0 of 3 clones left in this answer."),
        "{}",
        told[2]
    );
}

/// A server with the stand-in podman, its image built, Settings' "Running code" on,
/// and clones trusting the stand-in git host, of at most `clone_mb` (Settings), from GitHub,
/// GitLab and the user's `own` hosts.
async fn cloning(dir: &Path, host: &GitHost, clone_mb: u64, own: &[&str]) -> Nektar {
    let nektar = nektar_with(Options {
        podman: Some(fake_podman(dir)),
        git_ca: Some(host.ca.clone()),
        ..Options::default()
    })
    .await;
    fs::write(dir.join("podman/image"), "").unwrap();
    let on = json!({"advancedTools": true, "gitHosts": own, "cloneMb": clone_mb});
    let saved = call(&nektar, "PUT", "/store/settings", Some(on), &PAGE).await;
    assert_eq!(saved.status, 204, "{}", saved.text());
    nektar
}

#[tokio::test]
async fn the_server_clones_a_repository_that_the_conversation_s_later_code_reads() {
    let dir = tempfile::tempdir().unwrap();
    let host = GitHost::start(dir.path());
    let first = host.commit(
        "tools",
        &[
            ("README.md", b"Tools, first."),
            ("src/main.py", b"print(1)"),
        ],
    );
    // the user's own host, named by its address and port
    let own = format!("127.0.0.1:{}", host.port);
    let nektar = cloning(dir.path(), &host, 200, &[&own]).await;
    let url = host.url("tools");
    nektar.flm.call_tool("clone_repo", json!({"url": url}));
    nektar.flm.call_tool(
        "run",
        json!({"language": "bash", "code": "ls in/repos/tools; cat in/repos/tools/README.md"}),
    );
    let start = turn_request(
        "chat",
        question("q1", None, "What's in my tools?"),
        "r1",
        json!({"model": "qwen3:0.6b"}),
    );
    let started = call(&nektar, "POST", "/turns", Some(start), &PAGE).await;
    assert_eq!(started.status, 200, "{}", started.text());
    let reply = finished_reply(&nektar, "chat", "r1").await;
    assert_eq!(reply["finish"], "stop", "{reply}");

    // the step, for the page: where it is, at what commit, how large
    let step = &reply["steps"][0];
    let repo = format!("127.0.0.1:{}/tools", host.port);
    assert_eq!(
        (&step["kind"], &step["state"], &step["repo"], &step["url"]),
        (&json!("clone"), &json!("ok"), &json!(repo), &json!(url)),
        "{step}"
    );
    assert_eq!(step["commit"], first);
    assert_eq!(step["path"], "/work/in/repos/tools");
    assert!(step["size"].as_u64().unwrap() > 0);
    // the model told where it is and what it has; the code after it finds it
    let told = tool_answers(&nektar);
    assert!(
        told[0].starts_with(&format!(
            "Cloned {repo} at commit {first}: that commit only"
        )),
        "{}",
        told[0]
    );
    assert!(told[0].contains("/work/in/repos/tools"), "{}", told[0]);
    assert!(
        told[0].ends_with("Its top level:\nsrc/\nREADME.md\n\n2 of 3 clones left in this answer."),
        "{}",
        told[0]
    );
    assert_eq!(reply["steps"][1]["stdout"], "README.md\nsrc\nTools, first.");
    // kept with the conversation
    let kept = nektar.dir.path().join("data/repos/chat/tools");
    assert!(kept.join(".git").is_dir());

    // a later answer's code finds it without cloning again, and the model what it cloned
    nektar.flm.call_tool(
        "run",
        json!({"language": "bash", "code": "cat in/repos/tools/src/main.py"}),
    );
    let next = turn_request(
        "chat",
        question("q2", Some("r1"), "And the code?"),
        "r2",
        json!({"model": "qwen3:0.6b"}),
    );
    let started = call(&nektar, "POST", "/turns", Some(next), &PAGE).await;
    assert_eq!(started.status, 200, "{}", started.text());
    let reply = finished_reply(&nektar, "chat", "r2").await;
    assert_eq!(reply["steps"][0]["kind"], "run", "{reply}");
    assert_eq!(reply["steps"][0]["stdout"], "print(1)");
    let sent = nektar
        .flm
        .requests()
        .into_iter()
        .rfind(|r| r["messages"].as_array().unwrap().last().unwrap()["content"] == "And the code?")
        .unwrap();
    let messages = sent["messages"].as_array().unwrap();
    let cloned = messages
        .iter()
        .position(|m| m["tool_calls"][0]["id"] == "call_step_1_0")
        .expect("the first answer's clone, sent again");
    assert_eq!(
        messages[cloned + 1]["content"],
        format!(
            "Cloned {repo} at commit {first}, {}: in /work/in/repos/tools.",
            size_of(step["size"].as_u64().unwrap())
        )
    );

    // the same URL again fetches it afresh
    let second = host.commit("tools", &[("README.md", b"Tools, second.")]);
    nektar.flm.call_tool("clone_repo", json!({"url": url}));
    nektar.flm.call_tool(
        "run",
        json!({"language": "bash", "code": "cat in/repos/tools/README.md; ls in/repos"}),
    );
    let again = turn_request(
        "chat",
        question("q3", Some("r2"), "Fetch it again."),
        "r3",
        json!({"model": "qwen3:0.6b"}),
    );
    let started = call(&nektar, "POST", "/turns", Some(again), &PAGE).await;
    assert_eq!(started.status, 200, "{}", started.text());
    let reply = finished_reply(&nektar, "chat", "r3").await;
    assert_eq!(reply["steps"][0]["commit"], second, "{reply}");
    assert_eq!(reply["steps"][1]["stdout"], "Tools, second.tools\n");

    // a fork has them too, for the replies it copied
    let fork =
        json!({"into": "copy", "title": "Fork", "message": "r3", "leaf": "r3", "mode": "to"});
    let forked = call(
        &nektar,
        "POST",
        "/store/conversations/chat/fork",
        Some(fork),
        &PAGE,
    )
    .await;
    assert_eq!(forked.status, 200, "{}", forked.text());
    // and keeps them when the conversation it came from goes, with its repositories
    let deleted = call(&nektar, "DELETE", "/store/conversations/chat", None, &PAGE).await;
    assert_eq!(deleted.status, 204, "{}", deleted.text());
    assert!(!nektar.dir.path().join("data/repos/chat").exists());
    nektar.flm.call_tool(
        "run",
        json!({"language": "bash", "code": "cat in/repos/tools/README.md"}),
    );
    let in_fork = turn_request(
        "copy",
        question("q4", Some("r3"), "Still there?"),
        "r4",
        json!({"model": "qwen3:0.6b"}),
    );
    let started = call(&nektar, "POST", "/turns", Some(in_fork), &PAGE).await;
    assert_eq!(started.status, 200, "{}", started.text());
    let reply = finished_reply(&nektar, "copy", "r4").await;
    assert_eq!(reply["steps"][0]["stdout"], "Tools, second.", "{reply}");
    let told: Vec<String> = sent_tool_answers(&nektar, "Still there?");
    assert!(
        told.iter()
            .any(|t| t.starts_with(&format!("Cloned {repo} at commit {second}"))),
        "{told:?}"
    );
}

/// A PNG's first bytes, which is all the stand-in web server's map has.
const MAP_PNG: &[u8] = b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR a map";

/// A stand-in web server for files, its address: a CSV file, a picture at a link without an
/// extension that redirects, a file of 2 MB, and a link that redirects to this machine.
async fn fake_files() -> (std::net::SocketAddr, tokio::task::JoinHandle<()>) {
    use axum::http::header;
    use axum::response::Redirect;
    use axum::routing::get;
    let app = axum::Router::new()
        .route(
            "/data/towns.csv",
            get(|| async {
                (
                    [(header::CONTENT_TYPE, "text/csv; charset=utf-8")],
                    "name,people\nKalmar,41000\n",
                )
            }),
        )
        // two files of one name, a year apart
        .route(
            "/2023/towns.csv",
            get(|| async { ([(header::CONTENT_TYPE, "text/csv")], "Kalmar,40000\n") }),
        )
        .route(
            "/2024/towns.csv",
            get(|| async { ([(header::CONTENT_TYPE, "text/csv")], "Kalmar,41000\n") }),
        )
        // a name longer, in bytes, than a file system takes
        .route(
            "/long",
            get(|| async {
                let name: String = "中".repeat(100);
                let encoded: String = format!("{name}.csv")
                    .bytes()
                    .map(|b| format!("%{b:02X}"))
                    .collect();
                (
                    [
                        (header::CONTENT_TYPE, "text/csv".to_owned()),
                        (
                            header::CONTENT_DISPOSITION,
                            format!("attachment; filename*=UTF-8''{encoded}"),
                        ),
                    ],
                    "long,name\n",
                )
            }),
        )
        // like Overpass: no file for anything that claims to be a browser
        .route(
            "/picky",
            get(|headers: header::HeaderMap| async move {
                let agent = headers
                    .get(header::USER_AGENT)
                    .and_then(|v| v.to_str().ok())
                    .unwrap_or_default()
                    .to_owned();
                if agent.starts_with("Mozilla/") {
                    return (axum::http::StatusCode::NOT_ACCEPTABLE, String::new());
                }
                (axum::http::StatusCode::OK, format!("agent\n{agent}\n"))
            }),
        )
        // a page that links to its data, and the data
        .route(
            "/stats/kalmar",
            get(|| async {
                (
                    [(header::CONTENT_TYPE, "text/html; charset=utf-8")],
                    r#"<html><head><title>Kalmar in numbers</title></head><body>
                    <nav><a href="/">Home</a></nav>
                    <main><h1>Kalmar</h1><p>About 41,000 people live in Kalmar, as the
                    <a href="../data/towns.csv">table of towns</a> shows; all of it is in
                    <a href="/stats/all.zip">one archive</a>. See also
                    <a href="/stats/about.html">how it was counted</a>.</p></main>
                    </body></html>"#,
                )
            }),
        )
        .route(
            "/stats/all.zip",
            get(|| async {
                (
                    [(header::CONTENT_TYPE, "application/zip")],
                    b"PK\x03\x04\x14\0\0\0\x08\0rest of the archive".to_vec(),
                )
            }),
        )
        .route(
            "/stats/towns.json",
            get(|| async {
                (
                    [(header::CONTENT_TYPE, "application/json")],
                    r#"{"Kalmar": 41000, "Växjö": 97000}"#,
                )
            }),
        )
        .route(
            "/stats/report.pdf",
            get(|| async {
                (
                    [(header::CONTENT_TYPE, "application/pdf")],
                    b"%PDF-1.7\n1 0 obj << /Type /Catalog >> endobj\n".to_vec(),
                )
            }),
        )
        // a table longer than the 8 kB its type is told by, its columns apart by tabs
        .route(
            "/stats/long.tsv",
            get(|| async {
                (
                    [(header::CONTENT_TYPE, "text/tab-separated-values")],
                    long_table(),
                )
            }),
        )
        // a page nested deeper than any page is
        .route(
            "/stats/deep",
            get(|| async {
                let depth = 100_000;
                (
                    [(header::CONTENT_TYPE, "text/html")],
                    format!(
                        "<html><body>{}deep{}</body></html>",
                        "<div>".repeat(depth),
                        "</div>".repeat(depth)
                    ),
                )
            }),
        )
        // the page about Kalmar, moved: its links are relative to where it is now
        .route(
            "/a/b/c/kalmar",
            get(|| async { Redirect::to("/stats/kalmar") }),
        )
        .route(
            "/stats/gone",
            get(|| async { (axum::http::StatusCode::NOT_FOUND, "Not here") }),
        )
        .route("/export", get(|| async { Redirect::to("/tiles/export") }))
        .route(
            "/tiles/export",
            get(|| async { ([(header::CONTENT_TYPE, "image/png")], MAP_PNG) }),
        )
        .route(
            "/big",
            get(|| async {
                (
                    [(header::CONTENT_TYPE, "application/octet-stream")],
                    vec![7u8; 2 << 20],
                )
            }),
        )
        .route(
            "/away",
            get(|| async { Redirect::to("http://127.0.0.1:9/secret") }),
        )
        // no length said: a stream that never ends
        .route(
            "/endless",
            get(|| async {
                let piece = bytes::Bytes::from(vec![7u8; 64 << 10]);
                let pieces =
                    futures_util::StreamExt::map(futures_util::stream::repeat(piece), |piece| {
                        Ok::<_, std::io::Error>(piece)
                    });
                axum::body::Body::from_stream(pieces)
            }),
        );
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let task = tokio::spawn(async move {
        axum::serve(listener, app).await.unwrap();
    });
    (address, task)
}

#[tokio::test]
async fn the_server_downloads_a_file_that_the_answer_s_code_and_later_ones_read() {
    let dir = tempfile::tempdir().unwrap();
    let (address, _files) = fake_files().await;
    let nektar = nektar_with(Options {
        podman: Some(fake_podman(dir.path())),
        web_resolve: vec![("files.test".to_owned(), address)],
        ..Options::default()
    })
    .await;
    fs::write(dir.path().join("podman/image"), "").unwrap();
    let settings = json!({"advancedTools": true, "downloadMb": 1});
    let saved = call(&nektar, "PUT", "/store/settings", Some(settings), &PAGE).await;
    assert_eq!(saved.status, 204, "{}", saved.text());
    let site = format!("http://files.test:{}", address.port());

    let csv = format!("{site}/data/towns.csv");
    nektar.flm.call_tool("download_file", json!({"url": csv}));
    nektar
        .flm
        .call_tool("download_file", json!({"url": format!("{site}/export")}));
    nektar.flm.call_tool(
        "run",
        json!({"language": "bash", "code": "cat in/towns.csv; ls in"}),
    );
    nektar
        .flm
        .call_tool("download_file", json!({"url": format!("{site}/big")}));
    nektar
        .flm
        .call_tool("download_file", json!({"url": format!("{site}/away")}));
    nektar.flm.call_tool(
        "download_file",
        json!({"url": "http://localhost:8790/health"}),
    );
    nektar
        .flm
        .call_tool("download_file", json!({"url": format!("{site}/endless")}));
    let start = turn_request(
        "chat",
        question("q1", None, "How many live in Kalmar?"),
        "r1",
        json!({"model": "qwen3:0.6b"}),
    );
    let started = call(&nektar, "POST", "/turns", Some(start), &PAGE).await;
    assert_eq!(started.status, 200, "{}", started.text());
    let reply = finished_reply(&nektar, "chat", "r1").await;
    assert_eq!(reply["finish"], "stop", "{reply}");

    // the steps, for the page: what came, from where, and where the code finds it
    let steps = reply["steps"].as_array().unwrap();
    let towns = &steps[0];
    assert_eq!(
        (
            &towns["kind"],
            &towns["state"],
            &towns["name"],
            &towns["mime"]
        ),
        (
            &json!("download"),
            &json!("ok"),
            &json!("towns.csv"),
            &json!("text/csv")
        ),
        "{towns}"
    );
    assert_eq!(towns["url"], csv);
    assert_eq!(towns["finalUrl"], csv);
    assert_eq!(towns["size"], 25);
    assert_eq!(towns["path"], "/work/in/towns.csv");
    // named by its path, with an extension from its type, after the redirect
    let map = &steps[1];
    assert_eq!(map["state"], "ok", "{map}");
    assert_eq!(map["name"], "export.png");
    assert_eq!(map["mime"], "image/png");
    assert_eq!(map["finalUrl"], format!("{site}/tiles/export"));
    // the code after them reads them, in the same answer
    assert_eq!(
        steps[2]["stdout"], "name,people\nKalmar,41000\nexport.png\ntowns.csv\n",
        "{}",
        steps[2]
    );
    // too large, a redirect to this machine, and this machine
    assert_eq!(steps[3]["state"], "err");
    assert_eq!(steps[3]["err"], "the file is larger than 1 MB");
    assert_eq!(steps[4]["state"], "err");
    assert!(
        steps[4]["err"]
            .as_str()
            .unwrap()
            .contains("not a public address: 127.0.0.1"),
        "{}",
        steps[4]
    );
    assert_eq!(steps[5]["err"], "not a public address: localhost");
    // a file whose size isn't said is given up on as it passes the limit
    assert_eq!(steps[6]["err"], "the file is larger than 1 MB");

    // the model told where they are
    let told = tool_answers(&nektar);
    assert_eq!(
        told[0],
        format!(
            "Downloaded towns.csv (text/csv, 25 bytes) from {csv}. Code finds it read-only in \
             /work/in/towns.csv, in this answer and later ones. The user can download it \
             too.\n\n9 of 10 downloads left in this answer; 10 more may fail."
        )
    );
    assert!(told[3].starts_with("Error: the file is larger"), "{told:?}");
    // files of the reply, with where they came from; nothing left half written
    let files = reply["files"].as_array().unwrap();
    assert_eq!(files.len(), 2, "{files:?}");
    assert_eq!(files[0]["name"], "towns.csv");
    assert_eq!(files[0]["url"], csv);
    let attachments: Vec<String> = fs::read_dir(nektar.dir.path().join("data/attachments"))
        .unwrap()
        .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    assert!(
        attachments.iter().all(|name| name.len() == 64),
        "{attachments:?}"
    );

    // a later answer's code finds them without downloading again, and the model what came
    nektar.flm.call_tool(
        "run",
        json!({"language": "bash", "code": "cat in/towns.csv"}),
    );
    let next = turn_request(
        "chat",
        question("q2", Some("r1"), "And again?"),
        "r2",
        json!({"model": "qwen3:0.6b"}),
    );
    let started = call(&nektar, "POST", "/turns", Some(next), &PAGE).await;
    assert_eq!(started.status, 200, "{}", started.text());
    let reply = finished_reply(&nektar, "chat", "r2").await;
    assert_eq!(
        reply["steps"][0]["stdout"], "name,people\nKalmar,41000\n",
        "{reply}"
    );
    let told = sent_tool_answers(&nektar, "And again?");
    assert!(
        told.contains(&format!(
            "Downloaded towns.csv (text/csv, 25 bytes) from {csv}: in /work/in/towns.csv."
        )),
        "{told:?}"
    );
    assert!(
        told.contains(&"Error: the file is larger than 1 MB".to_owned()),
        "{told:?}"
    );

    // the Files page lists them as downloaded, with where they came from
    let listed = call(&nektar, "GET", "/store/files", None, &PAGE)
        .await
        .json();
    let mut downloaded: Vec<(&str, &str)> = listed["files"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|f| f["origin"] == "downloaded")
        .map(|f| (f["name"].as_str().unwrap(), f["url"].as_str().unwrap()))
        .collect();
    // of one reply, so in the order of their hashes
    downloaded.sort();
    assert_eq!(
        downloaded,
        [
            ("export.png", format!("{site}/tiles/export").as_str()),
            ("towns.csv", csv.as_str())
        ]
    );
}

#[tokio::test]
async fn files_of_one_name_and_long_names_are_each_kept_and_read() {
    let dir = tempfile::tempdir().unwrap();
    let (address, _files) = fake_files().await;
    let nektar = nektar_with(Options {
        podman: Some(fake_podman(dir.path())),
        web_resolve: vec![("files.test".to_owned(), address)],
        ..Options::default()
    })
    .await;
    fs::write(dir.path().join("podman/image"), "").unwrap();
    let settings = json!({"advancedTools": true});
    let saved = call(&nektar, "PUT", "/store/settings", Some(settings), &PAGE).await;
    assert_eq!(saved.status, 204, "{}", saved.text());
    let site = format!("http://files.test:{}", address.port());
    for path in ["/2023/towns.csv", "/2024/towns.csv", "/long"] {
        nektar
            .flm
            .call_tool("download_file", json!({"url": format!("{site}{path}")}));
    }
    // the code reads all three, then writes a file of the name the first two have
    nektar.flm.call_tool(
        "run",
        json!({"language": "bash",
               "code": "cat in/towns.csv 'in/towns (2).csv' in/*.csv | sort -u; \
                        echo mine > out/towns.csv"}),
    );
    let start = turn_request(
        "chat",
        question("q1", None, "Compare the years."),
        "r1",
        json!({"model": "qwen3:0.6b"}),
    );
    let started = call(&nektar, "POST", "/turns", Some(start), &PAGE).await;
    assert_eq!(started.status, 200, "{}", started.text());
    let reply = finished_reply(&nektar, "chat", "r1").await;
    let steps = reply["steps"].as_array().unwrap();
    // the second towns.csv takes a name of its own, and the long name is cut, in bytes, before
    // its extension
    assert_eq!(steps[0]["name"], "towns.csv", "{}", steps[0]);
    assert_eq!(steps[1]["name"], "towns (2).csv", "{}", steps[1]);
    assert_eq!(steps[1]["path"], "/work/in/towns (2).csv");
    let long = steps[2]["name"].as_str().unwrap();
    assert!(long.len() <= 200 && long.ends_with("中.csv"), "{long}");
    assert_eq!(steps[3]["state"], "ok", "{}", steps[3]);
    assert_eq!(
        steps[3]["stdout"], "Kalmar,40000\nKalmar,41000\nlong,name\n",
        "{}",
        steps[3]
    );
    // nothing replaced: the code's towns.csv takes a name no download has
    assert_eq!(steps[3]["files"], json!(["towns (3).csv"]));
    let files = reply["files"].as_array().unwrap();
    let names: Vec<&str> = files.iter().map(|f| f["name"].as_str().unwrap()).collect();
    assert_eq!(
        names,
        ["towns.csv", "towns (2).csv", long, "towns (3).csv"],
        "{files:?}"
    );
    for (file, body) in
        files
            .iter()
            .zip(["Kalmar,40000\n", "Kalmar,41000\n", "long,name\n", "mine\n"])
    {
        let path = format!("/store/attachments/{}", file["hash"].as_str().unwrap());
        let got = call(&nektar, "GET", &path, None, &PAGE).await;
        assert_eq!(got.status, 200, "{file}");
        assert_eq!(got.body, body.as_bytes(), "{file}");
    }

    // a later answer's code reads each, and the model is told where each is
    nektar.flm.call_tool(
        "run",
        json!({"language": "bash", "code": "cat in/towns.csv 'in/towns (2).csv' in/中*"}),
    );
    let next = turn_request(
        "chat",
        question("q2", Some("r1"), "Again?"),
        "r2",
        json!({"model": "qwen3:0.6b"}),
    );
    let started = call(&nektar, "POST", "/turns", Some(next), &PAGE).await;
    assert_eq!(started.status, 200, "{}", started.text());
    let reply = finished_reply(&nektar, "chat", "r2").await;
    assert_eq!(reply["steps"][0]["state"], "ok", "{reply}");
    assert_eq!(
        reply["steps"][0]["stdout"], "Kalmar,40000\nKalmar,41000\nlong,name\n",
        "{reply}"
    );
    let told = sent_tool_answers(&nektar, "Again?");
    assert!(
        told.iter()
            .any(|t| t.starts_with("Downloaded towns (2).csv")
                && t.ends_with("/work/in/towns (2).csv.")),
        "{told:?}"
    );
    assert!(
        !told.iter().any(|t| t.contains("isn't in /work/in")),
        "{told:?}"
    );
}

#[tokio::test]
async fn files_of_one_name_from_different_answers_are_each_kept_in_work_in() {
    let dir = tempfile::tempdir().unwrap();
    let (address, _files) = fake_files().await;
    let nektar = nektar_with(Options {
        podman: Some(fake_podman(dir.path())),
        web_resolve: vec![("files.test".to_owned(), address)],
        ..Options::default()
    })
    .await;
    fs::write(dir.path().join("podman/image"), "").unwrap();
    let settings = json!({"advancedTools": true});
    let saved = call(&nektar, "PUT", "/store/settings", Some(settings), &PAGE).await;
    assert_eq!(saved.status, 204, "{}", saved.text());
    let site = format!("http://files.test:{}", address.port());

    // a towns.csv in each of three answers: two downloaded, one the code wrote
    nektar.flm.call_tool(
        "download_file",
        json!({"url": format!("{site}/2023/towns.csv")}),
    );
    ask(&nektar, "chat", None, "2023?", "r1").await;
    nektar.flm.call_tool(
        "download_file",
        json!({"url": format!("{site}/2024/towns.csv")}),
    );
    let second = ask(&nektar, "chat", Some("r1"), "2024?", "r2").await;
    assert_eq!(
        second["steps"][0]["path"], "/work/in/towns (2).csv",
        "{second}"
    );
    nektar.flm.call_tool(
        "run",
        json!({"language": "bash", "code": "echo mine > out/towns.csv"}),
    );
    let third = ask(&nektar, "chat", Some("r2"), "Yours?", "r3").await;
    assert_eq!(third["steps"][0]["state"], "ok", "{third}");

    // the fourth answer's code finds all three, none in place of another
    nektar.flm.call_tool(
        "run",
        json!({"language": "bash",
               "code": "cat in/towns.csv 'in/towns (2).csv' 'in/towns (3).csv'"}),
    );
    let fourth = ask(&nektar, "chat", Some("r3"), "All of them?", "r4").await;
    assert_eq!(
        fourth["steps"][0]["stdout"], "Kalmar,40000\nKalmar,41000\nmine\n",
        "{fourth}"
    );
    let told = sent_tool_answers(&nektar, "All of them?");
    assert!(
        !told.iter().any(|t| t.contains("isn't in /work/in")),
        "{told:?}"
    );
    assert!(
        told.iter()
            .any(|t| t.contains("/2023/towns.csv: in /work/in/towns.csv.")),
        "{told:?}"
    );
    assert!(
        told.iter()
            .any(|t| t.contains("/2024/towns.csv: in /work/in/towns (2).csv.")),
        "{told:?}"
    );
}

#[tokio::test]
async fn files_one_run_writes_take_names_no_other_file_of_the_reply_has() {
    let dir = tempfile::tempdir().unwrap();
    let (address, _files) = fake_files().await;
    let nektar = nektar_with(Options {
        podman: Some(fake_podman(dir.path())),
        web_resolve: vec![("files.test".to_owned(), address)],
        ..Options::default()
    })
    .await;
    fs::write(dir.path().join("podman/image"), "").unwrap();
    let settings = json!({"advancedTools": true});
    let saved = call(&nektar, "PUT", "/store/settings", Some(settings), &PAGE).await;
    assert_eq!(saved.status, 204, "{}", saved.text());
    let site = format!("http://files.test:{}", address.port());
    nektar.flm.call_tool(
        "download_file",
        json!({"url": format!("{site}/2023/towns.csv")}),
    );
    // the downloaded file's name, and the name it would take in its place
    nektar.flm.call_tool(
        "run",
        json!({"language": "bash",
               "code": "echo a > out/towns.csv; echo b > 'out/towns (2).csv'"}),
    );
    // written again: each in place of its own
    nektar.flm.call_tool(
        "run",
        json!({"language": "bash",
               "code": "echo c > out/towns.csv; echo d > 'out/towns (2).csv'"}),
    );
    let reply = ask(&nektar, "chat", None, "Write them.", "r1").await;
    let files = reply["files"].as_array().unwrap();
    let mut kept: Vec<(String, String)> = Vec::new();
    for file in files {
        let path = format!("/store/attachments/{}", file["hash"].as_str().unwrap());
        let got = call(&nektar, "GET", &path, None, &PAGE).await;
        kept.push((
            file["name"].as_str().unwrap().to_owned(),
            String::from_utf8(got.body).unwrap(),
        ));
    }
    kept.sort();
    assert_eq!(
        kept,
        [
            ("towns (2).csv".to_owned(), "d\n".to_owned()),
            ("towns (3).csv".to_owned(), "c\n".to_owned()),
            ("towns.csv".to_owned(), "Kalmar,40000\n".to_owned()),
        ],
        "{files:?}"
    );
    for run in [&reply["steps"][1], &reply["steps"][2]] {
        let mut names: Vec<&str> = run["files"]
            .as_array()
            .unwrap()
            .iter()
            .map(|n| n.as_str().unwrap())
            .collect();
        names.sort();
        assert_eq!(names, ["towns (2).csv", "towns (3).csv"], "{run}");
    }
    // the model is told which was renamed, and why
    let told = tool_answers(&nektar);
    assert!(
        told[1].contains(
            "towns.csv (2 bytes, written now; the user gets it as towns (3).csv, as another \
             file of the reply has its name)"
        ),
        "{}",
        told[1]
    );
}

/// A table of 1,200 lines, more than 8 kB: each line's number, two tabs, and the number again.
fn long_table() -> String {
    (1..=1200).map(|n| format!("line {n}\t\t{n}\n")).collect()
}

/// Nektar with web search and running code, its pages and files fetched from `fake_files`.
async fn fetching(dir: &Path) -> (Nektar, u16, tokio::task::JoinHandle<()>) {
    let (address, files) = fake_files().await;
    let nektar = nektar_with(Options {
        podman: Some(fake_podman(dir)),
        web_resolve: vec![("files.test".to_owned(), address)],
        ..Options::default()
    })
    .await;
    fs::write(dir.join("podman/image"), "").unwrap();
    let settings = json!({"advancedTools": true, "webRounds": FETCHING_ROUNDS});
    let saved = call(&nektar, "PUT", "/store/settings", Some(settings), &PAGE).await;
    assert_eq!(saved.status, 204, "{}", saved.text());
    (nektar, address.port(), files)
}

/// The rounds of searches and pages an answer has in the tests with [`fetching`]'s Nektar.
const FETCHING_ROUNDS: u64 = 3;

/// Asks a question with web search on, and answers the reply when it's done.
async fn asked_with_web(nektar: &Nektar, id: &str, parent: Option<&str>, reply: &str) -> Value {
    let settings = json!({"model": "qwen3:0.6b", "web": true});
    let start = turn_request("chat", question(id, parent, "Find it."), reply, settings);
    let started = call(nektar, "POST", "/turns", Some(start), &PAGE).await;
    assert_eq!(started.status, 200, "{}", started.text());
    finished_reply(nektar, "chat", reply).await
}

/// What `request` has the model saying and calling: each of its messages, with its calls' names
/// and arguments.
fn said_and_called(request: &Value) -> Vec<(String, Vec<(String, String)>)> {
    let text = |value: &Value| value.as_str().unwrap_or_default().to_owned();
    request["messages"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|m| m["role"] == "assistant")
        .map(|m| {
            let calls = m["tool_calls"].as_array().into_iter().flatten();
            let calls = calls.map(|call| &call["function"]);
            let calls = calls.map(|f| (text(&f["name"]), text(&f["arguments"])));
            (text(&m["content"]), calls.collect())
        })
        .collect()
}

#[tokio::test]
async fn the_next_turn_reads_a_reply_in_the_rounds_it_was_written_in() {
    let nektar = nektar().await;
    let open = |url: &str| ("open", json!({"url": url}));
    let flm = &nektar.flm;
    flm.say_and_call("First the bees 🐝:", &[open("one"), open("two")]);
    flm.call_tools(&[open("three")]);
    flm.say_and_call("One more.", &[open("four")]);
    let reply = asked_with_web(&nektar, "q1", None, "r1").await;
    assert_eq!(reply["rounds"].as_array().unwrap().len(), 3, "{reply}");
    let mut written = said_and_called(&last_with_tools(&nektar));
    assert_eq!(written.len(), 3);
    assert_eq!(written[0].0, "First the bees 🐝:");
    assert_eq!(written[0].1.len(), 2);

    asked_with_web(&nektar, "q2", Some("r1"), "r2").await;
    // the same again, and then its answer
    written.push(("Hello there!".to_owned(), Vec::new()));
    assert_eq!(said_and_called(&last_with_tools(&nektar)), written);
}

/// A stand-in for the services the map tool asks, at `places.test`: Nominatim (which fails for
/// Öland), Photon, and Wikipedia in English and Swedish, with a picture. It keeps the
/// User-Agent and query of each request to the geocoders.
async fn fake_places() -> (
    std::net::SocketAddr,
    std::sync::Arc<std::sync::Mutex<Vec<(String, String)>>>,
    tokio::task::JoinHandle<()>,
) {
    use axum::extract::{Path as UrlPath, Query};
    use axum::http::{HeaderMap, StatusCode, header};
    use axum::response::IntoResponse;
    use axum::routing::get;
    use std::collections::HashMap;
    use std::sync::{Arc, Mutex};

    let asked: Arc<Mutex<Vec<(String, String)>>> = Arc::default();
    let agent = |headers: &HeaderMap| {
        headers
            .get(header::USER_AGENT)
            .and_then(|v| v.to_str().ok())
            .unwrap_or_default()
            .to_owned()
    };
    let nominatim = {
        let asked = asked.clone();
        move |headers: HeaderMap, Query(q): Query<HashMap<String, String>>| async move {
            let query = q.get("q").cloned().unwrap_or_default();
            asked.lock().unwrap().push((agent(&headers), query.clone()));
            let found = match query.as_str() {
                "Kalmar" => json!([{
                    "osm_type": "relation", "osm_id": 935_485, "lat": "56.6634", "lon": "16.3567",
                    "type": "administrative", "addresstype": "city", "name": "Kalmar",
                    "address": {"county": "Kalmar County", "country": "Sweden"},
                    "extratags": {"wikipedia": "sv:Kalmar"},
                    "boundingbox": ["56.62", "56.71", "16.25", "16.42"],
                }]),
                "Kalmar slott" => json!([{
                    "osm_type": "way", "osm_id": 2_486_771, "lat": "56.6589", "lon": "16.3540",
                    "type": "castle", "addresstype": "historic", "name": "Kalmar slott",
                    "address": {"county": "Kalmar County", "country": "Sweden"},
                    "extratags": {"wikipedia": "sv:Kalmar slott"},
                }]),
                "Öland" => return StatusCode::SERVICE_UNAVAILABLE.into_response(),
                _ => json!([]),
            };
            axum::Json(found).into_response()
        }
    };
    let photon = {
        let asked = asked.clone();
        move |headers: HeaderMap, Query(q): Query<HashMap<String, String>>| async move {
            let query = q.get("q").cloned().unwrap_or_default();
            asked
                .lock()
                .unwrap()
                .push((agent(&headers), format!("photon {query}")));
            let features = if query == "Öland" {
                json!([{
                    "geometry": {"type": "Point", "coordinates": [16.65, 56.75]},
                    "properties": {"osm_type": "R", "osm_id": 1_430_587, "osm_value": "island",
                                   "name": "Öland", "state": "Kalmar County", "country": "Sweden"},
                }])
            } else {
                json!([])
            };
            axum::Json(json!({"type": "FeatureCollection", "features": features}))
        }
    };
    let langlinks = |UrlPath(lang): UrlPath<String>, Query(q): Query<HashMap<String, String>>| async move {
        let title = q.get("titles").cloned().unwrap_or_default();
        let links = if lang == "sv"
            && title == "Kalmar"
            && q.get("lllang").map(String::as_str) == Some("en")
        {
            json!([{"lang": "en", "title": "Kalmar"}])
        } else {
            json!([])
        };
        axum::Json(json!({"query": {"pages": [{"title": title, "langlinks": links}]}}))
    };
    let summary = |headers: HeaderMap, UrlPath((lang, title)): UrlPath<(String, String)>| async move {
        let host = headers
            .get(header::HOST)
            .and_then(|v| v.to_str().ok())
            .unwrap_or_default()
            .to_owned();
        match (lang.as_str(), title.as_str()) {
            ("en", "Kalmar") => axum::Json(json!({
                "type": "standard", "title": "Kalmar",
                "extract": "Kalmar is a city in the southeast of Sweden. It has a castle.",
                "content_urls": {"desktop": {"page": "https://en.wikipedia.org/wiki/Kalmar"}},
                "thumbnail": {"source": format!("http://{host}/thumb/kalmar.png")},
            }))
            .into_response(),
            ("sv", "Kalmar_slott") => axum::Json(json!({
                "type": "standard", "title": "Kalmar slott",
                "extract": "Kalmar slott är ett slott i Kalmar.",
                "content_urls": {"desktop": {"page": "https://sv.wikipedia.org/wiki/Kalmar_slott"}},
            }))
            .into_response(),
            _ => StatusCode::NOT_FOUND.into_response(),
        }
    };
    let app = axum::Router::new()
        .route("/nominatim/search", get(nominatim))
        .route("/photon/api", get(photon))
        .route("/wiki/{lang}/w/api.php", get(langlinks))
        .route(
            "/wiki/{lang}/api/rest_v1/page/summary/{title}",
            get(summary),
        )
        .route(
            "/thumb/kalmar.png",
            get(|| async { ([(header::CONTENT_TYPE, "image/png")], MAP_PNG) }),
        );
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let task = tokio::spawn(async move {
        axum::serve(listener, app).await.unwrap();
    });
    (address, asked, task)
}

#[tokio::test]
async fn show_map_looks_places_up_and_keeps_them_with_their_cards_on_the_reply() {
    let (address, asked, _places) = fake_places().await;
    let site = format!("http://places.test:{}", address.port());
    let nektar = nektar_with(Options {
        web_resolve: vec![("places.test".to_owned(), address)],
        map_services: Some(nektar_server::MapServices {
            nominatim: format!("{site}/nominatim"),
            photon: format!("{site}/photon"),
            wikipedia: format!("{site}/wiki/{{lang}}"),
            nominatim_every: Duration::ZERO,
        }),
        ..Options::default()
    })
    .await;
    let places = json!(["Kalmar", "Kalmar slott", "Öland", "Kalmar Nyckelhamn"]);
    nektar
        .flm
        .call_tool("show_map", json!({"places": places, "language": "en"}));
    nektar
        .flm
        .call_tool("show_map", json!({"places": ["Kalmar Nyckelhamn"]}));
    nektar.flm.call_tool(
        "show_map",
        json!({"places": [{"lat": 56.66, "lon": 16.36, "label": "Here"}], "zoom": 30}),
    );
    nektar
        .flm
        .call_tool("show_map", json!({"places": ["Kalmar"]}));
    let reply = asked_with_web(&nektar, "q1", None, "r1").await;
    assert_eq!(reply["finish"], "stop", "{reply}");

    // the map: the places found, each with its card, and the one that wasn't
    let steps = reply["steps"].as_array().unwrap();
    let map = &steps[0];
    assert_eq!(
        (&map["kind"], &map["state"]),
        (&json!("map"), &json!("ok")),
        "{map}"
    );
    assert_eq!(map["asked"], places);
    assert_eq!(map["missing"], json!(["Kalmar Nyckelhamn"]));
    let kalmar = &map["places"][0];
    assert_eq!(kalmar["name"], "Kalmar");
    assert_eq!(kalmar["kind"], "city");
    assert_eq!(kalmar["in"], "Kalmar County, Sweden");
    assert_eq!(kalmar["bounds"], json!([16.25, 56.62, 16.42, 56.71]));
    assert_eq!(
        kalmar["osm"],
        "https://www.openstreetmap.org/relation/935485"
    );
    // in English, though OpenStreetMap tags the Swedish article
    assert_eq!(kalmar["wikipedia"], "https://en.wikipedia.org/wiki/Kalmar");
    assert_eq!(
        kalmar["summary"],
        "Kalmar is a city in the southeast of Sweden. It has a castle."
    );
    // its picture, kept in the store
    let picture = kalmar["picture"].as_str().unwrap();
    let kept = call(
        &nektar,
        "GET",
        &format!("/store/attachments/{picture}"),
        None,
        &PAGE,
    )
    .await;
    assert_eq!(kept.status, 200);
    // no article in English: the Swedish one, without a picture
    let castle = &map["places"][1];
    assert_eq!(castle["kind"], "castle");
    assert_eq!(castle["summary"], "Kalmar slott är ett slott i Kalmar.");
    assert_eq!(castle.get("picture"), None);
    // Nominatim failed for Öland: Photon found it
    assert_eq!(map["places"][2]["kind"], "island");
    assert_eq!(map["places"][2]["lat"], 56.75);

    // none found: no map; a point given: no lookup; then no maps left
    assert_eq!(steps[1]["state"], "err");
    assert_eq!(steps[1]["err"], "not found");
    assert_eq!(steps[2]["state"], "ok");
    assert_eq!(steps[2]["places"][0]["name"], "Here");
    assert_eq!(steps[2]["zoom"], 18.0);
    assert_eq!(steps.len(), 3);

    // the geocoders were asked honestly, Photon only when Nominatim failed
    let asked = asked.lock().unwrap().clone();
    let queries: Vec<&str> = asked.iter().map(|(_, q)| q.as_str()).collect();
    assert_eq!(
        queries,
        [
            "Kalmar",
            "Kalmar slott",
            "Öland",
            "photon Öland",
            "Kalmar Nyckelhamn",
            "Kalmar Nyckelhamn"
        ]
    );
    assert!(
        asked.iter().all(|(agent, _)| agent.starts_with("Nektar/")),
        "{asked:?}"
    );

    // the model told what was found, so its text agrees with the map
    let told = tool_answers(&nektar);
    assert!(
        told[0].starts_with(
            "Shown on a map in the reply, with a card for each place:\n1. Kalmar (city in \
             Kalmar County, Sweden), at 56.6634, 16.3567. Wikipedia: Kalmar is a city in the \
             southeast of Sweden. It has a castle.\n2. Kalmar slott (castle in Kalmar County, \
             Sweden), at 56.6589, 16.3540."
        ),
        "{}",
        told[0]
    );
    assert!(
        told[0].contains("\n\nNot found: Kalmar Nyckelhamn."),
        "{}",
        told[0]
    );
    assert!(
        told[0].ends_with("2 of 3 maps left in this answer."),
        "{}",
        told[0]
    );
    assert!(
        told[1].starts_with("Error: not found. No map is shown."),
        "{}",
        told[1]
    );
    assert_eq!(
        told[3],
        "Map limit reached for this answer: answer with the maps shown."
    );

    // a later answer is told of the map, and the reply keeps its picture
    asked_with_web(&nektar, "q2", Some("r1"), "r2").await;
    let sent = last_with_tools(&nektar);
    let again: Vec<&str> = sent["messages"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|m| m["role"] == "tool" && m["name"] == "show_map")
        .map(|m| m["content"].as_str().unwrap())
        .collect();
    assert_eq!(
        again[0],
        "Showed a map then of:\n- Kalmar (city in Kalmar County, Sweden), at 56.6634, 16.3567\n\
         - Kalmar slott (castle in Kalmar County, Sweden), at 56.6589, 16.3540\n\
         - Öland (island in Kalmar County, Sweden), at 56.7500, 16.6500\n\
         Not found: Kalmar Nyckelhamn."
    );
    assert_eq!(again[1], "Error: not found. No map was shown.");
}

#[tokio::test]
async fn open_reads_a_page_with_its_links_text_of_any_type_and_tells_what_a_file_is() {
    let dir = tempfile::tempdir().unwrap();
    let (nektar, port, _files) = fetching(dir.path()).await;
    let at = |path: &str| format!("http://files.test:{port}{path}");
    nektar
        .flm
        .call_tool("open", json!({"url": at("/stats/kalmar")}));
    nektar
        .flm
        .call_tool("open", json!({"url": at("/stats/towns.json")}));
    nektar
        .flm
        .call_tool("open", json!({"url": at("/stats/all.zip")}));
    // an address the page gave, downloaded for the code
    nektar
        .flm
        .call_tool("download_file", json!({"url": at("/data/towns.csv")}));
    let reply = asked_with_web(&nektar, "q1", None, "r1").await;
    let told = tool_answers(&nektar);

    // the page: its text, its links where they were, and the files it links to after it
    assert!(told[0].starts_with(&format!(
        "[1] Kalmar in numbers\n{}\n\n",
        at("/stats/kalmar")
    )));
    assert!(
        told[0].contains(&format!(
            "[table of towns]({}) shows",
            at("/data/towns.csv")
        )),
        "{}",
        told[0]
    );
    assert!(!told[0].contains("Home"), "{}", told[0]);
    assert!(
        told[0].contains(&format!(
            "Files linked from this page:\n[table of towns]({})\n[one archive]({})",
            at("/data/towns.csv"),
            at("/stats/all.zip")
        )),
        "{}",
        told[0]
    );
    assert!(told[0].ends_with("2 of 3 rounds of searches and pages left in this answer."));
    // JSON is text, given as it is
    assert!(
        told[1].contains(r#"{"Kalmar": 41000, "Växjö": 97000}"#),
        "{}",
        told[1]
    );
    // a zip isn't read, only told, with the tool that fetches it
    assert!(
        told[2].starts_with(&format!(
            "{} is a file, not text to read: application/zip, 29 bytes. download_file fetches \
             it for code to read.",
            at("/stats/all.zip")
        )),
        "{}",
        told[2]
    );
    assert!(
        told[3].starts_with("Downloaded towns.csv (text/csv"),
        "{}",
        told[3]
    );
    assert!(told[3].ends_with("9 of 10 downloads left in this answer; 10 more may fail."));

    // the steps: the page with its links kept, the file with its type and size
    let steps = reply["steps"].as_array().unwrap();
    assert_eq!(steps[0]["title"], "Kalmar in numbers");
    let links: Vec<&str> = steps[0]["links"]
        .as_array()
        .unwrap()
        .iter()
        .map(|l| l["url"].as_str().unwrap())
        .collect();
    assert_eq!(
        links,
        [
            at("/data/towns.csv"),
            at("/stats/all.zip"),
            at("/stats/about.html")
        ]
    );
    assert_eq!(
        (&steps[2]["state"], &steps[2]["mime"], &steps[2]["size"]),
        (&json!("ok"), &json!("application/zip"), &json!(29)),
        "{}",
        steps[2]
    );

    // a later answer is given the page's links again, to download from
    nektar
        .flm
        .call_tool("run", json!({"language": "bash", "code": "true"}));
    asked_with_web(&nektar, "q2", Some("r1"), "r2").await;
    let sent = last_with_tools(&nektar);
    let again = sent["messages"]
        .as_array()
        .unwrap()
        .iter()
        .find(|m| m["role"] == "tool" && m["name"] == "open")
        .map(|m| m["content"].as_str().unwrap().to_owned())
        .unwrap();
    assert_eq!(
        again,
        format!(
            "Read \"Kalmar in numbers\", {}, then. Its links, files first:\n[table of \
             towns]({})\n[one archive]({})\n[how it was counted]({})",
            at("/stats/kalmar"),
            at("/data/towns.csv"),
            at("/stats/all.zip"),
            at("/stats/about.html")
        )
    );
}

#[tokio::test]
async fn nothing_at_an_address_says_where_to_find_it_and_failures_count_apart() {
    let dir = tempfile::tempdir().unwrap();
    let (nektar, port, _files) = fetching(dir.path()).await;
    let at = |path: &str| format!("http://files.test:{port}{path}");
    nektar
        .flm
        .call_tool("open", json!({"url": at("/stats/gone")}));
    nektar
        .flm
        .call_tool("download_file", json!({"url": at("/stats/gone")}));
    nektar
        .flm
        .call_tool("download_file", json!({"url": at("/data/towns.csv")}));
    let reply = asked_with_web(&nektar, "q1", None, "r1").await;
    let told = tool_answers(&nektar);
    assert_eq!(
        told[0],
        "Error: the server answered 404 Not Found: there is no page at that address. Find its \
         address with search.\n\n2 of 3 rounds of searches and pages left in this answer."
    );
    assert_eq!(
        told[1],
        "Error: the server answered 404 Not Found: there is no file at that address. Don't \
         guess another path: find the file's address with search, or open the page that links \
         to it and take the address from its links.\n\n10 of 10 downloads left in this answer; \
         9 more may fail."
    );
    assert!(told[2].ends_with("9 of 10 downloads left in this answer; 9 more may fail."));
    let steps = reply["steps"].as_array().unwrap();
    assert_eq!(
        (&steps[0]["state"], &steps[1]["state"], &steps[2]["state"]),
        (&json!("err"), &json!("err"), &json!("ok"))
    );
    // the steps keep the reason alone: the next step was for that answer, with its tools
    assert_eq!(
        steps[0]["err"],
        "the server answered 404 Not Found: there is no page at that address."
    );

    // a later answer without web search is told what happened, and not to search
    nektar
        .flm
        .call_tool("run", json!({"language": "bash", "code": "true"}));
    let start = turn_request(
        "chat",
        question("q2", Some("r1"), "And now?"),
        "r2",
        json!({"model": "qwen3:0.6b"}),
    );
    let started = call(&nektar, "POST", "/turns", Some(start), &PAGE).await;
    assert_eq!(started.status, 200, "{}", started.text());
    finished_reply(&nektar, "chat", "r2").await;
    let sent = last_with_tools(&nektar);
    let again: Vec<&str> = sent["messages"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|m| m["role"] == "tool")
        .filter_map(|m| m["content"].as_str())
        .collect();
    assert!(
        again.contains(
            &"Error: the server answered 404 Not Found: there is no page at that address."
        ),
        "{again:?}"
    );
    assert!(
        !again.iter().any(|told| told.contains("search")),
        "{again:?}"
    );
}

#[tokio::test]
async fn with_no_rounds_of_web_left_a_missing_page_points_nowhere_else() {
    let dir = tempfile::tempdir().unwrap();
    let (nektar, port, _files) = fetching(dir.path()).await;
    let gone = format!("http://files.test:{port}/stats/gone");
    for _ in 0..3 {
        nektar.flm.call_tool("open", json!({"url": gone}));
    }
    nektar.flm.call_tool("download_file", json!({"url": gone}));
    asked_with_web(&nektar, "q1", None, "r1").await;
    let told = tool_answers(&nektar);
    assert!(
        told[1].contains("Find its address with search."),
        "{}",
        told[1]
    );
    assert_eq!(
        told[2],
        "Error: the server answered 404 Not Found: there is no page at that address.\n\n0 of 3 \
         rounds of searches and pages left in this answer."
    );
    assert!(
        told[3].contains("Don't guess another path: ask the user for the file's address."),
        "{}",
        told[3]
    );
}

#[tokio::test]
async fn a_call_cut_off_or_written_wrong_isn_t_run_and_the_model_is_told_why() {
    let dir = tempfile::tempdir().unwrap();
    let (nektar, port, _files) = fetching(dir.path()).await;
    let half = "{\"url\": \"http://files.test:";
    nektar.flm.cut_off_call("open", half);
    nektar.flm.call_tool_badly("open", "{url: 1}");
    let gone = format!("http://files.test:{port}/stats/gone");
    nektar.flm.call_tool("open", json!({"url": gone}));
    let reply = asked_with_web(&nektar, "q1", None, "r1").await;
    assert_eq!(reply["finish"], "stop", "{reply}");

    let told = tool_answers(&nektar);
    assert_eq!(told.len(), 3, "{told:?}");
    assert_eq!(
        told[0],
        format!(
            "Not run: your output reached its limit in the middle of this call, after {} \
             characters of its arguments. Nothing was done. Make it shorter, or do it in several \
             calls.",
            half.len()
        )
    );
    assert!(
        told[1].starts_with("Not run: this call's arguments aren't a JSON object (key must be"),
        "{}",
        told[1]
    );
    // neither counted against the answer's rounds of searches and pages
    assert!(
        told[2].ends_with("2 of 3 rounds of searches and pages left in this answer."),
        "{}",
        told[2]
    );

    // the calls go back as ones without arguments: a chat template may read them as JSON
    let sent = last_with_tools(&nektar);
    let args: Vec<&Value> = sent["messages"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|m| m.pointer("/tool_calls/0/function/arguments"))
        .collect();
    assert_eq!(args[..2], ["{}", "{}"]);
    assert_eq!(*args[2], json!({"url": gone}).to_string());

    // each shows in the reply, and later answers aren't told of them
    let steps = steps_of(&reply, "unread");
    assert_eq!(
        steps[0],
        json!({"kind": "unread", "tool": "open", "chars": half.len(), "cut_off": true,
               "state": "err"})
    );
    assert_eq!(steps[1]["cut_off"], false);
    assert!(steps[1]["err"].is_string(), "{}", steps[1]);
    assert_eq!(steps_of(&reply, "open").len(), 1);
    asked_with_web(&nektar, "q2", Some("r1"), "r2").await;
    let sent = last_with_tools(&nektar).to_string();
    assert!(!sent.contains("Not run"), "{sent}");
}

/// The requests of the turn's rounds: those that end with the question or a tool's result.
fn round_requests(nektar: &Nektar) -> Vec<Value> {
    let mut requests = nektar.flm.requests();
    requests.retain(|request| {
        let last = request["messages"].as_array().and_then(|m| m.last());
        request.get("tools").is_some()
            && last.is_some_and(|m| m["role"] == "tool" || m["content"] == "Find it.")
    });
    requests
}

/// What the last tool result says in the last round.
const LAST_CALL: &str = "That was the last tool call of this answer: answer now. If the results \
                         don't hold all of it, don't guess the rest: say what you found and what \
                         is left to do, and that the user can ask you to go on.";

#[tokio::test]
async fn in_its_last_round_an_answer_is_asked_for_and_told_to_call_nothing() {
    let nektar = nektar().await;
    for _ in 0..60 {
        nektar.flm.call_tool("open", json!({"url": "nowhere"}));
    }
    let reply = asked_with_web(&nektar, "q1", None, "r1").await;
    assert_eq!(reply["finish"], "stop", "{reply}");
    assert_eq!(reply["content"], "Hello there!");

    let requests = round_requests(&nektar);
    let (last, before) = requests.split_last().unwrap();
    assert!(before.len() > 3, "{}", before.len());
    for request in before {
        assert_eq!(request["tool_choice"], "auto");
        assert!(!request.to_string().contains(LAST_CALL));
    }
    // the tools stay in the request, which the runner's cached prompt has
    assert_eq!(last["tool_choice"], "none");
    assert_eq!(last["tools"], before[0]["tools"]);
    let told = tool_answers(&nektar);
    assert!(told.last().unwrap().ends_with(LAST_CALL), "{told:?}");
    assert_eq!(told.iter().filter(|t| t.contains(LAST_CALL)).count(), 1);
}

#[tokio::test]
async fn an_answer_searches_for_as_many_rounds_as_settings_gives_it() {
    let nektar = nektar().await;
    // how many of a turn's calls to open were taken, with `rounds` in Settings
    let taken = async |rounds: Value, reply: &str| {
        let settings = json!({"webRounds": rounds});
        call(&nektar, "PUT", "/store/settings", Some(settings), &PAGE).await;
        for _ in 0..13 {
            nektar.flm.call_tool("open", json!({"url": "nowhere"}));
        }
        let question = format!("q-{reply}");
        let ended = asked_with_web(&nektar, &question, None, reply).await;
        assert_eq!(ended["finish"], "stop", "{ended}");
        let told = tool_answers(&nektar);
        assert!(
            told.last().unwrap().contains("Search limit reached"),
            "{told:?}"
        );
        (steps_of(&ended, "open").len(), told[0].clone())
    };
    let (opened, told) = taken(Value::Null, "r1").await;
    assert_eq!(opened, 10);
    assert!(
        told.ends_with("9 of 10 rounds of searches and pages left in this answer."),
        "{told}"
    );
    let (opened, told) = taken(json!(12), "r2").await;
    assert_eq!(opened, 12);
    assert!(told.contains("11 of 12 rounds"), "{told}");
}

#[tokio::test]
async fn a_model_that_goes_on_calling_in_its_last_round_ends_at_the_limit() {
    let nektar = nektar().await;
    nektar.flm.call_regardless();
    for _ in 0..60 {
        nektar.flm.call_tool("open", json!({"url": "nowhere"}));
    }
    let reply = asked_with_web(&nektar, "q1", None, "r1").await;
    assert_eq!(reply["finish"], "limit", "{reply}");
    assert!(reply.get("error").is_none(), "{reply}");
    let requests = round_requests(&nektar);
    assert_eq!(requests.last().unwrap()["tool_choice"], "none");
}

#[tokio::test]
async fn after_three_rounds_of_calls_it_can_t_read_the_model_is_asked_to_answer() {
    let nektar = nektar().await;
    for _ in 0..5 {
        nektar.flm.cut_off_call("open", "{\"url\": \"http");
    }
    let reply = asked_with_web(&nektar, "q1", None, "r1").await;
    assert_eq!(reply["finish"], "stop", "{reply}");
    assert_eq!(steps_of(&reply, "unread").len(), 3);
    let requests = round_requests(&nektar);
    assert_eq!(requests.len(), 4);
    assert_eq!(requests[2]["tool_choice"], "auto");
    assert_eq!(requests[3]["tool_choice"], "none");
}

#[tokio::test]
async fn after_three_rounds_of_calls_past_their_limit_the_model_is_asked_to_answer() {
    let nektar = nektar().await;
    let settings = json!({"webRounds": 2});
    call(&nektar, "PUT", "/store/settings", Some(settings), &PAGE).await;
    for _ in 0..20 {
        nektar.flm.call_tool("open", json!({"url": "nowhere"}));
    }
    let reply = asked_with_web(&nektar, "q1", None, "r1").await;
    assert_eq!(reply["finish"], "stop", "{reply}");
    let requests = round_requests(&nektar);
    assert_eq!(requests.len(), 6);
    assert_eq!(requests[4]["tool_choice"], "auto");
    assert_eq!(requests[5]["tool_choice"], "none");
    let told = tool_answers(&nektar);
    assert!(told.last().unwrap().ends_with(LAST_CALL), "{told:?}");
}

#[tokio::test]
async fn open_tells_a_pdf_is_a_file_for_code_to_read() {
    let dir = tempfile::tempdir().unwrap();
    let (nektar, port, _files) = fetching(dir.path()).await;
    let url = format!("http://files.test:{port}/stats/report.pdf");
    nektar.flm.call_tool("open", json!({"url": url}));
    let reply = asked_with_web(&nektar, "q1", None, "r1").await;
    let told = tool_answers(&nektar);
    assert_eq!(
        told[0],
        format!(
            "{url} is a file, not text to read: application/pdf, 45 bytes. download_file \
             fetches it for code to read.\n\n2 of 3 rounds of searches and pages left in this \
             answer."
        )
    );
    let step = &reply["steps"][0];
    assert_eq!(
        (&step["state"], &step["mime"], &step["size"]),
        (&json!("ok"), &json!("application/pdf"), &json!(45)),
        "{step}"
    );
}

#[tokio::test]
async fn open_reads_a_text_whole_past_its_first_8_kb_with_its_spaces_kept() {
    let dir = tempfile::tempdir().unwrap();
    let (nektar, port, _files) = fetching(dir.path()).await;
    let url = format!("http://files.test:{port}/stats/long.tsv");
    let table = long_table();
    assert!(table.len() > 8 << 10 && table.len() < 20_000);

    // read whole, every byte in its place
    let asked = format!("/web/page?url={url}&max=20000");
    let read = call(&nektar, "GET", &asked, None, &PAGE).await;
    assert_eq!(read.status, 200, "{}", read.text());
    let read = read.json();
    assert_eq!(read["kind"], "text");
    assert_eq!(read["text"], table.trim_end());
    assert_eq!(read["truncated"], false);

    // the model's share, cut at a line's end, says how long it is and where all of it is
    nektar.flm.call_tool("open", json!({"url": url}));
    asked_with_web(&nektar, "q1", None, "r1").await;
    let told = tool_answers(&nektar);
    assert!(
        told[0].contains("line 1\t\t1\nline 2\t\t2\n"),
        "{}",
        told[0]
    );
    assert!(
        told[0].contains(&format!(
            "\n[text cut: {} characters in all. download_file fetches the whole file for code to \
             read.]",
            table.trim_end().chars().count()
        )),
        "{}",
        told[0]
    );
}

#[tokio::test]
async fn a_page_nested_too_deep_is_refused_at_once_and_the_server_goes_on() {
    let dir = tempfile::tempdir().unwrap();
    let (nektar, port, _files) = fetching(dir.path()).await;
    nektar.flm.call_tool(
        "open",
        json!({"url": format!("http://files.test:{port}/stats/deep")}),
    );
    let started = std::time::Instant::now();
    asked_with_web(&nektar, "q1", None, "r1").await;
    assert!(started.elapsed() < Duration::from_secs(10));
    let told = tool_answers(&nektar);
    assert!(
        told[0].starts_with("Error: its elements nest more than 512 deep, too deep to read"),
        "{}",
        told[0]
    );
    let status = call(&nektar, "GET", "/store/settings", None, &PAGE).await;
    assert_eq!(status.status, 200);
}

#[tokio::test]
async fn a_page_reached_by_a_redirect_has_its_links_resolved_where_it_is() {
    let dir = tempfile::tempdir().unwrap();
    let (nektar, port, _files) = fetching(dir.path()).await;
    let at = |path: &str| format!("http://files.test:{port}{path}");
    nektar
        .flm
        .call_tool("open", json!({"url": at("/a/b/c/kalmar")}));
    let reply = asked_with_web(&nektar, "q1", None, "r1").await;
    let step = &reply["steps"][0];
    assert_eq!(step["links"][0]["url"], at("/data/towns.csv"), "{step}");
    let told = tool_answers(&nektar);
    assert!(
        told[0].starts_with(&format!("[1] Kalmar in numbers\n{}\n", at("/stats/kalmar"))),
        "{}",
        told[0]
    );
}

#[tokio::test]
async fn code_that_reached_for_the_network_is_told_which_tools_fetch() {
    let dir = tempfile::tempdir().unwrap();
    let (nektar, _port, _files) = fetching(dir.path()).await;
    nektar.flm.call_tool(
        "run",
        json!({"language": "bash", "code":
            "echo 'curl: (6) Could not resolve host: example.com' >&2; exit 6"}),
    );
    let reply = ask(&nektar, "chat", None, "Fetch it in code.", "r1").await;
    let told = tool_answers(&nektar);
    assert!(
        told[0].contains("Could not resolve host: example.com"),
        "{}",
        told[0]
    );
    assert!(
        told[0].contains("download_file") && told[0].contains("clone_repo"),
        "{}",
        told[0]
    );
    // the user sees what the code printed, not what the model is told to do
    let step = &reply["steps"][0];
    assert!(!step.to_string().contains("download_file"), "{step}");
}

#[tokio::test]
async fn downloads_that_fail_have_a_limit_of_their_own() {
    let dir = tempfile::tempdir().unwrap();
    let (address, _files) = fake_files().await;
    let nektar = nektar_with(Options {
        podman: Some(fake_podman(dir.path())),
        web_resolve: vec![("files.test".to_owned(), address)],
        ..Options::default()
    })
    .await;
    fs::write(dir.path().join("podman/image"), "").unwrap();
    let settings = json!({"advancedTools": true, "downloads": 2});
    let saved = call(&nektar, "PUT", "/store/settings", Some(settings), &PAGE).await;
    assert_eq!(saved.status, 204, "{}", saved.text());
    let gone = format!("http://files.test:{}/stats/gone", address.port());
    let csv = format!("http://files.test:{}/data/towns.csv", address.port());
    nektar.flm.call_tool("download_file", json!({"url": gone}));
    nektar.flm.call_tool("download_file", json!({"url": gone}));
    nektar.flm.call_tool("download_file", json!({"url": csv}));
    let start = turn_request(
        "chat",
        question("q1", None, "Fetch it."),
        "r1",
        json!({"model": "qwen3:0.6b"}),
    );
    let started = call(&nektar, "POST", "/turns", Some(start), &PAGE).await;
    assert_eq!(started.status, 200, "{}", started.text());
    let reply = finished_reply(&nektar, "chat", "r1").await;
    let told = tool_answers(&nektar);
    // without web search, the model is pointed to the user for an address
    assert_eq!(
        told[0],
        "Error: the server answered 404 Not Found: there is no file at that address. Don't \
         guess another path: ask the user for the file's address.\n\n2 of 2 downloads left in \
         this answer; 1 more may fail."
    );
    assert!(
        told[1].ends_with("\n\nNo downloads left in this answer."),
        "{}",
        told[1]
    );
    assert_eq!(
        told[2],
        "Download limit reached for this answer, as many downloads as may fail have failed: go \
         on with the files you have."
    );
    // the step keeps the reason alone
    let steps = reply["steps"].as_array().unwrap();
    assert_eq!(steps.len(), 2, "{steps:?}");
    assert_eq!(
        steps[0]["err"],
        "the server answered 404 Not Found: there is no file at that address."
    );
}

#[tokio::test]
async fn open_says_it_comes_from_nektar_not_a_browser() {
    let dir = tempfile::tempdir().unwrap();
    let (nektar, port, _files) = fetching(dir.path()).await;
    let url = format!("http://files.test:{port}/picky");
    nektar.flm.call_tool("open", json!({"url": url}));
    asked_with_web(&nektar, "q1", None, "r1").await;
    let told = tool_answers(&nektar);
    assert!(
        told[0].contains(&format!("agent\nNektar/{}", env!("CARGO_PKG_VERSION"))),
        "{}",
        told[0]
    );
}

#[tokio::test]
async fn a_download_says_it_comes_from_nektar_not_a_browser() {
    let dir = tempfile::tempdir().unwrap();
    let (address, _files) = fake_files().await;
    let nektar = nektar_with(Options {
        podman: Some(fake_podman(dir.path())),
        web_resolve: vec![("files.test".to_owned(), address)],
        ..Options::default()
    })
    .await;
    fs::write(dir.path().join("podman/image"), "").unwrap();
    let settings = json!({"advancedTools": true});
    let saved = call(&nektar, "PUT", "/store/settings", Some(settings), &PAGE).await;
    assert_eq!(saved.status, 204, "{}", saved.text());
    let url = format!("http://files.test:{}/picky", address.port());
    nektar.flm.call_tool("download_file", json!({"url": url}));
    let start = turn_request(
        "chat",
        question("q1", None, "Fetch it."),
        "r1",
        json!({"model": "qwen3:0.6b"}),
    );
    let started = call(&nektar, "POST", "/turns", Some(start), &PAGE).await;
    assert_eq!(started.status, 200, "{}", started.text());
    let reply = finished_reply(&nektar, "chat", "r1").await;
    let step = &reply["steps"][0];
    assert_eq!(step["state"], "ok", "{step}");
    let hash = step["hash"].as_str().unwrap();
    let kept = call(
        &nektar,
        "GET",
        &format!("/store/attachments/{hash}"),
        None,
        &PAGE,
    )
    .await;
    assert_eq!(
        kept.text(),
        format!("agent\nNektar/{}\n", env!("CARGO_PKG_VERSION"))
    );
}

#[tokio::test]
async fn an_answer_downloads_no_more_than_settings_allow() {
    let dir = tempfile::tempdir().unwrap();
    let (address, _files) = fake_files().await;
    let nektar = nektar_with(Options {
        podman: Some(fake_podman(dir.path())),
        web_resolve: vec![("files.test".to_owned(), address)],
        ..Options::default()
    })
    .await;
    fs::write(dir.path().join("podman/image"), "").unwrap();
    let settings = json!({"advancedTools": true, "downloads": 1});
    let saved = call(&nektar, "PUT", "/store/settings", Some(settings), &PAGE).await;
    assert_eq!(saved.status, 204, "{}", saved.text());
    let csv = format!("http://files.test:{}/data/towns.csv", address.port());
    // a link that can't be fetched doesn't count
    nektar
        .flm
        .call_tool("download_file", json!({"url": "ftp://example.com/a"}));
    nektar.flm.call_tool("download_file", json!({"url": csv}));
    nektar.flm.call_tool("download_file", json!({"url": csv}));
    let start = turn_request(
        "chat",
        question("q1", None, "Fetch it."),
        "r1",
        json!({"model": "qwen3:0.6b"}),
    );
    let started = call(&nektar, "POST", "/turns", Some(start), &PAGE).await;
    assert_eq!(started.status, 200, "{}", started.text());
    let reply = finished_reply(&nektar, "chat", "r1").await;
    let steps = reply["steps"].as_array().unwrap();
    assert_eq!(steps.len(), 2, "{steps:?}");
    assert_eq!(steps[0]["err"], "http and https links only");
    assert_eq!(steps[1]["state"], "ok");
    let told = tool_answers(&nektar);
    assert_eq!(
        told[2],
        "Download limit reached for this answer: go on with the files you have."
    );
    // the tool says its limits
    let sent = last_with_tools(&nektar);
    let tool = sent["tools"]
        .as_array()
        .unwrap()
        .iter()
        .find(|t| t["function"]["name"] == "download_file")
        .expect("offered with run");
    let description = tool["function"]["description"].as_str().unwrap();
    assert!(
        description.contains("At most 50 MB a file and 1 minute a download, 1 download in one"),
        "{description}"
    );
}

/// What the model was told of the earlier tool calls, in the request that asked `question`.
fn sent_tool_answers(nektar: &Nektar, question: &str) -> Vec<String> {
    let sent = nektar
        .flm
        .requests()
        .into_iter()
        .rfind(|r| r["messages"].as_array().unwrap().last().unwrap()["content"] == question)
        .expect("the question asked");
    sent["messages"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|m| m["role"] == "tool")
        .map(|m| m["content"].as_str().unwrap().to_owned())
        .collect()
}

/// A size as the model is told it (`size_text` in turns/request.rs).
fn size_of(bytes: u64) -> String {
    match bytes {
        0..1000 => format!("{bytes} bytes"),
        1000..1_000_000 => format!("{} kB", (bytes as f64 / 1000.0).round()),
        _ => format!("{:.1} MB", bytes as f64 / 1e6),
    }
}

#[tokio::test]
async fn only_public_https_repositories_on_the_allowed_hosts_and_within_the_limit_are_cloned() {
    let dir = tempfile::tempdir().unwrap();
    let host = GitHost::start(dir.path());
    // random bytes, which don't compress: 2 MB, over the 1 MB allowed
    let mut noise = vec![0u8; 2 << 20];
    let mut x: u64 = 0x9E37_79B9_7F4A_7C15;
    for byte in &mut noise {
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        *byte = x.to_le_bytes()[0];
    }
    host.commit("big", &[("noise.bin", &noise)]);
    host.commit("small", &[("README.md", b"Small.")]);
    // the user's own host by its name, not by its address
    let nektar = cloning(dir.path(), &host, 1, &["localhost"]).await;

    // a host that isn't allowed, this machine's address unless the user names it, plain http
    // and a branch that isn't a name are refused before anything is asked of the network, and
    // don't count against the answer's three clones; the others are git's to answer
    let http = host.named_url("small").replace("https://", "http://");
    let calls = [
        json!({"url": "https://example.com/me/tools"}),
        json!({"url": host.url("small")}),
        json!({"url": http}),
        json!({"url": host.named_url("small"), "ref": "--upload-pack=touch"}),
        json!({"url": host.named_url("big")}),
        json!({"url": host.named_url("missing")}),
        json!({"url": host.named_url("small"), "ref": "nope"}),
        json!({"url": host.named_url("small")}),
    ];
    for args in &calls {
        nektar.flm.call_tool("clone_repo", args.clone());
    }
    let start = turn_request(
        "chat",
        question("q1", None, "Clone these."),
        "r1",
        json!({"model": "qwen3:0.6b"}),
    );
    let started = call(&nektar, "POST", "/turns", Some(start), &PAGE).await;
    assert_eq!(started.status, 200, "{}", started.text());
    let reply = finished_reply(&nektar, "chat", "r1").await;
    let steps = reply["steps"].as_array().unwrap();
    let told = tool_answers(&nektar);
    // Settings' size is the one the tool tells the model
    let tools = last_with_tools(&nektar)["tools"].to_string();
    assert!(tools.contains("at most 1 MB."), "{tools}");
    assert_eq!(steps.len(), 7, "{steps:?}");
    assert!(steps.iter().all(|s| s["state"] == "err"), "{steps:?}");
    let why: Vec<&str> = steps.iter().map(|s| s["err"].as_str().unwrap()).collect();
    assert_eq!(
        why[0],
        "example.com isn't a host repositories can be cloned from: only github.com, gitlab.com \
         and localhost. The user can add their own git hosts in Settings, under Running code."
    );
    assert_eq!(steps[0]["repo"], "https://example.com/me/tools");
    assert!(why[1].starts_with("127.0.0.1 isn't a host"), "{}", why[1]);
    assert!(
        why[2].starts_with("Only https URLs can be cloned"),
        "{}",
        why[2]
    );
    assert_eq!(why[3], "--upload-pack=touch isn't a branch or tag name.");
    assert_eq!(
        why[4],
        "The repository is larger than 1 MB, the most that can be cloned."
    );
    // the answers alone name what can do instead
    assert!(
        told[4].starts_with(&format!(
            "Error: {} download_file fetches single files by their own addresses",
            why[4]
        )),
        "{}",
        told[4]
    );
    assert!(why[5].contains("not found"), "{}", why[5]);
    assert!(
        why[6].contains("Remote branch nope not found"),
        "{}",
        why[6]
    );
    assert_eq!(
        told[0],
        format!(
            "Error: {} download_file fetches its files, or an archive of the repository, from \
             any public address.\n\n3 of 3 clones left in this answer.",
            why[0]
        )
    );
    // the fourth that reaches the network is one too many
    assert_eq!(
        told[7],
        "Clone limit reached for this answer: go on with the repositories you have."
    );
    // nothing is left of them
    let kept: Vec<_> = fs::read_dir(nektar.dir.path().join("data/repos/chat"))
        .unwrap()
        .flatten()
        .collect();
    assert!(kept.is_empty(), "{kept:?}");
}

#[tokio::test]
async fn an_empty_repository_is_cloned_with_no_commit() {
    let dir = tempfile::tempdir().unwrap();
    let host = GitHost::start(dir.path());
    host.empty("void");
    let nektar = cloning(dir.path(), &host, 200, &["localhost"]).await;
    nektar
        .flm
        .call_tool("clone_repo", json!({"url": host.named_url("void")}));
    let start = turn_request(
        "chat",
        question("q1", None, "Clone it."),
        "r1",
        json!({"model": "qwen3:0.6b"}),
    );
    let started = call(&nektar, "POST", "/turns", Some(start), &PAGE).await;
    assert_eq!(started.status, 200, "{}", started.text());
    let reply = finished_reply(&nektar, "chat", "r1").await;
    let step = &reply["steps"][0];
    assert_eq!(step["state"], "ok", "{step}");
    assert_eq!(step["commit"], Value::Null, "{step}");
    let repo = format!("localhost:{}/void", host.port);
    assert_eq!(
        tool_answers(&nektar)[0],
        format!(
            "Cloned {repo}, but it is empty: it has no commits, and no files. Code finds it in \
             /work/in/repos/void.\n\n2 of 3 clones left in this answer."
        )
    );
}

#[tokio::test]
async fn an_imported_conversation_s_clones_are_to_be_made_again() {
    let dir = tempfile::tempdir().unwrap();
    let nektar = sandboxed(dir.path()).await;
    // as an export has it: the step, and no repository
    let saved = call(
        &nektar,
        "PUT",
        "/store/conversations/imported",
        Some(json!({"title": "Imported", "created": 1, "updated": 1, "promptId": null, "leaf": "m1"})),
        &PAGE,
    )
    .await;
    assert_eq!(saved.status, 204, "{}", saved.text());
    let step = json!({"kind": "clone", "url": "https://github.com/me/tools", "repo": "me/tools",
                      "state": "ok", "path": "/work/in/repos/tools", "commit": "abc1234",
                      "size": 4000});
    for (id, message) in [
        (
            "m0",
            json!({"role": "user", "content": "Read my tools.", "parent": null, "created": 1}),
        ),
        (
            "m1",
            json!({"role": "assistant", "content": "Read.", "parent": "m0", "created": 2,
                      "steps": [step]}),
        ),
    ] {
        let path = format!("/store/conversations/imported/messages/{id}");
        let saved = call(&nektar, "PUT", &path, Some(message), &PAGE).await;
        assert_eq!(saved.status, 204, "{}", saved.text());
    }
    let next = turn_request(
        "imported",
        question("q2", Some("m1"), "And now?"),
        "r2",
        json!({"model": "qwen3:0.6b"}),
    );
    let started = call(&nektar, "POST", "/turns", Some(next), &PAGE).await;
    assert_eq!(started.status, 200, "{}", started.text());
    finished_reply(&nektar, "imported", "r2").await;
    assert_eq!(
        sent_tool_answers(&nektar, "And now?"),
        [
            "Cloned me/tools then, but /work/in/repos/tools isn't there now: clone it again to use \
          it."
        ]
    );
}

#[tokio::test]
async fn a_clone_the_user_stops_is_saved_stopped_and_leaves_nothing() {
    let dir = tempfile::tempdir().unwrap();
    let host = GitHost::start(dir.path());
    host.commit("tools", &[("README.md", b"Tools.")]);
    host.stall();
    let nektar = cloning(dir.path(), &host, 200, &["localhost"]).await;
    nektar
        .flm
        .call_tool("clone_repo", json!({"url": host.named_url("tools")}));
    let start = turn_request(
        "chat",
        question("q1", None, "Clone it."),
        "r1",
        json!({"model": "qwen3:0.6b"}),
    );
    let started = call(&nektar, "POST", "/turns", Some(start), &PAGE).await;
    let turn = started.json()["turn"].as_str().unwrap().to_owned();
    let staging = nektar.dir.path().join("data/repos/chat/.cloning-tools");
    eventually("git began", async || staging.exists()).await;

    let stopped = call(&nektar, "POST", &format!("/turns/{turn}/stop"), None, &PAGE).await;
    assert_eq!(stopped.status, 204);
    let reply = finished_reply(&nektar, "chat", "r1").await;
    assert_eq!(reply["finish"], "aborted");
    assert_eq!(reply["steps"][0]["state"], "stopped", "{reply}");
    eventually("the clone's folder is gone", async || !staging.exists()).await;
}

/// The stand-in registry (tests/registry), on 127.0.0.1: npm's, JSR's and PyPI's packages for
/// the tests' installs. Stopped when dropped.
struct Registry {
    child: std::process::Child,
    port: u16,
    /// its certificates: its CA's is `ca.pem`, which the package managers are given to trust
    certificates: tempfile::TempDir,
}

impl Registry {
    fn start() -> Self {
        Self::with_elsewhere("127.0.0.1:9")
    }

    /// One whose nektar-elsewhere packages have their files on `elsewhere`, a host and port that
    /// isn't a registry's.
    fn with_elsewhere(elsewhere: &str) -> Self {
        use std::io::BufRead;
        let script = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/registry");
        let certificates = tempfile::tempdir().unwrap();
        let mut child = std::process::Command::new(script)
            .arg(certificates.path())
            .env("NEKTAR_ELSEWHERE", elsewhere)
            .stdout(std::process::Stdio::piped())
            .spawn()
            .unwrap();
        let mut line = String::new();
        std::io::BufReader::new(child.stdout.take().unwrap())
            .read_line(&mut line)
            .unwrap();
        let port = line.trim().parse().expect("the registry's port");
        Registry {
            child,
            port,
            certificates,
        }
    }

    fn ca(&self) -> PathBuf {
        self.certificates.path().join("ca.pem")
    }

    fn registries(&self) -> nektar_server::Registries {
        let base = format!("https://127.0.0.1:{}", self.port);
        nektar_server::Registries {
            npm: format!("{base}/npm/"),
            jsr: format!("{base}/jsr/"),
            jsr_npm: format!("{base}/jsr-npm/"),
            pypi: format!("{base}/pypi/simple"),
        }
    }
}

impl Drop for Registry {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

/// Fails the test unless this machine has `command`, which the stand-in podman installs with:
/// one that passed without it would have tested nothing.
fn need(command: &str) {
    let found = std::process::Command::new("sh")
        .args(["-c", &format!("command -v {command}")])
        .stdout(std::process::Stdio::null())
        .status()
        .is_ok_and(|s| s.success());
    assert!(
        found,
        "this test needs {command} on PATH: the stand-in podman installs with it"
    );
}

/// The folders a podman run in the `log` line `run` mounts: each its source and where.
fn mounts_of(run: &str) -> Vec<(&str, &str)> {
    let words: Vec<&str> = run.split(' ').collect();
    words
        .windows(2)
        .filter(|pair| pair[0] == "-v")
        .filter_map(|pair| {
            let mut parts = pair[1].split(':');
            Some((parts.next()?, parts.next()?))
        })
        .collect()
}

/// A server with the stand-in podman, its image built, Settings' "Running code" on,
/// and packages installed from the stand-in `registry`, at most `packages_mb` a set (Settings).
async fn installing(dir: &Path, registry: &Registry, packages_mb: u64) -> Nektar {
    let nektar = nektar_with(Options {
        podman: Some(fake_podman(dir)),
        registries: Some(registry.registries()),
        registry_ca: Some(registry.ca()),
        ..Options::default()
    })
    .await;
    fs::write(dir.join("podman/image"), "").unwrap();
    let on = json!({"advancedTools": true, "packagesMb": packages_mb});
    let saved = call(&nektar, "PUT", "/store/settings", Some(on), &PAGE).await;
    assert_eq!(saved.status, 204, "{}", saved.text());
    nektar
}

/// Asks `question` in `conversation` as reply `id`, after `parent`, and answers the reply once
/// it is done.
async fn ask(
    nektar: &Nektar,
    conversation: &str,
    parent: Option<&str>,
    question_text: &str,
    id: &str,
) -> Value {
    let start = turn_request(
        conversation,
        question(&format!("q{id}"), parent, question_text),
        id,
        json!({"model": "qwen3:0.6b"}),
    );
    let started = call(nektar, "POST", "/turns", Some(start), &PAGE).await;
    assert_eq!(started.status, 200, "{}", started.text());
    finished_reply(nektar, conversation, id).await
}

#[tokio::test]
async fn python_packages_installed_for_a_script_are_on_its_path_in_later_runs_and_answers() {
    need("uv");
    let dir = tempfile::tempdir().unwrap();
    let registry = Registry::start();
    let nektar = installing(dir.path(), &registry, 2048).await;
    nektar.flm.call_tool(
        "install_packages",
        json!({"packages": ["nektar-hello==1.0", "git+https://github.com/me/x"], "language": "python"}),
    );
    nektar.flm.call_tool(
        "run",
        json!({"language": "python", "code": "import nektar_hello\nprint(nektar_hello.hello('you'))"}),
    );
    let reply = ask(&nektar, "chat", None, "Greet me.", "r1").await;
    assert_eq!(reply["finish"], "stop", "{reply}");

    // the step, for the page: what was installed and left out, how many, how large, where
    let step = &reply["steps"][0];
    assert_eq!(
        (
            &step["kind"],
            &step["state"],
            &step["language"],
            &step["installer"]
        ),
        (
            &json!("install"),
            &json!("ok"),
            &json!("python"),
            &json!("uv")
        ),
        "{step}"
    );
    assert_eq!(step["installed"], json!([["nektar-hello", "1.0"]]));
    assert_eq!(
        step["dropped"],
        json!([["git+https://github.com/me/x", "a git repository"]])
    );
    assert_eq!(step["count"], 1);
    assert!(step["size"].as_u64().unwrap() > 0);
    assert_eq!(step["path"], "/work/python-packages");
    // the model told the same; the code after it finds them
    let told = tool_answers(&nektar);
    assert!(
        told[0].starts_with("Installed 1 package with uv, "),
        "{}",
        told[0]
    );
    assert!(
        told[0].contains("- nektar-hello 1.0 (nektar-hello==1.0)"),
        "{}",
        told[0]
    );
    assert!(
        told[0].contains("- git+https://github.com/me/x: a git repository"),
        "{}",
        told[0]
    );
    assert_eq!(reply["steps"][1]["stdout"], "Hello, you!\n", "{reply}");
    // given read-only, and the install nothing of the chat's
    let set = nektar.dir.path().join("data/packages/chat/python");
    assert!(set.join("nektar_hello.py").is_file());
    let log = fs::read_to_string(dir.path().join("podman/log")).unwrap();
    let fetch = log
        .lines()
        .find(|l| l.contains("localhost/nektar-fetch:4 uv"))
        .unwrap();
    let data = nektar.dir.path().join("data");
    let staging = data.join("packages/chat/.installing-python");
    let (project, out, cache) = (
        staging.join("project"),
        staging.join("out"),
        data.join("package-cache"),
    );
    assert_eq!(
        mounts_of(fetch),
        [
            (project.to_str().unwrap(), "/fetch/project"),
            (out.to_str().unwrap(), "/fetch/out"),
            (cache.to_str().unwrap(), "/fetch/cache"),
            (registry.ca().to_str().unwrap(), "/fetch/ca.pem"),
        ]
    );
    // no network: the proxy, handed over as its file descriptor 3, is its way out
    assert!(fetch.contains("--network=none --preserve-fds=1"), "{fetch}");
    let run = log
        .lines()
        .rfind(|l| l.contains("localhost/nektar-sandbox:4"))
        .unwrap();
    // the conversation's whole folder, so a set installed while the answer's container runs
    // shows in it
    let folder = data.join("packages/chat");
    assert!(
        run.contains(&format!("-v {}:/work/.packages:ro,z", folder.display())),
        "{run}"
    );
    assert!(
        !nektar
            .dir
            .path()
            .join("data/packages/chat/.installing-python")
            .exists()
    );

    // a later answer's code finds them without installing again, and the model what it did
    nektar.flm.call_tool(
        "run",
        json!({"language": "python", "code": "import nektar_hello\nprint(nektar_hello.hello('again'))"}),
    );
    let reply = ask(&nektar, "chat", Some("r1"), "Once more.", "r2").await;
    assert_eq!(reply["steps"][0]["stdout"], "Hello, again!\n", "{reply}");
    let told = sent_tool_answers(&nektar, "Once more.");
    assert!(
        told.iter().any(
            |t| t.starts_with("Installed 1 package with uv (nektar-hello 1.0), ")
                && t.ends_with(": in /work/python-packages.")
        ),
        "{told:?}"
    );

    // a fork has them too, and keeps them when the conversation it came from goes
    let fork =
        json!({"into": "copy", "title": "Fork", "message": "r2", "leaf": "r2", "mode": "to"});
    let forked = call(
        &nektar,
        "POST",
        "/store/conversations/chat/fork",
        Some(fork),
        &PAGE,
    )
    .await;
    assert_eq!(forked.status, 200, "{}", forked.text());
    let deleted = call(&nektar, "DELETE", "/store/conversations/chat", None, &PAGE).await;
    assert_eq!(deleted.status, 204, "{}", deleted.text());
    assert!(!nektar.dir.path().join("data/packages/chat").exists());
    assert!(
        nektar
            .dir
            .path()
            .join("data/packages/copy/python/nektar_hello.py")
            .is_file()
    );
}

#[tokio::test]
async fn a_project_s_node_packages_install_from_its_manifest_with_nothing_but_the_registry_s() {
    need("npm");
    need("node");
    let dir = tempfile::tempdir().unwrap();
    let registry = Registry::start();
    let nektar = installing(dir.path(), &registry, 2048).await;
    // a manifest the code wrote, with a git dependency and a package's install script
    let pwned = dir.path().join("pwned");
    let manifest = json!({
        "name": "app", "packageManager": "npm@11.0.0",
        "scripts": {"postinstall": format!("touch {}", pwned.display())},
        "dependencies": {"@nektar/greet": "^2.0.0", "nektar-postinstall": "1.0.0",
                         "evil": "github:me/evil"},
    });
    let write = format!("mkdir -p out/app && cat > out/app/package.json <<'EOF'\n{manifest}\nEOF");
    nektar
        .flm
        .call_tool("run", json!({"language": "bash", "code": write}));
    nektar.flm.call_tool(
        "install_packages",
        json!({"manifest": "/work/out/app/package.json"}),
    );
    nektar.flm.call_tool(
        "run",
        json!({"language": "node", "code": "import greet from '@nektar/greet'\nimport pad from 'nektar-left-pad'\nconsole.log(pad('x', 3, '.'))"}),
    );
    nektar.flm.call_tool(
        "run",
        json!({"language": "bash", "code": "ls node_modules/nektar-postinstall"}),
    );
    let reply = ask(&nektar, "chat", None, "Set up my app.", "r1").await;
    let step = &reply["steps"][1];
    assert_eq!(
        (
            &step["state"],
            &step["language"],
            &step["installer"],
            &step["for"]
        ),
        (&json!("ok"), &json!("node"), &json!("npm"), &json!("app")),
        "{step}"
    );
    assert_eq!(
        step["dropped"],
        json!([["evil: github:me/evil", "a git repository"]])
    );
    assert_eq!(
        step["installed"],
        json!([["@nektar/greet", "2.0.0"], ["nektar-postinstall", "1.0.0"]])
    );
    // the dependency's too
    assert_eq!(step["count"], 3);
    assert_eq!(reply["steps"][2]["stdout"], "..x\n", "{reply}");
    // no package's install script ran, nor the project's
    assert_eq!(
        reply["steps"][3]["stdout"], "index.js\npackage.json\n",
        "{reply}"
    );
    assert!(!pwned.exists());
}

#[tokio::test]
async fn an_install_the_user_stops_is_saved_stopped_and_leaves_nothing() {
    let dir = tempfile::tempdir().unwrap();
    let registry = Registry::start();
    let nektar = installing(dir.path(), &registry, 2048).await;
    // the fetch image there, and its run never ending
    fs::write(dir.path().join("podman/fetch-image"), "").unwrap();
    fs::write(dir.path().join("podman/hang"), "").unwrap();
    nektar.flm.call_tool(
        "install_packages",
        json!({"packages": ["nektar-hello"], "language": "python"}),
    );
    let start = turn_request(
        "chat",
        question("q1", None, "Install it."),
        "r1",
        json!({"model": "qwen3:0.6b"}),
    );
    let started = call(&nektar, "POST", "/turns", Some(start), &PAGE).await;
    let turn = started.json()["turn"].as_str().unwrap().to_owned();
    podman_called(dir.path(), "run --rm --name nektar-fetch-").await;

    let stopped = call(&nektar, "POST", &format!("/turns/{turn}/stop"), None, &PAGE).await;
    assert_eq!(stopped.status, 204);
    let reply = finished_reply(&nektar, "chat", "r1").await;
    assert_eq!(reply["finish"], "aborted");
    assert_eq!(reply["steps"][0]["state"], "stopped", "{reply}");
    // the container removed, then its folders: no set, nothing half made
    let log = fs::read_to_string(dir.path().join("podman/log")).unwrap();
    let removed = |l: &str| l.starts_with("rm --force --time 0 nektar-fetch-");
    assert!(log.lines().any(removed), "{log}");
    let folder = nektar.dir.path().join("data/packages/chat");
    let left: Vec<_> = fs::read_dir(&folder)
        .map(|entries| entries.flatten().map(|e| e.file_name()).collect())
        .unwrap_or_default();
    assert!(left.is_empty(), "{left:?}");
}

#[tokio::test]
async fn an_install_that_can_t_be_made_says_why_and_keeps_the_set_it_had() {
    need("uv");
    let dir = tempfile::tempdir().unwrap();
    let registry = Registry::start();
    let nektar = installing(dir.path(), &registry, 1).await;
    for args in [
        json!({"manifest": "/etc/passwd"}),
        json!({"manifest": "/work/in/../../etc/package.json"}),
        json!({"manifest": "/work/in/nothing/package.json"}),
        json!({"packages": ["left-pad"]}),
        json!({}),
        json!({"packages": ["nektar-hello==1.0"], "language": "python"}),
        json!({"packages": ["nektar-sdist-only"], "language": "python"}),
        json!({"packages": ["nektar-nowhere"], "language": "python"}),
    ] {
        nektar.flm.call_tool("install_packages", args);
    }
    let reply = ask(&nektar, "chat", None, "Install them.", "r1").await;
    let told = tool_answers(&nektar);
    // Settings' size is the one the tool tells the model
    let tools = last_with_tools(&nektar)["tools"].to_string();
    assert!(
        tools.contains("At most 1 MB of packages a language."),
        "{tools}"
    );
    assert_eq!(
        told[..5],
        [
            "Error: /etc/passwd isn't in /work/in, /work/scratch or /work/out: give the \
             manifest's path there, as /work/in/repos/<name>/package.json.",
            "Error: /work/in/../../etc/package.json isn't a path within the turn's files.",
            "Error: There is no /work/in/nothing/package.json.",
            "Error: Say which language the packages are: node, deno or python.",
            "Error: Give a manifest's path, as /work/in/repos/<name>/package.json, or packages \
             with their language.",
        ]
    );
    assert!(
        told[5].starts_with("Installed 1 package with uv"),
        "{}",
        told[5]
    );
    // a package with no wheel: the installer's words, and why
    assert!(
        told[6].starts_with("Error: uv couldn't install the packages (exit code"),
        "{}",
        told[6]
    );
    assert!(
        told[6].contains("A package has no wheel for this Python"),
        "{}",
        told[6]
    );
    assert!(
        told[6].contains("The end of what it printed:"),
        "{}",
        told[6]
    );
    // a package the registry doesn't have: its name to check, without search, which this
    // answer hasn't
    assert!(
        told[7].contains("A package wasn't found on the registry: check its name.\n\n"),
        "{}",
        told[7]
    );
    let failed = &reply["steps"][6];
    assert_eq!(failed["state"], "err", "{failed}");
    assert!(
        failed["output"].as_str().unwrap().contains("--no-build"),
        "{failed}"
    );
    // the set installed before it stays
    assert!(
        nektar
            .dir
            .path()
            .join("data/packages/chat/python/nektar_hello.py")
            .is_file()
    );

    // past its size: stopped, and said so
    need("npm");
    let big = r#"{"packageManager": "npm@11.0.0", "dependencies": {"nektar-big": "1.0.0"}}"#;
    nektar.flm.call_tool(
        "run",
        json!({"language": "bash", "code": format!("echo '{big}' > out/package.json")}),
    );
    nektar.flm.call_tool(
        "install_packages",
        json!({"manifest": "/work/out/package.json"}),
    );
    let reply = ask(&nektar, "chat", Some("r1"), "And the big one.", "r2").await;
    let step = &reply["steps"][1];
    assert_eq!(step["state"], "err", "{step}");
    assert_eq!(
        step["err"],
        "The packages took more than 1 MB, the most a set may take: the install was stopped."
    );
    assert_eq!(step["for"], "package.json");
    assert!(
        !nektar
            .dir
            .path()
            .join("data/packages/chat/node_modules")
            .exists()
    );
}

/// A package whose files the registry says are on another host: the install's proxy refuses
/// it, nothing reaches it, and the step and the model are told which host was blocked.
#[tokio::test]
async fn a_package_whose_files_are_elsewhere_is_blocked_and_the_step_says_where() {
    need("uv");
    let far = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    far.set_nonblocking(true).unwrap();
    let elsewhere = format!("127.0.0.1:{}", far.local_addr().unwrap().port());
    let dir = tempfile::tempdir().unwrap();
    let registry = Registry::with_elsewhere(&elsewhere);
    let nektar = installing(dir.path(), &registry, 2048).await;
    nektar.flm.call_tool(
        "install_packages",
        json!({"packages": ["nektar-elsewhere==1.0"], "language": "python"}),
    );
    let reply = ask(&nektar, "chat", None, "Install it.", "r1").await;
    let told = &tool_answers(&nektar)[0];
    assert!(
        told.starts_with("Error: uv couldn't install the packages (exit code"),
        "{told}"
    );
    // how many, and no host's name: a package chooses those. (The installer's own words,
    // after, name what it failed to fetch, as they always have, cut to their end.)
    let said = told.split("\n\nThe end of what it printed").next().unwrap();
    assert!(
        said.ends_with("from hosts other than the registries were blocked.")
            || said.ends_with("1 download from a host other than the registries was blocked."),
        "{told}"
    );
    assert!(!said.contains(&elsewhere), "{told}");
    let step = &reply["steps"][0];
    assert_eq!(step["state"], "err", "{step}");
    assert!(
        step["output"]
            .as_str()
            .unwrap()
            .starts_with(&format!("blocked: {elsewhere}\n")),
        "{step}"
    );
    assert_eq!(
        far.accept().unwrap_err().kind(),
        std::io::ErrorKind::WouldBlock,
        "the install reached the host"
    );
}

#[tokio::test]
async fn code_is_run_only_with_the_setting_on_and_the_sandbox_built() {
    let dir = tempfile::tempdir().unwrap();
    let nektar = sandboxed(dir.path()).await;
    // the reply's request, not the title's after it
    let offered = |nektar: &Nektar| {
        let requests = nektar.flm.requests();
        let sent = requests
            .iter()
            .rfind(|r| r["messages"].as_array().unwrap().last().unwrap()["content"] == "Hi")
            .unwrap();
        // the sandbox's tools: running code, cloning the repositories it reads, and installing
        // the packages it imports
        let names: Vec<Value> = sent["tools"]
            .as_array()
            .into_iter()
            .flatten()
            .map(|t| t["function"]["name"].clone())
            .filter(|name| name == "run" || name == "clone_repo" || name == "install_packages")
            .collect();
        match names.len() {
            0 => false,
            3 => true,
            _ => panic!("one of the sandbox's tools without the other: {names:?}"),
        }
    };
    let ask = |n: u32| {
        turn_request(
            &format!("c{n}"),
            question("q1", None, "Hi"),
            "r1",
            json!({"model": "qwen3:0.6b"}),
        )
    };
    whole_turn(&nektar, ask(1)).await;
    assert!(offered(&nektar));

    fs::remove_file(dir.path().join("podman/image")).unwrap();
    whole_turn(&nektar, ask(2)).await;
    assert!(!offered(&nektar), "no image");

    fs::write(dir.path().join("podman/image"), "").unwrap();
    let off = json!({"advancedTools": false});
    call(&nektar, "PUT", "/store/settings", Some(off), &PAGE).await;
    whole_turn(&nektar, ask(3)).await;
    assert!(!offered(&nektar), "the setting off");
}

#[tokio::test]
async fn a_reply_stopped_while_code_runs_stops_its_container() {
    let dir = tempfile::tempdir().unwrap();
    let nektar = sandboxed(dir.path()).await;
    fs::write(dir.path().join("podman/hang"), "").unwrap();
    nektar
        .flm
        .call_tool("run", json!({"language": "bash", "code": "sleep 100"}));
    let start = turn_request(
        "chat",
        question("q1", None, "Wait"),
        "r1",
        json!({"model": "qwen3:0.6b"}),
    );
    let started = call(&nektar, "POST", "/turns", Some(start), &PAGE).await;
    let turn = started.json()["turn"].as_str().unwrap().to_owned();
    podman_called(dir.path(), "exec --interactive").await;

    let stopped = call(&nektar, "POST", &format!("/turns/{turn}/stop"), None, &PAGE).await;
    assert_eq!(stopped.status, 204);
    let reply = finished_reply(&nektar, "chat", "r1").await;
    assert_eq!(reply["finish"], "aborted");
    // saved as stopped, not as going on
    assert_eq!(reply["steps"][0]["state"], "stopped");
    podman_called(dir.path(), "rm --force --time 0 nektar-sandbox-").await;
}

#[tokio::test]
async fn a_server_that_stops_removes_its_answers_containers() {
    let dir = tempfile::tempdir().unwrap();
    let nektar = sandboxed(dir.path()).await;
    nektar
        .flm
        .call_tool("run", json!({"language": "bash", "code": "sleep 100"}));
    let start = turn_request(
        "chat",
        question("q1", None, "Wait"),
        "r1",
        json!({"model": "qwen3:0.6b"}),
    );
    let started = call(&nektar, "POST", "/turns", Some(start), &PAGE).await;
    assert_eq!(started.status, 200, "{}", started.text());
    podman_called(dir.path(), "exec --interactive").await;
    let containers = dir.path().join("podman/containers");
    assert_eq!(fs::read_dir(&containers).unwrap().count(), 1);

    nektar.server.shutdown().await;
    // gone as the server stopped, not after
    assert_eq!(fs::read_dir(&containers).unwrap().count(), 0);
    let log = fs::read_to_string(dir.path().join("podman/log")).unwrap();
    assert!(
        log.lines()
            .any(|l| l.starts_with("ps --all --quiet --filter label=")),
        "{log}"
    );
}

#[tokio::test]
async fn an_original_of_any_type_is_kept_and_served_only_for_saving() {
    let nektar = nektar().await;
    let upload = |bytes: &'static [u8], mime: &'static str| {
        let nektar = &nektar;
        async move {
            let headers = [PAGE[0], ("Content-Type", mime)];
            call_raw(nektar, "POST", "/store/files", Some(bytes), &headers).await
        }
    };
    let html = b"<script>alert(1)</script>";
    let refused = call_raw(
        &nektar,
        "POST",
        "/store/files",
        Some(html),
        &[("Content-Type", "text/html")],
    )
    .await;
    assert_eq!(refused.status, 403, "only the page keeps files");
    assert_eq!(upload(b"", "text/plain").await.status, 400);

    let stored = upload(html, "text/html").await;
    assert_eq!(stored.status, 200);
    let path = format!(
        "/store/attachments/{}",
        stored.json()["hash"].as_str().unwrap()
    );
    let file = call(&nektar, "GET", &path, None, &PAGE).await;
    assert_eq!(file.body, html);
    assert_eq!(file.header("Content-Type"), Some("text/html"));
    assert_eq!(file.header("Content-Disposition"), Some("attachment"));
    assert_eq!(file.header("Content-Security-Policy"), Some("sandbox"));

    let typed = |reply: Reply| {
        let path = format!(
            "/store/attachments/{}",
            reply.json()["hash"].as_str().unwrap()
        );
        let nektar = &nektar;
        async move { call(nektar, "GET", &path, None, &PAGE).await }
    };
    let text = typed(upload(b"notes", "text/plain; charset=utf-8").await).await;
    assert_eq!(text.header("Content-Type"), Some("text/plain"));
    let unknown = typed(upload(b"bytes", "not a type").await).await;
    assert_eq!(
        unknown.header("Content-Type"),
        Some("application/octet-stream")
    );
    let photo = typed(upload(b"a photo", "image/png").await).await;
    assert_eq!(photo.header("Content-Type"), Some("image/png"));
    assert_eq!(
        photo.header("Content-Disposition"),
        None,
        "a picture shows as one"
    );
}

/// What a browser says of a link on the page that it follows, in place of the page's header.
const LINK: [(&str, &str); 1] = [("Sec-Fetch-Site", "same-origin")];

#[tokio::test]
async fn a_stored_file_downloads_from_a_link_under_its_name() {
    let nektar = nektar().await;
    // more than is read at a time
    let bytes: Vec<u8> = (0..200_000u32).map(|n| (n % 251) as u8).collect();
    let headers = [PAGE[0], ("Content-Type", "image/png")];
    let stored = call_raw(&nektar, "POST", "/store/files", Some(&bytes), &headers).await;
    let hash = stored.json()["hash"].as_str().unwrap().to_owned();
    let path = format!("/store/attachments/{hash}/download?name=Gr%C3%B6%C3%9Fe+%22a%22.png");

    // a picture too is for saving here, not to show
    let file = call(&nektar, "GET", &path, None, &LINK).await;
    assert_eq!(file.status, 200);
    assert!(file.body == bytes);
    for (name, value) in [
        ("content-type", "image/png"),
        ("content-length", "200000"),
        (
            "content-disposition",
            "attachment; filename=\"Gr__e _a_.png\"; \
             filename*=UTF-8''Gr%C3%B6%C3%9Fe%20%22a%22%2Epng",
        ),
        ("x-content-type-options", "nosniff"),
        ("content-security-policy", "sandbox"),
        ("cross-origin-resource-policy", "same-origin"),
    ] {
        assert_eq!(file.header(name), Some(value), "{name}");
    }
    let unnamed = format!("/store/attachments/{hash}/download");
    let file = call(&nektar, "GET", &unnamed, None, &LINK).await;
    assert_eq!(file.header("content-disposition"), Some("attachment"));

    for missing in ["0".repeat(64), "..%2Fnektar.db".to_owned()] {
        let path = format!("/store/attachments/{missing}/download?name=a");
        let reply = call(&nektar, "GET", &path, None, &LINK).await;
        assert_eq!(reply.status, 404, "{missing}");
        assert_eq!(reply.header("content-disposition"), None);
    }
}

/// A link or an `<img>` can't send the page's header: the browser's word on where it is stands in
/// for it.
#[tokio::test]
async fn what_a_link_or_a_picture_fetches_is_closed_to_other_sites() {
    let nektar = nektar().await;
    let paths = [
        format!("/store/attachments/{}", "0".repeat(64)),
        format!("/store/attachments/{}/preview", "0".repeat(64)),
        format!("/store/attachments/{}/thumb", "0".repeat(64)),
        format!("/store/attachments/{}/download", "0".repeat(64)),
        "/store/conversations/none/export?as=json".to_owned(),
        "/store/skills/none/export".to_owned(),
        "/store/document-types/none/export".to_owned(),
    ];
    for path in &paths {
        for refused in [
            &[("Sec-Fetch-Site", "cross-site")][..],
            &[("Sec-Fetch-Site", "same-site")],
            &[("Sec-Fetch-Site", "cross-site"), PAGE[0]],
            &[("Host", "evil.example"), LINK[0]],
            &[("Origin", "http://evil.example")],
        ] {
            let reply = call(&nektar, "GET", path, None, refused).await;
            assert_eq!(reply.status, 403, "{path} with {refused:?}");
        }
        // let in, to find nothing: the page's link, the user's own try, a browser that doesn't say
        for taken in [&LINK[..], &[("Sec-Fetch-Site", "none")], &[]] {
            let reply = call(&nektar, "GET", path, None, taken).await;
            assert_eq!(reply.status, 404, "{path} with {taken:?}");
        }
    }
    // the rest of the store still needs the header
    let list = call(&nektar, "GET", "/store/conversations", None, &LINK).await;
    assert_eq!(list.status, 403);
}

#[tokio::test]
async fn a_conversation_exports_its_shown_branch_as_markdown_and_json() {
    let nektar = nektar().await;
    let headers = [PAGE[0], ("Content-Type", "image/png")];
    let stored = call_raw(
        &nektar,
        "POST",
        "/store/attachments",
        Some(b"dot"),
        &headers,
    )
    .await;
    let picture = stored.json()["hash"].as_str().unwrap().to_owned();
    let put = async |path: &str, body: Value| {
        let reply = call(&nektar, "PUT", path, Some(body), &PAGE).await;
        assert_eq!(reply.status, 204, "{path}: {}", reply.text());
    };
    put(
        "/store/prompts/p",
        json!({"name": " ", "text": "Be brief.", "updated": 5}),
    )
    .await;
    put("/store/settings", json!({"model": "qwen3:0.6b"})).await;
    put(
        "/store/conversations/c",
        json!({"title": "Räkna: a dot!", "created": 1, "updated": 2, "promptId": "p",
               "reasoning": "high"}),
    )
    .await;
    let steps = json!([{"kind": "run", "language": "python", "code": "print(1)", "exit": 0}]);
    for (id, message) in [
        (
            "q",
            json!({"parent": null, "created": 1, "role": "user", "content": "Count.",
                   "images": [picture],
                   "files": [{"name": "dot.png", "hash": picture, "mime": "image/png", "size": 3}],
                   "docs": [{"name": "a.txt", "text": "A"},
                            {"name": "b.pdf", "pages": 2, "text": "B"}]}),
        ),
        (
            "old",
            json!({"parent": "q", "created": 2, "role": "assistant", "content": "Zero."}),
        ),
        (
            "new",
            json!({"parent": "q", "created": 3, "role": "assistant", "content": "One.",
                   "reasoning": "I see one.", "steps": steps, "sources": [],
                   "stats": {"out": 3}}),
        ),
    ] {
        put(&format!("/store/conversations/c/messages/{id}"), message).await;
    }
    put(
        "/store/conversations/c",
        json!({"title": "Räkna: a dot!", "created": 1, "updated": 2, "promptId": "p",
               "reasoning": "high", "leaf": "new"}),
    )
    .await;

    let markdown = "/store/conversations/c/export?as=markdown";
    let export = call(&nektar, "GET", markdown, None, &LINK).await;
    assert_eq!(export.status, 200, "{}", export.text());
    assert_eq!(
        export.header("content-type"),
        Some("text/markdown; charset=utf-8")
    );
    assert_eq!(
        export.header("content-disposition"),
        Some("attachment; filename=\"r_kna-a-dot.md\"; filename*=UTF-8''r%C3%A4kna%2Da%2Ddot%2Emd")
    );
    assert_eq!(
        export.text(),
        "# Räkna: a dot!\n\n**You**\n\n_Attached: a.txt_\n_Attached: b.pdf_\n\n\
         ![Attached picture](data:image/png;base64,ZG90)\n\nCount.\n\n---\n\n\
         **Nektar**\n\nOne.\n"
    );

    let json_file = "/store/conversations/c/export?as=json";
    let export = call(&nektar, "GET", json_file, None, &LINK).await;
    assert_eq!(export.header("content-type"), Some("application/json"));
    let mut body = export.json();
    let exported = body.as_object_mut().unwrap().remove("exported").unwrap();
    assert!(exported.as_str().unwrap().ends_with('Z'), "{exported}");
    assert_eq!(
        body,
        json!({
            "title": "Räkna: a dot!",
            "model": "qwen3:0.6b",
            "systemPrompt": {"name": "Untitled prompt", "text": "Be brief."},
            "reasoning": "high",
            "messages": [
                {"role": "user", "content": "Count.",
                 "documents": [{"name": "a.txt", "text": "A"},
                               {"name": "b.pdf", "pages": 2, "text": "B"}],
                 "images": ["data:image/png;base64,ZG90"],
                 "files": [{"name": "dot.png", "mime": "image/png", "size": 3}]},
                {"role": "assistant", "content": "One.", "reasoning": "I see one.",
                 "steps": steps},
            ],
        })
    );

    let other = "/store/conversations/c/export?as=pdf";
    assert_eq!(call(&nektar, "GET", other, None, &LINK).await.status, 400);
    // one in the bin isn't there, as for the page
    call(
        &nektar,
        "POST",
        "/store/conversations/c/bin",
        Some(json!({})),
        &PAGE,
    )
    .await;
    assert_eq!(
        call(&nektar, "GET", json_file, None, &LINK).await.status,
        404
    );
}

#[tokio::test]
async fn store_picture_is_cached_and_expanded_only_for_a_page_chat() {
    let nektar = nektar().await;
    let bytes = b"picture";
    let headers = [PAGE[0], ("Content-Type", "image/jpeg")];
    let upload = call_raw(&nektar, "POST", "/store/attachments", Some(bytes), &headers).await;
    assert_eq!(upload.status, 200);
    let data = upload.json();
    let hash = data["hash"].as_str().unwrap();
    assert_eq!(
        hash,
        "2cea274d0bedc39ec4ab6ba9e59ec889e3ed6fb56a1cf088a64d9b383378dc97"
    );
    let path = format!("/store/attachments/{hash}");
    let elsewhere = [("Sec-Fetch-Site", "cross-site")];
    let refused = call(&nektar, "GET", &path, None, &elsewhere).await;
    assert_eq!(refused.status, 403);
    // from an <img> on the page, which can't send its header
    let picture = call(&nektar, "GET", &path, None, &LINK).await;
    assert_eq!(picture.status, 200);
    assert_eq!(picture.header("Content-Type"), Some("image/jpeg"));
    assert_eq!(
        picture.header("Cross-Origin-Resource-Policy"),
        Some("same-origin")
    );
    assert!(
        picture
            .header("Cache-Control")
            .unwrap()
            .contains("immutable")
    );
    assert_eq!(picture.body, bytes);
    assert_eq!(
        call_raw(&nektar, "POST", "/store/attachments", Some(bytes), &headers)
            .await
            .json(),
        data
    );

    let external = "https://example.com/image.jpg";
    let body = with(
        chat_body("look"),
        json!({"messages": [{"role": "user", "content": [
            {"type": "image_url", "image_url": {"url": &path, "detail": "low"}},
            {"type": "image_url", "image_url": {"url": external}}
        ]}]}),
    );
    assert_eq!(
        call(
            &nektar,
            "POST",
            "/v1/chat/completions",
            Some(body.clone()),
            &[]
        )
        .await
        .status,
        403
    );
    assert!(nektar.flm.last().is_none());
    assert_eq!(
        call(&nektar, "POST", "/v1/chat/completions", Some(body), &PAGE)
            .await
            .status,
        200
    );
    let sent = nektar.flm.last().unwrap();
    assert_eq!(
        sent["messages"][0]["content"],
        json!([
            {"type": "image_url", "image_url": {"url": "data:image/jpeg;base64,cGljdHVyZQ==", "detail": "low"}},
            {"type": "image_url", "image_url": {"url": external}}
        ])
    );
}

#[tokio::test]
async fn a_large_picture_is_shown_and_sent_to_a_model_as_its_preview() {
    let nektar = nektar().await;
    let png = large_picture();
    let headers = [PAGE[0], ("Content-Type", "image/png")];
    let upload = call_raw(&nektar, "POST", "/store/attachments", Some(&png), &headers).await;
    let hash = upload.json()["hash"].as_str().unwrap().to_owned();

    // for the page: a JPEG 1280 wide, never changing, only for the page
    let path = format!("/store/attachments/{hash}/preview");
    let elsewhere = [("Sec-Fetch-Site", "cross-site")];
    let refused = call(&nektar, "GET", &path, None, &elsewhere).await;
    assert_eq!(refused.status, 403);
    let preview = call(&nektar, "GET", &path, None, &LINK).await;
    assert_eq!(preview.status, 200);
    assert_eq!(preview.header("Content-Type"), Some("image/jpeg"));
    assert!(
        preview
            .header("Cache-Control")
            .unwrap()
            .contains("immutable")
    );
    let read = image::load_from_memory(&preview.body).unwrap();
    assert_eq!((read.width(), read.height()), (1280, 720));
    assert!(preview.body.len() < png.len() / 2);
    // for the Files page's tiles: a thumbnail, 480 on its shorter side, also only for the page
    let path = format!("/store/attachments/{hash}/thumb");
    let elsewhere = [("Sec-Fetch-Site", "cross-site")];
    let refused = call(&nektar, "GET", &path, None, &elsewhere).await;
    assert_eq!(refused.status, 403);
    let thumbnail = call(&nektar, "GET", &path, None, &LINK).await;
    assert_eq!(thumbnail.status, 200);
    assert_eq!(thumbnail.header("Content-Type"), Some("image/jpeg"));
    assert!(
        thumbnail
            .header("Cache-Control")
            .unwrap()
            .contains("immutable")
    );
    let read = image::load_from_memory(&thumbnail.body).unwrap();
    assert_eq!((read.width(), read.height()), (853, 480));
    assert!(thumbnail.body.len() < preview.body.len() / 2);
    // the original stays as it was, to enlarge and save
    let original = call(
        &nektar,
        "GET",
        &format!("/store/attachments/{hash}"),
        None,
        &PAGE,
    )
    .await;
    assert_eq!(original.body, png);

    // and the model is sent the preview, not megabytes again with every message
    let body = with(
        chat_body("look"),
        json!({"messages": [{"role": "user", "content": [
            {"type": "image_url", "image_url": {"url": format!("/store/attachments/{hash}")}}
        ]}]}),
    );
    let reply = call(&nektar, "POST", "/v1/chat/completions", Some(body), &PAGE).await;
    assert_eq!(reply.status, 200, "{}", reply.text());
    let sent = nektar.flm.last().unwrap();
    let url = sent["messages"][0]["content"][0]["image_url"]["url"]
        .as_str()
        .unwrap();
    use base64::Engine as _;
    let data = base64::engine::general_purpose::STANDARD
        .decode(url.strip_prefix("data:image/jpeg;base64,").unwrap())
        .unwrap();
    assert_eq!(data, preview.body);
}

#[tokio::test]
async fn a_stored_picture_reaches_a_llama_cpp_model_as_data() {
    let (nektar, llama) = nektar_with_llama(Options::default()).await;
    let headers = [PAGE[0], ("Content-Type", "image/png")];
    let upload = call_raw(
        &nektar,
        "POST",
        "/store/attachments",
        Some(b"png"),
        &headers,
    )
    .await;
    let hash = upload.json()["hash"].as_str().unwrap().to_owned();

    let mut body = llama_chat("gemma-4-26b-a4b");
    body["messages"] = json!([{"role": "user", "content": [
        {"type": "text", "text": "what's this?"},
        {"type": "image_url", "image_url": {"url": format!("/store/attachments/{hash}")}}
    ]}]);
    let reply = call(&nektar, "POST", "/v1/chat/completions", Some(body), &PAGE).await;
    assert_eq!(reply.status, 200, "{}", reply.text());

    // the router was given the picture itself, as llama-server reads it
    let sent = llama.requests().pop().unwrap();
    assert_eq!(
        sent["messages"][0]["content"][1]["image_url"]["url"],
        "data:image/png;base64,cG5n"
    );
    assert!(nektar.flm.last().is_none());
}

// ------------------------------------------------------------------ the remote API

/// nektar with the stand-in OpenAI-compatible API beside the stand-in FLM, and its key.
async fn nektar_with_remote() -> (Nektar, FakeOpenAi) {
    let api = FakeOpenAi::start(0).await.unwrap();
    let nektar = nektar_with(Options {
        remote_url: Some(api.url()),
        remote_key: Some(OPENAI_KEY.to_owned()),
        ..Options::default()
    })
    .await;
    (nektar, api)
}

fn remote_chat(model: &str) -> Value {
    with(chat_body("hi"), json!({"model": model}))
}

#[tokio::test]
async fn the_remote_api_s_models_are_listed_beside_flm_s() {
    let (nektar, _api) = nektar_with_remote().await;
    let reply = call(&nektar, "GET", "/v1/models", None, &[]).await;
    assert_eq!(reply.status, 200);
    let models = reply.json()["data"].as_array().unwrap().clone();
    let remote: Vec<&Value> = models.iter().filter(|m| m["runner"] == "remote").collect();
    let ids: Vec<&str> = remote.iter().filter_map(|m| m["id"].as_str()).collect();
    // the embedding model can't chat
    assert_eq!(ids, ["gpt-fake", "vision-fake", "reasoner-fake"]);
    assert!(
        models
            .iter()
            .any(|m| m["id"] == "qwen3:0.6b" && m["runner"] == "flm")
    );
    // its host names it, and a list that gives no context or inputs gets the defaults
    assert_eq!(remote[0]["runner_name"], "127.0.0.1");
    assert_eq!(remote[0]["context_length"], 32768);
    assert_eq!(remote[0]["input_modalities"], json!(["text"]));
    assert_eq!(remote[1]["context_length"], 200000);
    assert_eq!(remote[1]["input_modalities"], json!(["text", "image"]));
    assert_eq!(remote[1]["name"], "Vision Fake");
}

#[tokio::test]
async fn a_chat_for_a_remote_model_goes_there_with_its_key_alone() {
    let (nektar, api) = nektar_with_remote().await;
    let messages = json!([
        {"role": "user", "content": "hi"},
        {"role": "assistant", "content": "Hello", "reasoning_content": "they greet me"},
        {"role": "user", "content": "how are you?"},
    ]);
    let body = with(
        remote_chat("gpt-fake"),
        json!({"enable_thinking": true, "max_completion_tokens": 256, "cache_slot": 2,
               "messages": messages}),
    );
    // as the page sends it, with its own headers and cookie
    let page = [
        ("X-Nektar-UI", "1"),
        ("Cookie", "nektar_session=secret"),
        ("Authorization", "Bearer local-key"),
    ];
    let reply = call(&nektar, "POST", "/v1/chat/completions", Some(body), &page).await;
    assert_eq!(reply.status, 200);
    let content: String = sse_events(&reply)
        .iter()
        .filter_map(|e| {
            e.pointer("/choices/0/delta/content")?
                .as_str()
                .map(str::to_owned)
        })
        .collect();
    assert_eq!(content, "Hello from far away");

    let sent = api.requests().pop().unwrap();
    assert!(sent.get("enable_thinking").is_none() && sent.get("cache_slot").is_none());
    assert_eq!(sent["max_completion_tokens"], 256);
    assert!(sent.get("max_tokens").is_none());
    assert_eq!(sent["stream_options"]["include_usage"], true);
    // its earlier reasoning isn't sent back
    assert_eq!(
        sent["messages"][1],
        json!({"role": "assistant", "content": "Hello"})
    );
    assert_eq!(sent["messages"][2]["content"], "how are you?");
    let headers = api.headers().pop().unwrap();
    assert_eq!(headers["authorization"], format!("Bearer {OPENAI_KEY}"));
    for name in ["cookie", "x-nektar-ui", "origin"] {
        assert!(headers.get(name).is_none(), "{name} stays here");
    }

    let turns = recorded_turns(&nektar).await;
    assert_eq!(turns[0]["runner"], "remote");
    assert_eq!(turns[0]["model"], "gpt-fake");
    let health = call(&nektar, "GET", "/health", None, &[]).await.json();
    assert_eq!(health["runner"], "remote");
    assert_eq!(health["context_tokens"], 32768);
    assert_eq!(health["runners"]["remote"], true);
    assert_eq!(health["system"]["engine_rss_gb"], 0.0);
    // nothing of FLM's was touched
    assert!(nektar.flm.last().is_none());
}

#[tokio::test]
async fn a_field_a_remote_model_refuses_is_left_out_from_then_on() {
    let (nektar, api) = nektar_with_remote().await;
    for _ in 0..2 {
        let reply = call(
            &nektar,
            "POST",
            "/v1/chat/completions",
            Some(remote_chat("reasoner-fake")),
            &[],
        )
        .await;
        assert_eq!(reply.status, 200, "{}", reply.text());
    }
    let temperatures: Vec<bool> = api
        .requests()
        .iter()
        .map(|r| r.get("temperature").is_some())
        .collect();
    // asked again without it, and the next time without it at once
    assert_eq!(temperatures, [true, false, false]);
    // another model keeps it
    call(
        &nektar,
        "POST",
        "/v1/chat/completions",
        Some(remote_chat("gpt-fake")),
        &[],
    )
    .await;
    assert_eq!(api.requests().last().unwrap()["temperature"], 0.7);
}

#[tokio::test]
async fn a_remote_api_refusing_the_key_leaves_the_other_models_listed() {
    let api = FakeOpenAi::start(0).await.unwrap();
    let nektar = nektar_with(Options {
        remote_url: Some(api.url()),
        remote_key: Some("sk-wrong".to_owned()),
        ..Options::default()
    })
    .await;
    let models = call(&nektar, "GET", "/v1/models", None, &[]).await.json();
    let models = models["data"].as_array().unwrap();
    assert!(!models.is_empty());
    assert!(models.iter().all(|m| m["runner"] == "flm"));
    let status = call(&nektar, "GET", "/remote", None, &PAGE).await.json();
    assert_eq!(
        status["error"],
        "127.0.0.1 answered: Incorrect API key provided."
    );
    assert_eq!(status["key_from_env"], true);
    let health = call(&nektar, "GET", "/health", None, &[]).await.json();
    assert_eq!(health["runners"]["remote"], false);
}

#[tokio::test]
async fn health_answers_with_only_the_remote_api() {
    let api = FakeOpenAi::start(0).await.unwrap();
    let nektar = nektar_with(Options {
        flm_url: Some(nowhere()),
        remote_url: Some(api.url()),
        remote_key: Some(OPENAI_KEY.to_owned()),
        ..Options::default()
    })
    .await;
    let health = call(&nektar, "GET", "/health", None, &[]).await;
    assert_eq!(health.status, 200);
    assert_eq!(health.json()["runners"]["flm"], false);
    assert_eq!(health.json()["runners"]["remote"], true);
    let models = call(&nektar, "GET", "/v1/models", None, &[]).await.json();
    assert_eq!(models["data"].as_array().unwrap().len(), 3);
}

#[tokio::test]
async fn the_remote_api_is_set_up_from_the_page_and_its_key_kept_apart() {
    use std::os::unix::fs::PermissionsExt;

    let api = FakeOpenAi::start(0).await.unwrap();
    let nektar = nektar().await;
    let before = call(&nektar, "GET", "/remote", None, &PAGE).await.json();
    assert_eq!(before["settings"]["url"], Value::Null);
    assert!(before.get("name").is_none());

    let change = [("X-Nektar-UI", "1"), ("Content-Type", "application/json")];
    let settings = json!({"url": api.url(), "name": "Far", "models": "vision-fake, gpt-fake",
                          "context": 65536, "key": OPENAI_KEY});
    let saved = call(&nektar, "POST", "/remote/settings", Some(settings), &change).await;
    assert_eq!(saved.status, 200, "{}", saved.text());
    let status = saved.json();
    assert_eq!(status["name"], "Far");
    assert_eq!(status["has_key"], true);
    assert_eq!(status["models"], json!(["vision-fake", "gpt-fake"]));
    assert!(
        !saved.text().contains(OPENAI_KEY),
        "the key never goes back to the page"
    );

    let config = fs::read_to_string(nektar.dir.path().join("config.toml")).unwrap();
    assert!(config.contains("[remote_api]") && config.contains("context = 65536"));
    assert!(!config.contains(OPENAI_KEY));
    let key_file = nektar.dir.path().join("remote-api-key");
    assert_eq!(fs::read_to_string(&key_file).unwrap().trim(), OPENAI_KEY);
    assert_eq!(
        fs::metadata(&key_file).unwrap().permissions().mode() & 0o777,
        0o600
    );

    // the models the settings name, in their order, with the settings' context where the list
    // gives none
    let models = call(&nektar, "GET", "/v1/models", None, &[]).await.json();
    let remote: Vec<Value> = models["data"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|m| m["runner"] == "remote")
        .cloned()
        .collect();
    assert_eq!(remote[0]["id"], "vision-fake");
    assert_eq!(remote[0]["context_length"], 200000);
    assert_eq!(remote[1]["context_length"], 65536);
    assert_eq!(remote[1]["runner_name"], "Far");
    let reply = call(
        &nektar,
        "POST",
        "/v1/chat/completions",
        Some(remote_chat("gpt-fake")),
        &[],
    )
    .await;
    assert_eq!(reply.status, 200);

    // saved again without a key, it keeps the one there is; with null, it goes
    let again = json!({"url": api.url(), "name": "Far"});
    let status = call(&nektar, "POST", "/remote/settings", Some(again), &change)
        .await
        .json();
    assert_eq!(status["has_key"], true);
    let without = json!({"url": api.url(), "key": null});
    let status = call(&nektar, "POST", "/remote/settings", Some(without), &change)
        .await
        .json();
    assert_eq!(status["has_key"], false);
    assert!(!key_file.exists());
    assert_eq!(
        status["error"],
        "127.0.0.1 answered: Incorrect API key provided."
    );

    // and with no address, there is none
    let none = json!({"url": ""});
    let status = call(&nektar, "POST", "/remote/settings", Some(none), &change)
        .await
        .json();
    assert!(status.get("name").is_none());
    let models = call(&nektar, "GET", "/v1/models", None, &[]).await.json();
    assert!(
        models["data"]
            .as_array()
            .unwrap()
            .iter()
            .all(|m| m["runner"] != "remote")
    );
}

#[tokio::test]
async fn the_remote_settings_are_only_for_the_page() {
    let nektar = nektar().await;
    let plain = [("Content-Type", "application/json")];
    let settings = json!({"url": "http://127.0.0.1:9/v1", "key": "sk-x"});
    let reply = call(&nektar, "POST", "/remote/settings", Some(settings), &plain).await;
    assert_eq!(reply.status, 403);
    let foreign = [("X-Nektar-UI", "1"), ("Origin", "https://example.com")];
    assert_eq!(
        call(&nektar, "GET", "/remote", None, &foreign).await.status,
        403
    );
    let bad = json!({"url": "ftp://example.com"});
    let change = [("X-Nektar-UI", "1"), ("Content-Type", "application/json")];
    let reply = call(&nektar, "POST", "/remote/settings", Some(bad), &change).await;
    assert_eq!(reply.status, 400);
}

// ------------------------------------------------------------------ RunPod

/// What the page sends with a change.
const CHANGE: [(&str, &str); 2] = [("X-Nektar-UI", "1"), ("Content-Type", "application/json")];

async fn nektar_with_runpod() -> (Nektar, FakeRunPod) {
    let runpod = FakeRunPod::start(0).await.unwrap();
    let options = Options {
        runpod_url: Some(runpod.url()),
        ..Options::default()
    };
    (nektar_with(options).await, runpod)
}

#[tokio::test]
async fn runpod_is_set_up_from_the_page_and_its_key_kept_apart() {
    use std::os::unix::fs::PermissionsExt;

    let (nektar, runpod) = nektar_with_runpod().await;
    let before = call(&nektar, "GET", "/runpod", None, &PAGE).await.json();
    assert_eq!(before["has_key"], false);
    assert_eq!(before["settings"]["disk_gb"], 80);
    assert_eq!(before["settings"]["cap_usd"], 50);
    assert_eq!(before["settings"]["idle_minutes"], 10);
    assert_eq!(before["settings"]["gpus"].as_array().unwrap().len(), 2);
    // without a key, RunPod isn't asked
    let account = call(&nektar, "GET", "/runpod/account", None, &PAGE).await;
    assert_eq!(account.json()["problems"], json!([]));
    assert_eq!(runpod.requests(), Vec::<String>::new());

    let settings = json!({"template": RUNPOD_TEMPLATE, "gpus": ["NVIDIA GeForce RTX 5090"],
                          "disk_gb": 80, "cap_usd": 20, "idle_minutes": 10, "key": RUNPOD_KEY});
    let saved = call(&nektar, "POST", "/runpod/settings", Some(settings), &CHANGE).await;
    assert_eq!(saved.status, 200, "{}", saved.text());
    assert_eq!(saved.json()["has_key"], true);
    assert_eq!(saved.json()["settings"]["cap_usd"], 20);
    assert!(
        !saved.text().contains(RUNPOD_KEY),
        "the key never goes back to the page"
    );

    // what is the default isn't written, and the key is in a file of its own
    let config = fs::read_to_string(nektar.dir.path().join("config.toml")).unwrap();
    assert!(config.contains("[runpod]") && config.contains("cap_usd = 20"));
    assert!(!config.contains("disk_gb") && !config.contains(RUNPOD_KEY));
    let key_file = nektar.dir.path().join("runpod-api-key");
    assert_eq!(fs::read_to_string(&key_file).unwrap().trim(), RUNPOD_KEY);
    assert_eq!(
        fs::metadata(&key_file).unwrap().permissions().mode() & 0o777,
        0o600
    );

    let account = call(&nektar, "GET", "/runpod/account", None, &PAGE).await;
    assert!(!account.text().contains("RUNPOD_SECRET"), "no variables");
    let account = account.json();
    assert_eq!(account["problems"], json!([]));
    assert_eq!(account["balance"], 42.18);
    assert_eq!(account["template"]["image"], "ostris/aitoolkit:0.14.8");
    assert_eq!(account["template"]["volume_gb"], 20);
    // the Secure Cloud's NVIDIA cards only, the cheapest first
    let gpus: Vec<(&str, f64, &str)> = account["gpus"]
        .as_array()
        .unwrap()
        .iter()
        .map(|gpu| {
            (
                gpu["name"].as_str().unwrap(),
                gpu["price"].as_f64().unwrap(),
                gpu["stock"].as_str().unwrap(),
            )
        })
        .collect();
    assert_eq!(
        gpus,
        [
            ("RTX 5090", 1.39, "none"),
            ("RTX PRO 6000", 2.69, "low"),
            ("RTX PRO 6000 WK", 2.79, "high"),
        ]
    );

    // saved again without a key, it keeps the one there is; with null, it goes
    let again = json!({"template": RUNPOD_TEMPLATE});
    let status = call(&nektar, "POST", "/runpod/settings", Some(again), &CHANGE).await;
    assert_eq!(status.json()["has_key"], true);
    let without = json!({"key": null});
    let status = call(&nektar, "POST", "/runpod/settings", Some(without), &CHANGE).await;
    assert_eq!(status.json()["has_key"], false);
    assert!(!key_file.exists());
}

#[tokio::test]
async fn a_runpod_key_without_a_permission_still_gets_the_rest() {
    let (nektar, runpod) = nektar_with_runpod().await;
    let settings = json!({"template": RUNPOD_TEMPLATE, "key": RUNPOD_KEY});
    call(&nektar, "POST", "/runpod/settings", Some(settings), &CHANGE).await;
    runpod.refuse("/templates/");
    let account = call(&nektar, "GET", "/runpod/account", None, &PAGE).await;
    let account = account.json();
    assert_eq!(
        account["problems"],
        json!(["The API key lacks a permission RunPod wants for this: templates:read."])
    );
    assert_eq!(account["template"], Value::Null);
    assert_eq!(account["balance"], 42.18);

    // a wrong key is refused for each, and told once
    let settings = json!({"template": RUNPOD_TEMPLATE, "key": "rpa_wrong"});
    call(&nektar, "POST", "/runpod/settings", Some(settings), &CHANGE).await;
    let account = call(&nektar, "GET", "/runpod/account", None, &PAGE).await;
    assert_eq!(
        account.json()["problems"],
        json!(["RunPod refused the API key."])
    );
}

#[tokio::test]
async fn runpod_settings_that_make_no_sense_are_refused_and_nothing_is_saved() {
    let (nektar, _runpod) = nektar_with_runpod().await;
    for (bad, why) in [
        (json!({"template": "../pods"}), "not a template's id"),
        (json!({"cap_usd": 0}), "The cap"),
        (json!({"disk_gb": 10}), "The disk"),
        (json!({"idle_minutes": 100_000}), "The idle minutes"),
        (json!({"key": "two words"}), "one word"),
        (json!({"key": 5}), "one word"),
    ] {
        let reply = call(
            &nektar,
            "POST",
            "/runpod/settings",
            Some(bad.clone()),
            &CHANGE,
        )
        .await;
        assert_eq!(reply.status, 400, "{bad}");
        assert!(reply.text().contains(why), "{bad}: {}", reply.text());
    }
    assert!(!nektar.dir.path().join("config.toml").exists());
    assert!(!nektar.dir.path().join("runpod-api-key").exists());
}

/// The GPUs of an approval, as the page sends them, at the stand-in's prices.
fn approval() -> Value {
    json!({"cap_usd": 20, "gpus": [
        {"id": "NVIDIA RTX PRO 6000 Blackwell Server Edition", "price": 2.69},
        {"id": "NVIDIA RTX PRO 6000 Blackwell Workstation Edition", "price": 2.79},
    ]})
}

/// Nektar with RunPod set up, ready to rent.
async fn nektar_to_rent() -> (Nektar, FakeRunPod) {
    let (nektar, runpod) = nektar_with_runpod().await;
    let settings = json!({"template": RUNPOD_TEMPLATE, "key": RUNPOD_KEY});
    let saved = call(&nektar, "POST", "/runpod/settings", Some(settings), &CHANGE).await;
    assert_eq!(saved.status, 200);
    (nektar, runpod)
}

/// Has a pod given this many trainings at once.
async fn give_at_once(nektar: &Nektar, trainings: u32) {
    let settings = json!({"template": RUNPOD_TEMPLATE, "at_once": trainings});
    let saved = call(nektar, "POST", "/runpod/settings", Some(settings), &CHANGE).await;
    assert_eq!(saved.status, 200, "{}", saved.text());
}

async fn rent(nektar: &Nektar, approval: Value) -> Value {
    let reply = call(nektar, "POST", "/runpod/pods", Some(approval), &CHANGE).await;
    assert_eq!(reply.status, 200, "{}", reply.text());
    reply.json()
}

async fn end_rental(nektar: &Nektar, rental: &Value) {
    let path = format!("/runpod/pods/{}/end", rental["id"].as_str().unwrap());
    let reply = call(nektar, "POST", &path, Some(json!({})), &CHANGE).await;
    assert_eq!(reply.status, 200, "{}", reply.text());
}

/// The rental, once `done` says so of it.
async fn rental_when(nektar: &Nektar, what: &str, done: impl Fn(&Value) -> bool) -> Value {
    eventually(format!("the rental is {what}"), async || {
        let rental = call(nektar, "GET", "/runpod/pods", None, &PAGE).await;
        let rental = rental.json();
        found_if(done(&rental), rental)
    })
    .await
}

async fn when_ready(nektar: &Nektar) -> Value {
    rental_when(nektar, "ready", |r| state_of(r) == "ready").await
}

async fn when_over(nektar: &Nektar) -> Value {
    rental_when(nektar, "over", |r| r["open"] == false).await
}

/// The state of the rental's latest pod.
fn state_of(rental: &Value) -> &str {
    let pods = rental["pods"].as_array().map_or(&[][..], Vec::as_slice);
    pods.last()
        .and_then(|pod| pod["state"].as_str())
        .unwrap_or_default()
}

/// When RunPod stops the pod by itself, once that is another time than `first`.
async fn lease_moved(runpod: &FakeRunPod, first: &str) -> String {
    eventually("the pod's lease is moved", async || {
        let stop_at = runpod.pods()[0].stop_at.clone();
        found_if(stop_at != first, stop_at)
    })
    .await
}

/// Lets the watcher look a few times at the pod there is. A look asks RunPod for the pod, and at
/// most three times more, so that at least two have been made whole since this was called.
async fn a_few_looks(runpod: &FakeRunPod) {
    let asked = || {
        let requests = runpod.requests();
        let of_pods = requests.iter().filter(|r| r.contains(" /v2/pods"));
        of_pods.count()
    };
    let enough = asked() + 12;
    eventually("the watcher looks a few times", async || {
        found_if(asked() >= enough, format!("{} of {enough}", asked()))
    })
    .await;
}

/// Passes `time`, and lets a look under way end: one that began before it, and finds the pod as it
/// is made to be after, would keep that with the time before.
async fn pass_time_there(nektar: &Nektar, runpod: &FakeRunPod, time: Duration) {
    nektar.server.pass_time(time);
    a_few_looks(runpod).await;
}

/// Checks that RunPod is asked nothing where nothing is rented, which gives no sign.
async fn left_alone(runpod: &FakeRunPod) {
    let had = runpod.requests();
    let asked = async || runpod.requests() != had;
    never_within("RunPod is asked", Duration::from_millis(200), asked).await;
}

const MINUTE: Duration = Duration::from_mins(1);

#[tokio::test]
async fn a_pod_is_rented_when_approved_and_ends_when_told() {
    let (nektar, runpod) = nektar_to_rent().await;
    let none = call(&nektar, "GET", "/runpod/pods", None, &PAGE).await;
    assert_eq!(none.json(), Value::Null);
    left_alone(&runpod).await;
    assert_eq!(runpod.requests(), Vec::<String>::new(), "nothing to tend");

    rent(&nektar, approval()).await;
    let ready = when_ready(&nektar).await;
    assert_eq!(ready["open"], true);
    assert_eq!(ready["pods"][0]["price"], 2.69);
    assert_eq!(ready["pods"][0]["data_center"], "US-NC-1");
    let pods = runpod.pods();
    assert_eq!(pods.len(), 1);
    let made = &pods[0].request;
    assert_eq!(made["cloud"], "SECURE");
    assert_eq!(made["disk"], 80);
    assert_eq!(made["gpu"]["count"], 1);
    assert!(pods[0].name.starts_with("nektar-"));
    let password = made["env"]["AI_TOOLKIT_AUTH"].as_str().unwrap();
    assert!(password.len() >= 32);
    // for the user to open AI Toolkit's own page with
    let toolkit = &ready["pods"][0]["toolkit"];
    assert_eq!(toolkit["password"], password);
    let address = toolkit["address"].as_str().unwrap();
    assert!(address.ends_with(&format!("/proxy/{}", pods[0].id)));

    // one at a time
    let again = call(&nektar, "POST", "/runpod/pods", Some(approval()), &CHANGE).await;
    assert_eq!(again.status, 409);

    end_rental(&nektar, &ready).await;
    let over = when_over(&nektar).await;
    assert_eq!(over["why"], "You ended it.");
    assert_eq!(state_of(&over), "gone");
    assert_eq!(over["pods"][0]["toolkit"], Value::Null);
    assert!(runpod.pods().is_empty());
    // and then RunPod is left alone
    comes_to_rest(
        "what RunPod is asked",
        Duration::from_millis(200),
        async || runpod.requests().len(),
    )
    .await;
}

#[tokio::test]
async fn an_approval_that_makes_no_sense_rents_nothing() {
    let (nektar, _runpod) = nektar_with_runpod().await;
    let reply = call(&nektar, "POST", "/runpod/pods", Some(approval()), &CHANGE).await;
    assert_eq!(reply.status, 409, "no key yet: {}", reply.text());

    let (nektar, runpod) = nektar_to_rent().await;
    for (field, bad) in [
        ("gpus", json!([])),
        ("gpus", json!([{"id": "a", "price": 0}])),
        ("cap_usd", json!(0)),
        ("cap_usd", json!(5000)),
    ] {
        let mut approval = approval();
        approval[field] = bad;
        let reply = call(&nektar, "POST", "/runpod/pods", Some(approval), &CHANGE).await;
        assert_eq!(reply.status, 400, "{field}: {}", reply.text());
    }
    left_alone(&runpod).await;
    assert_eq!(runpod.requests(), Vec::<String>::new());
}

#[tokio::test]
async fn a_pod_whose_answer_was_lost_is_found_by_its_name_and_not_made_twice() {
    let (nektar, runpod) = nektar_to_rent().await;
    runpod.creates([Create::MadeButLost]);
    rent(&nektar, approval()).await;
    when_ready(&nektar).await;
    assert_eq!(runpod.pods().len(), 1);
    let creates = |requests: Vec<String>| requests.iter().filter(|r| *r == "POST /v2/pods").count();
    assert_eq!(creates(runpod.requests()), 1);
}

#[tokio::test]
async fn a_pod_that_was_never_made_is_looked_for_a_while_and_then_asked_for_again() {
    let (nektar, runpod) = nektar_to_rent().await;
    runpod.creates([Create::Lost]);
    rent(&nektar, approval()).await;
    a_few_looks(&runpod).await;
    assert!(runpod.pods().is_empty(), "it may still come");
    nektar.server.pass_time(3 * MINUTE);
    let ready = when_ready(&nektar).await;
    assert_eq!(ready["pods"].as_array().unwrap().len(), 2);
    assert_eq!(runpod.pods().len(), 1);
}

#[tokio::test]
async fn a_server_cut_off_while_making_a_pod_goes_on_with_it() {
    let (nektar, runpod) = nektar_to_rent().await;
    runpod.creates([Create::MadeAndSilent]);
    rent(&nektar, approval()).await;
    rental_when(&nektar, "asked for", |r| state_of(r) == "creating").await;
    eventually("a pod is made", async || !runpod.pods().is_empty()).await;
    let nektar = nektar.restart().await;
    let ready = when_ready(&nektar).await;
    assert_eq!(runpod.pods().len(), 1);

    // cut off again with the pod told to end, which RunPod wouldn't do yet
    runpod.undying(true);
    end_rental(&nektar, &ready).await;
    let ending = rental_when(&nektar, "in trouble", |r| r["trouble"].is_string()).await;
    assert_eq!(state_of(&ending), "ending");
    let name = runpod.pods()[0].name.clone();
    assert!(ending["trouble"].as_str().unwrap().contains(&name));
    let nektar = nektar.restart().await;
    a_few_looks(&runpod).await;
    assert_eq!(runpod.pods().len(), 1);
    runpod.undying(false);
    when_over(&nektar).await;
    assert!(runpod.pods().is_empty());
}

#[tokio::test]
async fn slow_pods_are_thrown_away_and_three_are_tried_under_one_approval() {
    let (nektar, runpod) = nektar_to_rent().await;
    runpod.toolkit(FakeToolkit::Down);
    rent(&nektar, approval()).await;
    for tried in 1..=3 {
        rental_when(&nektar, "starting", |r| {
            state_of(r) == "starting" && r["pods"].as_array().unwrap().len() == tried
        })
        .await;
        let pods = runpod.pods();
        assert_eq!(pods.len(), 1, "one at a time");
        // elsewhere than where the first was slow, while there is somewhere else
        let center = if tried == 2 { "EU-RO-1" } else { "US-NC-1" };
        assert_eq!(pods[0].data_center, center);
        a_few_looks(&runpod).await;
        assert_eq!(runpod.pods()[0].id, pods[0].id, "it has its five minutes");
        nektar.server.pass_time(5 * MINUTE);
    }
    let over = when_over(&nektar).await;
    assert_eq!(over["why"], "3 pods were tried, and none got ready.");
    assert_eq!(over["pods"][2]["why"], "AI Toolkit wasn't up in time.");
    assert!(runpod.pods().is_empty());
}

#[tokio::test]
async fn a_pod_for_a_base_model_is_ready_once_the_model_is_there() {
    let (nektar, runpod) = nektar_to_rent().await;
    runpod.downloaded(12_000_000_000, false);
    train(&nektar, &["mira"]).await;
    rent(&nektar, approval()).await;
    let seen = rental_when(&nektar, "downloading", |r| {
        r["pods"][0]["download"]["done_bytes"] == 12_000_000_000_u64
    })
    .await;
    assert_eq!(state_of(&seen), "starting");
    runpod.downloaded(26_300_000_000, true);
    when_ready(&nektar).await;
}

#[tokio::test]
async fn gpus_are_tried_in_order_and_never_above_the_price_approved() {
    let (nektar, runpod) = nektar_to_rent().await;
    runpod.creates([Create::Refused(400, "no capacity")]);
    let rental = rent(&nektar, approval()).await;
    let ready = when_ready(&nektar).await;
    assert_eq!(ready["pods"].as_array().unwrap().len(), 1);
    assert_eq!(ready["pods"][0]["price"], 2.79);
    end_rental(&nektar, &rental).await;
    when_over(&nektar).await;

    // no money: the next GPU isn't asked for
    runpod.creates([Create::Refused(402, "insufficient balance")]);
    rent(&nektar, approval()).await;
    let over = when_over(&nektar).await;
    assert_eq!(over["why"], "The RunPod account hasn't enough money.");
    assert_eq!(over["pods"], json!([]));

    // dearer than when it was approved
    runpod.set_price(3.5);
    let mut one = approval();
    one["gpus"].as_array_mut().unwrap().truncate(1);
    rent(&nektar, one).await;
    let over = when_over(&nektar).await;
    let why = "RunPod's price has gone up since you approved it.";
    assert_eq!(over["why"], why);
    assert!(runpod.pods().is_empty());

    // and none free: it waits, says so, and doesn't wait for ever
    let mut busy = approval();
    busy["gpus"] = json!([{"id": "NVIDIA GeForce RTX 5090", "price": 1.39}]);
    rent(&nektar, busy).await;
    let waiting = rental_when(&nektar, "waiting", |r| r["trouble"].is_string()).await;
    assert_eq!(waiting["open"], true);
    nektar.server.pass_time(10 * MINUTE);
    let over = when_over(&nektar).await;
    assert!(over["why"].as_str().unwrap().starts_with("No pod could"));
}

#[tokio::test]
async fn an_idle_pod_ends_after_the_minutes_in_settings() {
    let (nektar, runpod) = nektar_to_rent().await;
    rent(&nektar, approval()).await;
    when_ready(&nektar).await;
    a_few_looks(&runpod).await;
    nektar.server.pass_time(9 * MINUTE);
    a_few_looks(&runpod).await;
    assert_eq!(runpod.pods().len(), 1);
    nektar.server.pass_time(MINUTE);
    let over = when_over(&nektar).await;
    assert_eq!(over["why"], "It had nothing to train.");
    assert!(runpod.pods().is_empty());
}

#[tokio::test]
async fn a_pod_is_leased_a_while_at_a_time_and_ends_at_its_cap() {
    let (nektar, runpod) = nektar_with_runpod().await;
    // no pod is idle for so long here
    let settings = json!({"template": RUNPOD_TEMPLATE, "key": RUNPOD_KEY, "idle_minutes": 240});
    call(&nektar, "POST", "/runpod/settings", Some(settings), &CHANGE).await;
    let mut approval = approval();
    approval["cap_usd"] = json!(10); // 3 hours 43 minutes of it
    rent(&nektar, approval).await;
    when_ready(&nektar).await;
    let first = runpod.pods()[0].stop_at.clone();
    nektar.server.pass_time(10 * MINUTE);
    a_few_looks(&runpod).await;
    assert_eq!(runpod.pods()[0].stop_at, first, "not for a few minutes");
    nektar.server.pass_time(55 * MINUTE);
    let moved = lease_moved(&runpod, &first).await;
    // to the end of the cap, which is sooner than three hours on
    assert!(moved > first);
    nektar.server.pass_time(90 * MINUTE);
    a_few_looks(&runpod).await;
    assert_eq!(runpod.pods()[0].stop_at, moved, "never past the cap");
    nektar.server.pass_time(65 * MINUTE);
    let over = when_over(&nektar).await;
    assert_eq!(over["why"], "It reached its cap of $10.");
    let spent = over["spent"].as_f64().unwrap();
    assert!(spent > 9.0 && spent <= 10.0, "{spent}");
    assert!(runpod.pods().is_empty());
}

#[tokio::test]
async fn a_pod_runpod_ended_or_lets_anyone_into_is_not_kept() {
    let (nektar, runpod) = nektar_to_rent().await;
    rent(&nektar, approval()).await;
    when_ready(&nektar).await;
    runpod.lose_pods();
    let over = when_over(&nektar).await;
    assert_eq!(over["why"], "RunPod ended the pod.");
    assert_eq!(over["pods"].as_array().unwrap().len(), 1, "no other");

    // stopped at the end of its lease, as while Nektar was off: its disk still costs
    rent(&nektar, approval()).await;
    when_ready(&nektar).await;
    runpod.set_status("EXITED");
    let over = when_over(&nektar).await;
    assert_eq!(over["why"], "RunPod stopped the pod.");
    assert!(runpod.pods().is_empty());

    runpod.toolkit(FakeToolkit::Open);
    rent(&nektar, approval()).await;
    let over = when_over(&nektar).await;
    let why = over["why"].as_str().unwrap();
    assert!(why.contains("without the password"), "{why}");
    assert!(runpod.pods().is_empty());
}

#[tokio::test]
async fn pods_nektar_did_not_make_are_shown_and_left_alone() {
    let (nektar, runpod) = nektar_to_rent().await;
    runpod.add_pod("nektar-from-elsewhere");
    runpod.add_pod("the user's own");
    let account = call(&nektar, "GET", "/runpod/account", None, &PAGE).await;
    assert_eq!(account.json()["strays"], json!(["nektar-from-elsewhere"]));
    let rental = rent(&nektar, approval()).await;
    when_ready(&nektar).await;
    end_rental(&nektar, &rental).await;
    when_over(&nektar).await;
    let left: Vec<String> = runpod.pods().into_iter().map(|pod| pod.name).collect();
    assert_eq!(left, ["nektar-from-elsewhere", "the user's own"]);
}

#[tokio::test]
async fn the_key_that_can_end_a_pod_is_kept_while_there_is_one() {
    let (nektar, runpod) = nektar_to_rent().await;
    let rental = rent(&nektar, approval()).await;
    when_ready(&nektar).await;
    let change = async |key: Value| {
        let settings = json!({"template": RUNPOD_TEMPLATE, "key": key});
        let path = "/runpod/settings";
        call(&nektar, "POST", path, Some(settings), &CHANGE)
            .await
            .status
    };
    assert_eq!(change(Value::Null).await, 409);
    assert_eq!(change(json!("rpa_wrong")).await, 409);
    assert_eq!(change(json!(RUNPOD_KEY)).await, 200);
    end_rental(&nektar, &rental).await;
    when_over(&nektar).await;
    assert!(runpod.pods().is_empty());
    assert_eq!(change(Value::Null).await, 200);
}

/// A zip as the user's skill makes it, of a training named `name`, with `files` besides.
fn training_zip(name: &str, files: &[(&str, &[u8])]) -> Vec<u8> {
    const JPEG: &[u8] = b"\xFF\xD8\xFF\xE0 a picture";
    let mut config = include_str!("ostris_config.yml")
        .replace("<run_name>", name)
        .replace("<trigger>", "mira");
    for n in 1..=4 {
        config = config.replace(&format!("<prompt_{n}>"), "a portrait of mira");
    }
    let mut all: Vec<(&str, &[u8])> = vec![
        ("ostris_config.yml", config.as_bytes()),
        ("excluded/blurred.jpg", JPEG),
        ("images/mira-01.jpg", JPEG),
        ("images/mira-01.txt", b"mira at sea"),
        ("images/mira-02.jpg", JPEG),
        ("images/mira-02.txt", b"mira in a red coat"),
    ];
    all.extend(files);
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("set.zip");
    let mut listed = Vec::new();
    for (name, bytes) in all {
        let file = dir.path().join(name);
        fs::create_dir_all(file.parent().unwrap()).unwrap();
        fs::write(file, bytes).unwrap();
        listed.push(name.to_owned());
    }
    // as Python makes it, which is what the skill's code does: deflated
    let script = "import sys, zipfile\n\
                  with zipfile.ZipFile(sys.argv[1], 'w', zipfile.ZIP_DEFLATED) as z:\n    \
                  for name in sys.argv[2:]: z.write(name)";
    let made = std::process::Command::new("python3")
        .args(["-I", "-c", script])
        .arg(&path)
        .args(&listed)
        .current_dir(dir.path())
        .status()
        .unwrap();
    assert!(made.success());
    fs::read(path).unwrap()
}

async fn ask_to_train(nektar: &Nektar, asked: Value) -> Reply {
    call(nektar, "POST", "/trainings", Some(asked), &CHANGE).await
}

/// Puts a training of each name in the queue.
async fn train(nektar: &Nektar, names: &[&str]) {
    let mut asked = Vec::new();
    for name in names {
        let zip = upload_file(nektar, "application/zip", &training_zip(name, &[])).await;
        asked.push(json!({"file": zip}));
    }
    let asked = json!({"trainings": asked, "overrides": {"train.steps": 1000}});
    let reply = ask_to_train(nektar, asked).await;
    assert_eq!(reply.status, 200, "{}", reply.text());
}

/// The training `name`, once `done` says so of it.
async fn training_when(
    nektar: &Nektar,
    name: &str,
    what: &str,
    done: impl Fn(&Value) -> bool,
) -> Value {
    eventually(format!("{name} is {what}"), async || {
        let all = call(nektar, "GET", "/trainings", None, &PAGE).await.json();
        let all = all.as_array().unwrap();
        let training = all.iter().find(|t| t["name"] == name).unwrap().clone();
        found_if(done(&training), training)
    })
    .await
}

async fn training_is(nektar: &Nektar, name: &str, state: &str) -> Value {
    training_when(nektar, name, state, |t| t["state"] == state).await
}

async fn stop_training(nektar: &Nektar, training: &Value) {
    let path = format!("/trainings/{}/stop", training["id"].as_str().unwrap());
    let reply = call(nektar, "POST", &path, Some(json!({})), &CHANGE).await;
    assert_eq!(reply.status, 200, "{}", reply.text());
}

#[tokio::test]
async fn trainings_wait_for_a_pod_and_are_trained_one_after_another() {
    let (nektar, runpod) = nektar_to_rent().await;
    runpod.downloaded(26_300_000_000, true);
    give_at_once(&nektar, 2).await;
    train(&nektar, &["mira", "nova", "orla"]).await;
    left_alone(&runpod).await;
    assert_eq!(runpod.requests(), Vec::<String>::new(), "they rent nothing");
    let waiting = training_is(&nektar, "mira", "waiting").await;
    assert_eq!(waiting["pictures"], 2);
    assert_eq!(waiting["excluded"], 1);
    assert_eq!(waiting["steps"], 1000);

    rent(&nektar, approval()).await;
    training_is(&nektar, "mira", "training").await;
    training_is(&nektar, "nova", "queued").await;
    training_is(&nektar, "orla", "waiting").await;
    let pod = runpod.pods().remove(0);
    assert_eq!(pod.training_folder, "/workspace/output");
    assert_eq!(pod.jobs.len(), 2, "one more than the one that runs");
    let sent = ["mira-01.jpg", "mira-01.txt", "mira-02.jpg", "mira-02.txt"];
    let mut there = pod.datasets["mira"].clone();
    there.sort();
    assert_eq!(there, sent, "and nothing of excluded/");
    let config = &pod.jobs[0].config["config"];
    assert_eq!(config["name"], "mira");
    let process = &config["process"][0];
    assert_eq!(process["train"]["steps"], 1000);
    let folder = &process["datasets"][0]["folder_path"];
    assert_eq!(folder, "/app/ai-toolkit/datasets/mira");

    runpod.set_job("mira", |job| {
        job.step = 430;
        job.info = "Training".to_owned();
    });
    let seen = training_when(&nektar, "mira", "at 430", |t| t["step"] == 430).await;
    assert_eq!(seen["info"], "Training");
    runpod.set_job("mira", |job| job.status = "completed".to_owned());
    let done = training_is(&nektar, "mira", "done").await;
    assert_eq!(done["step"], 1000);
    training_is(&nektar, "nova", "training").await;
    training_is(&nektar, "orla", "queued").await;

    // the rest by themselves, and one more of a name there is already: sent when Settings lets a
    // pod have more
    train(&nektar, &["Mira"]).await;
    a_few_looks(&runpod).await;
    training_is(&nektar, "Mira_2", "waiting").await;
    give_at_once(&nektar, 3).await;
    // through a restart, as with a newer Nektar: the pod and what it trains are taken up again
    let had = runpod.pods().remove(0);
    let nektar = nektar.restart().await;
    training_is(&nektar, "Mira_2", "queued").await;
    training_is(&nektar, "nova", "training").await;
    training_is(&nektar, "orla", "queued").await;
    // (what mira made is fetched before it goes from the pod)
    let on_pod = |name: &str| runpod.pods()[0].jobs.iter().any(|job| job.name == name);
    eventually("mira has gone from the pod", async || !on_pod("mira")).await;
    let pods = runpod.pods();
    assert_eq!((pods.len(), &pods[0].id), (1, &had.id));
    let jobs: Vec<&str> = pods[0].jobs.iter().map(|job| job.name.as_str()).collect();
    assert_eq!(jobs, ["nova", "orla", "Mira_2"], "each once, in its turn");
    runpod.train(true);
    training_is(&nektar, "Mira_2", "done").await;
    training_is(&nektar, "orla", "done").await;
    // and the pod isn't kept for nothing
    when_ready(&nektar).await;
    a_few_looks(&runpod).await;
    nektar.server.pass_time(10 * MINUTE);
    assert_eq!(when_over(&nektar).await["why"], "It had nothing to train.");
}

#[tokio::test]
async fn trainings_with_anything_wrong_are_all_refused_with_what_it_is() {
    let (nektar, runpod) = nektar_to_rent().await;
    let good = upload_file(&nektar, "application/zip", &training_zip("mira", &[])).await;
    let bare = training_zip("nova", &[("images/nova-03.png", b"\x89PNG\r\n\x1a\n..")]);
    let bare = upload_file(&nektar, "application/zip", &bare).await;
    let asked = json!({"trainings": [
        {"file": good, "name": "mira", "overrides": {"train.stesp": 10}},
        {"file": bare},
        {"file": "0".repeat(64)},
    ]});
    let reply = ask_to_train(&nektar, asked).await;
    assert_eq!(reply.status, 400);
    let problems = reply.json()["problems"].clone();
    let problems: Vec<&str> = problems
        .as_array()
        .unwrap()
        .iter()
        .map(|p| p.as_str().unwrap())
        .collect();
    assert_eq!(problems.len(), 3, "{problems:?}");
    assert!(problems[0].starts_with("mira: ") && problems[0].contains("Did you mean train.steps"));
    assert_eq!(problems[1], "Training 2: No caption for nova-03.png.");
    assert_eq!(problems[2], "Training 3: Attachment not found.");

    let none = ask_to_train(&nektar, json!({"trainings": []})).await;
    assert_eq!(none.status, 400);
    let text = upload_file(&nektar, "text/plain", b"not a zip").await;
    let reply = ask_to_train(&nektar, json!({"trainings": [{"file": text}]})).await;
    assert_eq!(reply.json()["error"], "The zip isn't a zip file.");
    let all = call(&nektar, "GET", "/trainings", None, &PAGE).await;
    assert_eq!(all.json(), json!([]));
    assert!(!nektar.dir.path().join("data/trainings").exists());
    assert_eq!(runpod.requests(), Vec::<String>::new());
}

#[tokio::test]
async fn a_training_is_sent_once_however_unsteady_the_pod_or_nektar() {
    let (nektar, runpod) = nektar_to_rent().await;
    runpod.downloaded(26_300_000_000, true);
    train(&nektar, &["mira"]).await;
    // as AI Toolkit does at first; the two that see whether it is up come before
    runpod.toolkit_answers([200, 404, 401, 404, 500]);
    rent(&nektar, approval()).await;
    training_is(&nektar, "mira", "training").await;
    let nektar = nektar.restart().await;
    runpod.set_job("mira", |job| job.step = 10);
    training_when(&nektar, "mira", "at 10", |t| t["step"] == 10).await;
    assert_eq!(runpod.pods()[0].jobs.len(), 1);
    // refused for good, it doesn't keep the pod
    end_rental(&nektar, &when_ready(&nektar).await).await;
    when_over(&nektar).await;
    training_is(&nektar, "mira", "waiting").await;
}

#[tokio::test]
async fn a_failed_training_says_why_and_a_pod_where_all_failed_ends() {
    let (nektar, runpod) = nektar_to_rent().await;
    train(&nektar, &["mira", "nova"]).await;
    rent(&nektar, approval()).await;
    training_is(&nektar, "mira", "training").await;
    runpod.set_job("mira", |job| {
        job.status = "error".to_owned();
        job.info = "Job failed".to_owned();
        job.log = "huggingface_hub.errors.GatedRepoError: 403".to_owned();
    });
    let failed = training_is(&nektar, "mira", "failed").await;
    let why = failed["why"].as_str().unwrap();
    assert!(
        why.contains("krea/Krea-2-Raw. Accept the model's terms"),
        "{why}"
    );
    training_is(&nektar, "nova", "training").await;
    runpod.set_job("nova", |job| {
        job.status = "error".to_owned();
        job.info = "No such optimizer".to_owned();
    });
    let failed = training_is(&nektar, "nova", "failed").await;
    assert_eq!(failed["why"], "No such optimizer");
    // though the base model never came: that isn't the pod's slowness
    let over = when_over(&nektar).await;
    assert_eq!(over["why"], "Every training on it failed.");
    assert_eq!(over["pods"].as_array().unwrap().len(), 1);
}

#[tokio::test]
async fn a_training_is_stopped_wherever_it_is() {
    let (nektar, runpod) = nektar_to_rent().await;
    runpod.downloaded(26_300_000_000, true);
    give_at_once(&nektar, 2).await;
    train(&nektar, &["mira", "nova", "orla"]).await;
    rent(&nektar, approval()).await;
    let running = training_is(&nektar, "mira", "training").await;
    let queued = training_is(&nektar, "nova", "queued").await;
    let waiting = training_is(&nektar, "orla", "waiting").await;
    stop_training(&nektar, &waiting).await;
    training_is(&nektar, "orla", "stopped").await;
    // one that is queued on the pod is taken away, as it would still get its turn
    stop_training(&nektar, &queued).await;
    training_is(&nektar, "nova", "stopped").await;
    let names = |runpod: &FakeRunPod| -> Vec<String> {
        let jobs = &runpod.pods()[0].jobs;
        jobs.iter().map(|job| job.name.clone()).collect()
    };
    assert_eq!(names(&runpod), ["mira"]);
    stop_training(&nektar, &running).await;
    let stopped = training_is(&nektar, "mira", "stopped").await;
    assert_eq!(stopped["why"], "You stopped it.");
    all_here(&nektar, "mira").await;
    assert_eq!(names(&runpod), Vec::<String>::new());
    let reply = call(
        &nektar,
        "POST",
        "/trainings/x/stop",
        Some(json!({})),
        &CHANGE,
    )
    .await;
    assert_eq!(reply.status, 404);
    // the sets of those over go when the server starts, and only theirs
    train(&nektar, &["pia"]).await;
    let nektar = nektar.restart().await;
    let sets = nektar.dir.path().join("data/trainings");
    assert_eq!(fs::read_dir(sets).unwrap().count(), 1);
    training_is(&nektar, "pia", "training").await;
}

#[tokio::test]
async fn what_a_lost_pod_had_yet_to_train_goes_to_the_next() {
    let (nektar, runpod) = nektar_to_rent().await;
    runpod.downloaded(26_300_000_000, true);
    train(&nektar, &["mira", "nova", "orla"]).await;
    rent(&nektar, approval()).await;
    training_is(&nektar, "mira", "training").await;
    runpod.set_job("mira", |job| job.status = "completed".to_owned());
    training_is(&nektar, "nova", "training").await;
    let orla = training_is(&nektar, "orla", "queued").await;
    stop_training(&nektar, &orla).await;
    runpod.lose_pods();
    when_over(&nektar).await;
    training_is(&nektar, "mira", "done").await;
    training_is(&nektar, "orla", "stopped").await;
    let back = training_is(&nektar, "nova", "waiting").await;
    assert_eq!(back["step"], 0);
    rent(&nektar, approval()).await;
    training_is(&nektar, "nova", "training").await;
}

#[tokio::test]
async fn a_pod_that_trains_is_kept_until_nothing_comes_of_it() {
    let (nektar, runpod) = nektar_to_rent().await;
    runpod.downloaded(26_300_000_000, true);
    train(&nektar, &["mira", "nova"]).await;
    rent(&nektar, approval()).await;
    when_ready(&nektar).await;
    training_is(&nektar, "mira", "training").await;
    let first = runpod.pods()[0].stop_at.clone();
    for step in [100, 200, 300] {
        pass_time_there(&nektar, &runpod, 20 * MINUTE).await;
        runpod.set_job("mira", |job| job.step = step);
        training_when(&nektar, "mira", "further", |t| t["step"] == step).await;
    }
    // 12 s a step: 700 and nova's 1000 take 5.7 hours, and two more; the cap comes before
    a_few_looks(&runpod).await;
    assert_eq!(runpod.pods().len(), 1, "it isn't idle");
    let stop_at = runpod.pods()[0].stop_at.clone();
    // the ISO times of one day or the next, in minutes
    let minutes = |at: &str| {
        let part = |from: usize| at[from..from + 2].parse::<i64>().unwrap();
        part(11) * 60 + part(14)
    };
    let further = (minutes(&stop_at) - minutes(&first)).rem_euclid(24 * 60);
    // 7 hours 26 minutes for $20, of which three were leased
    assert!((260..=270).contains(&further), "{further} minutes");

    nektar.server.pass_time(30 * MINUTE);
    let failed = training_is(&nektar, "mira", "failed").await;
    assert_eq!(failed["why"], "Nothing came of it for 30 minutes.");
    // the one after it wasn't to blame
    training_is(&nektar, "nova", "training").await;
}

// ------------------------------------------------------------------ what the trainings made

/// The training, once all it made is here.
async fn all_here(nektar: &Nektar, name: &str) -> Value {
    training_when(nektar, name, "all here", |t| {
        t["ended"].is_i64() && t["coming"] == false
    })
    .await
}

/// The files of a training that are here.
async fn files_of(nektar: &Nektar, training: &Value) -> Vec<Value> {
    let path = format!("/trainings/{}/files", training["id"].as_str().unwrap());
    let reply = call(nektar, "GET", &path, None, &PAGE).await;
    assert_eq!(reply.status, 200, "{}", reply.text());
    reply.json()["files"].as_array().unwrap().clone()
}

/// The steps of the checkpoints among `files`.
fn lora_steps(files: &[Value]) -> Vec<u64> {
    let loras = files.iter().filter(|file| file["kind"] == "lora");
    loras.map(|file| file["step"].as_u64().unwrap()).collect()
}

fn file_path(training: &Value, file: &Value) -> String {
    let (id, name) = (&training["id"], &file["name"]);
    let (id, name) = (id.as_str().unwrap(), name.as_str().unwrap());
    format!("/trainings/{id}/files/{}/{name}", file["run"])
}

/// A pod that trains mira, at `step`.
async fn training_at(nektar: &Nektar, runpod: &FakeRunPod, step: u64) {
    runpod.downloaded(26_300_000_000, true);
    train(nektar, &["mira"]).await;
    rent(nektar, approval()).await;
    when_ready(nektar).await;
    training_is(nektar, "mira", "training").await;
    runpod.set_job("mira", |job| job.step = step);
    training_when(nektar, "mira", "further", |t| t["step"] == step).await;
}

#[tokio::test]
async fn what_a_training_makes_is_fetched_as_it_goes_and_chosen_from() {
    let (nektar, runpod) = nektar_to_rent().await;
    // more than is asked for at once
    runpod.checkpoint_size(20_000_000);
    training_at(&nektar, &runpod, 300).await;
    let mira = training_when(&nektar, "mira", "fetched", |t| {
        t["loras"] == 1 && t["samples"] == 8
    })
    .await;
    assert_eq!(lora_steps(&files_of(&nektar, &mira).await), [250]);
    // one that is on its way there isn't taken for whole
    runpod.set_job("mira", |job| job.step = 500);
    a_few_looks(&runpod).await;
    assert_eq!(lora_steps(&files_of(&nektar, &mira).await), [250]);
    runpod.set_job("mira", |job| job.status = "completed".to_owned());
    let mira = all_here(&nektar, "mira").await;
    let files = files_of(&nektar, &mira).await;
    assert_eq!(lora_steps(&files), [250, 500, 750, 1000]);
    assert_eq!(
        mira["samples"], 20,
        "of four prompts, one before the training"
    );
    assert!(files.iter().all(|file| file["kind"] != "optimizer"));
    // the pod's small disk is free for the next
    let pod = runpod.pods().remove(0);
    assert!(pod.files.is_empty() && pod.jobs.is_empty() && pod.datasets.is_empty());

    // the LoRA is as it was there, and only for the page
    let last = files.iter().find(|file| file["name"] == "mira.safetensors");
    let path = file_path(&mira, last.unwrap());
    let link = [("Sec-Fetch-Site", "same-origin")];
    let saved = call(&nektar, "GET", &format!("{path}?save=true"), None, &link).await;
    assert_eq!(saved.status, 200, "{}", saved.text());
    assert_eq!(saved.body.len(), 20_000_000);
    assert!(saved.body.ends_with(&[232, 232, 232]), "step 1000's bytes");
    let attached = saved.header("Content-Disposition").unwrap();
    assert!(attached.contains("mira.safetensors"), "{attached}");
    let elsewhere = [("Sec-Fetch-Site", "cross-site")];
    let refused = call(&nektar, "GET", &path, None, &elsewhere).await;
    assert_eq!(refused.status, 403);
    let sample = files.iter().find(|file| file["kind"] == "sample").unwrap();
    let shown = call(&nektar, "GET", &file_path(&mira, sample), None, &link).await;
    assert_eq!(shown.header("Content-Type"), Some("image/jpeg"));

    // those not kept go, and stay gone
    let others: Vec<&Value> = files.iter().filter(|file| file["step"] != 750).collect();
    let path = format!("/trainings/{}/files/delete", mira["id"].as_str().unwrap());
    let unknown = json!({"files": [others[0], {"run": 1, "name": "../set.zip"}]});
    let refused = call(&nektar, "POST", &path, Some(unknown), &CHANGE).await;
    assert_eq!(refused.status, 404);
    assert_eq!(files_of(&nektar, &mira).await.len(), 24, "all or none");
    let deleted = call(
        &nektar,
        "POST",
        &path,
        Some(json!({"files": others})),
        &CHANGE,
    )
    .await;
    assert_eq!(deleted.status, 200, "{}", deleted.text());
    assert_eq!(deleted.json()[0]["loras"], 1);
    let nektar = nektar.restart().await;
    a_few_looks(&runpod).await;
    let kept = files_of(&nektar, &mira).await;
    assert_eq!((lora_steps(&kept), kept.len()), (vec![750], 5));
    let folder = nektar.dir.path().join("data/trainings");
    let folder = folder.join(mira["id"].as_str().unwrap());
    assert!(!folder.join("set.zip").exists());
    assert_eq!(fs::read_dir(folder.join("run-1")).unwrap().count(), 5);
}

#[tokio::test]
async fn a_checkpoint_cut_short_is_left_and_the_optimizer_is_kept_when_asked_for() {
    let (nektar, runpod) = nektar_to_rent().await;
    runpod.downloaded(26_300_000_000, true);
    let zip = upload_file(&nektar, "application/zip", &training_zip("mira", &[])).await;
    let asked = json!({"trainings": [{"file": zip, "keep_optimizer": true}]});
    assert_eq!(ask_to_train(&nektar, asked).await.status, 200);
    rent(&nektar, approval()).await;
    training_is(&nektar, "mira", "training").await;
    runpod.set_job("mira", |job| job.step = 500);
    training_when(&nektar, "mira", "at 500", |t| t["loras"] == 1).await;
    // it was stopped as it wrote that
    runpod.set_file("mira_000000500.safetensors", |bytes| bytes.truncate(30_000));
    runpod.set_job("mira", |job| job.status = "stopped".to_owned());
    training_is(&nektar, "mira", "stopped").await;
    a_few_looks(&runpod).await;
    let mira = training_is(&nektar, "mira", "stopped").await;
    assert_eq!(mira["coming"], true, "it may still be whole");
    nektar.server.pass_time(2 * MINUTE);
    let mira = all_here(&nektar, "mira").await;
    assert_eq!(lora_steps(&files_of(&nektar, &mira).await), [250]);

    let asked = json!({"trainings": [{"file": zip, "name": "nova", "keep_optimizer": true}]});
    assert_eq!(ask_to_train(&nektar, asked).await.status, 200);
    training_is(&nektar, "nova", "training").await;
    runpod.set_job("nova", |job| job.status = "completed".to_owned());
    let nova = all_here(&nektar, "nova").await;
    let files = files_of(&nektar, &nova).await;
    assert!(files.iter().any(|file| file["kind"] == "optimizer"));
}

#[tokio::test]
async fn a_pod_that_ends_gives_what_was_trained_first() {
    let (nektar, runpod) = nektar_to_rent().await;
    training_at(&nektar, &runpod, 300).await;
    // near its cap, how far it is is saved too: $20 are 7 hours 26 minutes
    nektar.server.pass_time(7 * 60 * MINUTE + 22 * MINUTE);
    let over = when_over(&nektar).await;
    assert!(over["why"].as_str().unwrap().contains("$20"), "{over}");
    assert!(runpod.pods().is_empty());
    let mira = training_is(&nektar, "mira", "waiting").await;
    let files = files_of(&nektar, &mira).await;
    assert_eq!(lora_steps(&files), [250, 300]);

    // it begins anew, beside what it made before
    rent(&nektar, approval()).await;
    training_is(&nektar, "mira", "training").await;
    runpod.set_job("mira", |job| job.step = 260);
    let mira = training_when(&nektar, "mira", "fetched", |t| t["loras"] == 3).await;
    let files = files_of(&nektar, &mira).await;
    let runs: Vec<&Value> = files.iter().map(|file| &file["run"]).collect();
    assert!(runs.contains(&&json!(1)) && runs.contains(&&json!(2)));
}

#[tokio::test]
async fn a_pod_runpod_stopped_is_started_again_for_what_is_on_it() {
    let (nektar, runpod) = nektar_to_rent().await;
    training_at(&nektar, &runpod, 300).await;
    training_when(&nektar, "mira", "fetched", |t| t["loras"] == 1).await;
    // it was done, and stopped, before Nektar looked again
    runpod.toolkit(FakeToolkit::Down);
    runpod.set_job("mira", |job| job.status = "completed".to_owned());
    runpod.set_status("EXITED");
    runpod.toolkit(FakeToolkit::Up);
    let done = training_is(&nektar, "mira", "done").await;
    assert_eq!(runpod.pods()[0].starts, 1);
    let steps = eventually("four LoRAs are fetched", async || {
        let steps = lora_steps(&files_of(&nektar, &done).await);
        let all = steps.len() == 4;
        all.then_some(steps.clone()).ok_or(format!("{steps:?}"))
    })
    .await;
    assert_eq!(steps, [250, 500, 750, 1000]);
    // AI Toolkit may be unsteady at first: the pod isn't ended on its first word
    a_few_looks(&runpod).await;
    assert_eq!(runpod.pods().len(), 1);
    nektar.server.pass_time(2 * MINUTE);
    let over = when_over(&nektar).await;
    assert_eq!(over["why"], "RunPod stopped the pod.");
    assert!(runpod.pods().is_empty());
    let done = training_is(&nektar, "mira", "done").await;
    assert_eq!(
        (&done["coming"], &done["lost"]),
        (&json!(false), &json!(false))
    );
}

#[tokio::test]
async fn files_that_can_t_be_had_are_the_user_s_to_give_up() {
    let dir = tempfile::tempdir().unwrap();
    let (nektar, runpod) = nektar_that_trains(dir.path()).await;
    let step = chat_asks_to_train(&nektar, "chat", &["mira"], 1000).await;
    let approved = approve_ask(&nektar, &step, json!({"rent": approval()})).await;
    assert_eq!(approved.status, 200, "{}", approved.text());
    messages_when(&nektar, "chat", 4).await;
    training_is(&nektar, "mira", "training").await;
    runpod.set_job("mira", |job| job.step = 300);
    training_when(&nektar, "mira", "fetched", |t| t["loras"] == 1).await;
    // it stops, and once more when it was started again
    runpod.toolkit(FakeToolkit::Down);
    runpod.set_status("EXITED");
    eventually("the pod is started again", async || {
        runpod.pods()[0].starts > 0
    })
    .await;
    nektar.server.pass_time(5 * MINUTE);
    runpod.set_status("EXITED");
    let stuck = rental_when(&nektar, "stuck", |r| r["stuck"] == true).await;
    assert_eq!((&stuck["open"], state_of(&stuck)), (&json!(true), "ending"));
    let trouble = stuck["trouble"].as_str().unwrap();
    assert!(trouble.contains("of mira"), "{trouble}");
    let messages = messages_when(&nektar, "chat", 5).await;
    assert_eq!(messages[4]["what"], "stuck");
    // it costs nothing but its disk, and nothing happens to it by itself
    nektar.server.pass_time(5 * 60 * MINUTE);
    a_few_looks(&runpod).await;
    let still = rental_when(&nektar, "stuck", |r| r["stuck"] == true).await;
    assert_eq!(still["spent"], stuck["spent"]);
    assert_eq!((runpod.pods().len(), runpod.pods()[0].starts), (1, 1));

    // the user has it tried again, and then gives them up
    let path = format!("/runpod/pods/{}", stuck["id"].as_str().unwrap());
    let again = Some(json!({"cap_usd": 25}));
    let again = call(&nektar, "POST", &format!("{path}/fetch"), again, &CHANGE).await;
    assert_eq!(again.status, 200, "{}", again.text());
    assert_eq!(again.json()["cap_usd"], 25);
    eventually("the pod is started once more", async || {
        runpod.pods()[0].starts > 1
    })
    .await;
    let without = Some(json!({"without_files": true}));
    let ended = call(&nektar, "POST", &format!("{path}/end"), without, &CHANGE).await;
    assert_eq!(ended.status, 200, "{}", ended.text());
    when_over(&nektar).await;
    assert!(runpod.pods().is_empty());
    training_is(&nektar, "mira", "waiting").await;
}

// ------------------------------------------------------------------ LoRAs trained from a chat

/// Nektar with RunPod set up and the sandbox, so that a chat's model may ask to train.
async fn nektar_that_trains(dir: &Path) -> (Nektar, FakeRunPod) {
    let runpod = FakeRunPod::start(0).await.unwrap();
    let nektar = nektar_with(Options {
        podman: Some(fake_podman(dir)),
        runpod_url: Some(runpod.url()),
        ..Options::default()
    })
    .await;
    fs::write(dir.join("podman/image"), "").unwrap();
    let on = json!({"advancedTools": true});
    let saved = call(&nektar, "PUT", "/store/settings", Some(on), &PAGE).await;
    assert_eq!(saved.status, 204, "{}", saved.text());
    let settings = json!({"template": RUNPOD_TEMPLATE, "key": RUNPOD_KEY});
    let saved = call(&nektar, "POST", "/runpod/settings", Some(settings), &CHANGE).await;
    assert_eq!(saved.status, 200);
    runpod.downloaded(26_300_000_000, true);
    (nektar, runpod)
}

/// A turn in which the model asks to train LoRAs of these names, from zips the user attached.
/// Answers its step.
async fn chat_asks_to_train(nektar: &Nektar, chat: &str, names: &[&str], steps: u32) -> Value {
    let (mut files, mut jobs) = (Vec::new(), Vec::new());
    for name in names {
        let hash = upload_file(nektar, "application/zip", &training_zip(name, &[])).await;
        let file = format!("{name}.zip");
        jobs.push(json!({"dataset": format!("/work/in/{file}")}));
        files.push(json!({"name": file, "hash": hash, "mime": "application/zip", "size": 9}));
    }
    nektar.flm.call_tool(
        "train_loras",
        json!({"jobs": jobs, "overrides": {"train.steps": steps}}),
    );
    let mut asked = question(&format!("{chat}-q"), None, "Train these, please");
    asked["files"] = json!(files);
    let reply = format!("{chat}-r");
    let start = turn_request(chat, asked, &reply, json!({"model": "qwen3:0.6b"}));
    whole_turn(nektar, start).await;
    let reply = finished_reply(nektar, chat, &reply).await;
    assert_eq!(reply["finish"], "stop", "{reply}");
    reply["steps"][0].clone()
}

async fn approve_ask(nektar: &Nektar, step: &Value, approving: Value) -> Reply {
    let path = format!("/trainings/asks/{}/approve", step["ask"].as_str().unwrap());
    call(nektar, "POST", &path, Some(approving), &CHANGE).await
}

async fn trained_notes(nektar: &Nektar, after: &Value) -> Value {
    let path = format!("/trainings/notes?after={after}");
    call(nektar, "GET", &path, None, &PAGE).await.json()
}

#[tokio::test]
async fn a_chat_s_training_waits_for_the_user_and_the_model_prints_how_to_connect() {
    let dir = tempfile::tempdir().unwrap();
    let (nektar, runpod) = nektar_that_trains(dir.path()).await;
    let since = trained_notes(&nektar, &json!(0)).await["after"].clone();
    let step = chat_asks_to_train(&nektar, "chat", &["mira"], 1000).await;
    assert_eq!(
        (&step["kind"], &step["action"], &step["state"]),
        (&json!("training"), &json!("train"), &json!("ok")),
        "{step}"
    );
    let job = &step["jobs"][0];
    assert_eq!(
        (
            &job["name"],
            &job["steps"],
            &job["pictures"],
            &job["excluded"]
        ),
        (&json!("mira"), &json!(1000), &json!(2), &json!(1))
    );
    let told = tool_answers(&nektar).remove(0);
    assert!(told.contains("wait for the user's approval"), "{told}");
    let asked = training_is(&nektar, "mira", "asked").await;
    assert_eq!(asked["ask"], step["ask"]);
    left_alone(&runpod).await;
    assert_eq!(runpod.requests(), Vec::<String>::new(), "nothing is rented");

    // only the page approves
    let path = format!("/trainings/asks/{}/approve", step["ask"].as_str().unwrap());
    let json_type = [("Content-Type", "application/json")];
    let refused = call(
        &nektar,
        "POST",
        &path,
        Some(json!({"rent": approval()})),
        &json_type,
    )
    .await;
    assert_eq!(refused.status, 403);
    // there is no pod to join
    let refused = approve_ask(&nektar, &step, json!({})).await;
    assert_eq!(refused.status, 409, "{}", refused.text());
    let approved = approve_ask(&nektar, &step, json!({"rent": approval()})).await;
    assert_eq!(approved.status, 200, "{}", approved.text());

    // the note, and the model's answer to it
    let messages = messages_when(&nektar, "chat", 4).await;
    let rental = rental_when(&nektar, "up", |r| r["pods"][0]["toolkit"].is_object()).await;
    let toolkit = &rental["pods"][0]["toolkit"];
    let note = &messages[2];
    assert_eq!(
        (&note["event"], &note["what"], &note["about"]),
        (&json!("training"), &json!("up"), &json!("chat-r"))
    );
    assert_eq!(&note["toolkit"], toolkit);
    let text = note["content"].as_str().unwrap();
    for part in ["address", "password"] {
        assert!(text.contains(toolkit[part].as_str().unwrap()), "{text}");
    }
    assert_eq!(messages[3]["parent"], note["id"]);
    let sent = last_with_tools(&nektar);
    let last = sent["messages"].as_array().unwrap().last().unwrap().clone();
    assert!(
        last["content"]
            .as_str()
            .unwrap()
            .contains(toolkit["password"].as_str().unwrap()),
        "the model reads it: {last}"
    );

    // the pages open then are told of it, once
    let came = trained_notes(&nektar, &since).await;
    assert_eq!(came["notes"].as_array().unwrap().len(), 1);
    assert_eq!(came["notes"][0]["note"]["id"], note["id"]);
    assert_eq!(came["notes"][0]["reply"]["id"], messages[3]["id"]);
    assert_eq!(
        trained_notes(&nektar, &came["after"]).await["notes"],
        json!([])
    );

    // done: a note, which no one answers
    training_is(&nektar, "mira", "training").await;
    runpod.set_job("mira", |job| job.status = "completed".to_owned());
    let messages = messages_when(&nektar, "chat", 5).await;
    assert_eq!(messages[4]["what"], "done");
    let text = messages[4]["content"].as_str().unwrap();
    assert!(
        text.contains("mira is done") && text.contains("of steps 250, 500, 750, 1000."),
        "{text}"
    );

    // which its card shows, by the training
    let trained = training_is(&nektar, "mira", "done").await;
    assert_eq!(messages[4]["training"], trained["id"]);
    all_here(&nektar, "mira").await;

    // the model ends the pod when the user asks for it
    nektar.flm.call_tool("stop_training", json!({"pod": true}));
    let last = messages[4]["id"].as_str().unwrap();
    let start = turn_request(
        "chat",
        question("q2", Some(last), "End the pod"),
        "r2",
        json!({"model": "qwen3:0.6b"}),
    );
    whole_turn(&nektar, start).await;
    let told = tool_answers(&nektar).pop().unwrap();
    assert!(told.starts_with("The pod ends once"), "{told}");
    // and the question said what the user did since the first reply
    let sent = last_with_tools(&nektar)["messages"].to_string();
    assert!(
        sent.contains("since your last answer, the user approved training mira"),
        "{sent}"
    );

    when_over(&nektar).await;
    assert!(runpod.pods().is_empty());
    let messages = messages_when(&nektar, "chat", 8).await;
    assert_eq!(messages[7]["what"], "over");
    assert_eq!(messages[7]["state"], "stopped", "nothing is lost");
}

#[tokio::test]
async fn more_trainings_join_the_pod_until_they_would_cost_more_than_approved() {
    let dir = tempfile::tempdir().unwrap();
    let (nektar, runpod) = nektar_that_trains(dir.path()).await;
    let first = chat_asks_to_train(&nektar, "one", &["mira"], 1000).await;
    assert_eq!(
        approve_ask(&nektar, &first, json!({"rent": approval()}))
            .await
            .status,
        200
    );
    messages_when(&nektar, "one", 4).await;
    training_is(&nektar, "mira", "training").await;

    // another chat's: no approval, and its answer says how to connect, so no note does
    let second = chat_asks_to_train(&nektar, "two", &["nova"], 1000).await;
    assert_eq!(second["joined"], true, "{second}");
    let password = when_ready(&nektar).await["pods"][0]["toolkit"]["password"].clone();
    let told = tool_answers(&nektar).pop().unwrap();
    assert!(told.contains(password.as_str().unwrap()), "{told}");
    training_is(&nektar, "nova", "queued").await;
    a_few_looks(&runpod).await;
    assert_eq!(all_messages(&nektar, "two").await.len(), 2);

    // at 12 s a step, with 7.4 hours to $20: 5000 more take 16
    runpod.set_job("mira", |job| job.step = 1);
    training_when(&nektar, "mira", "begun", |t| t["step"] == 1).await;
    pass_time_there(&nektar, &runpod, 20 * MINUTE).await;
    runpod.set_job("mira", |job| job.step = 101);
    training_when(&nektar, "mira", "further", |t| t["step"] == 101).await;
    let third = chat_asks_to_train(&nektar, "three", &["orla"], 5000).await;
    assert_eq!(third["joined"], Value::Null, "{third}");
    let told = tool_answers(&nektar).pop().unwrap();
    assert!(told.contains("more than its cap of $20"), "{told}");
    training_is(&nektar, "orla", "asked").await;
    // the user takes it all the same, without more money: the chats are asked
    assert_eq!(approve_ask(&nektar, &third, json!({})).await.status, 200);
    training_is(&nektar, "orla", "queued").await;
    for chat in ["one", "two", "three"] {
        let asks = async || {
            let messages = all_messages(&nektar, chat).await;
            messages.iter().filter(|m| m["what"] == "cap").count()
        };
        let what = format!("{chat} is asked about the cap");
        eventually(what, async || asks().await > 0).await;
        assert_eq!(asks().await, 1, "{chat}");
    }

    let rental = when_ready(&nektar).await;
    let cap = format!("/runpod/pods/{}/cap", rental["id"].as_str().unwrap());
    let raise = async |usd: u32| {
        let new = Some(json!({"cap_usd": usd}));
        call(&nektar, "POST", &cap, new, &CHANGE).await
    };
    assert_eq!(raise(10).await.status, 409, "it only goes up");
    assert_eq!(raise(2000).await.status, 400);
    assert_eq!(raise(80).await.json()["cap_usd"], 80);
    a_few_looks(&runpod).await;
    let messages = all_messages(&nektar, "one").await;
    let asks = messages.iter().filter(|m| m["what"] == "cap").count();
    assert_eq!(asks, 1, "all fits now");
}

#[tokio::test]
async fn a_pod_that_takes_a_slow_one_s_place_is_told_with_its_own_password() {
    let dir = tempfile::tempdir().unwrap();
    let (nektar, runpod) = nektar_that_trains(dir.path()).await;
    runpod.downloaded(1_000_000_000, false);
    let step = chat_asks_to_train(&nektar, "chat", &["mira"], 1000).await;
    approve_ask(&nektar, &step, json!({"rent": approval()})).await;
    let first = messages_when(&nektar, "chat", 4).await[2].clone();
    nektar.server.pass_time(10 * MINUTE);
    let second = messages_when(&nektar, "chat", 6).await[4].clone();
    assert_eq!(second["what"], "up");
    assert_ne!(second["toolkit"]["password"], first["toolkit"]["password"]);
    let text = second["content"].as_str().unwrap();
    assert!(
        text.contains("takes the place of a pod that was too slow"),
        "{text}"
    );
}

#[tokio::test]
async fn a_failed_training_is_explained_by_the_model_which_starts_nothing_by_itself() {
    let dir = tempfile::tempdir().unwrap();
    let (nektar, runpod) = nektar_that_trains(dir.path()).await;
    let step = chat_asks_to_train(&nektar, "chat", &["mira", "nova"], 1000).await;
    approve_ask(&nektar, &step, json!({"rent": approval()})).await;
    messages_when(&nektar, "chat", 4).await;
    training_is(&nektar, "mira", "training").await;
    nektar.flm.call_tool(
        "train_loras",
        json!({"jobs": [{"dataset": "/work/in/mira.zip"}]}),
    );
    runpod.set_job("mira", |job| {
        job.status = "error".to_owned();
        job.info = "No such file".to_owned();
        job.log = "Loading\n```\nNo such file".to_owned();
    });
    let messages = messages_when(&nektar, "chat", 6).await;
    let note = &messages[4];
    assert_eq!(
        (&note["what"], &note["state"], &note["why"]),
        (&json!("failed"), &json!("err"), &json!("No such file"))
    );
    let text = note["content"].as_str().unwrap();
    assert!(text.contains("Loading\n'''\nNo such file"), "{text}");
    let refused = &messages[5]["steps"][0];
    assert_eq!(refused["state"], "err", "{refused}");
    let all = call(&nektar, "GET", "/trainings", None, &PAGE).await.json();
    assert_eq!(all.as_array().unwrap().len(), 2, "{all}");
}

#[tokio::test]
async fn trainings_a_user_does_not_approve_are_over_and_wrong_ones_are_not_asked_for() {
    let dir = tempfile::tempdir().unwrap();
    let (nektar, runpod) = nektar_that_trains(dir.path()).await;
    let step = chat_asks_to_train(&nektar, "chat", &["mira"], 1000).await;
    let path = format!("/trainings/asks/{}/reject", step["ask"].as_str().unwrap());
    let rejected = call(&nektar, "POST", &path, Some(json!({})), &CHANGE).await;
    assert_eq!(rejected.status, 200, "{}", rejected.text());
    let over = training_is(&nektar, "mira", "stopped").await;
    assert_eq!(over["why"], "You didn't approve it.");
    let late = approve_ask(&nektar, &step, json!({"rent": approval()})).await;
    assert_eq!(late.status, 409, "it is settled");

    nektar.flm.call_tool(
        "train_loras",
        json!({"jobs": [{"dataset": "/work/out/nova.zip"}]}),
    );
    nektar.flm.call_tool(
        "train_loras",
        json!({"jobs": [{"dataset": "/work/in/mira.zip"}], "overrides": {"train.stepz": 5}}),
    );
    nektar.flm.call_tool("training_status", json!({}));
    let mut asked = question("q2", Some("chat-r"), "Try another");
    // after the user said no, as a page has it
    asked["created"] = json!(over["ended"].as_i64().unwrap() + 1);
    let start = turn_request("chat", asked, "r2", json!({"model": "qwen3:0.6b"}));
    whole_turn(&nektar, start).await;
    let told = tool_answers(&nektar);
    let [_, missing, wrong, status] = &told[..] else {
        panic!("{told:?}");
    };
    assert!(
        missing.starts_with("Error: there is no /work/out/nova.zip"),
        "{missing}"
    );
    assert!(
        wrong.contains("nothing was asked for") && wrong.contains("stepz"),
        "{wrong}"
    );
    assert!(status.starts_with("No pod has been rented."), "{status}");
    assert!(
        status.contains("mira was stopped: You didn't approve it."),
        "{status}"
    );
    let sent = last_with_tools(&nektar)["messages"].to_string();
    assert!(
        sent.contains("the user didn't approve training mira"),
        "{sent}"
    );
    assert_eq!(runpod.requests(), Vec::<String>::new());
    assert_eq!(
        all_messages(&nektar, "chat").await.len(),
        4,
        "no notes of it"
    );
}

#[tokio::test]
async fn a_chat_may_train_only_with_runpod_set_up_and_switched_on() {
    let dir = tempfile::tempdir().unwrap();
    let (nektar, _runpod) = nektar_that_trains(dir.path()).await;
    let offered = async |chat: &str| {
        let start = turn_request(
            chat,
            question(&format!("{chat}-q"), None, "Hello"),
            &format!("{chat}-r"),
            json!({"model": "qwen3:0.6b"}),
        );
        whole_turn(&nektar, start).await;
        last_with_tools(&nektar)["tools"]
            .to_string()
            .contains("train_loras")
    };
    assert!(offered("one").await);
    let settings = json!({"template": RUNPOD_TEMPLATE, "in_chats": false});
    let saved = call(&nektar, "POST", "/runpod/settings", Some(settings), &CHANGE).await;
    assert_eq!(saved.json()["settings"]["in_chats"], false);
    assert!(!offered("two").await);
    let settings = json!({"template": null, "in_chats": true});
    call(&nektar, "POST", "/runpod/settings", Some(settings), &CHANGE).await;
    assert!(!offered("three").await);
}

// ------------------------------------------------------------------ turns run by the server

/// A turn's start, as the page sends it: a question in conversation `conversation`, its reply's
/// id, and the settings.
fn turn_request(conversation: &str, question: Value, reply: &str, settings: Value) -> Value {
    json!({
        "conversation": {"id": conversation, "title": "Turns", "created": 1, "updated": 1, "promptId": null},
        "kind": "send",
        "question": question,
        "reply": reply,
        "settings": settings,
    })
}

fn question(id: &str, parent: Option<&str>, content: &str) -> Value {
    json!({"id": id, "parent": parent, "created": 5, "role": "user", "content": content})
}

/// A turn's events, each with its number.
fn turn_events(reply: &Reply) -> Vec<(u64, Value)> {
    reply
        .text()
        .split("\n\n")
        .filter_map(|frame| {
            let mut id = None;
            let mut data = None;
            for line in frame.lines() {
                if let Some(n) = line.strip_prefix("id: ") {
                    id = n.parse().ok();
                } else if let Some(d) = line.strip_prefix("data: ") {
                    data = serde_json::from_str(d).ok();
                }
            }
            Some((id?, data?))
        })
        .collect()
}

/// A saved message of a conversation.
async fn saved_message(nektar: &Nektar, conversation: &str, id: &str) -> Value {
    let detail = call(
        nektar,
        "GET",
        &format!("/store/conversations/{conversation}"),
        None,
        &PAGE,
    )
    .await
    .json();
    detail["messages"]
        .as_array()
        .unwrap()
        .iter()
        .find(|m| m["id"] == id)
        .cloned()
        .unwrap_or(Value::Null)
}

/// Waits until no turn that `is` so runs.
async fn once_no_turn(nektar: &Nektar, is: impl Fn(&Value) -> bool) {
    eventually("such a turn is over", async || {
        let running = call(nektar, "GET", "/turns", None, &PAGE).await.json();
        found_if(!running.as_array().unwrap().iter().any(&is), running)
    })
    .await;
}

/// The reply once it is no longer being written, and its turn makes room for the next: that is a
/// moment after the reply is saved.
async fn finished_reply(nektar: &Nektar, conversation: &str, id: &str) -> Value {
    let ended = |reply: &Value| reply["finish"] != "running" && !reply.is_null();
    let reply = once_saved(nektar, conversation, id, ended).await;
    once_no_turn(nektar, |turn| turn["reply"] == id).await;
    reply
}

/// Reply `id` of the conversation, as saved, once it is as `is` has it.
async fn once_saved(
    nektar: &Nektar,
    conversation: &str,
    id: &str,
    is: impl Fn(&Value) -> bool,
) -> Value {
    let what = format!("{id} in {conversation} is saved as it is to be");
    eventually(what, async || {
        let reply = saved_message(nektar, conversation, id).await;
        found_if(is(&reply), reply)
    })
    .await
}

/// The id of the message the conversation's shown branch ends with, once it has one: what is
/// queued in a new conversation is sent as soon as nothing runs, and then its reply is there.
async fn once_begun(nektar: &Nektar, conversation: &str) -> String {
    let path = format!("/store/conversations/{conversation}");
    eventually(format!("{conversation} has a reply"), async || {
        let chat = call(nektar, "GET", &path, None, &PAGE).await.json();
        chat["leaf"].as_str().map(str::to_owned).ok_or(chat)
    })
    .await
}

/// Waits until FLM has been asked for a reply.
async fn flm_asked(nektar: &Nektar) {
    let asked = async || !nektar.flm.requests().is_empty();
    eventually("FLM is asked for a reply", asked).await;
}

#[tokio::test]
async fn a_turn_is_saved_as_it_streams_and_its_events_replay() {
    let nektar = nektar().await;
    without_memories(&nektar).await;
    nektar.flm.set_delay(Duration::from_millis(10));
    let held = nektar.flm.hold_answer(1);
    let start = turn_request(
        "chat",
        question("q1", None, "Tell me something slow"),
        "r1",
        json!({"model": "qwen3:0.6b", "temperature": 0.5, "reasoning": true}),
    );
    let started = call(&nektar, "POST", "/turns", Some(start.clone()), &PAGE).await;
    assert_eq!(started.status, 200, "{}", started.text());
    let turn = started.json()["turn"].as_str().unwrap().to_owned();

    // while it runs: it is the conversation's, its reply is saved and shown, and it holds the
    // conversation's shown branch and messages
    let running = call(&nektar, "GET", "/turns?conversation=chat", None, &PAGE)
        .await
        .json();
    assert_eq!(running[0]["turn"], turn.as_str());
    assert_eq!(running[0]["reply"], "r1");
    let detail = call(&nektar, "GET", "/store/conversations/chat", None, &PAGE)
        .await
        .json();
    assert_eq!(detail["leaf"], "r1");
    assert_eq!(
        saved_message(&nektar, "chat", "q1").await["content"],
        "Tell me something slow"
    );
    assert_eq!(saved_message(&nektar, "chat", "r1").await["parent"], "q1");
    let conversation = "/store/conversations/chat";
    let with_leaf =
        json!({"title": "Turns", "created": 1, "updated": 2, "promptId": null, "leaf": "q1"});
    assert_eq!(
        call(&nektar, "PUT", conversation, Some(with_leaf), &PAGE)
            .await
            .status,
        409
    );
    let renamed = json!({"title": "Renamed", "created": 1, "updated": 2, "promptId": null});
    assert_eq!(
        call(&nektar, "PUT", conversation, Some(renamed), &PAGE)
            .await
            .status,
        204
    );
    let delete = call(
        &nektar,
        "DELETE",
        "/store/conversations/chat/messages/q1",
        None,
        &PAGE,
    );
    assert_eq!(delete.await.status, 409);
    // and another turn waits for it
    let other = turn_request(
        "other",
        question("x1", None, "hi"),
        "x2",
        json!({"model": "qwen3:0.6b"}),
    );
    let refused = call(&nektar, "POST", "/turns", Some(other), &PAGE).await;
    assert_eq!(refused.status, 409);
    assert_eq!(refused.json()["turn"]["turn"], turn.as_str());

    // the events, from the start, to its end
    drop(held);
    let events = call(
        &nektar,
        "GET",
        &format!("/turns/{turn}/events"),
        None,
        &PAGE,
    )
    .await;
    assert_eq!(events.header("content-type"), Some("text/event-stream"));
    let events = turn_events(&events);
    let numbers: Vec<u64> = events.iter().map(|(n, _)| *n).collect();
    assert_eq!(numbers, (1..=events.len() as u64).collect::<Vec<_>>());
    assert_eq!(events[0].1["type"], "start");
    assert_eq!(events[0].1["reply"]["id"], "r1");
    let written: String = events
        .iter()
        .filter(|(_, e)| e["type"] == "content")
        .map(|(_, e)| e["text"].as_str().unwrap())
        .collect();
    assert_eq!(written, "x".repeat(200));
    let (last, end) = events.last().unwrap();
    assert_eq!(end["type"], "end");
    assert_eq!(end["reply"]["finish"], "stop");
    assert_eq!(end["reply"]["reasoning"], "Let me think.");
    assert_eq!(end["reply"]["stats"]["out"], 3);
    assert_eq!(end["reply"]["stats"]["cached"], 30);

    // a page that had all but two catches up with them
    let header = (*last - 2).to_string();
    let rest = call(
        &nektar,
        "GET",
        &format!("/turns/{turn}/events"),
        None,
        &[("X-Nektar-UI", "1"), ("Last-Event-ID", &header)],
    )
    .await;
    let rest = turn_events(&rest);
    assert_eq!(rest.len(), 2);
    assert_eq!(rest[1].0, *last);

    // saved, and sent as the page sent it
    let reply = finished_reply(&nektar, "chat", "r1").await;
    assert_eq!(reply["content"], "x".repeat(200));
    assert_eq!(reply["finish"], "stop");
    let sent = nektar.flm.last().unwrap();
    assert_eq!(
        sent["messages"],
        json!([{"role": "user", "content": "Tell me something slow"}])
    );
    assert_eq!(sent["temperature"], 0.5);
    assert_eq!(sent["stream"], true);
    assert!(sent.get("tools").is_none());
    let detail = call(&nektar, "GET", "/store/conversations/chat", None, &PAGE)
        .await
        .json();
    assert_eq!(detail["title"], "Renamed");
    assert_eq!(detail["leaf"], "r1");
    // over: the conversation can change again, and the ids can't be used twice
    let running = call(&nektar, "GET", "/turns", None, &PAGE).await.json();
    assert_eq!(running, json!([]));
    let again = call(&nektar, "POST", "/turns", Some(start), &PAGE).await;
    assert_eq!(again.status, 400);
}

#[tokio::test]
async fn a_turn_goes_on_with_no_page_watching_and_stops_when_asked() {
    let nektar = nektar().await;
    nektar.flm.set_delay(Duration::from_millis(30));
    let _held = nektar.flm.hold_answer(100);
    let start = turn_request(
        "chat",
        question("q1", None, "slow please"),
        "r1",
        json!({"model": "qwen3:0.6b"}),
    );
    let turn = call(&nektar, "POST", "/turns", Some(start), &PAGE)
        .await
        .json()["turn"]
        .as_str()
        .unwrap()
        .to_owned();
    // nobody follows it, and it is saved as it grows
    let has_text = |r: &Value| r["content"].as_str().is_some_and(|c| !c.is_empty());
    let grown = once_saved(&nektar, "chat", "r1", has_text).await;
    assert_eq!(grown["finish"], "running");
    assert!(grown["content"].as_str().unwrap().starts_with('x'));

    let stopped = call(&nektar, "POST", &format!("/turns/{turn}/stop"), None, &PAGE).await;
    assert_eq!(stopped.status, 204);
    let reply = finished_reply(&nektar, "chat", "r1").await;
    assert_eq!(reply["finish"], "aborted");
    assert!(reply["content"].as_str().unwrap().len() < 200);
    assert!(nektar.flm.stream_ended(PATIENCE).await);
}

// ------------------------------------------------------------------ queued messages

/// Queues message `id` in conversation `conversation`, after `after`.
async fn enqueue(nektar: &Nektar, conversation: &str, id: &str, after: Option<&str>) -> Reply {
    let asked = json!({
        "conversation": {"id": conversation, "title": "Queue", "created": 1, "updated": 1, "promptId": null},
        "message": {
            "id": id, "after": after, "content": format!("Queued {id}"), "skill": null,
            "settings": {"model": "qwen3:0.6b"},
        },
    });
    call(nektar, "POST", "/queue", Some(asked), &PAGE).await
}

/// A turn's events, followed to its end: the stream closes once it has said what runs next.
async fn followed(nektar: &Nektar, turn: &str) -> Vec<Value> {
    let events = call(nektar, "GET", &format!("/turns/{turn}/events"), None, &PAGE).await;
    turn_events(&events).into_iter().map(|(_, e)| e).collect()
}

/// The turn a turn's events say runs next, with its question and reply.
fn next_of(events: &[Value]) -> Option<&Value> {
    events.iter().find(|e| e["type"] == "next")
}

async fn queue_of(nektar: &Nektar, conversation: &str) -> Value {
    let path = format!("/queue?conversation={conversation}");
    call(nektar, "GET", &path, None, &PAGE).await.json()
}

async fn start_turn(nektar: &Nektar, conversation: &str, q: &str, r: &str) -> String {
    let start = turn_request(
        conversation,
        question(q, None, "slow please"),
        r,
        json!({"model": "qwen3:0.6b"}),
    );
    let started = call(nektar, "POST", "/turns", Some(start), &PAGE).await;
    assert_eq!(started.status, 200, "{}", started.text());
    started.json()["turn"].as_str().unwrap().to_owned()
}

/// Waits until no turn runs, nor ends.
async fn all_quiet(nektar: &Nektar) {
    eventually("no turn runs, nor ends", async || nektar.server.is_idle()).await;
}

/// Follows a turn until it has said something that `is` so.
async fn once_told(nektar: &Nektar, turn: &str, what: &str, is: impl Fn(&Value) -> bool) {
    let url = format!("{}/turns/{turn}/events", nektar.server.url());
    let (name, value) = PAGE[0];
    let asked = reqwest::Client::new().get(url).header(name, value);
    let mut events = asked.send().await.unwrap();
    let told = async {
        let mut read = Vec::new();
        while let Some(more) = events.chunk().await.unwrap() {
            read.extend_from_slice(&more);
            let text = String::from_utf8_lossy(&read);
            let mut said = text.lines().filter_map(|line| {
                serde_json::from_str::<Value>(line.strip_prefix("data: ")?).ok()
            });
            if said.any(|event| is(&event)) {
                return true;
            }
        }
        false
    };
    assert!(
        in_time(what, told).await,
        "the turn ended, and never: {what}"
    );
}

#[tokio::test]
async fn messages_queued_while_nektar_answers_are_sent_in_turn_each_after_its_reply() {
    let nektar = nektar().await;
    without_memories(&nektar).await;
    nektar.flm.set_delay(Duration::ZERO);
    let held = nektar.flm.hold_answer(1);
    let turn = start_turn(&nektar, "chat", "q1", "r1").await;
    // two in the branch being answered, and one in another chat between them
    let first = enqueue(&nektar, "chat", "n1", Some("r1")).await;
    assert_eq!(first.status, 200, "{}", first.text());
    assert_eq!(first.json()["held"], false);
    assert_eq!(enqueue(&nektar, "other", "o1", None).await.status, 200);
    assert_eq!(enqueue(&nektar, "chat", "n2", Some("r1")).await.status, 200);
    let listed = queue_of(&nektar, "chat").await;
    assert_eq!(listed[0]["id"], "n1");
    assert_eq!(listed[0]["content"], "Queued n1");
    assert_eq!(listed[1]["id"], "n2");
    let conversations = call(&nektar, "GET", "/store/conversations", None, &PAGE)
        .await
        .json();
    let count = |id: &str| {
        conversations
            .as_array()
            .unwrap()
            .iter()
            .find(|c| c["id"] == id)
            .map(|c| c["queued"].clone())
    };
    assert_eq!(count("chat"), Some(json!(2)));
    assert_eq!(count("other"), Some(json!(1)));
    drop(held);

    // each turn says which runs next: oldest first, across chats
    let events = followed(&nektar, &turn).await;
    let next = next_of(&events).expect("the first queued message runs next");
    assert_eq!(events.last().unwrap()["type"], "next");
    assert_eq!(next["conversation"], "chat");
    assert_eq!(next["question"]["id"], "n1");
    assert_eq!(next["question"]["parent"], "r1");
    assert_eq!(next["question"]["content"], "Queued n1");
    let r_n1 = next["reply"]["id"].as_str().unwrap().to_owned();
    assert_eq!(next["reply"]["parent"], "n1");

    let events = followed(&nektar, next["turn"].as_str().unwrap()).await;
    let next = next_of(&events).unwrap();
    assert_eq!(next["conversation"], "other");
    assert_eq!(next["question"]["id"], "o1");
    assert_eq!(next["question"]["parent"], Value::Null);

    let events = followed(&nektar, next["turn"].as_str().unwrap()).await;
    let next = next_of(&events).unwrap();
    assert_eq!(next["question"]["id"], "n2");
    // the rest of a queue follows the reply before it
    assert_eq!(next["question"]["parent"], r_n1.as_str());
    let r_n2 = next["reply"]["id"].as_str().unwrap().to_owned();

    let events = followed(&nektar, next["turn"].as_str().unwrap()).await;
    assert!(next_of(&events).is_none());
    assert_eq!(
        finished_reply(&nektar, "chat", &r_n2).await["finish"],
        "stop"
    );
    assert_eq!(queue_of(&nektar, "chat").await, json!([]));
    let detail = call(&nektar, "GET", "/store/conversations/chat", None, &PAGE)
        .await
        .json();
    assert_eq!(detail["leaf"], r_n2.as_str());
    let sent = nektar.flm.requests();
    let asked = sent
        .iter()
        .rev()
        .find(|r| r["messages"].as_array().is_some_and(|m| m.len() == 5))
        .expect("the last reply was asked with the whole branch");
    let contents: Vec<_> = asked["messages"]
        .as_array()
        .unwrap()
        .iter()
        .map(|m| m["content"].as_str().unwrap_or_default().to_owned())
        .collect();
    assert_eq!(contents[0], "slow please");
    assert_eq!(contents[2], "Queued n1");
    assert_eq!(contents[4], "Queued n2");
}

#[tokio::test]
async fn a_stopped_reply_holds_its_queue_until_resumed_and_send_sends_one_alone() {
    let nektar = nektar().await;
    nektar.flm.set_delay(Duration::ZERO);
    let held = nektar.flm.hold_answer(1);
    let turn = start_turn(&nektar, "chat", "q1", "r1").await;
    for id in ["n1", "n2"] {
        assert_eq!(enqueue(&nektar, "chat", id, Some("r1")).await.status, 200);
    }
    let stopped = call(&nektar, "POST", &format!("/turns/{turn}/stop"), None, &PAGE).await;
    assert_eq!(stopped.status, 204);
    let events = followed(&nektar, &turn).await;
    drop(held);
    assert!(next_of(&events).is_none());
    assert_eq!(
        finished_reply(&nektar, "chat", "r1").await["finish"],
        "aborted"
    );
    all_quiet(&nektar).await;
    let held = queue_of(&nektar, "chat").await;
    assert_eq!(held[0]["held"], true);
    assert_eq!(held[1]["held"], true);
    // a message joining a held queue waits with it
    let joined = enqueue(&nektar, "chat", "n3", Some("r1")).await;
    assert_eq!(joined.json()["held"], true);
    assert_eq!(
        call(&nektar, "DELETE", "/queue/n3", None, &PAGE)
            .await
            .json()["content"],
        "Queued n3"
    );

    // Send: that one alone, after the stopped reply; the other stays held, after it
    let sent = call(&nektar, "POST", "/queue/n2/send", None, &PAGE).await;
    assert_eq!(sent.status, 204);
    let r_n2 = eventually("n2 is sent", async || {
        let messages = all_messages(&nektar, "chat").await;
        let reply = messages.iter().find(|m| m["parent"] == "n2")?;
        reply["id"].as_str().map(str::to_owned)
    })
    .await;
    assert_eq!(saved_message(&nektar, "chat", "n2").await["parent"], "r1");
    finished_reply(&nektar, "chat", &r_n2).await;
    all_quiet(&nektar).await;
    let left = queue_of(&nektar, "chat").await;
    assert_eq!(left.as_array().unwrap().len(), 1);
    assert_eq!(left[0]["id"], "n1");
    assert_eq!(left[0]["held"], true);
    assert_eq!(left[0]["after"], r_n2.as_str());

    // Resume: the queue goes on
    let branch = json!({"conversation": "chat", "after": r_n2});
    let resumed = call(&nektar, "POST", "/queue/resume", Some(branch), &PAGE).await;
    assert_eq!(resumed.status, 204);
    let sent_n1 = once_saved(&nektar, "chat", "n1", |n1| !n1.is_null()).await;
    assert_eq!(sent_n1["parent"], r_n2.as_str());
    assert_eq!(queue_of(&nektar, "chat").await, json!([]));
    all_quiet(&nektar).await;
}

#[tokio::test]
async fn send_stops_the_reply_being_written_and_goes_first() {
    let nektar = nektar().await;
    nektar.flm.set_delay(Duration::ZERO);
    let held = nektar.flm.hold_answer(1);
    let turn = start_turn(&nektar, "chat", "q1", "r1").await;
    assert_eq!(enqueue(&nektar, "chat", "n1", Some("r1")).await.status, 200);
    assert_eq!(enqueue(&nektar, "other", "o1", None).await.status, 200);
    let sent = call(&nektar, "POST", "/queue/o1/send", None, &PAGE).await;
    assert_eq!(sent.status, 204);
    let events = followed(&nektar, &turn).await;
    drop(held);
    let next = next_of(&events).expect("o1 runs next");
    assert_eq!(next["question"]["id"], "o1");
    assert_eq!(
        finished_reply(&nektar, "chat", "r1").await["finish"],
        "aborted"
    );
    followed(&nektar, next["turn"].as_str().unwrap()).await;
    all_quiet(&nektar).await;
    // the stopped reply's queue waits
    let held = queue_of(&nektar, "chat").await;
    assert_eq!(held[0]["id"], "n1");
    assert_eq!(held[0]["held"], true);
    let cleared = json!({"conversation": "chat", "after": "r1"});
    let cleared = call(&nektar, "POST", "/queue/clear", Some(cleared), &PAGE).await;
    assert_eq!(cleared.status, 204);
    assert_eq!(queue_of(&nektar, "chat").await, json!([]));
}

// ------------------------------------------------------------------ steering

/// Web pages at `gated.test` that answer once let: each needs a permit. Counts the pages asked
/// for.
struct SlowPages {
    address: std::net::SocketAddr,
    let_go: std::sync::Arc<tokio::sync::Semaphore>,
    asked: std::sync::Arc<std::sync::atomic::AtomicUsize>,
    task: tokio::task::JoinHandle<()>,
}

impl Drop for SlowPages {
    fn drop(&mut self) {
        self.task.abort();
    }
}

impl SlowPages {
    async fn start() -> Self {
        use std::sync::Arc;
        use std::sync::atomic::{AtomicUsize, Ordering};
        let let_go = Arc::new(tokio::sync::Semaphore::new(0));
        let asked = Arc::new(AtomicUsize::new(0));
        let (gate, count) = (let_go.clone(), asked.clone());
        let page = move |axum::extract::Path(name): axum::extract::Path<String>| {
            let (gate, count) = (gate.clone(), count.clone());
            async move {
                count.fetch_add(1, Ordering::SeqCst);
                gate.acquire().await.unwrap().forget();
                axum::response::Html(format!(
                    "<html><head><title>Page {name}</title></head><body><p>The text of page \
                     {name}, which says something.</p></body></html>"
                ))
            }
        };
        let app = axum::Router::new().route("/{name}", axum::routing::get(page));
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        let task = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        SlowPages {
            address,
            let_go,
            asked,
            task,
        }
    }

    fn asked(&self) -> usize {
        self.asked.load(std::sync::atomic::Ordering::SeqCst)
    }

    /// Waits until `n` pages have been asked for.
    async fn asked_for(&self, n: usize) {
        eventually(format!("{n} pages are asked for"), async || {
            found_if(self.asked() >= n, self.asked())
        })
        .await;
    }
}

/// A server whose model may open the slow pages.
async fn steerable() -> (Nektar, SlowPages) {
    let pages = SlowPages::start().await;
    let nektar = nektar_with(Options {
        web_resolve: vec![("gated.test".to_owned(), pages.address)],
        ..Options::default()
    })
    .await;
    (nektar, pages)
}

fn open_page(name: &str) -> (&'static str, Value) {
    ("open", json!({"url": format!("http://gated.test/{name}")}))
}

/// The model the steered replies are written with.
const STEERED_WITH: &str = "qwen3:0.6b";

/// Starts a turn that searches the web, in conversation "chat".
async fn start_steerable(nektar: &Nektar, q: &str, parent: Option<&str>, r: &str) -> String {
    let settings = json!({"model": STEERED_WITH, "web": true});
    let start = turn_request("chat", question(q, parent, "Read them."), r, settings);
    let started = call(nektar, "POST", "/turns", Some(start), &PAGE).await;
    assert_eq!(started.status, 200, "{}", started.text());
    started.json()["turn"].as_str().unwrap().to_owned()
}

/// Queues message `id` after reply `after`, to steer it, with `other` fields of its own.
async fn steer_with(nektar: &Nektar, id: &str, after: &str, other: Value) -> Value {
    let mut message = json!({
        "id": id, "after": after, "content": format!("Steer {id}"), "skill": null, "steer": true,
        "settings": {"model": STEERED_WITH, "web": true},
    });
    for (key, value) in other.as_object().unwrap() {
        message[key] = value.clone();
    }
    let asked = json!({
        "conversation": {"id": "chat", "title": "Turns", "created": 1, "updated": 1,
                         "promptId": null},
        "message": message,
    });
    let saved = call(nektar, "POST", "/queue", Some(asked), &PAGE).await;
    assert_eq!(saved.status, 200, "{}", saved.text());
    saved.json()
}

/// The steer events among a turn's.
fn steers_of(events: &[Value]) -> Vec<&Value> {
    events.iter().filter(|e| e["type"] == "steer").collect()
}

/// The last request's messages after the system message, each as its role and text.
fn last_sent(nektar: &Nektar) -> Vec<(String, String)> {
    last_with_tools(nektar)["messages"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|m| m["role"] != "system")
        .map(|m| {
            let text = match &m["content"] {
                Value::String(text) => text.clone(),
                other => other.to_string(),
            };
            (m["role"].as_str().unwrap().to_owned(), text)
        })
        .collect()
}

const NOT_RUN: &str =
    "Not run: the user sent a message first. Call it again if it is still needed.";

#[tokio::test]
async fn a_message_steers_the_reply_between_its_tool_calls_and_the_rest_are_left_out() {
    let (nektar, pages) = steerable().await;
    nektar
        .flm
        .call_tools(&["a", "b", "c", "d", "e"].map(open_page));
    let turn = start_steerable(&nektar, "q1", None, "r1").await;
    pages.asked_for(1).await;
    // one to wait for the reply, and two that steer it
    let waits = steer_with(&nektar, "w", "r1", json!({"steer": false})).await;
    assert_eq!(waits["steer"], false);
    assert_eq!(
        steer_with(&nektar, "n1", "r1", json!({})).await["steer"],
        true
    );
    steer_with(&nektar, "n2", "r1", json!({})).await;
    pages.let_go.add_permits(100);

    let events = followed(&nektar, &turn).await;
    // the four pages opened together were finished, and the one after them never begun
    assert_eq!(pages.asked(), 4);
    let steers = steers_of(&events);
    assert_eq!(steers.len(), 1);
    let steer = steers[0];
    assert_eq!(steer["ended"]["id"], "r1");
    assert_eq!(steer["ended"]["finish"], "steered");
    assert_eq!(steer["messages"][0]["parent"], "r1");
    assert_eq!(steer["messages"][1]["parent"], "n1");
    let went_on = steer["reply"]["id"].as_str().unwrap().to_owned();
    assert_eq!(steer["reply"]["parent"], "n2");
    // the turn ends with the reply that went on, and then the one that waited is sent
    let end = events.iter().find(|e| e["type"] == "end").unwrap();
    assert_eq!(end["reply"]["id"], went_on.as_str());
    assert_eq!(end["reply"]["content"], "Hello there!");
    let next = next_of(&events).expect("the message that waited is sent");
    assert_eq!(next["question"]["id"], "w");
    assert_eq!(next["question"]["parent"], went_on.as_str());
    followed(&nektar, next["turn"].as_str().unwrap()).await;
    all_quiet(&nektar).await;

    // saved as the pages were told
    let ended = saved_message(&nektar, "chat", "r1").await;
    assert_eq!(ended["finish"], "steered");
    assert_eq!(ended["steps"].as_array().unwrap().len(), 4);
    assert_eq!(ended["rounds"].as_array().unwrap().len(), 1);
    assert!(ended["stats"]["took"].is_number());
    let last = saved_message(&nektar, "chat", &went_on).await;
    assert_eq!(last["finish"], "stop");
    // the model cites the pages by the numbers it was given
    assert_eq!(last["sources"], ended["sources"]);
    assert_eq!(queue_of(&nektar, "chat").await, json!([]));

    // the request went on: every call has a result, then what the user wrote, in one message
    let sent = nektar.flm.requests();
    let steered = sent
        .iter()
        .find(|r| {
            r["messages"]
                .as_array()
                .is_some_and(|m| m.last().unwrap()["content"] == "Steer n1\n\nSteer n2")
        })
        .expect("what the user wrote was sent");
    let messages = steered["messages"].as_array().unwrap();
    let end = &messages[messages.len() - 7..];
    assert_eq!(end[0]["tool_calls"].as_array().unwrap().len(), 5);
    let read = end[1]["content"].as_str().unwrap();
    assert!(read.contains("The text of page a"), "{read}");
    assert_eq!(end[1]["tool_call_id"], "call_1");
    assert_eq!(end[5]["content"], NOT_RUN);
    assert_eq!(end[6]["role"], "user");
}

/// A server whose model may open the slow pages of `gated.test`, and those of `other.test`.
async fn two_slow_hosts() -> (Nektar, SlowPages, SlowPages) {
    let (gated, other) = (SlowPages::start().await, SlowPages::start().await);
    let hosts = [("gated.test", &gated), ("other.test", &other)];
    let nektar = nektar_with(Options {
        web_resolve: hosts
            .map(|(name, pages)| (name.to_owned(), pages.address))
            .to_vec(),
        ..Options::default()
    })
    .await;
    (nektar, gated, other)
}

fn open_other(name: &str) -> (&'static str, Value) {
    ("open", json!({"url": format!("http://other.test/{name}")}))
}

/// The state of each page a reply opened.
fn states_of(reply: &Value) -> Vec<String> {
    let opened = steps_of(reply, "open").into_iter();
    opened
        .map(|s| s["state"].as_str().unwrap().to_owned())
        .collect()
}

/// Waits until the pages the turn's reply opened are in these states.
async fn once_opened(nektar: &Nektar, turn: &str, states: &[&str]) {
    let what = format!("the pages are {states:?}");
    let is = |event: &Value| {
        let reply = &event["fields"];
        reply["steps"].is_array() && states_of(reply) == states
    };
    once_told(nektar, turn, &what, is).await;
}

#[tokio::test]
async fn pages_opened_together_are_fetched_side_by_side_and_told_in_the_order_of_the_calls() {
    let (nektar, gated, other) = two_slow_hosts().await;
    nektar.flm.call_tools(&[
        open_page("a"),
        // there is no such page, which is known at once
        open_page("missing/page"),
        open_page("b"),
        open_other("c"),
    ]);
    let turn = start_steerable(&nektar, "q1", None, "r1").await;
    // all under way at once, the last of them done first
    let let_go = async {
        gated.asked_for(2).await;
        other.asked_for(1).await;
        other.let_go.add_permits(1);
        once_opened(&nektar, &turn, &["run", "err", "run", "ok"]).await;
        gated.let_go.add_permits(2);
    };
    let (events, ()) = tokio::join!(followed(&nektar, &turn), let_go);
    // each step was done as its page came
    let seen: Vec<Vec<String>> = events
        .iter()
        .filter(|e| e["type"] == "reply" && e["fields"]["steps"].is_array())
        .map(|e| states_of(&e["fields"]))
        .collect();
    let last_first = ["run", "err", "run", "ok"];
    assert!(seen.iter().any(|s| *s == last_first), "{seen:?}");

    let reply = saved_message(&nektar, "chat", "r1").await;
    assert_eq!(states_of(&reply), ["ok", "err", "ok", "ok"]);
    let urls: Vec<&str> = reply["sources"]
        .as_array()
        .unwrap()
        .iter()
        .map(|s| s["url"].as_str().unwrap())
        .collect();
    let read = ["gated.test/a", "gated.test/b", "other.test/c"].map(|at| format!("http://{at}"));
    assert_eq!(urls, read);
    let answers = tool_answers(&nektar);
    let begins = ["[1] Page a", "Error: ", "[2] Page b", "[3] Page c"];
    assert_eq!(answers.len(), 4);
    for (answer, begin) in answers.iter().zip(begins) {
        assert!(answer.starts_with(begin), "{answer}");
        // together they are one round of the answer's
        assert!(answer.contains("9 of 10 rounds"), "{answer}");
    }
}

#[tokio::test]
async fn no_more_than_two_pages_of_a_host_and_four_in_all_are_fetched_at_once() {
    let (nektar, gated, other) = two_slow_hosts().await;
    let mut calls: Vec<_> = ["a", "b", "c"].map(open_page).to_vec();
    calls.extend(["d", "e"].map(open_other));
    nektar.flm.call_tools(&calls);
    let turn = start_steerable(&nektar, "q1", None, "r1").await;
    gated.asked_for(2).await;
    other.asked_for(1).await;
    // c waits for a or b, and e for the first four
    let more = async || (gated.asked(), other.asked()) != (2, 1);
    never_within(
        "another page is asked for",
        Duration::from_millis(100),
        more,
    )
    .await;
    gated.let_go.add_permits(3);
    other.let_go.add_permits(2);
    followed(&nektar, &turn).await;
    assert_eq!((gated.asked(), other.asked()), (3, 2));
}

#[tokio::test]
async fn pages_that_had_come_are_kept_when_the_user_stops_or_steers_the_reply_at_once() {
    for sent_now in [false, true] {
        let (nektar, gated, other) = two_slow_hosts().await;
        nektar.flm.call_tools(&[open_page("a"), open_other("b")]);
        let turn = start_steerable(&nektar, "q1", None, "r1").await;
        gated.asked_for(1).await;
        other.asked_for(1).await;
        other.let_go.add_permits(1);
        once_opened(&nektar, &turn, &["run", "ok"]).await;
        if sent_now {
            steer_with(&nektar, "n1", "r1", json!({})).await;
            let sent = call(&nektar, "POST", "/queue/n1/send", None, &PAGE).await;
            assert_eq!(sent.status, 204, "{}", sent.text());
        } else {
            let path = format!("/turns/{turn}/stop");
            assert_eq!(call(&nektar, "POST", &path, None, &PAGE).await.status, 204);
        }
        followed(&nektar, &turn).await;
        let reply = saved_message(&nektar, "chat", "r1").await;
        assert_eq!(states_of(&reply), ["stopped", "ok"]);
        assert_eq!(reply["sources"][0]["url"], "http://other.test/b");
        if sent_now {
            let answers = tool_answers(&nektar);
            assert!(answers[0].starts_with("Interrupted: "), "{}", answers[0]);
            assert!(answers[1].starts_with("[1] Page b"), "{}", answers[1]);
        }
    }
}

#[tokio::test]
async fn a_conversation_whose_first_reply_was_steered_is_still_named() {
    let (nektar, pages) = steerable().await;
    nektar.flm.call_tools(&[open_page("a")]);
    let turn = start_steerable(&nektar, "q1", None, "r1").await;
    pages.asked_for(1).await;
    steer_with(&nektar, "n1", "r1", json!({})).await;
    pages.let_go.add_permits(1);
    let events = followed(&nektar, &turn).await;
    assert_eq!(steers_of(&events).len(), 1);
    let title = events.iter().find(|e| e["type"] == "title");
    assert_eq!(title.expect("a title")["title"], "Hello there!");
}

#[tokio::test]
async fn a_message_written_as_the_model_calls_its_tools_leaves_them_all_out() {
    let (nektar, pages) = steerable().await;
    let held = nektar.flm.hold_calls(0);
    nektar.flm.call_tools(&[open_page("a"), open_page("b")]);
    let settings = json!({"model": STEERED_WITH, "web": true});
    let start = turn_request("chat", question("q1", None, "slow please"), "r1", settings);
    let started = call(&nektar, "POST", "/turns", Some(start), &PAGE).await;
    let turn = started.json()["turn"].as_str().unwrap().to_owned();
    flm_asked(&nektar).await;
    // while the calls are being written
    steer_with(&nektar, "n1", "r1", json!({})).await;
    nektar.flm.set_delay(Duration::ZERO);
    drop(held);
    pages.let_go.add_permits(100);
    let events = followed(&nektar, &turn).await;
    assert_eq!(steers_of(&events).len(), 1);
    assert_eq!(pages.asked(), 0);
    let ended = saved_message(&nektar, "chat", "r1").await;
    assert_eq!(ended["steps"], json!([]));
    let sent = last_sent(&nektar);
    assert_eq!(
        sent[sent.len() - 3..],
        [
            ("tool".to_owned(), NOT_RUN.to_owned()),
            ("tool".to_owned(), NOT_RUN.to_owned()),
            ("user".to_owned(), "Steer n1".to_owned()),
        ]
    );
}

#[tokio::test]
async fn what_cannot_steer_waits_for_the_reply_and_leaves_no_call_out() {
    let (nektar, pages) = steerable().await;
    nektar.flm.call_tools(&[open_page("a"), open_page("b")]);
    let turn = start_steerable(&nektar, "q1", None, "r1").await;
    pages.asked_for(1).await;
    let other = json!({"settings": {"model": "gemma4:12b", "web": true}});
    steer_with(&nektar, "n1", "r1", other).await;
    // it would steer, but changes its mind
    steer_with(&nektar, "n2", "r1", json!({})).await;
    let changed = json!({"steer": false});
    let changed = call(&nektar, "POST", "/queue/n2/steer", Some(changed), &PAGE).await;
    assert_eq!(changed.json()["steer"], false);
    let unknown = json!({"steer": false});
    let unknown = call(&nektar, "POST", "/queue/none/steer", Some(unknown), &PAGE).await;
    assert_eq!(unknown.status, 404);
    pages.let_go.add_permits(100);
    let events = followed(&nektar, &turn).await;
    assert!(steers_of(&events).is_empty());
    assert_eq!(pages.asked(), 2);
    let next = next_of(&events).unwrap();
    assert_eq!(next["question"]["id"], "n1");
    assert_eq!(next["question"]["parent"], "r1");
    assert_eq!(saved_message(&nektar, "chat", "r1").await["finish"], "stop");
    all_quiet(&nektar).await;
}

#[tokio::test]
async fn what_the_user_wrote_joins_the_pictures_the_round_shows_the_model() {
    let pages = SlowPages::start().await;
    let (searx, _task, _searches) = fake_searx().await;
    let pictures: std::net::SocketAddr = searx.trim_start_matches("http://").parse().unwrap();
    let nektar = nektar_with(Options {
        searx: Some(searx),
        web_resolve: vec![
            ("pics.test".to_owned(), pictures),
            ("gated.test".to_owned(), pages.address),
        ],
        ..Options::default()
    })
    .await;
    use sha2::Digest as _;
    let castle = hex::encode(sha2::Sha256::digest(png_picture()));
    let look = ("view_image", json!({"picture": &castle[..8]}));
    nektar
        .flm
        .call_tool("search", json!({"query": "Kalmar slott", "kind": "images"}));
    nektar.flm.call_tools(&[look.clone(), open_page("a")]);
    // the picture the reply before it found may be looked at by the one that goes on
    nektar.flm.call_tools(&[look]);
    let model = "qwen3.6-hauhau:35b-a3b";
    let settings = json!({"model": model, "web": true});
    let start = turn_request(
        "chat",
        question("q1", None, "Look."),
        "r1",
        settings.clone(),
    );
    let started = call(&nektar, "POST", "/turns", Some(start), &PAGE).await;
    let turn = started.json()["turn"].as_str().unwrap().to_owned();
    pages.asked_for(1).await;
    let sent = steer_with(
        &nektar,
        "n1",
        "r1",
        json!({"settings": settings, "images": [castle]}),
    );
    sent.await;
    pages.let_go.add_permits(100);
    let events = followed(&nektar, &turn).await;
    let steers = steers_of(&events);
    assert_eq!(steers.len(), 1);
    let went_on = steers[0]["reply"]["id"].as_str().unwrap();
    let last = saved_message(&nektar, "chat", went_on).await;
    assert_eq!(last["steps"][0]["kind"], "view");
    assert_eq!(last["steps"][0]["state"], "ok", "{last}");

    let sent = last_with_tools(&nektar)["messages"].clone();
    let sent = sent.as_array().unwrap();
    let joined = sent
        .iter()
        .find(|m| m.to_string().contains("Steer n1"))
        .unwrap();
    let kinds: Vec<&str> = joined["content"]
        .as_array()
        .unwrap()
        .iter()
        .map(|part| part["type"].as_str().unwrap())
        .collect();
    // the pictures' own words and pictures first, then the user's, which say they are theirs
    let said = kinds.len() - 3;
    let text = |at: usize| joined["content"][at]["text"].as_str().unwrap();
    assert!(text(said).starts_with("The rest of this message is from the user"));
    assert!(text(said + 1).starts_with("Steer n1"), "{}", text(said + 1));
    assert_eq!(kinds[said + 2], "image_url");
    // no two messages of the user's in a row
    assert!(
        sent.windows(2)
            .all(|two| two[0]["role"] != "user" || two[1]["role"] != "user")
    );
}

#[tokio::test]
async fn a_summary_written_after_a_reply_was_steered_doesn_t_send_what_steered_it_twice() {
    let (nektar, pages) = steerable().await;
    let size = qwen_context(&nektar).await;
    let chars = usize::try_from(size).unwrap() * 2 * 78 / 100;
    let mut start = stored_conversation(&nektar, chars, Some(undercounted())).await;
    start["settings"]["web"] = json!(true);
    let (chat, first) = (start["conversation"].clone(), start["reply"].clone());
    let model = start["settings"]["model"].clone();
    nektar.flm.call_tools(&[open_page("a")]);
    reading_notes(&nektar, 2).await;
    let started = call(&nektar, "POST", "/turns", Some(start), &PAGE).await;
    assert_eq!(started.status, 200, "{}", started.text());
    let turn = started.json()["turn"].as_str().unwrap().to_owned();
    pages.asked_for(1).await;
    let steer = json!({"conversation": chat, "message": {
        "id": "n1", "after": first, "content": "Steer n1", "skill": null, "steer": true,
        "settings": {"model": model, "web": true},
    }});
    let queued = call(&nektar, "POST", "/queue", Some(steer), &PAGE).await;
    assert_eq!(queued.status, 200, "{}", queued.text());
    pages.let_go.add_permits(100);
    let events = followed(&nektar, &turn).await;
    let at = |kind: &str| events.iter().position(|e| e["type"] == kind);
    assert!(at("steer").unwrap() < at("summary").expect("a summary"));
    let reply = ended_reply(&events);
    assert_eq!(reply["finish"], "stop", "{reply}");
    let sent = last_with_tools(&nektar).to_string();
    assert_eq!(sent.matches("Steer n1").count(), 1);
    assert!(!sent.contains(&"a".repeat(100)));
}

#[tokio::test]
async fn the_code_a_steered_reply_runs_has_the_files_that_came_with_the_message() {
    let pages = SlowPages::start().await;
    let dir = tempfile::tempdir().unwrap();
    let nektar = nektar_with(Options {
        podman: Some(fake_podman(dir.path())),
        web_resolve: vec![("gated.test".to_owned(), pages.address)],
        ..Options::default()
    })
    .await;
    fs::write(dir.path().join("podman/image"), "").unwrap();
    let on = json!({"advancedTools": true});
    call(&nektar, "PUT", "/store/settings", Some(on), &PAGE).await;
    let headers = [PAGE[0], ("Content-Type", "text/plain")];
    let notes = b"The NPU is fast.";
    let stored = call_raw(&nektar, "POST", "/store/files", Some(notes), &headers).await;
    let hash = stored.json()["hash"].as_str().unwrap().to_owned();
    // the sandbox's folder is made before the file comes
    let run = |code: &str| ("run", json!({"language": "python", "code": code}));
    nektar.flm.call_tools(&[run("print(1)"), open_page("a")]);
    nektar
        .flm
        .call_tools(&[run("print(open('in/notes.txt').read())")]);
    let turn = start_steerable(&nektar, "q1", None, "r1").await;
    pages.asked_for(1).await;
    let files = json!([{"name": "notes.txt", "hash": hash, "mime": "text/plain", "size": 16}]);
    steer_with(&nektar, "n1", "r1", json!({"files": files})).await;
    pages.let_go.add_permits(100);
    let events = followed(&nektar, &turn).await;
    let reply = ended_reply(&events);
    assert_eq!(reply["steps"][0]["state"], "ok", "{reply}");
    assert!(
        reply["steps"][0]["stdout"]
            .as_str()
            .unwrap()
            .contains("The NPU is fast."),
        "{reply}"
    );
    let said = last_sent(&nektar)
        .into_iter()
        .rfind(|(role, _)| role == "user")
        .unwrap();
    assert_eq!(said.1, "Steer n1\n\n(In /work/in: notes.txt.)");
}

#[tokio::test]
async fn a_reply_stopped_after_it_was_steered_holds_what_follows_it() {
    let (nektar, pages) = steerable().await;
    nektar.flm.call_tools(&[open_page("a")]);
    nektar.flm.call_tools(&[open_page("b")]);
    let turn = start_steerable(&nektar, "q1", None, "r1").await;
    pages.asked_for(1).await;
    steer_with(&nektar, "n1", "r1", json!({})).await;
    pages.let_go.add_permits(1);
    // the reply that goes on reads another page
    pages.asked_for(2).await;
    let running = call(&nektar, "GET", "/turns?conversation=chat", None, &PAGE)
        .await
        .json();
    assert_eq!(running[0]["first"], "r1");
    let went_on = running[0]["reply"].as_str().unwrap().to_owned();
    assert_ne!(went_on, "r1");
    let parent = saved_message(&nektar, "chat", &went_on).await["parent"].clone();
    assert_eq!(parent, "n1");
    // one that names the reply before, as a page that hasn't heard yet does
    let late = steer_with(&nektar, "n2", "r1", json!({"steer": false})).await;
    assert_eq!(late["after"], went_on.as_str());
    let stopped = call(&nektar, "POST", &format!("/turns/{turn}/stop"), None, &PAGE).await;
    assert_eq!(stopped.status, 204);
    let events = followed(&nektar, &turn).await;
    assert!(next_of(&events).is_none());
    all_quiet(&nektar).await;
    let last = saved_message(&nektar, "chat", &went_on).await;
    assert_eq!(last["finish"], "aborted");
    let held = queue_of(&nektar, "chat").await;
    assert_eq!(held[0]["id"], "n2");
    assert_eq!(held[0]["held"], true);
}

/// Sends queued message `id` now.
async fn send_it_now(nektar: &Nektar, id: &str) {
    let sent = call(nektar, "POST", &format!("/queue/{id}/send"), None, &PAGE).await;
    assert_eq!(sent.status, 204, "{}", sent.text());
}

/// Starts a turn asked to answer slowly, a piece every `pace` ms.
async fn start_slow(nektar: &Nektar, pace: u64) -> String {
    nektar.flm.set_delay(Duration::from_millis(pace));
    let settings = json!({"model": STEERED_WITH, "web": true});
    let start = turn_request("chat", question("q1", None, "slow please"), "r1", settings);
    let started = call(nektar, "POST", "/turns", Some(start), &PAGE).await;
    assert_eq!(started.status, 200, "{}", started.text());
    started.json()["turn"].as_str().unwrap().to_owned()
}

#[tokio::test]
async fn a_message_sent_now_cuts_the_text_short_and_the_model_goes_on_from_there() {
    let (nektar, _pages) = steerable().await;
    let _held = nektar.flm.hold_answer(100);
    let turn = start_slow(&nektar, 20).await;
    once_saved(&nektar, "chat", "r1", |r| {
        r["content"].as_str().is_some_and(|c| c.starts_with('x'))
    })
    .await;
    steer_with(&nektar, "w", "r1", json!({"steer": false})).await;
    steer_with(&nektar, "n1", "r1", json!({"steer": false})).await;
    nektar.flm.set_delay(Duration::ZERO);
    send_it_now(&nektar, "n1").await;

    let events = followed(&nektar, &turn).await;
    let steers = steers_of(&events);
    assert_eq!(steers.len(), 1);
    assert_eq!(steers[0]["messages"].as_array().unwrap().len(), 1);
    assert_eq!(steers[0]["messages"][0]["id"], "n1");
    let went_on = steers[0]["reply"]["id"].as_str().unwrap();
    // what it had written stays, and is what the model goes on from
    let ended = saved_message(&nektar, "chat", "r1").await;
    assert_eq!(ended["finish"], "steered");
    let text = ended["content"].as_str().unwrap();
    assert!(!text.is_empty() && text.len() < 200, "{text}");
    let sent = nektar.flm.requests();
    let steered = sent
        .iter()
        .find(|r| {
            let messages = r["messages"].as_array().unwrap();
            messages.last().unwrap()["content"] == "Steer n1"
        })
        .unwrap();
    let messages = steered["messages"].as_array().unwrap();
    let before = &messages[messages.len() - 2];
    assert_eq!(before["role"], "assistant");
    assert_eq!(before["content"], text);
    assert!(before.get("reasoning_content").is_none());

    // nothing was stopped, so the other message isn't held: it is sent after the reply
    let next = next_of(&events).expect("the one that waited");
    assert_eq!(next["question"]["id"], "w");
    assert_eq!(next["question"]["parent"], went_on);
    let last = saved_message(&nektar, "chat", went_on).await;
    assert_eq!(last["finish"], "stop");
    all_quiet(&nektar).await;
}

#[tokio::test]
async fn a_message_sent_before_the_reply_has_begun_is_read_with_the_question() {
    let (nektar, _pages) = steerable().await;
    let _held = nektar.flm.hold_answer(0);
    let turn = start_slow(&nektar, 0).await;
    flm_asked(&nektar).await;
    steer_with(&nektar, "n1", "r1", json!({})).await;
    send_it_now(&nektar, "n1").await;
    let events = followed(&nektar, &turn).await;
    assert_eq!(steers_of(&events).len(), 1);
    assert_eq!(
        last_sent(&nektar),
        [("user".to_owned(), "slow please\n\nSteer n1".to_owned())]
    );
    assert_eq!(saved_message(&nektar, "chat", "r1").await["content"], "");
}

#[tokio::test]
async fn a_message_sent_now_stops_the_code_going_on_and_the_next_run_starts_afresh() {
    let dir = tempfile::tempdir().unwrap();
    let nektar = sandboxed(dir.path()).await;
    let run = |code: &str| ("run", json!({"language": "python", "code": code}));
    let started = dir.path().join("started");
    let long = format!(
        "import time\nopen({:?}, 'w').close()\ntime.sleep(60)",
        started.display().to_string()
    );
    nektar.flm.call_tools(&[run(&long), run("print('second')")]);
    nektar.flm.call_tools(&[run("print('third')")]);
    let settings = json!({"model": STEERED_WITH});
    let start = turn_request("chat", question("q1", None, "Run it."), "r1", settings);
    let answer = call(&nektar, "POST", "/turns", Some(start), &PAGE).await;
    let turn = answer.json()["turn"].as_str().unwrap().to_owned();
    eventually("the code runs", async || started.exists()).await;
    let settings = json!({"settings": {"model": STEERED_WITH, "web": false}});
    steer_with(&nektar, "n1", "r1", settings).await;
    let asked = std::time::Instant::now();
    send_it_now(&nektar, "n1").await;
    let events = followed(&nektar, &turn).await;
    assert!(asked.elapsed() < Duration::from_secs(20));
    assert_eq!(steers_of(&events).len(), 1);

    // the first run stopped, the second never begun
    let ended = saved_message(&nektar, "chat", "r1").await;
    let steps = ended["steps"].as_array().unwrap();
    assert_eq!(steps.len(), 1);
    assert_eq!(steps[0]["state"], "stopped");
    // and the one after, in a sandbox of its own, not behind the code that was going on
    let reply = ended_reply(&events);
    assert_eq!(reply["steps"][0]["state"], "ok", "{reply}");
    assert_eq!(reply["steps"][0]["stdout"], "third\n");
    let log = fs::read_to_string(dir.path().join("podman/log")).unwrap();
    let begun = log
        .lines()
        .filter(|l| l.starts_with("run --detach"))
        .count();
    assert_eq!(begun, 2, "{log}");
    let told = tool_answers(&nektar);
    assert!(
        told[0].starts_with("Interrupted: the user sent a message before this was done"),
        "{}",
        told[0]
    );
    assert!(told[0].contains("The sandbox was restarted"));
    assert_eq!(told[1], NOT_RUN);
}

#[tokio::test]
async fn a_message_sent_now_waits_for_the_context_s_summary() {
    let (nektar, _pages) = steerable().await;
    let mut start = long_conversation(&nektar).await;
    start["settings"]["web"] = json!(true);
    // the summary is a slow answer, which is held
    start["question"]["content"] = json!("slow please");
    let (chat, first) = (start["conversation"].clone(), start["reply"].clone());
    let model = start["settings"]["model"].clone();
    let slow = json!({"id": "q1", "parent": null, "created": 1, "role": "user",
        "content": format!("slow {}", "a".repeat(40_000))});
    let path = "/store/conversations/long/messages/q1";
    let put = call(&nektar, "PUT", path, Some(slow), &PAGE).await;
    assert_eq!(put.status, 204);
    nektar.flm.set_delay(Duration::ZERO);
    let held = nektar.flm.hold_answer(1);
    let started = call(&nektar, "POST", "/turns", Some(start), &PAGE).await;
    assert_eq!(started.status, 200, "{}", started.text());
    let turn = started.json()["turn"].as_str().unwrap().to_owned();
    flm_asked(&nektar).await;
    let steer = json!({"conversation": chat, "message": {
        "id": "n1", "after": first, "content": "Steer n1", "skill": null, "steer": true,
        "settings": {"model": model, "web": true},
    }});
    let queued = call(&nektar, "POST", "/queue", Some(steer), &PAGE).await;
    assert_eq!(queued.status, 200, "{}", queued.text());
    send_it_now(&nektar, "n1").await;
    drop(held);
    let events = followed(&nektar, &turn).await;
    let at = |kind: &str| events.iter().position(|e| e["type"] == kind);
    assert!(at("summary").expect("the summary, whole") < at("steer").unwrap());
    let reply = ended_reply(&events);
    assert_eq!(reply["finish"], "stop", "{reply}");
    let sent = last_with_tools(&nektar).to_string();
    assert_eq!(sent.matches("Steer n1").count(), 1);
}

#[tokio::test]
async fn a_message_the_turn_cannot_take_stops_the_reply_when_sent_now() {
    let (nektar, _pages) = steerable().await;
    let _held = nektar.flm.hold_answer(100);
    let turn = start_slow(&nektar, 20).await;
    once_saved(&nektar, "chat", "r1", |r| r["content"] != "").await;
    steer_with(&nektar, "w", "r1", json!({"steer": false})).await;
    let other = json!({"settings": {"model": "gemma4:12b", "web": true}});
    steer_with(&nektar, "n1", "r1", other).await;
    nektar.flm.set_delay(Duration::ZERO);
    send_it_now(&nektar, "n1").await;
    let events = followed(&nektar, &turn).await;
    assert!(steers_of(&events).is_empty());
    assert_eq!(
        saved_message(&nektar, "chat", "r1").await["finish"],
        "aborted"
    );
    assert_eq!(next_of(&events).unwrap()["question"]["id"], "n1");
    all_quiet(&nektar).await;
    let held = queue_of(&nektar, "chat").await;
    assert_eq!(
        (held[0]["id"].as_str(), held[0]["held"].as_bool()),
        (Some("w"), Some(true))
    );
}

#[tokio::test]
async fn a_queued_edit_is_sent_beside_the_question_it_edits_and_the_rest_follow_it() {
    let nektar = nektar().await;
    nektar.flm.set_delay(Duration::ZERO);
    let held = nektar.flm.hold_answer(1);
    let turn = start_turn(&nektar, "chat", "q1", "r1").await;
    let edit = json!({
        "conversation": {"id": "chat", "title": "Queue", "created": 1, "updated": 1, "promptId": null},
        "message": {
            "id": "e1", "after": "r1", "edits": "q1", "content": "Fast, please", "skill": null,
            "settings": {"model": "qwen3:0.6b"},
        },
    });
    let queued = call(&nektar, "POST", "/queue", Some(edit), &PAGE).await;
    assert_eq!(queued.status, 200, "{}", queued.text());
    assert_eq!(queued.json()["edits"], "q1");
    assert_eq!(enqueue(&nektar, "chat", "n1", Some("r1")).await.status, 200);
    drop(held);

    let events = followed(&nektar, &turn).await;
    let next = next_of(&events).expect("the edit runs next");
    assert_eq!(next["question"]["id"], "e1");
    assert_eq!(next["question"]["parent"], Value::Null);
    assert_eq!(next["question"]["content"], "Fast, please");
    let r_e1 = next["reply"]["id"].as_str().unwrap().to_owned();

    let events = followed(&nektar, next["turn"].as_str().unwrap()).await;
    let next = next_of(&events).expect("the message queued after it runs next");
    assert_eq!(next["question"]["id"], "n1");
    assert_eq!(next["question"]["parent"], r_e1.as_str());
    followed(&nektar, next["turn"].as_str().unwrap()).await;
    all_quiet(&nektar).await;
    // both versions of the question are kept, and the chat shows the new one
    let detail = call(&nektar, "GET", "/store/conversations/chat", None, &PAGE)
        .await
        .json();
    assert_eq!(detail["leaf"], next["reply"]["id"]);
    let r1 = finished_reply(&nektar, "chat", "r1").await;
    assert_eq!(r1["parent"], "q1");
}

/// A turn in `conversation` whose conversation asks for reasoning at `level` (none: as Settings
/// say), on `model`; its reply once written.
async fn turn_at(nektar: &Nektar, conversation: &str, level: Option<&str>, model: &str) -> Value {
    let mut start = turn_request(
        conversation,
        question("q1", None, "Hi"),
        "r1",
        json!({"model": model}),
    );
    start["conversation"]["reasoning"] = json!(level);
    let started = call(nektar, "POST", "/turns", Some(start), &PAGE).await;
    assert_eq!(started.status, 200, "{}", started.text());
    let reply = finished_reply(nektar, conversation, "r1").await;
    // the model is asked for its title too, which is not to count among a later turn's requests
    all_quiet(nektar).await;
    reply
}

#[tokio::test]
async fn a_chat_s_level_goes_to_flm_in_its_names_and_its_default_is_sent_as_what_it_is() {
    let nektar = nektar().await;
    // the turn's own request, not the title's after it
    let sent_at = |before: usize| nektar.flm.requests()[before].clone();
    // Qwen 3 on FLM thinks on and off: no level of its own
    let before = nektar.flm.requests().len();
    let reply = turn_at(&nektar, "off", Some("none"), "qwen3:0.6b").await;
    let sent = sent_at(before);
    assert_eq!(
        (sent["think"].clone(), sent.get("reasoning_effort")),
        (json!(false), None)
    );
    assert!(sent.get("reasoning").is_none());
    assert_eq!(reply["stats"]["reasoning"], json!({"level": "none"}));
    // none kept: Settings' default, here the old on/off setting's off
    let settings = json!({"reason": false});
    call(&nektar, "PUT", "/store/settings", Some(settings), &PAGE).await;
    let before = nektar.flm.requests().len();
    turn_at(&nektar, "old", None, "qwen3:0.6b").await;
    assert_eq!(sent_at(before)["think"], false);
    // the model's default: FLM keeps the last level sent, so it's sent as the one it is
    call(
        &nektar,
        "PUT",
        "/store/settings",
        Some(json!({"reasoning": "default"})),
        &PAGE,
    )
    .await;
    let before = nektar.flm.requests().len();
    let reply = turn_at(&nektar, "default", None, "qwen3:0.6b").await;
    assert_eq!(sent_at(before)["think"], true);
    assert_eq!(reply["stats"]["reasoning"], json!({"level": "high"}));
}

#[tokio::test]
async fn llama_cpp_gets_the_template_s_level_and_a_level_it_hasn_t_is_clamped_in_the_stats() {
    let (nektar, llama) = nektar_with_llama(Options::default()).await;
    llama.set_template_caps(
        "qwen3-4b",
        json!({"reasoning_effort_levels": ["low", "high", "xhigh"],
               "reasoning_effort_rejected": ["minimal", "medium", "max"]}),
        Some("high"),
    );
    // not loaded yet: its levels are asked once it is, before the request goes
    let reply = turn_at(&nektar, "chat", Some("medium"), "qwen3-4b").await;
    assert_eq!(reply["finish"], "stop", "{reply}");
    // the turn's own request, not the title's after it
    let sent = llama.requests()[0].clone();
    assert_eq!(sent["reasoning_effort"], "low");
    assert_eq!(sent["chat_template_kwargs"]["enable_thinking"], true);
    assert_eq!(
        reply["stats"]["reasoning"],
        json!({"level": "low", "asked": "medium"})
    );
    assert_eq!(llama.props_asked(), ["qwen3-4b"]);
    // and the chat keeps what it asked for: the model is global
    let detail = call(&nektar, "GET", "/store/conversations/chat", None, &PAGE)
        .await
        .json();
    assert_eq!(detail["reasoning"], "medium");
}

/// The stand-in llama-server's model with an 8k context, given levels of its own.
async fn llama_with_levels() -> (Nektar, FakeLlama) {
    let (nektar, llama) = nektar_with_llama(Options::default()).await;
    llama.set_template_caps(
        "gemma-4-26b-a4b",
        json!({"reasoning_effort_levels": ["low", "medium", "high"]}),
        Some("high"),
    );
    (nektar, llama)
}

#[tokio::test]
async fn a_thinking_round_on_llama_cpp_leaves_its_answer_room_before_the_context_ends() {
    let (nektar, llama) = llama_with_levels().await;
    let reply = turn_at(&nektar, "chat", Some("high"), "gemma-4-26b-a4b").await;
    assert_eq!(reply["finish"], "stop", "{reply}");
    let sent = llama.requests()[0].clone();
    assert!(sent.get("reasoning_room").is_none());
    assert_eq!(sent["reasoning_budget_message"], "Time to answer.");
    let budget = sent["reasoning_budget_tokens"].as_u64().unwrap();
    let most = sent["max_tokens"].as_u64().unwrap();
    // the budget, the closing line and the answer's reserve, within the context
    let reserve = most - budget - 16;
    assert!((2048..=8192).contains(&reserve), "{sent}");
    assert!(most < 8192 && budget > 1024, "{sent}");

    // a set output limit is the answer's reserve
    let mut start = turn_request(
        "limit",
        question("q1", None, "Hi"),
        "r1",
        json!({"model": "gemma-4-26b-a4b", "maxTokens": 1500}),
    );
    start["conversation"]["reasoning"] = json!("high");
    let before = llama.requests().len();
    call(&nektar, "POST", "/turns", Some(start), &PAGE).await;
    finished_reply(&nektar, "limit", "r1").await;
    let sent = llama.requests()[before].clone();
    let budget = sent["reasoning_budget_tokens"].as_u64().unwrap();
    assert_eq!(
        sent["max_tokens"].as_u64().unwrap(),
        budget + 16 + 1500,
        "{sent}"
    );
}

#[tokio::test]
async fn a_round_left_too_little_room_to_think_answers_without_thinking() {
    let (nektar, llama) = llama_with_levels().await;
    // about 2,800 tokens of room are left: the answer's 2,048, and not enough to think in
    let mut start = stored_conversation(&nektar, 8000, None).await;
    start["settings"]["model"] = json!("gemma-4-26b-a4b");
    start["conversation"]["reasoning"] = json!("high");
    let started = call(&nektar, "POST", "/turns", Some(start), &PAGE).await;
    assert_eq!(started.status, 200, "{}", started.text());
    let reply = finished_reply(&nektar, "long", "a2").await;
    assert_eq!(reply["finish"], "stop", "{reply}");
    let sent = llama.requests()[0].clone();
    // the prompt begins as the rounds before it did, so the runner's cache still matches
    assert_eq!(sent["reasoning_budget_tokens"], 0, "{sent}");
    assert_eq!(sent["reasoning_effort"], "high");
    assert_eq!(sent["chat_template_kwargs"]["enable_thinking"], true);
    assert_eq!(
        reply["stats"]["reasoning"],
        json!({"level": "high", "skipped": true})
    );
}

#[tokio::test]
async fn suggestions_on_llama_cpp_keep_the_turns_prompt_and_do_not_think() {
    let (nektar, llama) = llama_with_levels().await;
    let prompt = json!({"name": "Suggesting", "text": "Be brief.", "updated": 5, "suggest": true});
    call(&nektar, "PUT", "/store/prompts/s", Some(prompt), &PAGE).await;
    let mut start = turn_request(
        "chat",
        question("q1", None, "Hi"),
        "r1",
        json!({"model": "gemma-4-26b-a4b"}),
    );
    start["conversation"]["promptId"] = json!("s");
    start["conversation"]["reasoning"] = json!("high");
    let events = whole_turn(&nektar, start).await;
    assert!(events.last().unwrap()["fields"]["suggestions"].is_array());

    let requests = llama.requests();
    let (turn, asked) = (&requests[0], requests.last().unwrap());
    // what a template writes the prompt from: the level, whether to think, the tools
    for field in ["reasoning_effort", "chat_template_kwargs", "tools"] {
        assert_eq!(asked.get(field), turn.get(field), "{field}");
    }
    let sent = turn["messages"].as_array().unwrap();
    let messages = asked["messages"].as_array().unwrap();
    assert_eq!(&messages[..sent.len()], &sent[..]);
    let thought = &finished_reply(&nektar, "chat", "r1").await["reasoning"];
    assert!(thought.is_string());
    assert_eq!(&messages[sent.len()]["reasoning_content"], thought);
    assert_eq!(asked["reasoning_budget_tokens"], 0);
    assert_eq!(asked["max_tokens"], 1024);
}

#[tokio::test]
async fn a_llama_cpp_model_told_to_write_no_calls_has_their_token_forbidden() {
    let (nektar, llama) = llama_with_levels().await;
    let mut body = json!({"model": "gemma-4-26b-a4b", "stream": false,
        "messages": [{"role": "user", "content": "Write a note."}],
        "tools": [{"type": "function", "function": {"name": "run", "parameters": {}}}],
        "tool_choice": "none", "forbid_calls": true});
    let sent = async |body: &Value| {
        let path = "/v1/chat/completions";
        let reply = call(&nektar, "POST", path, Some(body.clone()), &PAGE).await;
        assert_eq!(reply.status, 200, "{}", reply.text());
        llama.requests().pop().unwrap()
    };
    let asked = sent(&body).await;
    // only the mark that is one token: the pieces of the other are in other words too
    let forbidden = json!([[fake_flm::CALL_TOKEN, false]]);
    assert_eq!(asked["logit_bias"], forbidden);
    assert!(asked.get("forbid_calls").is_none());
    // the prompt is made of the same, for the runner's cache
    assert_eq!(asked["tools"], body["tools"]);

    body["forbid_calls"] = json!(false);
    let asked = sent(&body).await;
    assert!(asked.get("logit_bias").is_none() && asked.get("forbid_calls").is_none());
}

#[tokio::test]
async fn a_remote_api_gets_the_level_as_reasoning_effort() {
    let (nektar, api) = nektar_with_remote().await;
    let mut body = remote_chat("reasoner-fake");
    body["reasoning"] = json!("xhigh");
    let reply = call(&nektar, "POST", "/v1/chat/completions", Some(body), &[]).await;
    assert_eq!(reply.status, 200, "{}", reply.text());
    let sent = api.requests().last().cloned().unwrap();
    assert_eq!(sent["reasoning_effort"], "xhigh");
    assert!(sent.get("reasoning").is_none());
    // the model's own: nothing
    let mut body = remote_chat("reasoner-fake");
    body["reasoning"] = json!("default");
    call(&nektar, "POST", "/v1/chat/completions", Some(body), &[]).await;
    assert!(
        api.requests()
            .last()
            .unwrap()
            .get("reasoning_effort")
            .is_none()
    );
}

#[tokio::test]
async fn a_level_a_remote_model_refuses_is_dropped_for_it_and_the_chat_is_told() {
    let (nektar, api) = nektar_with_remote().await;
    let caps_of = async |id: &str| {
        let list = call(&nektar, "GET", "/v1/models", None, &[]).await.json();
        let model = list["data"]
            .as_array()
            .unwrap()
            .iter()
            .find(|m| m["id"] == id)
            .cloned();
        model.unwrap()["reasoning"].clone()
    };
    assert_eq!(caps_of("reasoner-fake").await["off"], true);
    // it takes low but not none: asked again without the level
    let reply = turn_at(&nektar, "chat", Some("none"), "reasoner-fake").await;
    assert_eq!(reply["finish"], "stop", "{reply}");
    let sent: Vec<Option<Value>> = api
        .requests()
        .iter()
        .map(|r| r.get("reasoning_effort").cloned())
        .collect();
    assert_eq!(sent[..2], [Some(json!("none")), None]);
    assert_eq!(
        reply["stats"]["reasoning"],
        json!({"level": "default", "asked": "none"})
    );
    let caps = caps_of("reasoner-fake").await;
    assert_eq!(
        (caps["off"].clone(), caps["levels"].clone()),
        (json!(false), json!(["low", "medium", "high"]))
    );
    // and the next goes without it at once (once the turn has asked for the chat's title)
    all_quiet(&nektar).await;
    let before = api.requests().len();
    let mut body = remote_chat("reasoner-fake");
    body["reasoning"] = json!("none");
    call(&nektar, "POST", "/v1/chat/completions", Some(body), &[]).await;
    assert_eq!(api.requests().len(), before + 1);
    assert!(
        api.requests()
            .last()
            .unwrap()
            .get("reasoning_effort")
            .is_none()
    );

    // a model that doesn't take the field at all doesn't reason, as far as Nektar can tell
    let mut body = remote_chat("gpt-fake");
    body["reasoning"] = json!("high");
    let reply = call(&nektar, "POST", "/v1/chat/completions", Some(body), &[]).await;
    assert_eq!(reply.status, 200, "{}", reply.text());
    assert_eq!(caps_of("gpt-fake").await["kind"], "none");
}

#[tokio::test]
async fn a_queued_message_takes_the_level_its_chat_has_when_it_is_sent() {
    let nektar = nektar().await;
    nektar.flm.set_delay(Duration::ZERO);
    let held = nektar.flm.hold_answer(1);
    let turn = start_turn(&nektar, "chat", "q1", "r1").await;
    // queued as the page did before there were levels: its settings say reasoning is on
    let asked = json!({
        "conversation": {"id": "chat", "title": "Queue", "created": 1, "updated": 1, "promptId": null},
        "message": {"id": "n1", "after": "q1", "content": "Queued", "skill": null,
                    "settings": {"model": "qwen3:0.6b", "reasoning": true}},
    });
    assert_eq!(
        call(&nektar, "POST", "/queue", Some(asked), &PAGE)
            .await
            .status,
        200
    );
    // the level chosen while it waits
    let meta = json!({"title": "Queue", "created": 1, "updated": 2, "promptId": null, "reasoning": "none"});
    let saved = call(
        &nektar,
        "PUT",
        "/store/conversations/chat",
        Some(meta),
        &PAGE,
    )
    .await;
    assert_eq!(saved.status, 204, "{}", saved.text());
    drop(held);
    let events = followed(&nektar, &turn).await;
    let next = next_of(&events).expect("the queued message runs next");
    let reply = next["reply"]["id"].as_str().unwrap().to_owned();
    let reply = finished_reply(&nektar, "chat", &reply).await;
    assert_eq!(reply["finish"], "stop", "{reply}");
    assert_eq!(reply["stats"]["reasoning"], json!({"level": "none"}));
    assert_eq!(nektar.flm.last().unwrap()["think"], false);
    all_quiet(&nektar).await;
}

#[tokio::test]
async fn a_message_queued_while_nothing_runs_is_sent_at_once_and_a_queue_is_checked() {
    let nektar = nektar().await;
    let plain = [("Content-Type", "application/json")];
    let asked = json!({"conversation": {"id": "c", "title": "Q", "created": 1, "updated": 1, "promptId": null},
                       "message": {"id": "n1", "content": "Hi", "settings": {"model": "qwen3:0.6b"}}});
    let refused = call(&nektar, "POST", "/queue", Some(asked), &plain).await;
    assert_eq!(refused.status, 403);
    let no_model = json!({"conversation": {"id": "c", "title": "Q", "created": 1, "updated": 1, "promptId": null},
                          "message": {"id": "n1", "content": "Hi", "settings": {"model": " "}}});
    let refused = call(&nektar, "POST", "/queue", Some(no_model), &PAGE).await;
    assert_eq!(refused.status, 400);
    assert_eq!(
        enqueue(&nektar, "c", "n0", Some("nowhere")).await.status,
        404
    );

    let queued = enqueue(&nektar, "c", "n1", None).await;
    assert_eq!(queued.status, 200);
    let leaf = once_begun(&nektar, "c").await;
    let reply = finished_reply(&nektar, "c", &leaf).await;
    assert_eq!(reply["parent"], "n1");
    assert_eq!(reply["finish"], "stop");
    assert_eq!(queue_of(&nektar, "c").await, json!([]));
    all_quiet(&nektar).await;
}

#[tokio::test]
async fn a_turn_sends_the_branch_from_its_summary_with_the_prompt_and_the_chosen_skill() {
    let nektar = nektar().await;
    let prompt = json!({"name": "Brief", "text": "Be brief.", "updated": 1});
    call(&nektar, "PUT", "/store/prompts/brief", Some(prompt), &PAGE).await;
    let skill =
        json!({"name": "Haiku", "description": "Poems", "text": "Write in 5-7-5.", "updated": 1});
    call(&nektar, "PUT", "/store/skills/haiku", Some(skill), &PAGE).await;
    let meta =
        json!({"title": "Garden", "created": 1, "updated": 1, "promptId": "brief", "leaf": "a2"});
    call(
        &nektar,
        "PUT",
        "/store/conversations/garden",
        Some(meta),
        &PAGE,
    )
    .await;
    let line = [
        json!({"id": "q1", "parent": null, "created": 1, "role": "user", "content": "What grows in shade?"}),
        json!({"id": "a1", "parent": "q1", "created": 2, "role": "assistant", "content": "Ferns."}),
        json!({"id": "q2", "parent": "a1", "created": 3, "role": "user", "content": "And in sun?",
               "summary": "They talked about shade."}),
        json!({"id": "a2", "parent": "q2", "created": 4, "role": "assistant", "content": ""}),
    ];
    for m in line {
        let path = format!(
            "/store/conversations/garden/messages/{}",
            m["id"].as_str().unwrap()
        );
        assert_eq!(
            call(&nektar, "PUT", &path, Some(m), &PAGE).await.status,
            204
        );
    }
    let mut start = turn_request(
        "garden",
        question("q3", Some("a2"), "Write about it"),
        "a3",
        json!({"model": "qwen3:0.6b", "web": false}),
    );
    start["conversation"]["promptId"] = json!("brief");
    start["skill"] = json!("haiku");
    let started = call(&nektar, "POST", "/turns", Some(start), &PAGE).await;
    assert_eq!(started.status, 200, "{}", started.text());
    let reply = finished_reply(&nektar, "garden", "a3").await;
    assert_eq!(
        reply["skills"],
        json!([{"name": "Haiku", "text": "Write in 5-7-5.", "chosen": true}])
    );

    let sent = nektar.flm.last().unwrap();
    let messages = sent["messages"].as_array().unwrap();
    let system = messages[0]["content"].as_str().unwrap();
    // the skills offered, the prompt, and the summary in place of what came before it
    assert!(
        system.starts_with("Be brief.\n\nThe earlier part of this conversation"),
        "{system}"
    );
    assert!(system.contains("They talked about shade."));
    assert!(system.contains("- Haiku: Poems"));
    assert_eq!(sent["tools"][0]["function"]["name"], "use_skill");
    // from the summary on; the empty reply left out, so the two questions go as one
    assert_eq!(
        messages[1],
        json!({"role": "user", "content": "And in sun?\n\nWrite about it"})
    );
    assert_eq!(
        messages[2]["tool_calls"][0]["function"]["name"],
        "use_skill"
    );
    assert_eq!(messages[3]["role"], "tool");
    assert_eq!(messages.len(), 4);
}

#[tokio::test]
async fn a_skill_changed_since_it_was_loaded_loads_again_when_asked_for() {
    let nektar = nektar().await;
    let save =
        |text: &str| json!({"name": "Haiku", "description": "Poems", "text": text, "updated": 1});
    call(
        &nektar,
        "PUT",
        "/store/skills/haiku",
        Some(save("Write in 5-7-5.")),
        &PAGE,
    )
    .await;
    let meta =
        json!({"title": "Poems", "created": 1, "updated": 1, "promptId": null, "leaf": "a1"});
    call(
        &nektar,
        "PUT",
        "/store/conversations/poems",
        Some(meta),
        &PAGE,
    )
    .await;
    let loaded = json!([{"name": "Haiku", "text": "Write in 5-7-5.", "chosen": false}]);
    for m in [
        json!({"id": "q1", "parent": null, "created": 1, "role": "user", "content": "A poem"}),
        json!({"id": "a1", "parent": "q1", "created": 2, "role": "assistant",
               "content": "Old pond", "skills": loaded}),
    ] {
        let path = format!(
            "/store/conversations/poems/messages/{}",
            m["id"].as_str().unwrap()
        );
        assert_eq!(
            call(&nektar, "PUT", &path, Some(m), &PAGE).await.status,
            204
        );
    }
    let ask = |n: u32, parent: &str| {
        let mut start = turn_request(
            "poems",
            question(&format!("q{n}"), Some(parent), "Another"),
            &format!("a{n}"),
            json!({"model": "qwen3:0.6b"}),
        );
        start["conversation"]["title"] = json!("Poems");
        start
    };
    // the model's answer to the call, in the request after it
    let answered = |nektar: &Nektar| {
        let requests = nektar.flm.requests();
        requests
            .iter()
            .rev()
            .find_map(|r| {
                let last = r["messages"].as_array().unwrap().last().unwrap().clone();
                (last["role"] == "tool").then_some(last["content"].as_str().unwrap().to_owned())
            })
            .unwrap()
    };

    // unchanged: what the model has stands
    nektar.flm.call_tool("use_skill", json!({"name": "Haiku"}));
    let events = whole_turn(&nektar, ask(2, "a1")).await;
    // while the model writes its call, the page is told so
    let phases: Vec<&str> = events
        .iter()
        .filter(|e| e["type"] == "phase")
        .map(|e| e["phase"].as_str().unwrap())
        .collect();
    assert!(phases.contains(&"calling"), "{phases:?}");
    assert_eq!(
        answered(&nektar),
        "The skill \"Haiku\" is already loaded: follow its instructions."
    );
    let reply = finished_reply(&nektar, "poems", "a2").await;
    assert_eq!(reply["skills"], Value::Null);

    // changed: the new instructions, in place of the earlier ones, kept on the reply
    call(
        &nektar,
        "PUT",
        "/store/skills/haiku",
        Some(save("Write in 3-5-3.")),
        &PAGE,
    )
    .await;
    // the turn gives it to the model again before it asks, so asking finds it loaded
    nektar.flm.call_tool("use_skill", json!({"name": "Haiku"}));
    whole_turn(&nektar, ask(3, "a2")).await;
    let first = nektar.flm.requests()[2]["messages"].clone();
    let given = first.as_array().unwrap().last().unwrap()["content"]
        .as_str()
        .unwrap()
        .to_owned();
    assert!(
        given.starts_with("The skill \"Haiku\" has changed since it was loaded earlier"),
        "{given}"
    );
    assert!(given.ends_with("Write in 3-5-3."), "{given}");
    assert_eq!(
        answered(&nektar),
        "The skill \"Haiku\" is already loaded: follow its instructions."
    );
    let reply = finished_reply(&nektar, "poems", "a3").await;
    assert_eq!(
        reply["skills"],
        json!([{"name": "Haiku", "text": "Write in 3-5-3."}])
    );
}

/// Starts a turn and waits for its last event; answers the events.
async fn whole_turn(nektar: &Nektar, start: Value) -> Vec<Value> {
    let started = call(nektar, "POST", "/turns", Some(start), &PAGE).await;
    assert_eq!(started.status, 200, "{}", started.text());
    let turn = started.json()["turn"].as_str().unwrap().to_owned();
    let events = call(nektar, "GET", &format!("/turns/{turn}/events"), None, &PAGE).await;
    turn_events(&events).into_iter().map(|(_, e)| e).collect()
}

/// A turn that asks "Hello" of the model, followed to its end: its events and its reply.
async fn asked_hello(nektar: &Nektar) -> (Vec<Value>, Value) {
    let start = turn_request(
        "chat",
        question("q1", None, "Hello"),
        "r1",
        json!({"model": "qwen3:0.6b"}),
    );
    let events = whole_turn(nektar, start).await;
    let end = events.iter().find(|e| e["type"] == "end").unwrap();
    let reply = end["reply"].clone();
    (events, reply)
}

/// The reply's text and reasoning as a page following `events` has them at the end.
fn as_followed(events: &[Value]) -> (String, String) {
    let (mut content, mut reasoning) = (String::new(), String::new());
    for event in events {
        match event["type"].as_str().unwrap() {
            "content" => content += event["text"].as_str().unwrap(),
            "reasoning" => reasoning += event["text"].as_str().unwrap(),
            "reply" => {
                for (field, text) in [("content", &mut content), ("reasoning", &mut reasoning)] {
                    if let Some(whole) = event["fields"][field].as_str() {
                        whole.clone_into(text);
                    }
                }
            }
            _ => {}
        }
    }
    (content, reasoning)
}

/// How many times the pages were told the model is asked again.
fn retried(events: &[Value]) -> usize {
    let retrying = json!({"type": "phase", "phase": "retrying"});
    events.iter().filter(|e| **e == retrying).count()
}

#[tokio::test]
async fn a_model_call_that_fails_for_now_is_made_again() {
    // each kind of trouble, then a reply
    for faults in [
        [Fault::Status(503, None), Fault::Status(429, Some(0))],
        // broken off in the thinking, and then in the text
        [Fault::Cut(1), Fault::Cut(3)],
        // ended as if that were all
        [Fault::Short(0), Fault::Short(3)],
        [Fault::Said(502), Fault::Not],
    ] {
        let nektar = nektar().await;
        nektar.flm.go_wrong(&faults);
        let (events, reply) = asked_hello(&nektar).await;
        assert_eq!(reply["finish"], "stop", "{reply}");
        assert_eq!(reply.get("error"), None);
        // what the broken tries wrote is gone, here and on the pages
        assert_eq!(reply["content"], "Hello there!");
        assert_eq!(reply["reasoning"], "Let me think.");
        let shown = ("Hello there!".to_owned(), "Let me think.".to_owned());
        assert_eq!(as_followed(&events), shown);
        assert_eq!(
            saved_message(&nektar, "chat", "r1").await["content"],
            "Hello there!"
        );
        let tries = faults.iter().filter(|f| **f != Fault::Not).count();
        assert_eq!(retried(&events), tries);
        // the same request each time
        let sent = nektar.flm.requests();
        for again in &sent[1..=tries] {
            assert_eq!(again, &sent[0]);
        }
    }
}

#[tokio::test]
async fn a_model_call_that_goes_on_failing_ends_the_reply_with_what_it_last_wrote() {
    let nektar = nektar().await;
    nektar.flm.go_wrong(&[Fault::Status(503, None); 4]);
    let (events, reply) = asked_hello(&nektar).await;
    assert_eq!(reply["finish"], "error");
    assert_eq!(reply["error"], "Error: The stand-in says 503");
    assert_eq!(retried(&events), 3);
    assert_eq!(nektar.flm.requests().len(), 4);

    let nektar = self::nektar().await;
    nektar.flm.go_wrong(&[Fault::Short(3); 4]);
    let (_, reply) = asked_hello(&nektar).await;
    assert_eq!(reply["finish"], "error");
    assert_eq!(
        reply["error"],
        "Error: the reply broke off before it was done"
    );
    assert_eq!(reply["content"], "Hello there");
}

#[tokio::test]
async fn a_model_call_that_fails_for_good_isn_t_made_again() {
    for (fault, said) in [
        (Fault::Status(401, None), "The stand-in says 401"),
        (Fault::Said(400), "The stand-in gave up"),
        // llama-server's answer to a request that will never work
        (Fault::Status(500, None), "The stand-in says 500"),
        (
            Fault::Status(429, Some(600)),
            "The stand-in says 429 (it asks to be left alone for 10 minutes)",
        ),
    ] {
        let nektar = nektar().await;
        nektar.flm.go_wrong(&[fault]);
        let (events, reply) = asked_hello(&nektar).await;
        assert_eq!(reply["finish"], "error");
        assert_eq!(reply["error"], format!("Error: {said}"));
        assert_eq!(retried(&events), 0);
    }
}

#[tokio::test]
async fn each_round_of_an_answer_has_its_own_tries() {
    let nektar = nektar().await;
    let busy = Fault::Status(503, None);
    // two before the round that searches, and three before the one that answers
    nektar
        .flm
        .go_wrong(&[busy, busy, Fault::Not, busy, busy, Fault::Cut(20)]);
    nektar.flm.call_tool("search", json!({"query": "bees"}));
    let settings = json!({"model": "qwen3:0.6b", "web": true});
    let start = turn_request("chat", question("q1", None, "slow bees"), "r1", settings);
    nektar.flm.set_delay(Duration::ZERO);
    let events = whole_turn(&nektar, start).await;
    let reply = saved_message(&nektar, "chat", "r1").await;
    assert_eq!(reply["finish"], "stop", "{reply}");
    assert_eq!(reply["content"], "x".repeat(200));
    assert_eq!(retried(&events), 5);
    // the search was made once, and its result sent each time
    assert_eq!(steps_of(&reply, "search").len(), 1);
}

#[tokio::test]
async fn a_reply_waiting_to_try_again_stops_at_once() {
    let nektar = nektar().await;
    nektar.flm.go_wrong(&[Fault::Status(429, Some(50))]);
    let start = turn_request(
        "chat",
        question("q1", None, "Hello"),
        "r1",
        json!({"model": "qwen3:0.6b"}),
    );
    let started = call(&nektar, "POST", "/turns", Some(start), &PAGE).await;
    let turn = started.json()["turn"].as_str().unwrap().to_owned();
    let waits = |event: &Value| event["phase"] == "retrying";
    once_told(&nektar, &turn, "it waits to try again", waits).await;
    let asked = std::time::Instant::now();
    let stopped = call(&nektar, "POST", &format!("/turns/{turn}/stop"), None, &PAGE).await;
    assert_eq!(stopped.status, 204, "{}", stopped.text());
    let events = followed(&nektar, &turn).await;
    assert!(asked.elapsed() < Duration::from_secs(10));
    assert_eq!(retried(&events), 1);
    let reply = saved_message(&nektar, "chat", "r1").await;
    assert_eq!(reply["finish"], "aborted");
    assert_eq!(nektar.flm.requests().len(), 1);
}

#[tokio::test]
async fn a_message_sent_now_is_read_at_once_by_a_reply_waiting_to_try_again() {
    let (nektar, _pages) = steerable().await;
    nektar.flm.go_wrong(&[Fault::Status(429, Some(50))]);
    let turn = start_slow(&nektar, 0).await;
    flm_asked(&nektar).await;
    steer_with(&nektar, "n1", "r1", json!({"steer": false})).await;
    let asked = std::time::Instant::now();
    send_it_now(&nektar, "n1").await;
    let events = followed(&nektar, &turn).await;
    assert!(asked.elapsed() < Duration::from_secs(10));
    assert_eq!(retried(&events), 1);
    let sent = nektar.flm.requests();
    let last = sent[1]["messages"].as_array().unwrap().last().unwrap();
    assert!(last["content"].as_str().unwrap().contains("Steer n1"));
}

#[tokio::test]
async fn a_summary_is_tried_again_too() {
    let nektar = nektar().await;
    let (_, reply) = asked_hello(&nektar).await;
    assert_eq!(reply["finish"], "stop");
    let second = turn_request(
        "chat",
        question("q2", Some("r1"), "And again"),
        "r2",
        json!({"model": "qwen3:0.6b"}),
    );
    whole_turn(&nektar, second).await;
    nektar
        .flm
        .go_wrong(&[Fault::Status(503, None), Fault::Cut(2)]);
    let events = whole_turn(&nektar, summary_request("chat", "compact", None)).await;
    let end = events.iter().find(|e| e["type"] == "end").unwrap();
    assert_eq!(end["summary"], "Hello there!", "{end}");
    assert_eq!(retried(&events), 2);
}

const CIRCLED: &str = "Wait, I'll call the tool for the first one.";
/// The start of what Nektar tells a model that went in circles.
const TOLD_OF_CIRCLES: &str = "(From Nektar, not the user: you wrote the same thing";

/// A turn that asks the stand-in to go in circles, as `ask` says, followed to its end.
async fn asked_to_circle(nektar: &Nektar, ask: &str, settings: Value) -> (Vec<Value>, Value) {
    without_memories(nektar).await;
    nektar.flm.set_delay(Duration::from_millis(2));
    let start = turn_request("chat", question("q1", None, ask), "r1", settings);
    let events = whole_turn(nektar, start).await;
    let reply = saved_message(nektar, "chat", "r1").await;
    (events, reply)
}

#[tokio::test]
async fn a_model_that_thinks_in_circles_once_is_told_so_and_goes_on() {
    let nektar = nektar().await;
    nektar.flm.circle_times(1);
    let settings = json!({"model": "qwen3:0.6b"});
    let (events, reply) = asked_to_circle(&nektar, "Think in circles", settings).await;
    assert_eq!(reply["finish"], "stop", "{reply}");
    assert_eq!(reply.get("error"), None);
    // what it thought in the loop is gone, here and on the pages
    assert_eq!(reply["reasoning"], "Let me think.");
    assert_eq!(reply["content"], "Hello there!");
    let shown = ("Hello there!".to_owned(), "Let me think.".to_owned());
    assert_eq!(as_followed(&events), shown);
    // left before it was done, and told with the question
    assert_eq!(nektar.flm.disconnects(), 1);
    let sent = nektar.flm.requests();
    let messages = sent[1]["messages"].as_array().unwrap();
    assert_eq!(messages.len(), 1);
    let told = messages[0]["content"].as_str().unwrap();
    let start = format!("Think in circles\n\n{TOLD_OF_CIRCLES}");
    assert!(told.starts_with(&start), "{told}");
    // in the request, not the chat
    let asked = saved_message(&nektar, "chat", "q1").await;
    assert_eq!(asked["content"], "Think in circles");
}

#[tokio::test]
async fn a_model_that_writes_in_circles_goes_on_from_the_first_time_it_said_it() {
    let nektar = nektar().await;
    nektar.flm.circle_times(1);
    let settings = json!({"model": "qwen3:0.6b"});
    let (events, reply) = asked_to_circle(&nektar, "Go in circles aloud", settings).await;
    assert_eq!(reply["finish"], "stop", "{reply}");
    let text = format!("{CIRCLED}\n\nHello there!");
    assert_eq!(reply["content"], text);
    // its thinking wasn't the loop, and stays
    let thought = "Let me think.\n\nLet me think.";
    assert_eq!(reply["reasoning"], thought);
    assert_eq!(as_followed(&events), (text, thought.to_owned()));
    let sent = nektar.flm.requests();
    let messages = sent[1]["messages"].as_array().unwrap();
    assert_eq!(messages.len(), 3);
    assert_eq!(
        messages[1],
        json!({"role": "assistant", "content": CIRCLED})
    );
    assert_eq!(messages[2]["role"], "user");
    let told = messages[2]["content"].as_str().unwrap();
    assert!(told.starts_with(TOLD_OF_CIRCLES), "{told}");
}

#[tokio::test]
async fn a_model_in_circles_after_a_tool_call_keeps_what_the_tools_found() {
    let nektar = nektar().await;
    nektar.flm.circle_times(1);
    nektar.flm.call_tool("search", json!({"query": "bees"}));
    let settings = json!({"model": "qwen3:0.6b", "web": true});
    let (_, reply) = asked_to_circle(&nektar, "Think in circles", settings).await;
    assert_eq!(reply["finish"], "stop", "{reply}");
    assert_eq!(reply["content"], "Hello there!");
    assert_eq!(steps_of(&reply, "search").len(), 1);
    let sent = nektar.flm.requests();
    let messages = sent[2]["messages"].as_array().unwrap();
    let [.., result, told] = messages.as_slice() else {
        panic!("a result and what it was told");
    };
    assert_eq!(result["role"], "tool");
    assert_eq!(told["role"], "user");
    let told = told["content"].as_str().unwrap();
    assert!(told.starts_with(TOLD_OF_CIRCLES), "{told}");
}

#[tokio::test]
async fn a_reply_that_goes_round_in_circles_twice_is_stopped() {
    let nektar = nektar().await;
    let settings = json!({"model": "qwen3:0.6b"});
    let (_, reply) = asked_to_circle(&nektar, "Think in circles", settings).await;
    assert_eq!(reply["finish"], "error");
    assert_eq!(
        reply["error"],
        format!(
            "Error: the model went round in circles, writing \"{CIRCLED}\" 6 times in a row, so \
             Nektar stopped it"
        )
    );
    // the second time's thinking stays, and the model was left before it was done, both times
    let reasoning = reply["reasoning"].as_str().unwrap();
    assert!(reasoning.starts_with("Let me think."));
    assert_eq!(reasoning.matches(CIRCLED).count(), 6);
    assert_eq!(reply["content"], "");
    assert_eq!(nektar.flm.requests().len(), 2);
    assert_eq!(nektar.flm.disconnects(), 2);
}

fn summary_request(conversation: &str, kind: &str, message: Option<&str>) -> Value {
    json!({
        "conversation": {"id": conversation, "title": "Turns", "created": 1, "updated": 1, "promptId": null},
        "kind": kind,
        "message": message,
        "settings": {"model": "qwen3:0.6b"},
    })
}

#[tokio::test]
async fn a_message_is_the_user_s_or_the_assistant_s() {
    let nektar = nektar().await;
    for (role, status) in [
        ("user", 404),
        ("assistant", 404),
        ("system", 400),
        ("tool", 400),
    ] {
        let message = json!({"parent": null, "created": 1, "role": role, "content": "Hi"});
        let reply = call(
            &nektar,
            "PUT",
            "/store/conversations/none/messages/m1",
            Some(message),
            &PAGE,
        )
        .await;
        // one with a role the store keeps gets as far as its conversation, which isn't there
        assert_eq!(reply.status, status, "{role}: {}", reply.text());
    }
}

#[tokio::test]
async fn a_first_reply_names_the_conversation_and_summaries_are_written_on_request() {
    let nektar = nektar().await;
    let events = whole_turn(
        &nektar,
        turn_request(
            "chat",
            question("q1", None, "Hi"),
            "r1",
            json!({"model": "qwen3:0.6b"}),
        ),
    )
    .await;
    // after the reply's end: the title the model gave
    let types: Vec<&str> = events.iter().map(|e| e["type"].as_str().unwrap()).collect();
    assert_eq!(&types[types.len() - 2..], ["end", "title"]);
    assert_eq!(events.last().unwrap()["title"], "Hello there!");
    let asked = nektar.flm.last().unwrap();
    assert!(
        asked["messages"][2]["content"]
            .as_str()
            .unwrap()
            .starts_with("Write a title")
    );
    let detail = call(&nektar, "GET", "/store/conversations/chat", None, &PAGE)
        .await
        .json();
    assert_eq!(detail["title"], "Hello there!");

    // a second question, then "Summarize now": what comes before it, kept on it
    let q2 = json!({"id": "q2", "parent": "r1", "created": 9, "role": "user", "content": "More"});
    call(
        &nektar,
        "PUT",
        "/store/conversations/chat/messages/q2",
        Some(q2),
        &PAGE,
    )
    .await;
    let leaf = json!({"title": "Hello there!", "created": 1, "updated": 9, "promptId": null, "leaf": "q2"});
    call(
        &nektar,
        "PUT",
        "/store/conversations/chat",
        Some(leaf),
        &PAGE,
    )
    .await;
    let events = whole_turn(&nektar, summary_request("chat", "compact", None)).await;
    assert_eq!(events[0], json!({"type": "phase", "phase": "summarizing"}));
    assert!(
        events.contains(&json!({"type": "summary", "message": "q2", "summary": "Hello there!"}))
    );
    assert_eq!(
        events.last().unwrap(),
        &json!({"type": "end", "summary": "Hello there!"})
    );
    let asked = nektar.flm.last().unwrap();
    let messages = asked["messages"].as_array().unwrap();
    assert_eq!(messages[0], json!({"role": "user", "content": "Hi"}));
    assert!(
        messages[2]["content"]
            .as_str()
            .unwrap()
            .starts_with("Summarize the conversation")
    );
    assert_eq!(asked["temperature"], 0.2);
    assert_eq!(
        saved_message(&nektar, "chat", "q2").await["summary"],
        "Hello there!"
    );
    // and nothing new to summarize after it
    let again = call(
        &nektar,
        "POST",
        "/turns",
        Some(summary_request("chat", "compact", None)),
        &PAGE,
    );
    assert_eq!(again.await.status, 400);

    // a summary for a fork is only answered
    let events = whole_turn(&nektar, summary_request("chat", "summary", Some("r1"))).await;
    assert_eq!(events.last().unwrap()["summary"], "Hello there!");
    assert!(
        saved_message(&nektar, "chat", "r1")
            .await
            .get("summary")
            .is_none()
    );
    let first = call(
        &nektar,
        "POST",
        "/turns",
        Some(summary_request("chat", "summary", Some("q1"))),
        &PAGE,
    );
    assert_eq!(first.await.status, 400);
}

#[tokio::test]
async fn a_prompt_that_asks_for_them_has_the_model_suggest_replies_after_each_reply() {
    let nektar = nektar().await;
    let prompt = json!({"name": "Suggesting", "text": "Be brief.", "updated": 5, "suggest": true});
    call(&nektar, "PUT", "/store/prompts/s", Some(prompt), &PAGE).await;
    let listed = call(&nektar, "GET", "/store/prompts", None, &PAGE)
        .await
        .json();
    assert_eq!(listed[0]["suggest"], true);
    assert_eq!(listed[0]["suggestPrompt"], "");

    let mut start = turn_request(
        "chat",
        question("q1", None, "Hi"),
        "r1",
        json!({"model": "qwen3:0.6b"}),
    );
    start["conversation"]["promptId"] = json!("s");
    let events = whole_turn(&nektar, start.clone()).await;
    // after the reply's end and the title: the suggestions, one a line of the model's answer
    let types: Vec<&str> = events.iter().map(|e| e["type"].as_str().unwrap()).collect();
    assert_eq!(&types[types.len() - 3..], ["end", "title", "reply"]);
    let suggestions = json!(["Hello there!"]);
    assert_eq!(
        events.last().unwrap()["fields"],
        json!({"suggestions": suggestions})
    );
    assert_eq!(
        saved_message(&nektar, "chat", "r1").await["suggestions"],
        suggestions
    );
    // asked after the reply, the turn's request first, so the runner's cached prompt still
    // matches: short
    let asked = nektar.flm.last().unwrap();
    let messages = asked["messages"].as_array().unwrap();
    let requests = nektar.flm.requests();
    let turn = requests
        .iter()
        .find(|r| r["messages"].as_array().unwrap().last().unwrap()["content"] == "Hi")
        .unwrap();
    let sent = turn["messages"].as_array().unwrap();
    assert_eq!(&messages[..sent.len()], &sent[..]);
    assert_eq!(
        messages[sent.len()],
        json!({"role": "assistant", "content": "Hello there!"})
    );
    let ask = messages[sent.len() + 1]["content"].as_str().unwrap();
    assert!(ask.starts_with("Suggest 3 to 5 short messages"), "{ask}");
    assert_eq!(asked["max_tokens"], 1024);

    // steered by the prompt's own text, when it has one
    let prompt = json!({"name": "Suggesting", "text": "Be brief.", "updated": 6, "suggest": true, "suggestPrompt": "Two, please."});
    call(&nektar, "PUT", "/store/prompts/s", Some(prompt), &PAGE).await;
    let mut again = turn_request(
        "chat",
        question("q2", Some("r1"), "More"),
        "r2",
        json!({"model": "qwen3:0.6b"}),
    );
    again["conversation"]["promptId"] = json!("s");
    let events = whole_turn(&nektar, again.clone()).await;
    assert_eq!(events.last().unwrap()["fields"]["suggestions"], suggestions);
    let asked = nektar.flm.last().unwrap();
    let ask = asked["messages"].as_array().unwrap().last().unwrap()["content"]
        .as_str()
        .unwrap()
        .to_owned();
    assert!(ask.starts_with("Two, please.\n\n"), "{ask}");
    // the next turn's request has nothing of the ask before it, nor of the suggestions: only
    // the exchanges themselves
    let next = nektar
        .flm
        .requests()
        .into_iter()
        .find(|r| r["messages"].as_array().unwrap().last().unwrap()["content"] == "More")
        .unwrap();
    let sent = serde_json::to_string(&next["messages"]).unwrap();
    assert!(!sent.contains("Suggest 3 to 5"), "{sent}");
    assert!(!sent.contains("each on a line of its own"), "{sent}");
    assert_eq!(next["messages"].as_array().unwrap().len(), 4, "{sent}");

    // none from a prompt that doesn't ask for them
    let prompt = json!({"name": "Quiet", "text": "Be brief.", "updated": 7});
    call(&nektar, "PUT", "/store/prompts/s", Some(prompt), &PAGE).await;
    let mut quiet = turn_request(
        "chat",
        question("q3", Some("r2"), "Thanks"),
        "r3",
        json!({"model": "qwen3:0.6b"}),
    );
    quiet["conversation"]["promptId"] = json!("s");
    let events = whole_turn(&nektar, quiet).await;
    assert_eq!(events.last().unwrap()["type"], "end");
    assert!(
        saved_message(&nektar, "chat", "r3")
            .await
            .get("suggestions")
            .is_none()
    );
}

#[tokio::test]
async fn a_prompt_s_slots_are_filled_in_for_each_turn_and_its_title() {
    let nektar = nektar().await;
    let put = |path: &'static str, body: Value| call(&nektar, "PUT", path, Some(body), &PAGE);
    put("/store/projects/garden", json!({"name": "Garden"})).await;
    put(
        "/store/projects/beds",
        json!({"name": "Beds", "parent": "garden"}),
    )
    .await;
    let text = "{{current_date_iso}}|{{ model }}|{{chat_title}}|{{project}}|{{user}}|{{tools}}";
    let prompt = json!({"name": "Slots", "text": text, "updated": 5});
    put("/store/prompts/slots", prompt).await;

    let mut start = turn_request(
        "chat",
        question("q1", None, "Hi"),
        "r1",
        json!({"model": "qwen3:0.6b", "web": true}),
    );
    start["conversation"]["promptId"] = json!("slots");
    start["conversation"]["projectId"] = json!("beds");
    whole_turn(&nektar, start).await;
    let requests = nektar.flm.requests();
    let turn = requests
        .iter()
        .find(|r| r["messages"].as_array().unwrap().last().unwrap()["content"] == "Hi")
        .unwrap();
    // the prompt, then what the tools say
    let sent = turn["messages"][0]["content"].as_str().unwrap();
    let (system, _) = sent.split_once("\n\n").unwrap();
    let parts: Vec<&str> = system.split('|').collect();
    // the date as 2026-12-18
    let date: Vec<&str> = parts[0].split('-').collect();
    let lengths: Vec<usize> = date.iter().map(|d| d.len()).collect();
    assert_eq!(lengths, [4, 2, 2], "{system}");
    assert!(
        parts[0].chars().all(|c| c.is_ascii_digit() || c == '-'),
        "{system}"
    );
    // a slot of another name is sent as written; the tools are what Settings give a turn
    assert_eq!(
        &parts[1..5],
        ["qwen3:0.6b", "Turns", "Garden / Beds", "{{user}}"],
        "{system}"
    );
    assert_eq!(parts[5], "web search", "{system}");
    // the title is asked for with the prompt as the turn sent it
    let named = nektar.flm.last().unwrap();
    assert!(
        named["messages"].as_array().unwrap().last().unwrap()["content"]
            .as_str()
            .unwrap()
            .starts_with("Write a title")
    );
    assert_eq!(named["messages"][0]["content"], system);
}

/// qwen3:0.6b's context, in tokens, as the model list has it.
async fn qwen_context(nektar: &Nektar) -> u64 {
    let models = call(nektar, "GET", "/v1/models", None, &[]).await.json();
    models["data"]
        .as_array()
        .unwrap()
        .iter()
        .find(|m| m["id"] == "qwen3:0.6b")
        .and_then(|m| m["context_length"].as_u64())
        .unwrap()
}

/// A conversation of two messages each filling about 0.4 of qwen3:0.6b's context, stored, and
/// the request for a turn that asks one more question in it.
async fn long_conversation(nektar: &Nektar) -> Value {
    let size = usize::try_from(qwen_context(nektar).await).unwrap();
    // each about 0.4 of the context at three characters to a token
    stored_conversation(nektar, size * 6 / 5, None).await
}

/// A conversation "long" of a question and its answer, `chars` characters each, stored, the
/// answer with the model's `stats` when given; and the request for a turn that asks one more
/// question in it.
async fn stored_conversation(nektar: &Nektar, chars: usize, stats: Option<Value>) -> Value {
    let long = |c: &str| c.repeat(chars);
    let meta = json!({"title": "Long", "created": 1, "updated": 1, "promptId": null, "leaf": "a1"});
    call(
        nektar,
        "PUT",
        "/store/conversations/long",
        Some(meta),
        &PAGE,
    )
    .await;
    let mut answer = json!({"id": "a1", "parent": "q1", "created": 2, "role": "assistant", "content": long("b")});
    if let Some(stats) = stats {
        answer["stats"] = stats;
    }
    for m in [
        json!({"id": "q1", "parent": null, "created": 1, "role": "user", "content": long("a")}),
        answer,
    ] {
        let path = format!(
            "/store/conversations/long/messages/{}",
            m["id"].as_str().unwrap()
        );
        assert_eq!(call(nektar, "PUT", &path, Some(m), &PAGE).await.status, 204);
    }
    let mut start = turn_request(
        "long",
        question("q2", Some("a1"), "And now?"),
        "a2",
        json!({"model": "qwen3:0.6b"}),
    );
    start["conversation"]["title"] = json!("Long");
    start
}

#[tokio::test]
async fn the_page_is_told_how_full_a_conversation_leaves_the_context() {
    let nektar = nektar().await;
    let asked = "/turns/context?conversation=chat&model=qwen3:0.6b";
    let told = async |path: &str| call(&nektar, "GET", path, None, &PAGE).await.json();
    // the page's alone
    assert_eq!(call(&nektar, "GET", asked, None, &[]).await.status, 403);

    // a conversation not saved yet: nothing but its system prompt, when it has one
    let empty = told(asked).await;
    let size = empty["size"].as_u64().unwrap();
    assert!(size > 0, "{empty}");
    assert_eq!(
        empty,
        json!({"used": 0, "size": size, "can_compact": false})
    );
    let prompt = json!({"name": "Short", "text": "Be brief.", "updated": 5});
    call(&nektar, "PUT", "/store/prompts/p", Some(prompt), &PAGE).await;
    // "Be brief." is 9 characters
    assert_eq!(told(&format!("{asked}&prompt=p")).await["used"], 3);
    assert_eq!(told(&format!("{asked}&prompt=gone")).await["used"], 0);
    // a model nothing lists has no context to fill
    let unknown = told("/turns/context?conversation=chat&model=nobody").await;
    assert_eq!(
        unknown,
        json!({"used": 0, "size": null, "can_compact": false})
    );

    // one exchange: counted, with nothing before its question to summarize
    let settings = json!({"model": "qwen3:0.6b"});
    whole_turn(
        &nektar,
        turn_request("chat", question("q1", None, "Hi"), "r1", settings.clone()),
    )
    .await;
    let one = told(asked).await;
    let used = one["used"].as_u64().unwrap();
    assert!(used > 0, "{one}");
    assert_eq!(one["can_compact"], false);

    // a second: the fake model counts the same for it, and the first could be summarized
    let second = question("q2", Some("r1"), "And then?");
    whole_turn(&nektar, turn_request("chat", second, "r2", settings)).await;
    let two = told(asked).await;
    assert!(two["used"].as_u64().unwrap() >= used, "{two}");
    assert_eq!(two["can_compact"], true);
}

// ------------------------------------------------------------------ room between rounds

/// The room a round keeps for the answer, in qwen3:0.6b's context, with no output limit set.
const ANSWER_ROOM: u64 = 2048;

/// Has the model load the skill "Notes" and read its file of 12,000 characters `times` times in
/// one answer, as the runner counts its prompts: 3,000 tokens a read.
async fn reading_notes(nektar: &Nektar, times: usize) {
    nektar.flm.count_prompts();
    let hash = upload_file(nektar, "text/plain", "n".repeat(12_000).as_bytes()).await;
    let skill = json!({"name": "Notes", "description": "notes", "text": "Read the notes.",
        "updated": 1, "files": [{"name": "notes.txt", "hash": hash, "mime": "text/plain",
        "description": "The notes."}]});
    let put = call(nektar, "PUT", "/store/skills/notes", Some(skill), &PAGE).await;
    assert_eq!(put.status, 204, "{}", put.text());
    nektar.flm.call_tool("use_skill", json!({"name": "Notes"}));
    for _ in 0..times {
        nektar.flm.call_tool(
            "read_skill_file",
            json!({"skill": "Notes", "file": "notes.txt"}),
        );
    }
}

/// The reply a turn's events end with.
fn ended_reply(events: &[Value]) -> Value {
    events.iter().find(|e| e["type"] == "end").unwrap()["reply"].clone()
}

/// The reply's steps of `kind`.
fn steps_of(reply: &Value, kind: &str) -> Vec<Value> {
    reply["steps"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|s| s["kind"] == kind)
        .cloned()
        .collect()
}

/// That no request of the turn's answer was sent that wouldn't leave the answer its room.
fn every_round_fit(nektar: &Nektar, size: u64) {
    for request in nektar.flm.requests() {
        if request.get("tools").is_some() {
            let prompt = prompt_count(&request);
            assert!(prompt + ANSWER_ROOM <= size, "{prompt} of {size} sent");
        }
    }
}

#[tokio::test]
async fn a_long_tool_turn_clears_its_older_results_and_keeps_the_latest_two_rounds() {
    let nektar = nektar().await;
    without_memories(&nektar).await;
    let size = qwen_context(&nektar).await;
    // about 0.48 of the context as the runner counts, three characters to a token as Nektar
    // guesses: under the 0.7 a turn compacts the conversation at first
    let chars = usize::try_from(size).unwrap() * 2 * 48 / 100;
    let start = stored_conversation(&nektar, chars, None).await;
    reading_notes(&nektar, 5).await;
    let events = whole_turn(&nektar, start).await;
    let reply = ended_reply(&events);
    assert_eq!(reply["finish"], "stop", "{reply}");
    every_round_fit(&nektar, size);

    // the fifth read left no room: the oldest results were cleared, in one go, down to a quarter
    // of the context free
    let compacted = steps_of(&reply, "compact");
    assert_eq!(compacted.len(), 1, "{compacted:?}");
    assert_eq!(compacted[0]["how"], "cleared");
    assert_eq!(compacted[0]["state"], "ok");
    let cleared = compacted[0]["results"].as_u64().unwrap();
    assert!(cleared >= 2, "{cleared}");
    let answers = tool_answers(&nektar);
    assert_eq!(answers.len(), 6);
    let note = "was cleared to make room in the context. Call the tool again if you need it.)";
    let cleared = usize::try_from(cleared).unwrap();
    // the skill's instructions stay: they hold for the rest of the turn
    for (i, answer) in answers.iter().enumerate() {
        let old = (1..=cleared).contains(&i);
        assert_eq!(answer.ends_with(note), old, "{i}: {answer}");
    }
    assert!(
        answers[1].starts_with(
            "(This result of read_skill_file {\"skill\":\"Notes\",\"file\":\"notes.txt\"} was cleared"
        ),
        "{}",
        answers[1]
    );
    // the latest two rounds whole, the last of which says it is, and the calls all there
    assert!(answers[5].ends_with(&format!("{}\n\n{LAST_CALL}", "n".repeat(12_000))));
    let told = answers[4].split_once(&"n".repeat(12_000)).unwrap().1;
    assert!(
        told.is_empty() || told.starts_with("\n\n(Context: about "),
        "{told}"
    );
    let sent = last_with_tools(&nektar);
    let calls = sent["messages"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|m| m.get("tool_calls").is_some())
        .count();
    assert_eq!(calls, 6);
    // the steps keep every read; nothing was summarized
    let reads = steps_of(&reply, "read");
    assert_eq!(reads.len(), 5);
    assert!(
        reads
            .iter()
            .all(|r| r["state"] == "ok" && r["chars"] == 12_000)
    );
    assert!(events.iter().all(|e| e["type"] != "summary"));
    let saved = finished_reply(&nektar, "long", "a2").await;
    assert_eq!(saved["steps"], reply["steps"]);
}

#[tokio::test]
async fn the_meter_falls_once_a_long_tool_turn_is_done() {
    let nektar = nektar().await;
    let size = qwen_context(&nektar).await;
    let chars = usize::try_from(size).unwrap() * 2 * 20 / 100;
    let start = stored_conversation(&nektar, chars, None).await;
    reading_notes(&nektar, 4).await;
    let reply = ended_reply(&whole_turn(&nektar, start).await);
    let requests = nektar.flm.requests();
    let (first, last) = (prompt_count(&requests[0]), prompt_count(&requests[5]));
    assert!(last > first + 11_000, "{first} then {last}");
    // the reply's own stats say how full it got, and what it began with
    assert_eq!(reply["stats"]["first"], first);
    assert_eq!(reply["stats"]["prompt"], last);
    // and the last round's own words apart from what the rounds before it wrote
    let (own, out) = (&reply["stats"]["last"], &reply["stats"]["out"]);
    assert!(
        own.as_u64().unwrap() > 0 && own.as_u64() < out.as_u64(),
        "{own} of {out}"
    );

    // what it read isn't sent again, so the meter doesn't count it
    let told = "/turns/context?conversation=long&model=qwen3:0.6b";
    let told = call(&nektar, "GET", told, None, &PAGE).await.json();
    let used = told["used"].as_u64().unwrap();
    assert!((first..first + 1_000).contains(&used), "{first}, {told}");
}

#[tokio::test]
async fn while_a_reply_is_written_the_meter_shows_all_that_its_turn_has_in_the_context() {
    let nektar = nektar().await;
    reading_notes(&nektar, 4).await;
    nektar.flm.set_delay(Duration::from_millis(5));
    let held = nektar.flm.hold_answer(1);
    let settings = json!({"model": "qwen3:0.6b"});
    let start = turn_request(
        "chat",
        question("q1", None, "Read them, slowly."),
        "r1",
        settings,
    );
    let started = call(&nektar, "POST", "/turns", Some(start), &PAGE).await;
    assert_eq!(started.status, 200, "{}", started.text());

    let used = async |model: &str| {
        let path = format!("/turns/context?conversation=chat&model={model}");
        let told = call(&nektar, "GET", &path, None, &PAGE).await.json();
        told["used"].as_u64().unwrap()
    };
    // four results of 3,000 tokens each
    eventually("the meter shows the work", async || {
        let used = used("qwen3:0.6b").await;
        found_if(used >= 12_000, used)
    })
    .await;
    // of another model's context the turn says nothing
    assert!(used("nobody").await < 6_000);
    drop(held);
    // and once it has ended, what a later turn would be sent
    finished_reply(&nektar, "chat", "r1").await;
    assert!(used("qwen3:0.6b").await < 6_000);
}

#[tokio::test]
async fn older_results_are_cleared_before_the_context_is_nearly_full() {
    let nektar = nektar().await;
    let size = qwen_context(&nektar).await;
    // the fourth read fills more than seven eighths of the context, and leaves the answer its room
    let chars = usize::try_from(size).unwrap() * 2 * 52 / 100;
    let largest = |nektar: &Nektar| {
        let requests = nektar.flm.requests();
        requests.iter().map(prompt_count).max().unwrap()
    };
    let start = stored_conversation(&nektar, chars, None).await;
    reading_notes(&nektar, 4).await;
    let reply = ended_reply(&whole_turn(&nektar, start).await);
    assert_eq!(reply["finish"], "stop", "{reply}");
    assert_eq!(steps_of(&reply, "compact").len(), 1, "{reply}");
    let most = largest(&nektar);
    assert!(most <= size * 7 / 8, "{most} of {size}");

    // with Auto-compaction off the turn goes on while the answer has its room
    let nektar = self::nektar().await;
    let off = json!({"autoCompact": false});
    call(&nektar, "PUT", "/store/settings", Some(off), &PAGE).await;
    let start = stored_conversation(&nektar, chars, None).await;
    reading_notes(&nektar, 4).await;
    let reply = ended_reply(&whole_turn(&nektar, start).await);
    assert_eq!(reply["finish"], "stop", "{reply}");
    assert!(steps_of(&reply, "compact").is_empty(), "{reply}");
    let most = largest(&nektar);
    assert!(most > size * 7 / 8, "{most} of {size}");
    every_round_fit(&nektar, size);
}

/// A stored answer's stats counting far fewer tokens than it has, so that the turn doesn't
/// compact the conversation first, and the runner's count shows it full once a round has.
fn undercounted() -> Value {
    json!({"prompt": 100, "out": 50, "from": 0})
}

#[tokio::test]
async fn when_clearing_isn_t_enough_the_earlier_messages_are_summarized_between_rounds() {
    let nektar = nektar().await;
    let size = qwen_context(&nektar).await;
    // 0.78 of the context, as the runner counts
    let chars = usize::try_from(size).unwrap() * 2 * 78 / 100;
    let start = stored_conversation(&nektar, chars, Some(undercounted())).await;
    reading_notes(&nektar, 2).await;
    let events = whole_turn(&nektar, start).await;
    let reply = ended_reply(&events);
    assert_eq!(reply["finish"], "stop", "{reply}");
    every_round_fit(&nektar, size);

    // only the skill's loading was old, and its instructions still hold
    let compacted = steps_of(&reply, "compact");
    let how: Vec<&Value> = compacted.iter().map(|c| &c["how"]).collect();
    assert_eq!(how, ["summarized"], "{compacted:?}");
    assert_eq!(compacted[0]["state"], "ok");
    let summary = json!({"type": "summary", "message": "q2", "summary": "Hello there!"});
    assert!(events.contains(&summary), "{events:?}");
    assert!(events.contains(&json!({"type": "phase", "phase": "summarizing"})));

    // the summary was asked for between the second read and the answer
    let requests = nektar.flm.requests();
    let asked = requests
        .iter()
        .position(|r| r.to_string().contains("Summarize the conversation"))
        .expect("a summary asked for");
    assert_eq!(asked, 3);
    // then the answer: the summary in place of the first exchange, and the turn's own rounds
    // as they were
    let last = &requests[4];
    let text = last.to_string();
    assert!(!text.contains(&"a".repeat(100)));
    assert!(text.contains("Hello there!"));
    let answers = tool_answers(&nektar);
    assert_eq!(answers.len(), 3);
    assert!(answers[2].ends_with(&"n".repeat(12_000)));
    assert_eq!(reply["stats"]["from"], 2);
    let saved = saved_message(&nektar, "long", "q2").await;
    assert_eq!(saved["summary"], "Hello there!");
}

#[tokio::test]
async fn with_auto_compaction_off_a_turn_that_fills_the_context_stops_before_the_round() {
    let nektar = nektar().await;
    let off = json!({"autoCompact": false});
    call(&nektar, "PUT", "/store/settings", Some(off), &PAGE).await;
    let size = qwen_context(&nektar).await;
    let chars = usize::try_from(size).unwrap() * 2 * 78 / 100;
    let start = stored_conversation(&nektar, chars, Some(undercounted())).await;
    reading_notes(&nektar, 4).await;
    let events = whole_turn(&nektar, start).await;
    let reply = ended_reply(&events);

    // the second read left no room for the answer: the turn ended there, with what it had done
    assert_eq!(reply["finish"], "full", "{reply}");
    assert!(reply.get("error").is_none(), "{reply}");
    every_round_fit(&nektar, size);
    assert_eq!(steps_of(&reply, "read").len(), 2);
    assert!(steps_of(&reply, "compact").is_empty());
    assert_eq!(nektar.flm.requests().len(), 3);
    assert!(events.iter().all(|e| e["type"] != "summary"));
    let saved = finished_reply(&nektar, "long", "a2").await;
    assert_eq!(saved["finish"], "full");
}

#[tokio::test]
async fn with_auto_compaction_off_a_conversation_too_full_to_answer_isn_t_sent() {
    let nektar = nektar().await;
    let off = json!({"autoCompact": false});
    call(&nektar, "PUT", "/store/settings", Some(off), &PAGE).await;
    let size = usize::try_from(qwen_context(&nektar).await).unwrap();
    // 0.96 of the context, as Nektar guesses
    let start = stored_conversation(&nektar, size * 144 / 100, None).await;
    let events = whole_turn(&nektar, start).await;
    let reply = ended_reply(&events);
    assert_eq!(reply["finish"], "full", "{reply}");
    assert_eq!(reply["content"], "");
    assert!(nektar.flm.requests().is_empty());
}

#[tokio::test]
async fn with_auto_compaction_off_a_too_full_context_is_sent_whole() {
    let nektar = nektar().await;
    let off = json!({"autoCompact": false, "memories": false});
    let saved = call(&nektar, "PUT", "/store/settings", Some(off), &PAGE).await;
    assert_eq!(saved.status, 204, "{}", saved.text());
    let start = long_conversation(&nektar).await;
    let events = whole_turn(&nektar, start).await;
    assert!(events.iter().all(|e| e["type"] != "summary"));
    assert!(!events.contains(&json!({"type": "phase", "phase": "summarizing"})));
    let end = events.iter().find(|e| e["type"] == "end").unwrap();
    assert_eq!(end["reply"]["stats"]["from"], 0);
    // the one request, with all three messages
    let requests = nektar.flm.requests();
    assert!(
        requests
            .iter()
            .all(|r| !r.to_string().contains("Summarize the conversation"))
    );
    assert_eq!(
        nektar.flm.last().unwrap()["messages"]
            .as_array()
            .unwrap()
            .len(),
        3
    );
}

#[tokio::test]
async fn a_turn_summarizes_the_older_messages_first_when_the_context_is_too_full() {
    let nektar = nektar().await;
    without_memories(&nektar).await;
    let start = long_conversation(&nektar).await;
    let events = whole_turn(&nektar, start).await;
    let summary = json!({"type": "summary", "message": "q2", "summary": "Hello there!"});
    let at = events
        .iter()
        .position(|e| *e == summary)
        .expect("a summary first");
    assert!(events[..at].contains(&json!({"type": "phase", "phase": "summarizing"})));
    let end = events.iter().find(|e| e["type"] == "end").unwrap();
    assert_eq!(end["reply"]["finish"], "stop");
    assert_eq!(end["reply"]["stats"]["from"], 2);
    // not the first exchange: not named
    assert!(events.iter().all(|e| e["type"] != "title"));

    // the summary request, then the reply's, which is sent the summary in place of the two
    let requests = nektar.flm.requests();
    let summarized = &requests[requests.len() - 2];
    assert!(
        summarized
            .to_string()
            .contains("Summarize the conversation")
    );
    let replied = &requests[requests.len() - 1];
    let messages = replied["messages"].as_array().unwrap();
    let system = messages[0]["content"].as_str().unwrap();
    assert!(system.starts_with("The earlier part of this conversation is no longer shown"));
    assert!(system.ends_with("Hello there!"));
    assert_eq!(messages[1], json!({"role": "user", "content": "And now?"}));
    assert_eq!(messages.len(), 2);
    assert_eq!(
        saved_message(&nektar, "long", "q2").await["summary"],
        "Hello there!"
    );
}

#[tokio::test]
async fn a_turn_records_what_its_prompt_was_made_of_for_the_monitor() {
    let nektar = nektar().await;
    let settings = json!({"model": "qwen3:0.6b", "web": true});
    whole_turn(
        &nektar,
        turn_request("chat", question("q1", None, "Hi"), "r1", settings),
    )
    .await;
    // nektar's own field went no further
    assert!(
        !nektar
            .flm
            .last()
            .unwrap()
            .to_string()
            .contains("nektar_system")
    );
    let turns = call(&nektar, "GET", "/profile", None, &[]).await.json()["turns"].clone();
    let parts = &turns.as_array().unwrap().last().unwrap()["parts"];
    // the web tools and their instructions; the question; no system prompt was chosen
    assert!(parts["tools"].as_u64().unwrap() > 100, "{parts}");
    assert_eq!(parts["messages"], 1);
    assert_eq!(parts["system"], 0);
    assert_eq!(parts["files"], 0);
}

#[tokio::test]
async fn a_reply_is_written_again_goes_on_and_an_edited_question_branches() {
    let nektar = nektar().await;
    let settings = json!({"model": "qwen3:0.6b", "web": true});
    whole_turn(
        &nektar,
        turn_request("chat", question("q1", None, "Hi"), "r1", settings.clone()),
    )
    .await;
    let conversation = json!({"id": "chat", "title": "Hello there!", "created": 1, "updated": 1, "promptId": null});

    // written again: beside the first, which the model isn't sent
    let again = json!({"conversation": conversation, "kind": "again", "asked": "q1", "reply": "r2",
                       "settings": settings});
    let events = whole_turn(&nektar, again).await;
    assert!(events.iter().all(|e| e["type"] != "title"));
    let end = events.iter().find(|e| e["type"] == "end").unwrap();
    assert_eq!(end["reply"]["parent"], "q1");
    assert_eq!(end["reply"]["content"], "Hello there!");
    let sent = nektar.flm.last().unwrap();
    assert_eq!(
        sent["messages"].as_array().unwrap().last().unwrap(),
        &json!({"role": "user", "content": "Hi"})
    );
    let detail = call(&nektar, "GET", "/store/conversations/chat", None, &PAGE)
        .await
        .json();
    assert_eq!(detail["leaf"], "r2");
    assert_eq!(
        saved_message(&nektar, "chat", "r1").await["content"],
        "Hello there!"
    );

    // going on: the reply as it was, and the rest added to it
    let cont = json!({"conversation": conversation, "kind": "continue", "reply": "r2", "settings": settings});
    let events = whole_turn(&nektar, cont.clone()).await;
    let start = events.iter().find(|e| e["type"] == "start").unwrap();
    assert_eq!(start["reply"]["content"], "Hello there!");
    assert_eq!(start["reply"]["finish"], "running");
    let sent = nektar.flm.last().unwrap();
    let messages = sent["messages"].as_array().unwrap();
    assert_eq!(messages[messages.len() - 2]["content"], "Hello there!");
    assert!(
        messages.last().unwrap()["content"]
            .as_str()
            .unwrap()
            .starts_with("Your last reply was cut off")
    );
    let reply = saved_message(&nektar, "chat", "r2").await;
    assert_eq!(reply["content"], "Hello there!Hello there!");
    assert_eq!(reply["finish"], "stop");
    // only the shown branch's last reply goes on
    let mut other = cont.clone();
    other["reply"] = json!("r1");
    assert_eq!(
        call(&nektar, "POST", "/turns", Some(other), &PAGE)
            .await
            .status,
        400
    );

    // an edited question: a new one beside it, with its own reply
    let edited = turn_request(
        "chat",
        question("q1b", None, "Hello"),
        "r3",
        settings.clone(),
    );
    let events = whole_turn(&nektar, edited).await;
    assert!(events.iter().all(|e| e["type"] != "title"));
    let sent = nektar.flm.last().unwrap();
    let messages = sent["messages"].as_array().unwrap();
    assert_eq!(
        messages.last().unwrap(),
        &json!({"role": "user", "content": "Hello"})
    );
    assert!(!sent["messages"].to_string().contains("\"Hi\""));
    let detail = call(&nektar, "GET", "/store/conversations/chat", None, &PAGE)
        .await
        .json();
    assert_eq!(detail["leaf"], "r3");
    assert_eq!(detail["title"], "Hello there!");
}

/// Uploads `bytes` as a file a skill can carry; answers its hash.
async fn upload_file(nektar: &Nektar, mime: &str, bytes: &[u8]) -> String {
    let headers = [PAGE[0], ("Content-Type", mime)];
    let stored = call_raw(nektar, "POST", "/store/files", Some(bytes), &headers).await;
    stored.json()["hash"].as_str().unwrap().to_owned()
}

/// The last request of a turn's tool loop: the last that offered tools.
fn last_with_tools(nektar: &Nektar) -> Value {
    let requests = nektar.flm.requests();
    requests
        .into_iter()
        .rev()
        .find(|r| r.get("tools").is_some())
        .unwrap()
}

/// The tool answers of the turn's last request, in order.
fn tool_answers(nektar: &Nektar) -> Vec<String> {
    let sent = last_with_tools(nektar);
    sent["messages"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|m| m["role"] == "tool")
        .map(|m| m["content"].as_str().unwrap().to_owned())
        .collect()
}

/// Has reply `reply` of the conversation "chat" go on, to its end; answers it as saved then.
async fn gone_on(nektar: &Nektar, reply: &str, settings: Value) -> Value {
    let start = json!({
        "conversation": {"id": "chat", "title": "Run it", "created": 1, "updated": 1,
                         "promptId": null},
        "kind": "continue", "reply": reply, "settings": settings,
    });
    whole_turn(nektar, start).await;
    finished_reply(nektar, "chat", reply).await
}

#[tokio::test]
async fn a_reply_stopped_in_its_work_goes_on_with_it_and_its_tools() {
    let dir = tempfile::tempdir().unwrap();
    let nektar = sandboxed(dir.path()).await;
    let run = |code: &str| ("run", json!({"language": "python", "code": code}));
    let started = dir.path().join("started");
    let long = format!(
        "import time\nopen({:?}, 'w').close()\ntime.sleep(60)",
        started.display().to_string()
    );
    let flm = &nektar.flm;
    flm.say_and_call("First this.", &[run("print('x' * 2000)")]);
    flm.say_and_call("Then that.", &[run(&long)]);
    let settings = json!({"model": STEERED_WITH});
    let mut start = turn_request(
        "chat",
        question("q1", None, "Run it."),
        "r1",
        settings.clone(),
    );
    start["conversation"]["title"] = json!("Run it");
    let answer = call(&nektar, "POST", "/turns", Some(start), &PAGE).await;
    let turn = answer.json()["turn"].as_str().unwrap().to_owned();
    eventually("the code runs", async || started.exists()).await;
    call(&nektar, "POST", &format!("/turns/{turn}/stop"), None, &PAGE).await;
    followed(&nektar, &turn).await;
    assert_eq!(
        finished_reply(&nektar, "chat", "r1").await["finish"],
        "aborted"
    );

    let before = nektar.flm.requests().len();
    flm.call_tools(&[run("print('third')")]);
    let reply = gone_on(&nektar, "r1", settings).await;
    assert_eq!(reply["finish"], "stop", "{reply}");
    assert_eq!(
        reply["content"],
        "First this.\n\nThen that.\n\nHello there!"
    );
    // the work goes on in the same steps and rounds
    let steps = reply["steps"].as_array().unwrap();
    let states: Vec<&Value> = steps.iter().map(|s| &s["state"]).collect();
    assert_eq!(states, ["ok", "stopped", "ok"]);
    let ends = reply["rounds"].as_array().unwrap();
    let ends: Vec<&Value> = ends.iter().map(|end| &end["steps"]).collect();
    assert_eq!(ends, [1, 2, 3]);

    // the model has its rounds as they were, ending with the call the user stopped, and its tools
    let sent = nektar.flm.requests()[before].clone();
    assert!(sent.get("tools").is_some());
    let messages = sent["messages"].as_array().unwrap();
    let roles: Vec<&str> = messages
        .iter()
        .map(|m| m["role"].as_str().unwrap())
        .collect();
    let own = roles.iter().position(|&role| role == "user").unwrap();
    assert_eq!(
        roles[own..],
        ["user", "assistant", "tool", "assistant", "tool"]
    );
    let said: Vec<String> = said_and_called(&sent).into_iter().map(|s| s.0).collect();
    assert_eq!(said, ["First this.", "Then that."]);
    let result = |k: usize| messages[own + k]["content"].as_str().unwrap();
    assert!(result(2).contains(&"x".repeat(2000)), "{}", result(2));
    assert!(
        result(4).starts_with("The user stopped it."),
        "{}",
        result(4)
    );
    assert!(result(4).contains("in a new sandbox"), "{}", result(4));
    // the chat is named now that its first reply is whole
    let detail = call(&nektar, "GET", "/store/conversations/chat", None, &PAGE).await;
    assert_eq!(detail.json()["title"], "Hello there!");
}

#[tokio::test]
async fn a_reply_out_of_rounds_goes_on_with_rounds_anew_and_its_sources_numbered_on() {
    let (nektar, pages) = steerable().await;
    let settings = json!({"webRounds": 1});
    call(&nektar, "PUT", "/store/settings", Some(settings), &PAGE).await;
    pages.let_go.add_permits(2);
    nektar.flm.call_regardless();
    for _ in 0..60 {
        nektar.flm.call_tools(&[open_page("one")]);
    }
    let reply = asked_with_web(&nektar, "q1", None, "r1").await;
    assert_eq!(reply["finish"], "limit", "{reply}");
    assert_eq!(reply["sources"].as_array().unwrap().len(), 1);
    nektar.flm.forget_calls();

    nektar.flm.call_tools(&[open_page("two")]);
    let before = nektar.flm.requests().len();
    let web = json!({"model": "qwen3:0.6b", "web": true});
    let reply = gone_on(&nektar, "r1", web).await;
    assert_eq!(reply["finish"], "stop", "{reply}");
    let sources = reply["sources"].as_array().unwrap();
    assert_eq!(sources.len(), 2, "{reply}");
    let requests = nektar.flm.requests();
    // the page read before is told by its number, with what to do for its text
    let told = requests[before]["messages"].to_string();
    assert!(told.contains("[1] Read"), "{told}");
    assert!(told.contains("open it again"), "{told}");
    assert!(!told.contains(LAST_CALL), "{told}");
    // and the next is cited after it
    let answers = tool_answers(&nektar);
    assert!(answers.last().unwrap().starts_with("[2]"), "{answers:?}");
}

#[tokio::test]
async fn a_reply_that_filled_the_context_goes_on_from_a_note_of_its_work() {
    let nektar = nektar().await;
    let size = qwen_context(&nektar).await;
    let ran = |n: usize| {
        json!({"kind": "run", "language": "bash", "code": format!("cat {n}"), "state": "ok",
               "exit": 0, "stdout": "n".repeat(7000), "stderr": ""})
    };
    // more than the context holds, once told whole
    let count = usize::try_from(size).unwrap() / 2000;
    let steps: Vec<Value> = (0..count).map(ran).collect();
    let rounds: Vec<Value> = (1..=count)
        .map(|steps| json!({"reasoning": 0, "content": 0, "steps": steps}))
        .collect();
    let body = json!({"id": "chat", "leaf": "r1", "title": "Read", "created": 1, "updated": 1, "promptId": null});
    call(
        &nektar,
        "PUT",
        "/store/conversations/chat",
        Some(body),
        &PAGE,
    )
    .await;
    let reply = json!({"id": "r1", "parent": "q1", "created": 6, "role": "assistant", "content": "",
                       "reasoning": "", "finish": "full", "steps": steps, "rounds": rounds});
    for m in [question("q1", None, "Read them all."), reply] {
        let path = format!(
            "/store/conversations/chat/messages/{}",
            m["id"].as_str().unwrap()
        );
        call(&nektar, "PUT", &path, Some(m), &PAGE).await;
    }
    let settings = json!({"model": "qwen3:0.6b"});
    let reply = gone_on(&nektar, "r1", settings).await;
    assert_eq!(reply["finish"], "stop", "{reply}");
    assert_eq!(steps_of(&reply, "compact")[0]["how"], "noted");
    every_round_fit(&nektar, size);
}

#[tokio::test]
async fn results_that_don_t_fit_in_the_context_are_shortened_for_the_turn_to_go_on() {
    let nektar = nektar().await;
    let size = qwen_context(&nektar).await;
    reading_notes(&nektar, 0).await;
    let read = json!({"skill": "Notes", "file": "notes.txt"});
    let count = usize::try_from(size / 3000).unwrap() + 2;
    nektar
        .flm
        .call_tools(&vec![("read_skill_file", read); count]);
    let settings = json!({"model": "qwen3:0.6b"});
    let start = turn_request("chat", question("q1", None, "Read them."), "r1", settings);
    let events = whole_turn(&nektar, start).await;
    let reply = ended_reply(&events);
    assert_eq!(reply["finish"], "stop", "{}", reply["steps"]);
    every_round_fit(&nektar, size);
    let compacted = steps_of(&reply, "compact");
    assert_eq!(compacted.len(), 1, "{compacted:?}");
    assert_eq!(compacted[0]["how"], "shortened");
    assert_eq!(compacted[0]["results"], count);
    let answers = tool_answers(&nektar);
    let shortened = answers.iter().filter(|a| a.contains("are left out here"));
    assert_eq!(shortened.count(), count);
}

/// Has the model make `count` calls of about `share` sixteenths of the context each, whose results
/// say little.
async fn long_calls(nektar: &Nektar, count: usize, share: usize) {
    let size = usize::try_from(qwen_context(nektar).await).unwrap();
    call(
        nektar,
        "PUT",
        "/store/settings",
        Some(json!({"webRounds": 90})),
        &PAGE,
    )
    .await;
    nektar.flm.count_prompts();
    for n in 0..count {
        let written = format!("{n} {}", "w".repeat(size * 3 * share / 16));
        let args = json!({"url": format!("nowhere-{n}"), "why": written});
        nektar.flm.call_tools(&[("open", args)]);
    }
}

#[tokio::test]
async fn a_turn_whose_calls_alone_fill_the_context_goes_on_from_a_note_of_its_work() {
    let nektar = nektar().await;
    let size = qwen_context(&nektar).await;
    long_calls(&nektar, 20, 1).await;
    let reply = asked_with_web(&nektar, "q1", None, "r1").await;
    assert_eq!(reply["finish"], "stop", "{}", reply["steps"]);
    every_round_fit(&nektar, size);
    assert_eq!(steps_of(&reply, "open").len(), 20);
    let compacted = steps_of(&reply, "compact");
    let noted: Vec<&Value> = compacted.iter().filter(|s| s["how"] == "noted").collect();
    assert_eq!(noted.len(), 1, "{compacted:?}");
    assert_eq!(noted[0]["note"], "Hello there!");

    // asked for after all the work, with the tools there but not to be called
    let requests = nektar.flm.requests();
    let asks = |r: &Value| {
        r["messages"]
            .to_string()
            .contains("Write a note of your progress")
    };
    let asked = requests.iter().position(asks).unwrap();
    assert_eq!(requests[asked]["tool_choice"], "none");
    let last = &requests[asked]["messages"].as_array().unwrap().last();
    assert_eq!(last.unwrap()["role"], "user");
    // then the question, the note, and the latest round whole
    let sent = requests[asked + 1]["messages"].as_array().unwrap();
    let own = sent
        .iter()
        .position(|m| m["content"] == "Find it.")
        .unwrap();
    let roles: Vec<&str> = sent[own..]
        .iter()
        .map(|m| m["role"].as_str().unwrap())
        .collect();
    assert_eq!(roles, ["user", "assistant", "user", "assistant", "tool"]);
    assert_eq!(sent[own + 1]["content"], "Hello there!");
    let before = requests[asked - 1]["messages"].as_array().unwrap();
    assert_ne!(sent[own + 3], before[before.len() - 2]);
}

#[tokio::test]
async fn a_turn_that_fills_the_context_again_and_again_ends_after_six_notes() {
    let nektar = nektar().await;
    let size = qwen_context(&nektar).await;
    long_calls(&nektar, 80, 3).await;
    let reply = asked_with_web(&nektar, "q1", None, "r1").await;
    assert_eq!(reply["finish"], "full", "{}", reply["steps"]);
    every_round_fit(&nektar, size);
    let compacted = steps_of(&reply, "compact");
    let noted = compacted.iter().filter(|s| s["how"] == "noted").count();
    assert_eq!(noted, 6, "{compacted:?}");
}

#[tokio::test]
async fn a_skill_lists_its_files_when_loaded_and_the_model_reads_its_text_files() {
    let nektar = nektar().await;
    without_memories(&nektar).await;
    let workflow = br#"{"6": {"class_type": "CLIPTextEncode"}}"#;
    let workflow_hash = upload_file(&nektar, "application/json", workflow).await;
    let picture_hash = upload_file(&nektar, "image/png", b"\x89PNG\r\n\x1a\n\0\0").await;
    let skill = json!({"name": "Portraits", "description": "pictures of people",
    "text": "Use the workflow.", "updated": 1, "files": [
        {"name": "portrait.json", "hash": workflow_hash, "mime": "application/json",
         "description": "The portrait workflow.\n`prompt`: tags, subject first."},
        {"name": "face.png", "hash": picture_hash, "mime": "image/png", "description": ""},
    ]});
    call(
        &nektar,
        "PUT",
        "/store/skills/portraits",
        Some(skill),
        &PAGE,
    )
    .await;
    nektar
        .flm
        .call_tool("use_skill", json!({"name": "Portraits"}));
    nektar.flm.call_tool(
        "read_skill_file",
        json!({"skill": "portraits", "file": "PORTRAIT.json"}),
    );
    nektar.flm.call_tool(
        "read_skill_file",
        json!({"skill": "Portraits", "file": "face.png"}),
    );
    nektar.flm.call_tool(
        "read_skill_file",
        json!({"skill": "Portraits", "file": "x.txt"}),
    );

    let start = turn_request(
        "chat",
        question("q1", None, "A portrait, please"),
        "r1",
        json!({"model": "qwen3:0.6b", "web": false}),
    );
    whole_turn(&nektar, start).await;

    let sent = last_with_tools(&nektar);
    let tools: Vec<&str> = sent["tools"]
        .as_array()
        .unwrap()
        .iter()
        .map(|t| t["function"]["name"].as_str().unwrap())
        .collect();
    assert_eq!(tools, ["use_skill", "read_skill_file"]);
    let answers = tool_answers(&nektar);
    // the skill's files, each with its description, not their contents
    assert!(
        answers[0].ends_with(
            "Use the workflow.\n\nThis skill carries these files. Read a text file with \
             read_skill_file; with the run tool, they are in /work/in/skills/Portraits/.\n\
             - portrait.json (application/json, 39 bytes):\n  The portrait workflow.\n  \
             `prompt`: tags, subject first.\n\
             - face.png (image/png, 10 bytes)"
        ),
        "{}",
        answers[0]
    );
    assert_eq!(
        answers[1],
        format!(
            "The file \"portrait.json\" of the skill \"Portraits\":\n\n{}",
            String::from_utf8_lossy(workflow)
        )
    );
    assert_eq!(
        answers[2],
        "Error: \"face.png\" isn't a text file (image/png): it can't be read as text."
    );
    assert_eq!(
        answers[3],
        "Error: The skill \"Portraits\" carries no file named \"x.txt\". \
         Its files are \"portrait.json\", \"face.png\"."
    );

    // the reply keeps the files as they were, and a step for each file read
    let reply = finished_reply(&nektar, "chat", "r1").await;
    let kept = &reply["skills"][0]["files"];
    assert_eq!(kept[0]["hash"], workflow_hash);
    assert_eq!(kept[0]["size"], workflow.len());
    let steps = reply["steps"].as_array().unwrap();
    assert_eq!(
        steps[0],
        json!({"kind": "read", "skill": "Portraits", "file": "portrait.json", "state": "ok",
               "chars": workflow.len()})
    );
    assert_eq!(steps[1]["state"], "err");
    assert_eq!(steps.len(), 3);

    // the skill no longer carries the workflow: a later turn tells the model it changed, and
    // the file is gone
    let without = json!({"name": "Portraits", "description": "pictures of people",
        "text": "Use the workflow.", "updated": 2, "files": []});
    call(
        &nektar,
        "PUT",
        "/store/skills/portraits",
        Some(without),
        &PAGE,
    )
    .await;
    nektar.flm.call_tool(
        "read_skill_file",
        json!({"skill": "Portraits", "file": "portrait.json"}),
    );
    whole_turn(
        &nektar,
        turn_request(
            "chat",
            question("q2", Some("r1"), "Again"),
            "r2",
            json!({"model": "qwen3:0.6b", "web": false}),
        ),
    )
    .await;
    let answers = tool_answers(&nektar);
    assert!(
        answers
            .last()
            .unwrap()
            .starts_with("The skill \"Portraits\" has changed"),
        "{answers:?}"
    );
    // with no files left to read, the model isn't offered the tool that reads them
    let tools = last_with_tools(&nektar)["tools"].to_string();
    assert!(!tools.contains("read_skill_file"), "{tools}");
}

#[tokio::test]
async fn a_skill_with_no_files_offers_no_file_reading() {
    let nektar = nektar().await;
    without_memories(&nektar).await;
    let skill = json!({"name": "Haiku", "description": "Poems", "text": "Write in 5-7-5.",
                       "updated": 1});
    call(&nektar, "PUT", "/store/skills/haiku", Some(skill), &PAGE).await;
    whole_turn(
        &nektar,
        turn_request(
            "chat",
            question("q1", None, "Hi"),
            "r1",
            json!({"model": "qwen3:0.6b", "web": false}),
        ),
    )
    .await;
    let sent = last_with_tools(&nektar);
    assert_eq!(sent["tools"].as_array().unwrap().len(), 1);
    assert_eq!(sent["tools"][0]["function"]["name"], "use_skill");
}

#[tokio::test]
async fn the_sandbox_has_the_files_of_the_skills_loaded() {
    let dir = tempfile::tempdir().unwrap();
    let nektar = sandboxed(dir.path()).await;
    let hash = upload_file(&nektar, "text/plain", b"blurry, extra fingers").await;
    let skill = json!({"name": "Portraits", "description": "pictures of people",
        "text": "Keep the negatives.", "updated": 1, "files": [
            {"name": "negatives.txt", "hash": hash, "mime": "text/plain", "description": ""}]});
    call(
        &nektar,
        "PUT",
        "/store/skills/portraits",
        Some(skill),
        &PAGE,
    )
    .await;
    // a run before the skill is loaded doesn't have them; one after does
    let code = "import os\nprint(os.path.exists('in/skills/Portraits/negatives.txt'))";
    nektar
        .flm
        .call_tool("run", json!({"language": "python", "code": code}));
    nektar
        .flm
        .call_tool("use_skill", json!({"name": "Portraits"}));
    let read = "print(open('in/skills/Portraits/negatives.txt').read())";
    nektar
        .flm
        .call_tool("run", json!({"language": "python", "code": read}));

    let start = turn_request(
        "chat",
        question("q1", None, "Check the negatives"),
        "r1",
        json!({"model": "qwen3:0.6b"}),
    );
    whole_turn(&nektar, start).await;
    let reply = finished_reply(&nektar, "chat", "r1").await;
    let steps = reply["steps"].as_array().unwrap();
    assert_eq!(steps[0]["stdout"], "False\n", "{reply}");
    assert_eq!(steps[1]["stdout"], "blurry, extra fingers\n", "{reply}");
}

/// What the store recognizes in file `hash`.
async fn recognized(nektar: &Nektar, hash: String) -> Value {
    let path = format!("/store/attachments/{hash}/recognized");
    call(nektar, "GET", &path, None, &PAGE).await.json()
}

/// A workflow with one slot, `prompt`, in API form.
fn small_workflow() -> Value {
    json!({
        "6": {"class_type": "CLIPTextEncode", "_meta": {"title": "Positive @prompt"},
              "inputs": {"text": "a cat", "clip": ["4", 1]}},
        "9": {"class_type": "SaveImage", "_meta": {"title": "Save"},
              "inputs": {"filename_prefix": "nektar", "images": ["8", 0]}},
    })
}

#[tokio::test]
async fn a_skill_file_is_recognized_as_a_workflow_with_what_its_slots_take() {
    let workflow = small_workflow().to_string();

    // without ComfyUI's address, a guess from the file, and why
    let alone = nektar().await;
    let hash = upload_file(&alone, "application/json", workflow.as_bytes()).await;
    assert_eq!(
        recognized(&alone, hash).await,
        json!({"recognized": "ComfyUI workflow: prompt (text) (ComfyUI's address isn't set in \
               Settings, so what each slot takes is a guess from the file)"})
    );

    let (nektar, _llama, _comfy) = nektar_sharing_the_gpu("").await;
    let hash = upload_file(&nektar, "application/json", workflow.as_bytes()).await;
    assert_eq!(
        recognized(&nektar, hash).await,
        json!({"recognized": "ComfyUI workflow: prompt (text)"})
    );
    // a workflow ComfyUI can't run, and the editor's form, are warned of
    let mut custom = small_workflow();
    custom["9"]["class_type"] = json!("SaveAnimatedWEBP");
    let hash = upload_file(&nektar, "application/json", custom.to_string().as_bytes()).await;
    let warning = recognized(&nektar, hash).await;
    assert!(
        warning["warning"]
            .as_str()
            .unwrap()
            .contains("SaveAnimatedWEBP"),
        "{warning}"
    );
    let editor = br#"{"nodes": [], "links": []}"#;
    let hash = upload_file(&nektar, "application/json", editor).await;
    assert!(
        recognized(&nektar, hash).await["warning"]
            .as_str()
            .unwrap()
            .contains("Export (API)")
    );
    // anything else is nothing in particular
    let hash = upload_file(&nektar, "text/plain", b"blurry").await;
    assert_eq!(recognized(&nektar, hash).await, json!({}));
}

/// A nektar whose settings name a stand-in ComfyUI, with a skill that carries a workflow:
/// "Portraits", with portrait.json, whose slot is `prompt`.
async fn nektar_with_workflow() -> (Nektar, FakeComfy) {
    nektar_with_workflow_of(small_workflow()).await
}

/// nektar with the stand-in ComfyUI, and the skill Portraits carrying `graph` as portrait.json.
async fn nektar_with_workflow_of(graph: Value) -> (Nektar, FakeComfy) {
    nektar_with_workflow_described(graph, "The portrait workflow.").await
}

/// nektar with the stand-in ComfyUI, and the skill Portraits carrying `graph` as portrait.json,
/// which `description` describes.
async fn nektar_with_workflow_described(graph: Value, description: &str) -> (Nektar, FakeComfy) {
    let (comfy, _task) = FakeComfy::start().await;
    let config = format!("[llama_server]\ncomfyui = \"{}\"\n", comfy.url);
    let nektar = nektar_with(Options {
        config_file: Some(Box::leak(config.into_boxed_str())),
        ..Options::default()
    })
    .await;
    let workflow = graph.to_string();
    let hash = upload_file(&nektar, "application/json", workflow.as_bytes()).await;
    let skill = json!({"name": "Portraits", "description": "pictures of people",
        "text": "Write tags.", "updated": 1, "files": [
            {"name": "portrait.json", "hash": hash, "mime": "application/json",
             "description": description}]});
    call(
        &nektar,
        "PUT",
        "/store/skills/portraits",
        Some(skill),
        &PAGE,
    )
    .await;
    (nektar, comfy)
}

// ------------------------------------------------------------------ the routes for other apps

#[tokio::test]
async fn an_app_learns_the_version_and_the_workflows_the_skills_carry() {
    let (nektar, _comfy) = nektar_with_workflow_of(small_workflow()).await;
    let auth = bearer(&nektar, "Loom", &["portraits"]).await;
    let me = [("Authorization", auth.as_str())];
    let version = call(&nektar, "GET", "/apps", None, &me).await;
    assert_eq!(version.status, 200);
    assert_eq!(version.json(), json!({"version": 5, "app": "Loom"}));

    let listed = call(&nektar, "GET", "/apps/workflows", None, &me).await;
    assert_eq!(listed.status, 200);
    assert_eq!(
        listed.json(),
        json!({"comfyui": true, "workflows": [{
            "skill": "Portraits", "skill_id": "portraits", "manual": false,
            "file": "portrait.json",
            "slots": [{"name": "prompt", "default": "a cat", "takes": "text",
                       "kind": {"type": "text"}}],
            "base_models": [],
        }]})
    );
}

#[tokio::test]
async fn an_app_learns_the_base_models_a_workflow_s_loras_are_for() {
    // from the LoRAs its list names, as LoraManager knows them
    let (nektar, comfy) =
        nektar_with_workflow_of(lora_workflow(&["FieldHush_SoloLoRA_Kr2v1"])).await;
    comfy.state.lock().unwrap().loras = Some(lora_manager_list());
    let auth = bearer(&nektar, "Loom", &["portraits"]).await;
    let me = [("Authorization", auth.as_str())];
    let listed = call(&nektar, "GET", "/apps/workflows", None, &me)
        .await
        .json();
    assert_eq!(
        listed["workflows"][0]["base_models"],
        json!(["Krea 2"]),
        "{listed}"
    );

    // from its description, which wins, with no list of LoRAs at all and no LoraManager
    let described = "The portrait workflow.\nBase model: ZImageTurbo";
    let (nektar, _comfy) = nektar_with_workflow_described(small_workflow(), described).await;
    let auth = bearer(&nektar, "Loom", &["portraits"]).await;
    let me = [("Authorization", auth.as_str())];
    let listed = call(&nektar, "GET", "/apps/workflows", None, &me)
        .await
        .json();
    assert_eq!(
        listed["workflows"][0]["base_models"],
        json!(["ZImageTurbo"]),
        "{listed}"
    );
}

#[tokio::test]
async fn an_app_runs_a_skill_s_workflow_follows_it_and_fetches_its_pictures() {
    let (nektar, comfy) = nektar_with_workflow_of(small_workflow()).await;
    let auth = bearer(&nektar, "Loom", &["portraits"]).await;
    let me = [("Authorization", auth.as_str())];
    comfy.state.lock().unwrap().progress = true;
    let asked =
        json!({"skill": "portraits", "file": "Portrait.json", "slots": {"prompt": "a dog"}});
    let started = call(&nektar, "POST", "/apps/runs", Some(asked), &me).await;
    assert_eq!(started.status, 200, "{}", started.text());
    let started = started.json();
    assert_eq!(started["slots"], json!({"prompt": "a dog"}));
    let run = started["run"].as_str().unwrap().to_owned();
    // ComfyUI got the workflow with the app's value in its slot
    let sent = comfy.state.lock().unwrap().prompts[0].clone();
    assert_eq!(sent["prompt"]["6"]["inputs"]["text"], "a dog");

    // the events end once the run does, with its pictures
    let events = call(
        &nektar,
        "GET",
        &format!("/apps/runs/{run}/events"),
        None,
        &me,
    )
    .await;
    assert_eq!(events.header("content-type"), Some("text/event-stream"));
    let events = sse_events(&events);
    let url = format!("/apps/runs/{run}/pictures/0");
    assert_eq!(
        events.last().unwrap(),
        &json!({"state": "done", "pictures": [
            {"name": "nektar_00001_.png", "mime": "image/png", "size": png_picture().len(),
             "url": url}]})
    );
    let picture = call(&nektar, "GET", &url, None, &me).await;
    assert_eq!(picture.status, 200);
    assert_eq!(picture.header("content-type"), Some("image/png"));
    assert_eq!(picture.body, png_picture());
    // and again, until the run is dropped; a picture it didn't make isn't there
    assert_eq!(call(&nektar, "GET", &url, None, &me).await.status, 200);
    let none = format!("/apps/runs/{run}/pictures/1");
    assert_eq!(call(&nektar, "GET", &none, None, &me).await.status, 404);
    assert_eq!(
        call(&nektar, "GET", "/apps/runs/nope/events", None, &me)
            .await
            .status,
        404
    );
}

#[tokio::test]
async fn a_run_an_app_asks_for_is_checked_as_the_model_s_and_refused_with_why() {
    let (nektar, comfy) = nektar_with_workflow_of(small_workflow()).await;
    let auth = bearer(&nektar, "Loom", &["portraits"]).await;
    let me = [("Authorization", auth.as_str())];
    let refused = |asked: Value| {
        let (nektar, me) = (&nektar, &me);
        async move {
            let reply = call(nektar, "POST", "/apps/runs", Some(asked), me).await;
            (reply.status, reply.json()["error"]["message"].clone())
        }
    };
    assert_eq!(
        refused(json!({"skill": "Portraits", "file": "portrait.json", "slots": {"prompt": 5}}))
            .await,
        (400, json!("The slot prompt takes text."))
    );
    assert_eq!(
        refused(json!({"skill": "Landscapes", "file": "portrait.json"})).await,
        (404, json!("There is no skill \"Landscapes\"."))
    );
    assert_eq!(
        refused(json!({"skill": "Portraits", "file": "landscape.json"})).await,
        (
            404,
            json!("The skill \"Portraits\" carries no file \"landscape.json\".")
        )
    );
    assert_eq!(
        refused(json!({"file": "portrait.json"})).await,
        (400, json!("Name the skill and its file."))
    );
    assert!(comfy.state.lock().unwrap().prompts.is_empty());
}

#[tokio::test]
async fn an_app_stops_a_run_comfyui_still_has_queued() {
    let (nektar, comfy) = nektar_with_workflow_of(small_workflow()).await;
    let auth = bearer(&nektar, "Loom", &["portraits"]).await;
    let me = [("Authorization", auth.as_str())];
    comfy.state.lock().unwrap().hold = true;
    let asked = json!({"skill": "Portraits", "file": "portrait.json"});
    let run = call(&nektar, "POST", "/apps/runs", Some(asked), &me)
        .await
        .json()["run"]
        .as_str()
        .unwrap()
        .to_owned();
    let stopped = call(
        &nektar,
        "POST",
        &format!("/apps/runs/{run}/stop"),
        None,
        &me,
    )
    .await;
    assert_eq!(stopped.status, 204);
    let events = call(
        &nektar,
        "GET",
        &format!("/apps/runs/{run}/events"),
        None,
        &me,
    )
    .await;
    assert_eq!(
        sse_events(&events).last().unwrap(),
        &json!({"state": "stopped"})
    );
    // taken off ComfyUI's queue
    assert_eq!(
        comfy.state.lock().unwrap().deleted,
        vec![json!({"delete": ["job-1"]})]
    );
}

#[tokio::test]
async fn an_app_s_key_is_asked_for_by_apps_always_and_by_the_api_from_elsewhere() {
    let nektar = nektar_with(Options {
        allowed_hosts: vec!["nektar.example.dev".to_owned()],
        ..Options::default()
    })
    .await;
    // on this machine, the API as before; /apps not without a key
    assert_eq!(
        call(&nektar, "GET", "/v1/models", None, &[]).await.status,
        200
    );
    let refused = call(&nektar, "GET", "/apps", None, &[]).await;
    assert_eq!(refused.status, 401);
    assert_eq!(refused.header("www-authenticate"), Some("Bearer"));
    let why = refused.json()["error"]["message"]
        .as_str()
        .unwrap()
        .to_owned();
    assert!(why.contains("has no apps yet"), "{why}");

    let auth = bearer(&nektar, "Loom", &[]).await;
    let key = [("Authorization", auth.as_str())];
    let version = call(&nektar, "GET", "/apps", None, &key).await;
    assert_eq!(version.json(), json!({"version": 5, "app": "Loom"}));
    let refused = call(
        &nektar,
        "GET",
        "/apps",
        None,
        &[("Authorization", "Bearer nk_nope")],
    )
    .await;
    assert_eq!(refused.status, 401);
    let why = refused.json()["error"]["message"]
        .as_str()
        .unwrap()
        .to_owned();
    assert!(why.contains("no app's"), "{why}");
    // the key may come as X-Api-Key too
    let key_header = auth.trim_start_matches("Bearer ");
    let reply = call(&nektar, "GET", "/apps", None, &[("X-Api-Key", key_header)]).await;
    assert_eq!(reply.status, 200);

    // through a proxy here, from elsewhere: the key, but not for the page
    let proxied = [("Host", "nektar.example.dev")];
    assert_eq!(
        call(&nektar, "GET", "/v1/models", None, &proxied)
            .await
            .status,
        401
    );
    let keyed = [
        ("Host", "nektar.example.dev"),
        ("Authorization", auth.as_str()),
    ];
    assert_eq!(
        call(&nektar, "GET", "/v1/models", None, &keyed)
            .await
            .status,
        200
    );
    let as_page = [("Host", "nektar.example.dev"), ("X-Nektar-UI", "1")];
    assert_eq!(
        call(&nektar, "GET", "/v1/models", None, &as_page)
            .await
            .status,
        200
    );
    // the page's header alone doesn't open /apps
    assert_eq!(call(&nektar, "GET", "/apps", None, &PAGE).await.status, 401);

    // a key made anew: the old one is refused, the new one taken
    let apps = call(&nektar, "GET", "/store/apps", None, &PAGE)
        .await
        .json();
    let id = apps[0]["id"].as_str().unwrap();
    let renewed = call(
        &nektar,
        "POST",
        &format!("/store/apps/{id}/key"),
        Some(json!({})),
        &PAGE,
    )
    .await
    .json();
    let new = format!("Bearer {}", renewed["key"].as_str().unwrap());
    assert_eq!(call(&nektar, "GET", "/apps", None, &key).await.status, 401);
    let new_key = [("Authorization", new.as_str())];
    assert_eq!(
        call(&nektar, "GET", "/apps", None, &new_key).await.status,
        200
    );
    // the page lists the app by name and the key's last four characters, never the key
    let listed = call(&nektar, "GET", "/store/apps", None, &PAGE).await;
    assert!(!listed.text().contains(new.trim_start_matches("Bearer ")));
    assert_eq!(listed.json()[0]["keyHint"], json!(&new[new.len() - 4..]));
    // and only the page manages them
    assert_eq!(
        call(&nektar, "GET", "/store/apps", None, &key).await.status,
        403
    );
}

#[tokio::test]
async fn an_app_sees_and_runs_only_the_skills_offered_to_it_and_follows_only_its_runs() {
    let (nektar, comfy) = nektar_with_workflow_of(small_workflow()).await;
    comfy.state.lock().unwrap().hold = true;
    let loom = bearer(&nektar, "Loom", &["portraits"]).await;
    let other = bearer(&nektar, "Other", &[]).await;
    let (loom, other) = (
        [("Authorization", loom.as_str())],
        [("Authorization", other.as_str())],
    );

    let listed = call(&nektar, "GET", "/apps/workflows", None, &other).await;
    assert_eq!(listed.json()["workflows"], json!([]));
    let asked = json!({"skill": "Portraits", "file": "portrait.json"});
    let refused = call(&nektar, "POST", "/apps/runs", Some(asked.clone()), &other).await;
    assert_eq!(refused.status, 404);
    assert!(comfy.state.lock().unwrap().prompts.is_empty());

    let run = call(&nektar, "POST", "/apps/runs", Some(asked), &loom)
        .await
        .json()["run"]
        .as_str()
        .unwrap()
        .to_owned();
    for (method, path) in [
        ("GET", format!("/apps/runs/{run}/events")),
        ("GET", format!("/apps/runs/{run}/pictures/0")),
        ("POST", format!("/apps/runs/{run}/stop")),
    ] {
        let reply = call(&nektar, method, &path, None, &other).await;
        assert_eq!(reply.status, 404, "{path}");
    }
    let stopped = call(
        &nektar,
        "POST",
        &format!("/apps/runs/{run}/stop"),
        None,
        &loom,
    )
    .await;
    assert_eq!(stopped.status, 204);
}

#[tokio::test]
async fn an_app_lists_the_loras_comfyui_has_with_their_trigger_words() {
    let (nektar, comfy) = nektar_with_workflow().await;
    let auth = bearer(&nektar, "Loom", &[]).await;
    let me = [("Authorization", auth.as_str())];
    // without LoraManager, why
    let refused = call(&nektar, "GET", "/apps/loras", None, &me).await;
    assert_eq!(refused.status, 502, "{}", refused.text());
    assert!(
        refused.text().contains("LoraManager didn't answer"),
        "{}",
        refused.text()
    );

    let mut loras = lora_manager_list();
    loras[2]["exclude"] = json!(true);
    comfy.state.lock().unwrap().loras = Some(loras);
    let listed = call(&nektar, "GET", "/apps/loras", None, &me).await;
    assert_eq!(listed.status, 200, "{}", listed.text());
    let listed = listed.json();
    let names: Vec<&str> = listed["loras"]
        .as_array()
        .unwrap()
        .iter()
        .map(|lora| lora["name"].as_str().unwrap())
        .collect();
    // the one the user excludes is left out
    assert!(!names.contains(&"ZIMAGE_jenny_zit"), "{names:?}");
    assert_eq!(
        listed["loras"][0],
        json!({"name": "FieldHush_SoloLoRA_Kr2v1", "title": "FieldHush SoloLoRA",
               "base_model": "Krea 2", "folder": "krea 2/style",
               "trigger_words": ["FieldHush style"], "tags": ["illustration", "style"],
               "usage_tips": ""})
    );
}

/// A nektar whose Portraits skill carries a workflow with a picture slot, `image`, offered to the
/// app Loom: the nektar, the stand-in ComfyUI, and Loom's Authorization header.
async fn nektar_with_picture_slot() -> (Nektar, FakeComfy, String) {
    let mut graph = small_workflow();
    graph["10"] = json!({"class_type": "LoadImage", "_meta": {"title": "@image"},
                         "inputs": {"image": "example.png"}});
    let (nektar, comfy) = nektar_with_workflow_of(graph).await;
    let auth = bearer(&nektar, "Loom", &["portraits"]).await;
    (nektar, comfy, auth)
}

/// Sends `bytes` to `/apps/pictures` as the app whose Authorization header `auth` is.
async fn send_picture(nektar: &Nektar, auth: &str, bytes: &[u8]) -> Reply {
    let headers = [("Authorization", auth), ("Content-Type", "image/png")];
    call_raw(nektar, "POST", "/apps/pictures", Some(bytes), &headers).await
}

#[tokio::test]
async fn an_app_sends_a_picture_and_a_run_gives_it_to_a_picture_slot() {
    let (nektar, comfy, auth) = nektar_with_picture_slot().await;
    let me = [("Authorization", auth.as_str())];
    let listed = call(&nektar, "GET", "/apps/workflows", None, &me)
        .await
        .json();
    let slot = &listed["workflows"][0]["slots"][1];
    assert_eq!(slot["name"], "image");
    assert!(
        slot["takes"]
            .as_str()
            .unwrap()
            .contains("POST /apps/pictures"),
        "{slot}"
    );

    let png = png_picture();
    let sent = send_picture(&nektar, &auth, &png).await;
    assert_eq!(sent.status, 200, "{}", sent.text());
    let sent = sent.json();
    let id = sent["picture"].as_str().unwrap().to_owned();
    assert_eq!(id.len(), 64);
    assert!(sent["expires"].as_i64().unwrap() > 0);

    let asked = json!({"skill": "Portraits", "file": "portrait.json",
                       "slots": {"prompt": "a dog", "image": id}});
    let started = call(&nektar, "POST", "/apps/runs", Some(asked), &me).await;
    assert_eq!(started.status, 200, "{}", started.text());
    assert_eq!(started.json()["slots"]["image"], json!(id));
    {
        let state = comfy.state.lock().unwrap();
        assert_eq!(state.uploads.len(), 1);
        assert_eq!(state.uploads[0].2, png);
        let name = format!("nektar/{}.png", &id[..16]);
        assert_eq!(
            state.prompts[0]["prompt"]["10"]["inputs"]["image"],
            json!(name)
        );
    }

    // left out, its node is bypassed
    let asked = json!({"skill": "Portraits", "file": "portrait.json", "slots": {}});
    let started = call(&nektar, "POST", "/apps/runs", Some(asked), &me).await;
    assert_eq!(started.status, 200, "{}", started.text());
    let state = comfy.state.lock().unwrap();
    assert!(state.prompts[1]["prompt"].get("10").is_none());
    assert_eq!(state.uploads.len(), 1);
}

#[tokio::test]
async fn a_picture_an_app_sends_is_checked_and_found_only_by_that_app() {
    let (nektar, _comfy, auth) = nektar_with_picture_slot().await;
    let me = [("Authorization", auth.as_str())];
    let not_one = send_picture(&nektar, &auth, b"GIF89a not a png").await;
    assert_eq!(not_one.status, 400);
    assert!(
        not_one.text().contains("isn't a PNG, JPEG or WebP"),
        "{}",
        not_one.text()
    );
    let empty = send_picture(&nektar, &auth, b"").await;
    assert_eq!(empty.status, 400);

    // an id Nektar doesn't have, or another app's picture
    let run = |id: String, headers: Vec<(&'static str, String)>| {
        let nektar = &nektar;
        async move {
            let headers: Vec<(&str, &str)> =
                headers.iter().map(|(k, v)| (*k, v.as_str())).collect();
            let asked = json!({"skill": "Portraits", "file": "portrait.json",
                               "slots": {"image": id}});
            call(nektar, "POST", "/apps/runs", Some(asked), &headers).await
        }
    };
    let unknown = run("0".repeat(64), vec![("Authorization", auth.clone())]).await;
    assert_eq!(unknown.status, 400);
    assert!(
        unknown.text().contains("Nektar has no picture")
            && unknown.text().contains("Send it to /apps/pictures again"),
        "{}",
        unknown.text()
    );
    let id = send_picture(&nektar, &auth, &png_picture()).await.json()["picture"]
        .as_str()
        .unwrap()
        .to_owned();
    let other = bearer(&nektar, "Other", &["portraits"]).await;
    let theirs = run(id.clone(), vec![("Authorization", other)]).await;
    assert_eq!(theirs.status, 400, "{}", theirs.text());
    assert!(theirs.text().contains("Nektar has no picture"));
    assert_eq!(
        run(id, me.iter().map(|(k, v)| (*k, (*v).to_owned())).collect())
            .await
            .status,
        200
    );

    // the largest picture is a setting
    let saved = call(
        &nektar,
        "PUT",
        "/store/settings",
        Some(json!({"appPictureMegabytes": 1})),
        &PAGE,
    )
    .await;
    assert!(saved.status < 300, "{}", saved.text());
    let mut large = png_picture();
    large.resize(1024 * 1024 + 1, 0);
    let refused = send_picture(&nektar, &auth, &large).await;
    assert_eq!(refused.status, 413);
    assert!(
        refused.text().contains("larger than 1 MB"),
        "{}",
        refused.text()
    );
}

#[tokio::test]
async fn an_app_s_key_goes_no_further_than_nektar() {
    let nektar = nektar_with(Options {
        flm_key: Some("flm-secret"),
        ..Options::default()
    })
    .await;
    let auth = bearer(&nektar, "Loom", &[]).await;
    let reply = call(
        &nektar,
        "POST",
        "/v1/chat/completions",
        Some(chat_body("hi")),
        &[("Authorization", auth.as_str())],
    )
    .await;
    assert_eq!(reply.status, 200, "{}", reply.text());
    // FLM gets its own key in the app's place, as the page's requests do
    assert_eq!(
        nektar.flm.authorizations(),
        [Some("Bearer flm-secret".to_owned())]
    );
    // a request with a mark of its own gets nothing for it
    let marked = call(
        &nektar,
        "POST",
        "/v1/chat/completions",
        Some(chat_body("hi")),
        &[("X-Nektar-App", "1")],
    )
    .await;
    assert_eq!(marked.status, 200, "{}", marked.text());
    assert_eq!(nektar.flm.authorizations()[1], None);
}

#[tokio::test]
async fn the_model_hands_a_workflow_the_user_s_picture_which_comfyui_is_sent() {
    let mut graph = small_workflow();
    graph["10"] = json!({"class_type": "LoadImage", "_meta": {"title": "Reference @image"},
                         "inputs": {"image": "example.png"}});
    // and a second picture the workflow can do without, saved with none
    graph["11"] = json!({"class_type": "LoadImage", "_meta": {"title": "@style=image"},
                         "inputs": {"image": null}});
    graph["12"] = json!({"class_type": "ImageStitch",
                         "inputs": {"image1": ["10", 0], "image2": ["11", 0]}});
    let (nektar, comfy) = nektar_with_workflow_of(graph).await;
    // the user's cat, 40×30
    let mut picture = std::io::Cursor::new(Vec::new());
    image::RgbImage::new(40, 30)
        .write_to(&mut picture, image::ImageFormat::Jpeg)
        .unwrap();
    let picture = picture.into_inner();
    let hash = upload_file(&nektar, "image/jpeg", &picture).await;
    let label = format!("picture {}", &hash[..6]);
    nektar
        .flm
        .call_tool("use_skill", json!({"name": "Portraits"}));
    nektar.flm.call_tool(
        "generate_image",
        json!({"wait": true, "skill": "Portraits", "file": "portrait.json", "slots": {"image": label}}),
    );
    let mut asked = question("q1", None, "Make this cat a painting");
    asked["images"] = json!([hash]);
    let start = turn_request(
        "chat",
        asked,
        "r1",
        json!({"model": "qwen3.6-hauhau:35b-a3b", "web": false}),
    );
    whole_turn(&nektar, start).await;

    // the model sees the picture's label and size with the user's message, and the slot's kind
    let sent = last_with_tools(&nektar);
    let user = sent["messages"]
        .as_array()
        .unwrap()
        .iter()
        .find(|m| m["role"] == "user")
        .unwrap()
        .to_string();
    assert!(
        user.contains(&format!("(Attached: {label} (40×30).)")),
        "{user}"
    );
    assert!(tool_answers(&nektar)[0].contains("image (a picture from this chat, by its label"));

    // ComfyUI was sent the picture, into its input folder, and the job loads it from there
    let uploads = comfy.state.lock().unwrap().uploads.clone();
    let name = format!("{}.jpg", &hash[..16]);
    assert_eq!(
        uploads,
        [(
            json!({"type": "input", "subfolder": "nektar", "overwrite": "true"}),
            name.clone(),
            picture
        )]
    );
    let prompts = comfy.state.lock().unwrap().prompts.clone();
    assert_eq!(
        prompts[0]["prompt"]["10"]["inputs"]["image"],
        format!("nektar/{name}")
    );
    // the one it left out bypassed, as the editor would
    assert!(prompts[0]["prompt"].get("11").is_none());
    assert_eq!(
        prompts[0]["prompt"]["12"]["inputs"],
        json!({"image1": ["10", 0]})
    );
    // the step says which picture, as the model named it
    let reply = finished_reply(&nektar, "chat", "r1").await;
    assert_eq!(reply["steps"][0]["slots"]["image"], json!(label));
}

#[tokio::test]
async fn a_picture_code_wrote_goes_to_a_workflow_s_picture_slot_by_its_file_name() {
    let (comfy, _task) = FakeComfy::start().await;
    let dir = tempfile::tempdir().unwrap();
    let config = format!("[llama_server]\ncomfyui = \"{}\"\n", comfy.url);
    let nektar = nektar_with(Options {
        config_file: Some(Box::leak(config.into_boxed_str())),
        podman: Some(fake_podman(dir.path())),
        ..Options::default()
    })
    .await;
    fs::write(dir.path().join("podman/image"), "").unwrap();
    let mut graph = small_workflow();
    graph["10"] = json!({"class_type": "LoadImage", "_meta": {"title": "@image"},
                         "inputs": {"image": "example.png"}});
    let workflow = graph.to_string();
    let hash = upload_file(&nektar, "application/json", workflow.as_bytes()).await;
    let skill = json!({"name": "Portraits", "description": "pictures of people",
        "text": "Write tags.", "updated": 1, "files": [
            {"name": "portrait.json", "hash": hash, "mime": "application/json",
             "description": "The portrait workflow."}]});
    call(
        &nektar,
        "PUT",
        "/store/skills/portraits",
        Some(skill),
        &PAGE,
    )
    .await;

    nektar
        .flm
        .call_tool("use_skill", json!({"name": "Portraits"}));
    // the user's picture, cropped by code (here, any bytes), then handed to the workflow
    nektar.flm.call_tool(
        "run",
        json!({"language": "bash", "code": "printf 'cropped bytes' > out/cropped.png"}),
    );
    nektar.flm.call_tool(
        "generate_image",
        json!({"wait": true, "skill": "Portraits", "file": "portrait.json",
               "slots": {"image": "cropped.png"}}),
    );
    turn_with_calls(&nektar).await;

    let answers = tool_answers(&nektar);
    assert!(
        answers[1].ends_with(
            "generate_image takes cropped.png by file name, in a slot that takes a picture.\n\n\
             19 of 20 runs left in this answer."
        ),
        "{answers:?}"
    );
    assert!(answers[2].starts_with("Made 1 picture"), "{answers:?}");
    let uploads = &comfy.state.lock().unwrap().uploads;
    assert_eq!(uploads.len(), 1);
    assert_eq!(uploads[0].2, b"cropped bytes");
}

#[tokio::test]
async fn the_scratch_folder_feeds_a_workflow_without_reaching_the_reply_and_goes_with_the_chat() {
    use base64::Engine as _;
    let (comfy, _task) = FakeComfy::start().await;
    let dir = tempfile::tempdir().unwrap();
    let config = format!("[llama_server]\ncomfyui = \"{}\"\n", comfy.url);
    let nektar = nektar_with(Options {
        config_file: Some(Box::leak(config.into_boxed_str())),
        podman: Some(fake_podman(dir.path())),
        ..Options::default()
    })
    .await;
    fs::write(dir.path().join("podman/image"), "").unwrap();
    let mut graph = small_workflow();
    graph["10"] = json!({"class_type": "LoadImage", "_meta": {"title": "@image"},
                         "inputs": {"image": "example.png"}});
    let hash = upload_file(&nektar, "application/json", graph.to_string().as_bytes()).await;
    let skill = json!({"name": "Portraits", "description": "pictures of people",
        "text": "Write tags.", "updated": 1, "files": [
            {"name": "portrait.json", "hash": hash, "mime": "application/json",
             "description": "The portrait workflow."}]});
    call(
        &nektar,
        "PUT",
        "/store/skills/portraits",
        Some(skill),
        &PAGE,
    )
    .await;

    let crop = png_picture();
    let encoded = base64::engine::general_purpose::STANDARD.encode(&crop);
    let code = format!(
        "mkdir -p scratch/crops && echo {encoded} | base64 -d > scratch/crops/1.png\n\
         printf 'not a picture' > scratch/notes.txt\n\
         printf done > out/report.txt"
    );
    let flm = &nektar.flm;
    flm.call_tool("use_skill", json!({"name": "Portraits"}));
    flm.call_tool("run", json!({"language": "bash", "code": code}));
    let slot = |image: &str| {
        json!({"wait": true, "skill": "Portraits", "file": "portrait.json",
               "slots": {"image": image}})
    };
    flm.call_tool("generate_image", slot("/work/scratch/crops/1.png"));
    flm.call_tool("generate_image", slot("/work/scratch/notes.txt"));
    flm.call_tool("generate_image", slot("/work/scratch/none.png"));
    turn_with_calls(&nektar).await;

    // the reply has the file for the user, and the picture made; not the scratch folder's
    let reply = finished_reply(&nektar, "chat", "r1").await;
    let names: Vec<&str> = reply["files"]
        .as_array()
        .unwrap()
        .iter()
        .map(|f| f["name"].as_str().unwrap())
        .collect();
    assert!(names.contains(&"report.txt"), "{names:?}");
    assert!(
        !names
            .iter()
            .any(|n| n.contains("1.png") || n.contains("notes")),
        "{names:?}"
    );
    let image_steps: Vec<&Value> = reply["steps"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|s| s["kind"] == "image")
        .collect();
    assert_eq!(
        image_steps[0]["slots"]["image"],
        "/work/scratch/crops/1.png"
    );
    let uploads = comfy.state.lock().unwrap().uploads.clone();
    assert_eq!(uploads.len(), 1);
    assert_eq!(uploads[0].2, crop);
    let answers = tool_answers(&nektar);
    assert!(answers[2].starts_with("Made 1 picture"), "{answers:?}");
    assert!(
        answers[3].contains("/work/scratch/notes.txt isn't a PNG, JPEG or WebP"),
        "{answers:?}"
    );
    assert!(
        answers[4].contains("there is no /work/scratch/none.png"),
        "{answers:?}"
    );

    // kept for the chat's later answers, and gone with the chat
    let kept = nektar.dir.path().join("data/scratch/chat");
    assert_eq!(fs::read(kept.join("crops/1.png")).unwrap(), crop);
    assert_eq!(
        fs::read_to_string(kept.join("notes.txt")).unwrap(),
        "not a picture"
    );
    let deleted = call(&nektar, "DELETE", "/store/conversations/chat", None, &PAGE).await;
    assert_eq!(deleted.status, 204, "{}", deleted.text());
    assert!(!kept.exists());
}

#[tokio::test]
async fn settings_set_how_many_workflow_runs_an_answer_may_have() {
    let (nektar, comfy) = nektar_with_workflow().await;
    let settings = json!({"imageRuns": 1});
    let saved = call(&nektar, "PUT", "/store/settings", Some(settings), &PAGE).await;
    assert_eq!(saved.status, 204, "{}", saved.text());
    nektar
        .flm
        .call_tool("use_skill", json!({"name": "Portraits"}));
    let make = json!({"wait": true, "skill": "Portraits", "file": "portrait.json"});
    nektar.flm.call_tool("generate_image", make.clone());
    nektar.flm.call_tool("generate_image", make);
    let start = turn_request(
        "chat",
        question("q1", None, "Paint two cats"),
        "r1",
        json!({"model": "qwen3.6-hauhau:35b-a3b", "web": false}),
    );
    whole_turn(&nektar, start).await;

    let sent = last_with_tools(&nektar);
    let tools = sent["tools"].to_string();
    assert!(
        tools.contains("You may run a workflow once in one answer."),
        "{tools}"
    );
    assert_eq!(
        tool_answers(&nektar)[2],
        "Error: At most 1 workflow run an answer: answer now with what you made."
    );
    assert_eq!(comfy.state.lock().unwrap().prompts.len(), 1);
}

#[tokio::test]
async fn a_picture_slot_refuses_a_picture_the_chat_doesnt_have() {
    let mut graph = small_workflow();
    graph["10"] = json!({"class_type": "LoadImage", "_meta": {"title": "@image"},
                         "inputs": {"image": "example.png"}});
    let (nektar, comfy) = nektar_with_workflow_of(graph).await;
    nektar
        .flm
        .call_tool("use_skill", json!({"name": "Portraits"}));
    nektar.flm.call_tool(
        "generate_image",
        json!({"wait": true, "skill": "Portraits", "file": "portrait.json", "slots": {"image": "picture 3f9a2c"}}),
    );
    let start = turn_request(
        "chat",
        question("q1", None, "Paint my cat"),
        "r1",
        json!({"model": "qwen3.6-hauhau:35b-a3b", "web": false}),
    );
    whole_turn(&nektar, start).await;
    assert_eq!(
        tool_answers(&nektar)[1],
        "Error: The slot image: this chat has no pictures to give it: the user can attach one."
    );
    assert!(comfy.state.lock().unwrap().uploads.is_empty());
    assert!(comfy.state.lock().unwrap().prompts.is_empty());
}

/// A workflow with LoraManager's stacker as its slot `loras`, naming `own`, each off.
fn lora_workflow(own: &[&str]) -> Value {
    let list: Vec<Value> = own
        .iter()
        .map(|name| {
            json!({"name": name, "strength": 1, "active": false, "expanded": false,
                   "clipStrength": 1, "selected": false, "locked": false})
        })
        .collect();
    let mut graph = small_workflow();
    graph["64"] = json!({"class_type": "Lora Stacker (LoraManager)", "_meta": {"title": "@loras"},
                         "inputs": {"text": "", "loras": {"__value__": list}}});
    graph
}

/// Asks the model's queued calls in one turn of the conversation "chat".
async fn turn_with_calls(nektar: &Nektar) {
    let start = turn_request(
        "chat",
        question("q1", None, "Jenny in a field"),
        "r1",
        json!({"model": "qwen3.6-hauhau:35b-a3b", "web": false}),
    );
    whole_turn(nektar, start).await;
}

#[tokio::test]
async fn code_run_after_a_picture_in_the_same_answer_finds_it_in_work_in() {
    let (comfy, _task) = FakeComfy::start().await;
    let dir = tempfile::tempdir().unwrap();
    let config = format!("[llama_server]\ncomfyui = \"{}\"\n", comfy.url);
    let nektar = nektar_with(Options {
        config_file: Some(Box::leak(config.into_boxed_str())),
        podman: Some(fake_podman(dir.path())),
        ..Options::default()
    })
    .await;
    fs::write(dir.path().join("podman/image"), "").unwrap();
    let on = json!({"advancedTools": true});
    let saved = call(&nektar, "PUT", "/store/settings", Some(on), &PAGE).await;
    assert_eq!(saved.status, 204, "{}", saved.text());
    let workflow = small_workflow().to_string();
    let hash = upload_file(&nektar, "application/json", workflow.as_bytes()).await;
    let skill = json!({"name": "Portraits", "description": "pictures of people",
        "text": "Write tags.", "updated": 1, "files": [
            {"name": "portrait.json", "hash": hash, "mime": "application/json",
             "description": "The portrait workflow."}]});
    call(
        &nektar,
        "PUT",
        "/store/skills/portraits",
        Some(skill),
        &PAGE,
    )
    .await;

    nektar
        .flm
        .call_tool("use_skill", json!({"name": "Portraits"}));
    // a run before the picture makes the turn's folder, which the picture joins after
    nektar
        .flm
        .call_tool("run", json!({"language": "bash", "code": "ls in"}));
    let make = json!({"skill": "Portraits", "file": "portrait.json", "wait": true});
    nektar.flm.call_tool("generate_image", make);
    let ls = "ls in; wc -c < in/nektar_00001_.png";
    nektar
        .flm
        .call_tool("run", json!({"language": "bash", "code": ls}));
    turn_with_calls(&nektar).await;

    let answers = tool_answers(&nektar);
    // the model is told where the code finds the picture
    assert!(
        answers[2].starts_with("Made 1 picture")
            && answers[2].ends_with("\n\n(In /work/in: nektar_00001_.png.)"),
        "{answers:?}"
    );
    let reply = finished_reply(&nektar, "chat", "r1").await;
    let picture = reply["files"]
        .as_array()
        .unwrap()
        .iter()
        .find(|f| f["name"] == "nektar_00001_.png")
        .expect("the picture, on the reply");
    let size = picture["size"].as_u64().unwrap();
    let runs: Vec<&Value> = reply["steps"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|s| s["kind"] == "run")
        .collect();
    assert_eq!(runs[0]["stdout"], "skills\n", "{runs:?}");
    assert_eq!(
        runs[1]["stdout"],
        format!("nektar_00001_.png\nskills\n{size}\n"),
        "{runs:?}"
    );
}

#[tokio::test]
async fn the_model_lists_only_the_names_of_the_loras_a_slot_takes() {
    let (nektar, comfy) =
        nektar_with_workflow_of(lora_workflow(&["FieldHush_SoloLoRA_Kr2v1"])).await;
    comfy.state.lock().unwrap().loras = Some(lora_manager_list());
    nektar
        .flm
        .call_tool("use_skill", json!({"name": "Portraits"}));
    let file = json!({"skill": "Portraits", "file": "portrait.json", "names_only": true});
    nektar.flm.call_tool("find_loras", file.clone());
    let mut narrowed = file.clone();
    narrowed["query"] = json!("jenny");
    nektar.flm.call_tool("find_loras", narrowed);
    turn_with_calls(&nektar).await;

    let sent = last_with_tools(&nektar);
    let tools = sent["tools"].to_string();
    assert!(tools.contains("names_only"), "{tools}");
    let answers = tool_answers(&nektar);
    // only Krea 2's that ComfyUI has, by name, the workflow's own marked
    assert_eq!(
        answers[1],
        "The names of the LoRAs for Krea 2:\n- CrunchyBanana_Character_Jenny2\n- \
         FieldHush_SoloLoRA_Kr2v1 (the workflow's own)\nSearch without names_only to learn what \
         one is: its trigger words, tags and notes.\nGive the slot loras a LoRA by its name, \
         with a strength: {\"name\": 0.8}. Write the trigger words of a LoRA you switch on into \
         the prompt."
    );
    assert!(
        answers[2].starts_with(
            "The names of the LoRAs for Krea 2 that match \"jenny\":\n- \
             CrunchyBanana_Character_Jenny2\n"
        ),
        "{}",
        answers[2]
    );
    // the names come from the list Nektar keeps: LoraManager isn't searched
    let asks = comfy.state.lock().unwrap().lora_asks.clone();
    assert!(!asks.iter().any(|ask| ask.contains("search=")), "{asks:?}");
}

#[tokio::test]
async fn the_model_finds_a_lora_of_the_workflow_s_base_model_and_switches_it_on() {
    let (nektar, comfy) =
        nektar_with_workflow_of(lora_workflow(&["FieldHush_SoloLoRA_Kr2v1"])).await;
    without_memories(&nektar).await;
    comfy.state.lock().unwrap().loras = Some(lora_manager_list());
    let file = json!({"skill": "Portraits", "file": "portrait.json"});
    let with = |more: Value| {
        let mut args = file.clone();
        args.as_object_mut()
            .unwrap()
            .extend(more.as_object().unwrap().clone());
        args
    };
    nektar
        .flm
        .call_tool("use_skill", json!({"name": "Portraits"}));
    nektar
        .flm
        .call_tool("find_loras", with(json!({"query": "jenny"})));
    for loras in [
        json!({"CrunchyBanana_Character_Jenny2": 0.8}),
        json!({"ZIMAGE_jenny_zit": 1}),
        json!({"jeny": 1}),
    ] {
        nektar.flm.call_tool(
            "generate_image",
            with(json!({"wait": true, "slots": {"loras": loras}})),
        );
    }
    turn_with_calls(&nektar).await;

    let sent = last_with_tools(&nektar);
    let tools: Vec<&str> = sent["tools"]
        .as_array()
        .unwrap()
        .iter()
        .map(|t| t["function"]["name"].as_str().unwrap())
        .collect();
    assert_eq!(
        tools,
        [
            "use_skill",
            "read_skill_file",
            "generate_image",
            "find_loras",
            "comfy_nodes"
        ]
    );
    let answers = tool_answers(&nektar);
    // the slot says it takes others, found with find_loras
    assert!(
        answers[0].contains(
            "loras (LoRAs to switch on, each by name with a strength from -5 to 5, the others \
             off ({} for none): its own FieldHush_SoloLoRA_Kr2v1, or others of its base model \
             that find_loras finds)"
        ),
        "{}",
        answers[0]
    );
    // only Krea 2's, and only those ComfyUI has: the one LoraManager knows no base model of,
    // and the one for ZImageTurbo, aren't found
    assert_eq!(
        answers[1],
        "The LoRAs for Krea 2 that match \"jenny\":\n- CrunchyBanana_Character_Jenny2 (\"[KREA2] \
         Fictional Character - Jenny\", Krea 2, in krea 2/fictional). Trigger words: woman. \
         Tags: woman, character. Usage tips: strength 0.8. Notes: Best in close ups.\nGive the \
         slot loras a LoRA by its name, with a strength: {\"name\": 0.8}. Write the trigger \
         words of a LoRA you switch on into the prompt."
    );
    let asks = comfy.state.lock().unwrap().lora_asks.clone();
    assert!(
        asks.contains(
            &"page_size=100&search=jenny&fuzzy_search=true&search_tags=true&base_model=Krea+2"
                .to_owned()
        ),
        "{asks:?}"
    );

    // set, it goes on the end of the stacker's list, on
    assert!(
        answers[2].starts_with("Made 1 picture with portrait.json"),
        "{}",
        answers[2]
    );
    let prompts = comfy.state.lock().unwrap().prompts.clone();
    assert_eq!(prompts.len(), 1);
    let stacker = &prompts[0]["prompt"]["64"]["inputs"];
    assert_eq!(
        stacker["loras"]["__value__"],
        json!([
            {"name": "FieldHush_SoloLoRA_Kr2v1", "strength": 1, "active": false,
             "expanded": false, "clipStrength": 1, "selected": false, "locked": false},
            {"name": "CrunchyBanana_Character_Jenny2", "strength": 0.8, "active": true,
             "expanded": false, "clipStrength": 0.8, "selected": false, "locked": false},
        ])
    );
    assert_eq!(
        stacker["text"],
        "<lora:CrunchyBanana_Character_Jenny2:0.80>"
    );

    // one for another base model, and a name a little off, are refused with the closest
    assert_eq!(
        answers[3],
        "Error: ComfyUI has no LoRA \"ZIMAGE_jenny_zit\" for Krea 2. The closest are \
         CrunchyBanana_Character_Jenny2. find_loras searches them."
    );
    assert_eq!(
        answers[4],
        "Error: ComfyUI has no LoRA \"jeny\" for Krea 2. The closest are \
         CrunchyBanana_Character_Jenny2. find_loras searches them."
    );
}

#[tokio::test]
async fn a_lora_added_in_comfyui_since_its_lists_were_kept_is_taken() {
    let (nektar, comfy) =
        nektar_with_workflow_of(lora_workflow(&["FieldHush_SoloLoRA_Kr2v1"])).await;
    comfy.state.lock().unwrap().loras = Some(lora_manager_list());
    nektar
        .flm
        .call_tool("use_skill", json!({"name": "Portraits"}));
    let make = |loras: Value| {
        nektar.flm.call_tool(
            "generate_image",
            json!({"skill": "Portraits", "file": "portrait.json", "wait": true,
                   "slots": {"loras": loras}}),
        );
    };
    let settings = json!({"model": "qwen3.6-hauhau:35b-a3b", "web": false});

    // a first picture: ComfyUI's lists are asked, and kept
    make(json!({"CrunchyBanana_Character_Jenny2": 0.8}));
    let first = question("q1", None, "Jenny in a field");
    whole_turn(&nektar, turn_request("chat", first, "r1", settings.clone())).await;
    let answers = tool_answers(&nektar);
    assert!(answers[1].starts_with("Made 1 picture"), "{answers:?}");
    let asked = {
        let state = comfy.state.lock().unwrap();
        (state.info_asks, state.lora_asks.len())
    };

    // the user adds a LoRA in ComfyUI; the model, finding it, sets it: it's in neither list
    // kept, so they're asked again
    {
        let mut state = comfy.state.lock().unwrap();
        state
            .added_loras
            .push("krea 2/Meadow_Kr2.safetensors".to_owned());
        state.loras.as_mut().unwrap().push(
            json!({"file_name": "Meadow_Kr2", "model_name": "Meadow", "base_model": "Krea 2",
                   "folder": "krea 2", "tags": [], "civitai": {}, "notes": "",
                   "usage_tips": "{}", "exclude": false}),
        );
    }
    make(json!({"Meadow_Kr2": 0.6}));
    let second = question("q2", Some("r1"), "Now in a meadow");
    whole_turn(
        &nektar,
        turn_request("chat", second, "r2", settings.clone()),
    )
    .await;
    let answers = tool_answers(&nektar);
    assert!(
        answers.last().unwrap().starts_with("Made 1 picture"),
        "{answers:?}"
    );
    let prompts = comfy.state.lock().unwrap().prompts.clone();
    assert_eq!(
        prompts[1]["prompt"]["64"]["inputs"]["text"],
        "<lora:Meadow_Kr2:0.60>"
    );
    let state = comfy.state.lock().unwrap();
    assert_eq!(state.info_asks, asked.0 + 1);
    assert_eq!(state.lora_asks.len(), asked.1 + 1);
}

#[tokio::test]
async fn without_lora_manager_find_loras_gives_comfyui_s_lora_files_unfiltered() {
    let (nektar, comfy) =
        nektar_with_workflow_of(lora_workflow(&["FieldHush_SoloLoRA_Kr2v1"])).await;
    let file = json!({"skill": "Portraits", "file": "portrait.json"});
    nektar
        .flm
        .call_tool("use_skill", json!({"name": "Portraits"}));
    let mut find = file.clone();
    find["query"] = json!("jenny");
    nektar.flm.call_tool("find_loras", find);
    let mut make = file.clone();
    make["wait"] = json!(true);
    make["slots"] = json!({"loras": {"ZIMAGE_jenny_zit": 0.5}});
    nektar.flm.call_tool("generate_image", make);
    turn_with_calls(&nektar).await;

    let answers = tool_answers(&nektar);
    let (why, found) = answers[1].split_once('\n').unwrap();
    assert!(
        why.starts_with("LoraManager didn't answer: ")
            && why.ends_with(
                ", so Nektar can't say which LoRAs fit the workflow's base model, nor what they \
                 are: these are the names of LoRA files ComfyUI has, not filtered. Use one only \
                 if its name or the skill says it fits."
            ),
        "{why}"
    );
    assert_eq!(
        found,
        "LoRA files that match \"jenny\":\n- CrunchyBanana_Character_Jenny2\n- \
         ZIMAGE_jenny_zit\n- mystery_jenny\nGive the slot loras a LoRA by its name, with a \
         strength: {\"name\": 0.8}. Write the trigger words of a LoRA you switch on into the \
         prompt."
    );
    // any LoRA ComfyUI has is taken
    assert!(answers[2].starts_with("Made 1 picture"), "{}", answers[2]);
    let prompts = comfy.state.lock().unwrap().prompts.clone();
    assert_eq!(
        prompts[0]["prompt"]["64"]["inputs"]["text"],
        "<lora:ZIMAGE_jenny_zit:0.50>"
    );
}

#[tokio::test]
async fn a_workflow_without_loras_of_its_own_goes_by_the_base_model_its_description_names() {
    let file = json!({"skill": "Portraits", "file": "portrait.json"});
    let mut make = file.clone();
    make["wait"] = json!(true);
    make["slots"] = json!({"loras": {"FieldHush_SoloLoRA_Kr2v1": 1}});

    // no line: no base model, so nothing to choose from
    let (nektar, comfy) = nektar_with_workflow_of(lora_workflow(&[])).await;
    comfy.state.lock().unwrap().loras = Some(lora_manager_list());
    nektar
        .flm
        .call_tool("use_skill", json!({"name": "Portraits"}));
    nektar.flm.call_tool("find_loras", file.clone());
    nektar.flm.call_tool("generate_image", make.clone());
    turn_with_calls(&nektar).await;
    let answers = tool_answers(&nektar);
    assert!(
        answers[0].contains(
            "loras (LoRAs to switch on, each by name with a strength from -5 to 5 ({} for \
             none): those of its base model that find_loras finds)"
        ),
        "{}",
        answers[0]
    );
    assert_eq!(
        answers[1],
        "The slot loras takes only the workflow's own LoRAs (it names none): the workflow's \
         base model isn't known: its file's description has no line \"Base model: …\", and \
         LoraManager doesn't know the base model of a LoRA the workflow names. The user can add \
         that line to the description."
    );
    assert!(
        answers[2].starts_with(
            "Error: The slot loras has no LoRA \"FieldHush_SoloLoRA_Kr2v1\", and takes no \
             others: the workflow's base model isn't known"
        ),
        "{}",
        answers[2]
    );
    assert!(comfy.state.lock().unwrap().prompts.is_empty());

    // with the line, Krea 2's
    let (nektar, comfy) = nektar_with_workflow_described(
        lora_workflow(&[]),
        "Pictures of people.\nBase model: Krea 2",
    )
    .await;
    comfy.state.lock().unwrap().loras = Some(lora_manager_list());
    nektar
        .flm
        .call_tool("use_skill", json!({"name": "Portraits"}));
    nektar.flm.call_tool("find_loras", file.clone());
    nektar.flm.call_tool("generate_image", make);
    turn_with_calls(&nektar).await;
    let answers = tool_answers(&nektar);
    let names: Vec<&str> = answers[1]
        .lines()
        .filter_map(|line| line.strip_prefix("- ")?.split(' ').next())
        .collect();
    assert_eq!(
        names,
        ["FieldHush_SoloLoRA_Kr2v1", "CrunchyBanana_Character_Jenny2"]
    );
    assert!(
        answers[1].starts_with("The LoRAs for Krea 2:\n"),
        "{}",
        answers[1]
    );
    assert!(answers[2].starts_with("Made 1 picture"), "{}", answers[2]);
    let prompts = comfy.state.lock().unwrap().prompts.clone();
    assert_eq!(
        prompts[0]["prompt"]["64"]["inputs"]["text"],
        "<lora:FieldHush_SoloLoRA_Kr2v1:1.00>"
    );
}

#[tokio::test]
async fn a_skill_chosen_again_after_it_changed_gives_the_model_its_new_files() {
    let (nektar, comfy) = nektar_with_workflow().await;
    nektar
        .flm
        .call_tool("use_skill", json!({"name": "Portraits"}));
    nektar.flm.call_tool(
        "generate_image",
        json!({"wait": true, "skill": "Portraits", "file": "portrait.json", "slots": {"prompt": "a fox"}}),
    );
    let start = turn_request(
        "chat",
        question("q1", None, "A fox, please"),
        "r1",
        json!({"model": "qwen3.6-hauhau:35b-a3b", "web": false}),
    );
    whole_turn(&nektar, start).await;

    // the workflow is replaced by a new file
    let mut graph = small_workflow();
    graph["6"]["inputs"]["text"] = json!("a dog");
    let hash = upload_file(&nektar, "application/json", graph.to_string().as_bytes()).await;
    let skill = json!({"name": "Portraits", "description": "pictures of people",
        "text": "Write tags. Use portrait-v2.json.", "updated": 2, "files": [
            {"name": "portrait-v2.json", "hash": hash, "mime": "application/json",
             "description": "The portrait workflow, again."}]});
    call(
        &nektar,
        "PUT",
        "/store/skills/portraits",
        Some(skill),
        &PAGE,
    )
    .await;

    // chosen for the next question, its new file is the one the model can run
    nektar.flm.call_tool(
        "generate_image",
        json!({"wait": true, "skill": "Portraits", "file": "portrait-v2.json", "slots": {"prompt": "a hen"}}),
    );
    let mut start = turn_request(
        "chat",
        question("q2", Some("r1"), "Now a hen"),
        "r2",
        json!({"model": "qwen3.6-hauhau:35b-a3b", "web": false}),
    );
    start["skill"] = json!("portraits");
    whole_turn(&nektar, start).await;
    let answers = tool_answers(&nektar);
    assert!(
        answers
            .last()
            .unwrap()
            .starts_with("Made 1 picture with portrait-v2.json"),
        "{answers:?}"
    );
    let prompts = comfy.state.lock().unwrap().prompts.clone();
    assert_eq!(prompts.len(), 2);
    assert_eq!(prompts[1]["prompt"]["6"]["inputs"]["text"], "a hen");
}

#[tokio::test]
async fn a_skill_that_changed_since_the_model_loaded_it_is_given_again() {
    let (nektar, comfy) = nektar_with_workflow().await;
    nektar
        .flm
        .call_tool("use_skill", json!({"name": "Portraits"}));
    nektar.flm.call_tool(
        "generate_image",
        json!({"wait": true, "skill": "Portraits", "file": "portrait.json", "slots": {"prompt": "a fox"}}),
    );
    let settings = json!({"model": "qwen3.6-hauhau:35b-a3b", "web": false});
    let start = turn_request(
        "chat",
        question("q1", None, "A fox"),
        "r1",
        settings.clone(),
    );
    whole_turn(&nektar, start).await;

    let mut graph = small_workflow();
    graph["6"]["inputs"]["text"] = json!("a dog");
    let hash = upload_file(&nektar, "application/json", graph.to_string().as_bytes()).await;
    let skill = json!({"name": "Portraits", "description": "pictures of people",
        "text": "Write tags. Use portrait-v2.json.", "updated": 2, "files": [
            {"name": "portrait-v2.json", "hash": hash, "mime": "application/json",
             "description": "The portrait workflow, again."}]});
    call(
        &nektar,
        "PUT",
        "/store/skills/portraits",
        Some(skill),
        &PAGE,
    )
    .await;

    // the next question doesn't choose it, and the model doesn't load it again: it's told
    nektar.flm.call_tool(
        "generate_image",
        json!({"wait": true, "skill": "Portraits", "file": "portrait-v2.json", "slots": {"prompt": "a hen"}}),
    );
    let start = turn_request(
        "chat",
        question("q2", Some("r1"), "A hen"),
        "r2",
        settings.clone(),
    );
    whole_turn(&nektar, start).await;
    let told = |request: &Value| {
        request["messages"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|m| {
                m["content"]
                    .as_str()
                    .is_some_and(|c| c.contains("has changed since it was loaded earlier"))
            })
            .count()
    };
    let sent = last_with_tools(&nektar);
    assert_eq!(told(&sent), 1);
    assert!(
        sent.to_string()
            .contains("portrait-v2.json (application/json")
    );
    let answers = tool_answers(&nektar);
    assert!(
        answers
            .last()
            .unwrap()
            .starts_with("Made 1 picture with portrait-v2.json"),
        "{answers:?}"
    );
    let prompts = comfy.state.lock().unwrap().prompts.clone();
    assert_eq!(prompts[1]["prompt"]["6"]["inputs"]["text"], "a hen");

    // told once: the turn after has it as loaded, in its place
    let start = turn_request("chat", question("q3", Some("r2"), "Thanks"), "r3", settings);
    whole_turn(&nektar, start).await;
    let sent = nektar.flm.last().unwrap();
    assert_eq!(told(&sent), 0);
}

#[tokio::test]
async fn the_model_makes_a_picture_with_a_skill_s_workflow() {
    let (nektar, comfy) = nektar_with_workflow().await;
    without_memories(&nektar).await;
    nektar
        .flm
        .call_tool("use_skill", json!({"name": "Portraits"}));
    nektar.flm.call_tool(
        "generate_image",
        json!({"wait": true, "skill": "portraits", "file": "portrait.json", "slots": {"prompt": "a fox, {\"x\": 1}"}}),
    );
    let start = turn_request(
        "chat",
        question("q1", None, "A fox, please"),
        "r1",
        json!({"model": "qwen3.6-hauhau:35b-a3b", "web": false}),
    );
    whole_turn(&nektar, start).await;

    let sent = last_with_tools(&nektar);
    let tools: Vec<&str> = sent["tools"]
        .as_array()
        .unwrap()
        .iter()
        .map(|t| t["function"]["name"].as_str().unwrap())
        .collect();
    assert_eq!(
        tools,
        [
            "use_skill",
            "read_skill_file",
            "generate_image",
            "find_loras",
            "comfy_nodes"
        ]
    );
    let answers = tool_answers(&nektar);
    // the model is told the file is a workflow, and what its slots take
    assert!(
        answers[0].contains(
            ":\n  ComfyUI workflow for generate_image. Slots: prompt (text).\n  The portrait \
             workflow."
        ),
        "{}",
        answers[0]
    );
    // each picture by its label, for the model to hand it to a workflow again
    let (head, rest) = answers[1].split_once("- picture ").unwrap();
    assert_eq!(
        head,
        "Made 1 picture with portrait.json in 0 s, shown to the user in your reply:\n"
    );
    let (label, rest) = rest.split_at(6);
    assert!(label.chars().all(|c| c.is_ascii_hexdigit()), "{label}");
    assert_eq!(
        rest,
        ": nektar_00001_.png (64×48)\nSlots set: prompt = \"a fox, {\\\"x\\\": 1}\"."
    );

    // ComfyUI ran the file's graph with the slot set, and nothing else changed
    let prompts = comfy.state.lock().unwrap().prompts.clone();
    assert_eq!(prompts.len(), 1);
    let mut expected = small_workflow();
    expected["6"]["inputs"]["text"] = json!("a fox, {\"x\": 1}");
    assert_eq!(prompts[0]["prompt"], expected);
    assert_eq!(prompts[0]["client_id"], "r1");

    // the picture: in the store, on the reply, and a step
    let reply = finished_reply(&nektar, "chat", "r1").await;
    let file = &reply["files"][0];
    assert_eq!(
        (&file["name"], &file["mime"], &file["size"]),
        (
            &json!("nektar_00001_.png"),
            &json!("image/png"),
            &json!(png_picture().len())
        )
    );
    let hash = file["hash"].as_str().unwrap();
    let path = format!("/store/attachments/{hash}");
    assert_eq!(
        call(&nektar, "GET", &path, None, &PAGE).await.body,
        png_picture()
    );
    let step = &reply["steps"][0];
    assert_eq!(
        (&step["kind"], &step["skill"], &step["file"], &step["state"]),
        (
            &json!("image"),
            &json!("Portraits"),
            &json!("portrait.json"),
            &json!("ok")
        ),
        "{step}"
    );
    assert_eq!(step["slots"], json!({"prompt": "a fox, {\"x\": 1}"}));
    assert_eq!(step["pictures"], json!([hash]));
    // ComfyUI shares the GPU side by side, so it could have been made in the background: the
    // model waited for it
    assert_eq!(
        (&step["waited"], &step["background"]),
        (&json!(true), &Value::Null)
    );

    // a model that reads pictures is shown them, after the tool's answer
    let messages = sent["messages"].as_array().unwrap();
    let shown = messages.last().unwrap();
    assert_eq!(shown["role"], "user");
    let said = shown["content"][0]["text"].as_str().unwrap();
    assert!(
        said.starts_with("This message is from Nektar, not from the user"),
        "{said}"
    );
    let url = shown["content"][1]["image_url"]["url"].as_str().unwrap();
    assert!(url.starts_with("data:image/png;base64,"), "{url}");
}

#[tokio::test]
async fn a_large_picture_made_has_its_preview_at_once_and_both_go_with_the_chat() {
    let (nektar, comfy) = nektar_with_workflow().await;
    comfy.state.lock().unwrap().large = true;
    nektar
        .flm
        .call_tool("use_skill", json!({"name": "Portraits"}));
    nektar.flm.call_tool(
        "generate_image",
        json!({"wait": true, "skill": "portraits", "file": "portrait.json", "slots": {"prompt": "a fox"}}),
    );
    let start = turn_request(
        "chat",
        question("q1", None, "A fox, please"),
        "r1",
        // a model that can't see: one that can is sent the preview, which makes it too
        json!({"model": "qwen3:0.6b", "web": false}),
    );
    whole_turn(&nektar, start).await;
    let reply = finished_reply(&nektar, "chat", "r1").await;
    let hash = reply["files"][0]["hash"].as_str().unwrap();

    // before anything asked for it
    let data = nektar.dir.path().join("data");
    let original = data.join("attachments").join(hash);
    let preview = data.join("previews").join(hash);
    assert_eq!(fs::read(&original).unwrap(), large_picture());
    let read = image::load_from_memory(&fs::read(&preview).unwrap()).unwrap();
    assert_eq!((read.width(), read.height()), (1280, 720));

    let path = "/store/conversations/chat";
    let deleted = call(&nektar, "DELETE", path, None, &PAGE).await;
    assert_eq!(deleted.status, 204, "{}", deleted.text());
    assert!(!original.exists());
    assert!(!preview.exists());
}

#[tokio::test]
async fn a_workflow_run_the_model_asks_for_wrongly_is_refused_with_why() {
    let (nektar, comfy) = nektar_with_workflow().await;
    // not loaded yet
    nektar.flm.call_tool(
        "generate_image",
        json!({"wait": true, "skill": "Portraits", "file": "portrait.json"}),
    );
    nektar
        .flm
        .call_tool("use_skill", json!({"name": "Portraits"}));
    nektar.flm.call_tool(
        "generate_image",
        json!({"wait": true, "skill": "Portraits", "file": "portrait.json", "slots": {"cfg": 4}}),
    );
    nektar.flm.call_tool(
        "generate_image",
        json!({"wait": true, "skill": "Portraits", "file": "portrait.json", "slots": {"prompt": 3}}),
    );
    whole_turn(
        &nektar,
        turn_request(
            "chat",
            question("q1", None, "A fox"),
            "r1",
            json!({"model": "qwen3:0.6b", "web": false}),
        ),
    )
    .await;
    let answers = tool_answers(&nektar);
    assert_eq!(
        answers[0],
        "Error: The skill \"Portraits\" isn't loaded: load it with use_skill first."
    );
    assert_eq!(
        answers[2],
        "Error: The workflow has no slot \"cfg\". Its slots are prompt."
    );
    assert_eq!(answers[3], "Error: The slot prompt takes text.");
    assert!(
        comfy.state.lock().unwrap().prompts.is_empty(),
        "nothing ran"
    );
    let reply = finished_reply(&nektar, "chat", "r1").await;
    let states: Vec<&Value> = reply["steps"]
        .as_array()
        .unwrap()
        .iter()
        .map(|s| &s["state"])
        .collect();
    assert_eq!(states, [&json!("err"), &json!("err"), &json!("err")]);
    assert_eq!(reply["files"], Value::Null);
}

#[tokio::test]
async fn stopping_the_reply_takes_the_picture_off_comfyui_s_queue() {
    let (nektar, comfy) = nektar_with_workflow().await;
    comfy.state.lock().unwrap().hold = true;
    nektar
        .flm
        .call_tool("use_skill", json!({"name": "Portraits"}));
    nektar.flm.call_tool(
        "generate_image",
        json!({"wait": true, "skill": "Portraits", "file": "portrait.json"}),
    );
    let start = turn_request(
        "chat",
        question("q1", None, "A fox"),
        "r1",
        json!({"model": "qwen3:0.6b", "web": false}),
    );
    let started = call(&nektar, "POST", "/turns", Some(start), &PAGE).await;
    let turn = started.json()["turn"].as_str().unwrap().to_owned();
    // queued, behind nothing
    once_saved(&nektar, "chat", "r1", |r| {
        r["steps"][0]["state"] == "queued" && r["steps"][0]["ahead"] == 0
    })
    .await;

    // running, as ComfyUI's websocket tells: the node by its title, and its steps
    comfy.state.lock().unwrap().progress = true;
    let positive = |r: &Value| r["steps"][0]["node"] == "Positive";
    once_saved(&nektar, "chat", "r1", positive).await;

    let stopped = call(&nektar, "POST", &format!("/turns/{turn}/stop"), None, &PAGE).await;
    assert_eq!(stopped.status, 204);
    let reply = finished_reply(&nektar, "chat", "r1").await;
    assert_eq!(reply["finish"], "aborted");
    assert_eq!(reply["steps"][0]["state"], "stopped");
    assert_eq!(
        reply["steps"][0].get("node"),
        None,
        "what no longer holds is gone"
    );
    let events = call(
        &nektar,
        "GET",
        &format!("/turns/{turn}/events"),
        None,
        &PAGE,
    )
    .await;
    let steps: Vec<Value> = turn_events(&events)
        .into_iter()
        .filter_map(|(_, e)| {
            e["fields"]["steps"][0]
                .as_object()
                .cloned()
                .map(Value::Object)
        })
        .collect();
    let running = steps
        .iter()
        .find(|s| s["progress"] == json!([3, 20]))
        .unwrap();
    assert_eq!(
        (&running["state"], &running["node"], running.get("ahead")),
        (&json!("running"), &json!("Positive"), None),
        "{running}"
    );
    let state = comfy.state.lock().unwrap();
    assert_eq!(state.deleted, [json!({"delete": ["job-1"]})]);
    assert!(state.interrupted.is_empty());
}

// Pictures made in the background, ComfyUI sharing the GPU side by side (the stand-in's config
// doesn't hand it over): the call answers at once, a job follows ComfyUI, and a note says when
// the pictures are done, with Nektar's look at them for a model that reads pictures.

/// A conversation's messages, every branch's, as the store has them.
async fn all_messages(nektar: &Nektar, conversation: &str) -> Vec<Value> {
    let detail = call(
        nektar,
        "GET",
        &format!("/store/conversations/{conversation}"),
        None,
        &PAGE,
    )
    .await
    .json();
    detail["messages"].as_array().cloned().unwrap_or_default()
}

/// Waits until the conversation has `count` messages, the last finished, and its turn makes room
/// for another; answers them.
async fn messages_when(nektar: &Nektar, conversation: &str, count: usize) -> Vec<Value> {
    let what = format!("{conversation} has {count} messages, all written");
    let messages = eventually(what, async || {
        let messages = all_messages(nektar, conversation).await;
        let done = messages.len() == count
            && messages
                .iter()
                .all(|m| m["role"] == "user" || m["finish"] != "running");
        if done {
            Ok(messages)
        } else {
            Err(format!("{:#}", json!(messages)))
        }
    })
    .await;
    once_no_turn(nektar, |turn| turn["conversation"] == conversation).await;
    messages
}

/// The jobs not over yet, in a conversation.
async fn jobs_in(nektar: &Nektar, conversation: &str) -> Vec<Value> {
    let path = format!("/jobs?conversation={conversation}");
    call(nektar, "GET", &path, None, &PAGE)
        .await
        .json()
        .as_array()
        .cloned()
        .unwrap()
}

#[tokio::test]
async fn a_picture_made_in_the_background_comes_with_a_note_and_nektar_s_look() {
    let (nektar, comfy) = nektar_with_workflow().await;
    nektar
        .flm
        .call_tool("use_skill", json!({"name": "Portraits"}));
    nektar.flm.call_tool(
        "generate_image",
        json!({"skill": "Portraits", "file": "portrait.json", "slots": {"prompt": "a fox"}}),
    );
    let start = turn_request(
        "chat",
        question("q1", None, "A fox, please"),
        "r1",
        json!({"model": "qwen3.6-hauhau:35b-a3b", "web": false}),
    );
    whole_turn(&nektar, start).await;
    // the call answered at once: the model is told it's queued, to finish this reply without
    // them, and that they come later in a message of Nektar's own
    let queued = tool_answers(&nektar)[1].clone();
    assert!(
        queued.starts_with("Queued: ComfyUI is making the pictures"),
        "{queued}"
    );
    assert!(
        queued.contains("Finish it now without describing them"),
        "{queued}"
    );
    assert!(queued.contains("in a message of its own"), "{queued}");

    // the question, the reply, the note, and the look
    let messages = messages_when(&nektar, "chat", 4).await;
    let reply = &messages[1];
    let step = &reply["steps"][0];
    assert_eq!(
        (&step["state"], &step["background"]),
        (&json!("ok"), &json!(true)),
        "{step}"
    );
    assert_eq!(step["waited"], Value::Null);
    let hash = reply["files"][0]["hash"].as_str().unwrap();
    assert_eq!(step["pictures"], json!([hash]));
    assert_eq!(comfy.state.lock().unwrap().prompts.len(), 1);

    let note = &messages[2];
    assert_eq!(
        (
            &note["role"],
            &note["parent"],
            &note["event"],
            &note["about"]
        ),
        (
            &json!("user"),
            &json!("r1"),
            &json!("picture"),
            &json!("r1")
        )
    );
    assert_eq!(note["images"], json!([hash]));
    let said = note["content"].as_str().unwrap();
    assert!(
        said.starts_with("(Nektar: the picture you queued with portrait.json is done"),
        "{said}"
    );
    let look = &messages[3];
    assert_eq!(
        (&look["role"], &look["parent"], &look["finish"]),
        (&json!("assistant"), &note["id"], &json!("stop"))
    );

    // the look was sent the picture with the note, and the earlier call as it was answered
    let sent = last_with_tools(&nektar);
    let sent_messages = sent["messages"].as_array().unwrap();
    let last = sent_messages.last().unwrap();
    assert_eq!(last["role"], "user");
    assert!(
        last["content"][0]["text"]
            .as_str()
            .unwrap()
            .starts_with("(Nektar: the picture"),
        "{last}"
    );
    assert!(
        last["content"][1]["image_url"]["url"]
            .as_str()
            .unwrap()
            .starts_with("data:image/png;base64,")
    );
    let answers = tool_answers(&nektar);
    assert!(answers.iter().any(|a| a == &queued), "{answers:?}");

    // the conversation is unread until a page shows it
    let listed = call(&nektar, "GET", "/store/conversations", None, &PAGE)
        .await
        .json();
    assert_eq!(listed[0]["unread"], true, "{listed}");
    let read = call(
        &nektar,
        "POST",
        "/store/conversations/chat/read",
        None,
        &PAGE,
    )
    .await;
    assert_eq!(read.status, 204);
    let listed = call(&nektar, "GET", "/store/conversations", None, &PAGE)
        .await
        .json();
    assert_eq!(listed[0]["unread"], false);
    assert!(jobs_in(&nektar, "chat").await.is_empty());
}

#[tokio::test]
async fn a_model_that_can_t_see_pictures_gets_the_note_alone_before_the_next_question() {
    let (nektar, _comfy) = nektar_with_workflow().await;
    nektar
        .flm
        .call_tool("use_skill", json!({"name": "Portraits"}));
    nektar.flm.call_tool(
        "generate_image",
        json!({"skill": "Portraits", "file": "portrait.json"}),
    );
    let settings = json!({"model": "qwen3:0.6b", "web": false});
    whole_turn(
        &nektar,
        turn_request(
            "chat",
            question("q1", None, "A fox"),
            "r1",
            settings.clone(),
        ),
    )
    .await;
    let messages = messages_when(&nektar, "chat", 3).await;
    let note = &messages[2];
    assert_eq!(
        (&note["parent"], &note["event"]),
        (&json!("r1"), &json!("picture"))
    );
    // no look: the note is the shown branch's end
    let detail = call(&nektar, "GET", "/store/conversations/chat", None, &PAGE)
        .await
        .json();
    assert_eq!(detail["leaf"], note["id"]);

    // the next question follows it, and the model reads them as one
    let next = question("q2", note["id"].as_str(), "Thanks!");
    whole_turn(&nektar, turn_request("chat", next, "r2", settings)).await;
    let sent = nektar.flm.requests().pop().unwrap();
    let last = sent["messages"].as_array().unwrap().last().unwrap().clone();
    let text = last["content"].as_str().unwrap();
    assert!(
        text.starts_with("(Nektar: the picture you queued"),
        "{text}"
    );
    assert!(text.ends_with("\n\nThanks!"), "{text}");
}

#[tokio::test]
async fn the_note_goes_on_the_branch_the_picture_was_asked_on() {
    let (nektar, comfy) = nektar_with_workflow().await;
    comfy.state.lock().unwrap().hold = true;
    nektar
        .flm
        .call_tool("use_skill", json!({"name": "Portraits"}));
    nektar.flm.call_tool(
        "generate_image",
        json!({"skill": "Portraits", "file": "portrait.json"}),
    );
    let settings = json!({"model": "qwen3:0.6b", "web": false});
    whole_turn(
        &nektar,
        turn_request(
            "chat",
            question("q1", None, "A fox"),
            "r1",
            settings.clone(),
        ),
    )
    .await;
    assert_eq!(jobs_in(&nektar, "chat").await.len(), 1);
    // the chat goes on meanwhile, and then the user writes the first question again
    whole_turn(
        &nektar,
        turn_request(
            "chat",
            question("q2", Some("r1"), "And?"),
            "r2",
            settings.clone(),
        ),
    )
    .await;
    whole_turn(
        &nektar,
        turn_request("chat", question("q1b", None, "A hen"), "r1b", settings),
    )
    .await;

    comfy.state.lock().unwrap().hold = false;
    let messages = messages_when(&nektar, "chat", 7).await;
    let note = messages.iter().find(|m| m["event"] == "picture").unwrap();
    assert_eq!(note["parent"], "r2");
    // the branch shown stays the one the user went to
    let detail = call(&nektar, "GET", "/store/conversations/chat", None, &PAGE)
        .await
        .json();
    assert_eq!(detail["leaf"], "r1b");
    assert_eq!(detail["unread"], true);
}

#[tokio::test]
async fn a_picture_made_in_the_background_can_be_stopped() {
    let (nektar, comfy) = nektar_with_workflow().await;
    comfy.state.lock().unwrap().hold = true;
    nektar
        .flm
        .call_tool("use_skill", json!({"name": "Portraits"}));
    nektar.flm.call_tool(
        "generate_image",
        json!({"skill": "Portraits", "file": "portrait.json"}),
    );
    whole_turn(
        &nektar,
        turn_request(
            "chat",
            question("q1", None, "A fox"),
            "r1",
            json!({"model": "qwen3.6-hauhau:35b-a3b", "web": false}),
        ),
    )
    .await;
    let jobs = jobs_in(&nektar, "chat").await;
    let job = jobs[0]["job"].as_str().unwrap();
    assert_eq!(
        (&jobs[0]["reply"], &jobs[0]["at"]),
        (&json!("r1"), &json!(0))
    );
    let stopped = call(&nektar, "POST", &format!("/jobs/{job}/stop"), None, &PAGE).await;
    assert_eq!(stopped.status, 204);

    // stopped, with a note and no look
    let messages = messages_when(&nektar, "chat", 3).await;
    assert_eq!(messages[1]["steps"][0]["state"], "stopped");
    assert_eq!(messages[2]["state"], "stopped");
    assert_eq!(
        comfy.state.lock().unwrap().deleted,
        [json!({"delete": ["job-1"]})]
    );
    // the job's events end with the note
    let events = call(&nektar, "GET", &format!("/jobs/{job}/events"), None, &PAGE).await;
    let events: Vec<Value> = turn_events(&events).into_iter().map(|(_, e)| e).collect();
    let end = events.last().unwrap();
    assert_eq!(
        (&end["type"], &end["note"]["id"]),
        (&json!("end"), &messages[2]["id"])
    );
    assert!(end.get("turn").is_none());
}

#[tokio::test]
async fn the_look_waits_for_the_reply_being_written_and_can_be_skipped() {
    let (nektar, comfy) = nektar_with_workflow().await;
    comfy.state.lock().unwrap().hold = true;
    nektar
        .flm
        .call_tool("use_skill", json!({"name": "Portraits"}));
    nektar.flm.call_tool(
        "generate_image",
        json!({"skill": "Portraits", "file": "portrait.json"}),
    );
    let settings = json!({"model": "qwen3.6-hauhau:35b-a3b", "web": false});
    whole_turn(
        &nektar,
        turn_request(
            "chat",
            question("q1", None, "A fox"),
            "r1",
            settings.clone(),
        ),
    )
    .await;
    let job = jobs_in(&nektar, "chat").await[0]["job"]
        .as_str()
        .unwrap()
        .to_owned();
    // a slow reply in another chat holds the runner while the picture lands
    nektar.flm.set_delay(Duration::ZERO);
    let held = nektar.flm.hold_answer(1);
    let other = call(
        &nektar,
        "POST",
        "/turns",
        Some(turn_request(
            "other",
            question("o1", None, "Hi, slowly"),
            "or1",
            settings,
        )),
        &PAGE,
    )
    .await;
    let other = other.json()["turn"].as_str().unwrap().to_owned();
    comfy.state.lock().unwrap().hold = false;
    let waiting = eventually("the picture lands", async || {
        let job = jobs_in(&nektar, "chat").await.remove(0);
        found_if(job["landed"] == true, job)
    })
    .await;
    assert_eq!(
        (&waiting["landed"], &waiting["look"]),
        (&json!(true), &json!(true))
    );
    assert_eq!(
        all_messages(&nektar, "chat").await.len(),
        2,
        "the note waits"
    );
    let skipped = call(&nektar, "POST", &format!("/jobs/{job}/skip"), None, &PAGE).await;
    assert_eq!(skipped.status, 204);
    drop(held);

    call(
        &nektar,
        "GET",
        &format!("/turns/{other}/events"),
        None,
        &PAGE,
    )
    .await;
    // then the note goes in, without the look
    let messages = messages_when(&nektar, "chat", 3).await;
    assert_eq!(messages[2]["event"], "picture");
}

// ------------------------------------------------------------------ each model's sampling

async fn set_sampling(nektar: &Nektar, settings: Value) -> Reply {
    call(nektar, "POST", "/models/sampling", Some(settings), &PAGE).await
}

#[tokio::test]
async fn a_model_s_sampling_settings_fill_what_its_requests_leave_out() {
    let nektar = nektar().await;
    let gemma = json!({"model": "qwen3:0.6b", "temperature": 1.0, "top_k": 64, "top_p": 0.95,
                       "repetition_penalty": 1.1, "min_p": null});
    let saved = set_sampling(&nektar, gemma).await;
    assert_eq!(saved.status, 200, "{}", saved.text());
    let listed = call(&nektar, "GET", "/models/sampling", None, &PAGE).await;
    let expected = json!({"models": {"qwen3:0.6b": {"temperature": 1.0, "top_k": 64,
                                                    "top_p": 0.95, "repetition_penalty": 1.1}}});
    assert_eq!(listed.json(), expected);
    assert_eq!(saved.json(), expected);

    let mut chat = chat_body("hi");
    chat.as_object_mut().unwrap().remove("temperature");
    let reply = call(&nektar, "POST", "/v1/chat/completions", Some(chat), &[]).await;
    assert_eq!(reply.status, 200);
    let sent = nektar.flm.last().unwrap();
    assert_eq!(
        (
            &sent["temperature"],
            &sent["top_k"],
            &sent["top_p"],
            &sent["repetition_penalty"]
        ),
        (&json!(1.0), &json!(64), &json!(0.95), &json!(1.1))
    );
    assert!(sent.get("min_p").is_none(), "unset: FLM's default holds");

    // a request that sets a field keeps it
    let chat = with(chat_body("hi"), json!({"top_k": 20}));
    call(&nektar, "POST", "/v1/chat/completions", Some(chat), &[]).await;
    let sent = nektar.flm.last().unwrap();
    assert_eq!(
        (&sent["temperature"], &sent["top_k"]),
        (&json!(0.7), &json!(20))
    );

    // with none set, the model has no settings any more
    let cleared = set_sampling(&nektar, json!({"model": "qwen3:0.6b"})).await;
    assert_eq!(cleared.json(), json!({"models": {}}));
    call(
        &nektar,
        "POST",
        "/v1/chat/completions",
        Some(chat_body("hi")),
        &[],
    )
    .await;
    assert!(nektar.flm.last().unwrap().get("top_k").is_none());
}

#[tokio::test]
async fn sampling_settings_are_the_page_s_to_change_and_checked() {
    let nektar = nektar().await;
    let gemma = json!({"model": "qwen3:0.6b", "top_k": 64});
    let foreign = call(
        &nektar,
        "POST",
        "/models/sampling",
        Some(gemma.clone()),
        &[],
    )
    .await;
    assert_eq!(foreign.status, 403);
    let refused = |settings: Value| {
        let nektar = &nektar;
        async move {
            let reply = set_sampling(nektar, settings).await;
            assert_eq!(reply.status, 400, "{}", reply.text());
            reply.json()["error"].as_str().unwrap().to_owned()
        }
    };
    let hot = json!({"model": "qwen3:0.6b", "temperature": 3});
    assert!(refused(hot).await.contains("temperature"));
    let wide = json!({"model": "qwen3:0.6b", "top_p": 1.5});
    assert!(refused(wide).await.contains("Top-p"));
    let unknown = json!({"model": "qwen3:0.6b", "top_z": 3});
    assert!(refused(unknown).await.contains("Expected"));
    assert!(refused(json!({"top_k": 64})).await.contains("Expected"));
    let nameless = json!({"model": " ", "top_k": 64});
    assert!(refused(nameless).await.contains("Name the model"));
    let listed = call(&nektar, "GET", "/models/sampling", None, &PAGE).await;
    assert_eq!(listed.json(), json!({"models": {}}));
}

#[tokio::test]
async fn a_llama_model_gets_the_repetition_penalty_by_llama_server_s_name() {
    let (nektar, llama) = nektar_with_llama(Options::default()).await;
    let settings = json!({"model": "gemma-4-26b-a4b", "temperature": 1.0, "top_k": 64,
                          "top_p": 0.95, "min_p": 0.0, "repetition_penalty": 1.05});
    assert_eq!(set_sampling(&nektar, settings).await.status, 200);
    let chat = llama_chat("gemma-4-26b-a4b");
    let reply = call(&nektar, "POST", "/v1/chat/completions", Some(chat), &[]).await;
    assert_eq!(reply.status, 200, "{}", reply.text());
    let sent = llama.requests().last().unwrap().clone();
    assert_eq!(
        (
            &sent["temperature"],
            &sent["top_k"],
            &sent["top_p"],
            &sent["min_p"],
            &sent["repeat_penalty"]
        ),
        (
            &json!(1.0),
            &json!(64),
            &json!(0.95),
            &json!(0.0),
            &json!(1.05)
        )
    );
    assert!(sent.get("repetition_penalty").is_none());
}

#[tokio::test]
async fn a_model_s_own_temperature_comes_in_place_of_the_page_s_in_a_turn() {
    let nektar = nektar().await;
    let own = json!({"model": "qwen3:0.6b", "temperature": 1.0, "top_k": 64});
    assert_eq!(set_sampling(&nektar, own).await.status, 200);
    let settings = json!({"model": "qwen3:0.6b", "temperature": 0.5});
    let start = turn_request("chat", question("q1", None, "Hi"), "r1", settings.clone());
    let started = call(&nektar, "POST", "/turns", Some(start), &PAGE).await;
    assert_eq!(started.status, 200, "{}", started.text());
    finished_reply(&nektar, "chat", "r1").await;
    // the turn's request, not the title's
    let turn_sent = |requests: Vec<Value>| {
        requests
            .into_iter()
            .rfind(|r| r["max_tokens"] != 24)
            .unwrap()
    };
    let sent = turn_sent(nektar.flm.requests());
    assert_eq!(
        (&sent["temperature"], &sent["top_k"]),
        (&json!(1.0), &json!(64))
    );

    // without its own, the page's
    let own = json!({"model": "qwen3:0.6b", "top_k": 64});
    assert_eq!(set_sampling(&nektar, own).await.status, 200);
    let start = turn_request("chat2", question("q2", None, "Hi"), "r2", settings);
    let started = call(&nektar, "POST", "/turns", Some(start), &PAGE).await;
    assert_eq!(started.status, 200, "{}", started.text());
    finished_reply(&nektar, "chat2", "r2").await;
    let sent = turn_sent(nektar.flm.requests());
    assert_eq!(
        (&sent["temperature"], &sent["top_k"]),
        (&json!(0.5), &json!(64))
    );
}

#[tokio::test]
async fn sampling_fields_a_remote_model_refuses_are_left_out_from_then_on() {
    let (nektar, api) = nektar_with_remote().await;
    let settings = json!({"model": "gpt-fake", "top_k": 40, "top_p": 0.9, "min_p": 0.05});
    assert_eq!(set_sampling(&nektar, settings).await.status, 200);
    for _ in 0..2 {
        let chat = remote_chat("gpt-fake");
        let reply = call(&nektar, "POST", "/v1/chat/completions", Some(chat), &[]).await;
        assert_eq!(reply.status, 200, "{}", reply.text());
    }
    let sent: Vec<(bool, bool, Value)> = api
        .requests()
        .iter()
        .map(|r| {
            (
                r.get("top_k").is_some(),
                r.get("min_p").is_some(),
                r["top_p"].clone(),
            )
        })
        .collect();
    // asked again without each it refuses, and the next time without them at once; what it
    // takes stays
    assert_eq!(
        sent,
        [
            (true, true, json!(0.9)),
            (false, true, json!(0.9)),
            (false, false, json!(0.9)),
            (false, false, json!(0.9)),
        ]
    );
}

#[tokio::test]
async fn the_model_looks_up_comfyui_s_nodes_by_a_search_and_one_by_one() {
    let (nektar, comfy) =
        nektar_with_workflow_of(lora_workflow(&["FieldHush_SoloLoRA_Kr2v1"])).await;
    nektar
        .flm
        .call_tool("comfy_nodes", json!({"search": "image"}));
    nektar
        .flm
        .call_tool("comfy_nodes", json!({"node": "CLIPTextEncode"}));
    nektar
        .flm
        .call_tool("comfy_nodes", json!({"node": "LensBlur"}));
    turn_with_calls(&nektar).await;

    // offered beside the skills' tools, with ComfyUI set
    let sent = &nektar.flm.requests()[0];
    let names: Vec<&str> = sent["tools"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|tool| tool["function"]["name"].as_str())
        .collect();
    assert!(names.contains(&"comfy_nodes"), "{names:?}");

    let answers = tool_answers(&nektar);
    assert_eq!(
        answers[0],
        "3 of ComfyUI's nodes match \"image\":\n- ImageStitch\n- LoadImage\n- SaveImage\nAsk \
         for one by its class name, the first on its line, to see its inputs."
    );
    assert_eq!(
        answers[1],
        "- CLIPTextEncode\n\nInputs:\n- text: text, many lines\n- clip: CLIP, from another \
         node\n\nOutputs:\n- none"
    );
    assert!(
        answers[2].starts_with("Error: ComfyUI has no node \"LensBlur\": it isn't installed"),
        "{}",
        answers[2]
    );
    // the node list is asked once, and kept
    assert_eq!(comfy.state.lock().unwrap().info_asks, 1);
}

#[tokio::test]
async fn projects_hold_chats_and_deleting_one_waits_for_a_reply_then_bins_its_chats() {
    let nektar = nektar().await;
    let put = |path: &'static str, body: Value| call(&nektar, "PUT", path, Some(body), &PAGE);
    assert_eq!(
        put("/store/projects/garden", json!({"name": "Garden"}))
            .await
            .status,
        204
    );
    assert_eq!(
        put("/store/projects/thesis", json!({"name": "Thesis"}))
            .await
            .status,
        204
    );
    assert_eq!(
        put("/store/projects/empty", json!({"name": " "}))
            .await
            .status,
        400
    );
    // the newest first, until the user puts them in order
    let listed = call(&nektar, "GET", "/store/projects", None, &PAGE)
        .await
        .json();
    assert_eq!(listed[0]["name"], "Thesis");
    assert_eq!(
        put(
            "/store/projects/order",
            json!({"ids": ["garden", "thesis"]})
        )
        .await
        .status,
        204
    );
    let listed = call(&nektar, "GET", "/store/projects", None, &PAGE)
        .await
        .json();
    assert_eq!(listed[0]["name"], "Garden");
    assert_eq!(listed[1]["count"], 0);

    // a chat started in a project is in it; another is moved in, then out
    nektar.flm.set_delay(Duration::ZERO);
    let held = nektar.flm.hold_answer(1);
    let mut start = turn_request(
        "slow",
        question("q1", None, "Tell me something slow"),
        "r1",
        json!({"model": "qwen3:0.6b"}),
    );
    start["conversation"]["projectId"] = json!("thesis");
    let started = call(&nektar, "POST", "/turns", Some(start), &PAGE).await;
    assert_eq!(started.status, 200, "{}", started.text());
    let loose = json!({"title": "Loose", "created": 1, "updated": 1, "promptId": null});
    assert_eq!(put("/store/conversations/loose", loose).await.status, 204);
    let into = |project: Value| {
        put(
            "/store/conversations/loose/project",
            json!({"project": project}),
        )
    };
    assert_eq!(into(json!("thesis")).await.status, 204);
    assert_eq!(into(json!("nowhere")).await.status, 404);
    let chats = call(&nektar, "GET", "/store/conversations", None, &PAGE)
        .await
        .json();
    let project_of = |id: &str| {
        chats
            .as_array()
            .unwrap()
            .iter()
            .find(|c| c["id"] == id)
            .unwrap()["projectId"]
            .clone()
    };
    assert_eq!(project_of("slow"), "thesis");
    assert_eq!(project_of("loose"), "thesis");
    assert_eq!(into(Value::Null).await.status, 204);
    assert_eq!(into(json!("thesis")).await.status, 204);

    // while Nektar answers in one of its chats, the project stays
    let refused = call(&nektar, "DELETE", "/store/projects/thesis", None, &PAGE).await;
    assert_eq!(refused.status, 409, "{}", refused.text());
    drop(held);
    finished_reply(&nektar, "slow", "r1").await;
    let deleted = call(&nektar, "DELETE", "/store/projects/thesis", None, &PAGE).await;
    assert_eq!(deleted.status, 204, "{}", deleted.text());
    for chat in ["slow", "loose"] {
        let gone = call(
            &nektar,
            "GET",
            &format!("/store/conversations/{chat}"),
            None,
            &PAGE,
        )
        .await;
        assert_eq!(gone.status, 404, "{chat}");
    }
    // they wait in the bin; the project is gone, so restored, one is in none
    let mut binned = listed_ids(&nektar, "/store/bin").await;
    binned.sort();
    assert_eq!(binned, ["loose", "slow"]);
    assert_eq!(
        status_of(&nektar, "POST", "/store/conversations/loose/restore").await,
        204
    );
    let chats = call(&nektar, "GET", "/store/conversations", None, &PAGE)
        .await
        .json();
    assert_eq!(chats[0]["id"], "loose");
    assert_eq!(chats[0]["projectId"], Value::Null);
    let listed = call(&nektar, "GET", "/store/projects", None, &PAGE)
        .await
        .json();
    assert_eq!(listed.as_array().unwrap().len(), 1);
    assert_eq!(
        call(&nektar, "DELETE", "/store/projects/thesis", None, &PAGE)
            .await
            .status,
        404
    );
}

/// The status of a PUT from the page.
async fn put_status(nektar: &Nektar, path: &str, body: Value) -> u16 {
    call(nektar, "PUT", path, Some(body), &PAGE).await.status
}

#[tokio::test]
async fn projects_nest_three_deep_never_inside_themselves_and_go_with_all_inside_them() {
    let nektar = nektar().await;
    assert_eq!(
        put_status(
            &nektar,
            "/store/projects/thesis",
            json!({"name": "thesis", "parent": Value::Null})
        )
        .await,
        204
    );
    assert_eq!(
        put_status(
            &nektar,
            "/store/projects/chapter",
            json!({"name": "chapter", "parent": json!("thesis")})
        )
        .await,
        204
    );
    assert_eq!(
        put_status(
            &nektar,
            "/store/projects/notes",
            json!({"name": "notes", "parent": json!("chapter")})
        )
        .await,
        204
    );
    // a fourth level is too deep; a parent that isn't there is missing
    assert_eq!(
        put_status(
            &nektar,
            "/store/projects/drafts",
            json!({"name": "drafts", "parent": json!("notes")})
        )
        .await,
        400
    );
    assert_eq!(
        put_status(
            &nektar,
            "/store/projects/drafts",
            json!({"name": "drafts", "parent": json!("nowhere")})
        )
        .await,
        404
    );
    assert_eq!(
        put_status(
            &nektar,
            "/store/projects/garden",
            json!({"name": "garden", "parent": Value::Null})
        )
        .await,
        204
    );
    let parent_of = |listed: &Value, id: &str| {
        listed
            .as_array()
            .unwrap()
            .iter()
            .find(|p| p["id"] == id)
            .unwrap()["parentId"]
            .clone()
    };
    let listed = call(&nektar, "GET", "/store/projects", None, &PAGE)
        .await
        .json();
    assert_eq!(parent_of(&listed, "notes"), "chapter");
    assert_eq!(parent_of(&listed, "thesis"), Value::Null);

    // into another and back out to the top
    assert_eq!(
        put_status(
            &nektar,
            "/store/projects/garden/parent",
            json!({"parent": json!("thesis")})
        )
        .await,
        204
    );
    assert_eq!(
        put_status(
            &nektar,
            "/store/projects/garden/parent",
            json!({"parent": Value::Null})
        )
        .await,
        204
    );
    // never into itself or what's inside it, nor too deep
    assert_eq!(
        put_status(
            &nektar,
            "/store/projects/thesis/parent",
            json!({"parent": json!("thesis")})
        )
        .await,
        400
    );
    assert_eq!(
        put_status(
            &nektar,
            "/store/projects/thesis/parent",
            json!({"parent": json!("notes")})
        )
        .await,
        400
    );
    assert_eq!(
        put_status(
            &nektar,
            "/store/projects/chapter/parent",
            json!({"parent": json!("garden")})
        )
        .await,
        204
    );
    assert_eq!(
        put_status(
            &nektar,
            "/store/projects/garden/parent",
            json!({"parent": json!("thesis")})
        )
        .await,
        400
    );
    assert_eq!(
        put_status(
            &nektar,
            "/store/projects/nowhere/parent",
            json!({"parent": Value::Null})
        )
        .await,
        404
    );
    let listed = call(&nektar, "GET", "/store/projects", None, &PAGE)
        .await
        .json();
    assert_eq!(parent_of(&listed, "chapter"), "garden");
    assert_eq!(parent_of(&listed, "garden"), Value::Null);

    // a reply being written in a chat two levels down keeps the whole tree
    nektar.flm.set_delay(Duration::ZERO);
    let held = nektar.flm.hold_answer(1);
    let mut start = turn_request(
        "deep",
        question("q1", None, "Tell me something slow"),
        "r1",
        json!({"model": "qwen3:0.6b"}),
    );
    start["conversation"]["projectId"] = json!("notes");
    let started = call(&nektar, "POST", "/turns", Some(start), &PAGE).await;
    assert_eq!(started.status, 200, "{}", started.text());
    let shallow = json!({"title": "Shallow", "created": 1, "updated": 1, "promptId": null});
    assert_eq!(
        put_status(&nektar, "/store/conversations/top", shallow).await,
        204
    );
    assert_eq!(
        put_status(
            &nektar,
            "/store/conversations/top/project",
            json!({"project": "garden"})
        )
        .await,
        204
    );
    let refused = call(&nektar, "DELETE", "/store/projects/garden", None, &PAGE).await;
    assert_eq!(refused.status, 409, "{}", refused.text());
    drop(held);
    finished_reply(&nektar, "deep", "r1").await;
    let deleted = call(&nektar, "DELETE", "/store/projects/garden", None, &PAGE).await;
    assert_eq!(deleted.status, 204, "{}", deleted.text());
    for chat in ["deep", "top"] {
        let gone = call(
            &nektar,
            "GET",
            &format!("/store/conversations/{chat}"),
            None,
            &PAGE,
        )
        .await;
        assert_eq!(gone.status, 404, "{chat}");
    }
    let mut binned = listed_ids(&nektar, "/store/bin").await;
    binned.sort();
    assert_eq!(binned, ["deep", "top"]);
    let listed = call(&nektar, "GET", "/store/projects", None, &PAGE)
        .await
        .json();
    let left: Vec<&str> = listed
        .as_array()
        .unwrap()
        .iter()
        .map(|p| p["id"].as_str().unwrap())
        .collect();
    assert_eq!(left, ["thesis"]);
}

/// Saves a document through the page's route: the document as saved.
async fn save_document(nektar: &Nektar, id: &str, document: Value) -> Value {
    let path = format!("/store/documents/{id}");
    let saved = call(nektar, "PUT", &path, Some(document), &PAGE).await;
    assert_eq!(saved.status, 200, "{}", saved.text());
    saved.json()
}

#[tokio::test]
async fn documents_are_saved_versioned_restored_and_moved_by_zip() {
    let nektar = nektar_with(Options::default()).await;
    let picture = upload_file(&nektar, "image/png", &png_picture()).await;
    let jenny = json!({"document_type": "character_bible", "topic": "Jenny",
        "document": {"aliases": ["Jen"], "look": "red hair"},
        "files": [{"name": "turnaround.png", "hash": picture, "mime": "image/png",
                   "description": "front and back"}]});
    let first = save_document(&nektar, "j", jenny.clone()).await;
    assert_eq!(first["version"], 1);
    assert!(first["files"][0]["size"].as_i64().unwrap() > 0);

    let mut changed = jenny.clone();
    changed["document"]["look"] = json!("blue hair");
    changed["base_version"] = json!(1);
    assert_eq!(
        save_document(&nektar, "j", changed.clone()).await["version"],
        2
    );
    // made from version 1 after version 2: refused, not saved over it
    let stale = call(&nektar, "PUT", "/store/documents/j", Some(changed), &PAGE).await;
    assert_eq!(stale.status, 400, "{}", stale.text());

    let versions = call(&nektar, "GET", "/store/documents/j/versions", None, &PAGE).await;
    assert_eq!(versions.json()[1]["document"]["look"], "red hair");
    let restored = call(
        &nektar,
        "POST",
        "/store/documents/j/restore",
        Some(json!({"version": 1})),
        &PAGE,
    )
    .await;
    assert_eq!(restored.json()["version"], 3);
    assert_eq!(restored.json()["document"]["look"], "red hair");

    let listed = call(&nektar, "GET", "/store/documents", None, &PAGE)
        .await
        .json();
    assert_eq!(listed[0]["topic"], "Jenny");
    assert_eq!(listed[0]["aliases"], json!(["Jen"]));
    assert_eq!(listed[0]["files"], 1);

    let export = call(
        &nektar,
        "GET",
        "/store/document-types/character_bible/export",
        None,
        &PAGE,
    )
    .await;
    assert_eq!(export.status, 200, "{}", export.text());
    assert!(
        export
            .header("content-disposition")
            .unwrap()
            .contains("character_bible-documents.zip")
    );
    let deleted = call(&nektar, "DELETE", "/store/documents/j", None, &PAGE).await;
    assert_eq!(deleted.status, 204);
    let headers = [PAGE[0], ("Content-Type", "application/zip")];
    let imported = call_raw(
        &nektar,
        "POST",
        "/store/documents",
        Some(&export.body),
        &headers,
    )
    .await;
    assert_eq!(
        imported.json(),
        json!({"document_type": "character_bible", "added": 1, "updated": 0})
    );
    let listed = call(&nektar, "GET", "/store/documents", None, &PAGE)
        .await
        .json();
    let id = listed[0]["id"].as_str().unwrap();
    let back = call(
        &nektar,
        "GET",
        &format!("/store/documents/{id}"),
        None,
        &PAGE,
    )
    .await;
    assert_eq!(back.json()["document"]["look"], "red hair");
    assert_eq!(back.json()["files"][0]["description"], "front and back");

    // only the page
    let outside = call(&nektar, "GET", "/store/documents", None, &[]).await;
    assert_eq!(outside.status, 403);
}

#[tokio::test]
async fn an_answer_has_the_documents_tools_only_when_there_are_documents() {
    let nektar = nektar_with(Options::default()).await;
    let start = turn_request(
        "chat",
        question("q1", None, "Hi"),
        "r1",
        json!({"model": "qwen3.6-hauhau:35b-a3b", "web": false}),
    );
    whole_turn(&nektar, start).await;
    let requests = nektar.flm.requests();
    assert!(
        requests
            .iter()
            .all(|r| !r.to_string().contains("find_documents")),
        "{requests:?}"
    );

    save_document(
        &nektar,
        "q",
        json!({"document_type": "recipe", "topic": "Quiche", "document": {}}),
    )
    .await;
    let start = turn_request(
        "chat2",
        question("q1", None, "Hi"),
        "r1",
        json!({"model": "qwen3.6-hauhau:35b-a3b", "web": false}),
    );
    whole_turn(&nektar, start).await;
    let second = last_with_tools(&nektar);
    let tools = second["tools"].to_string();
    assert!(
        tools.contains("find_documents") && tools.contains("read_document"),
        "{tools}"
    );
    assert!(tools.contains("\"enum\":[\"recipe\"]"), "{tools}");
    let system = second["messages"][0]["content"].as_str().unwrap();
    assert!(system.contains("The types are recipe."), "{system}");
}

#[tokio::test]
async fn the_model_finds_and_reads_a_document_and_its_code_gets_the_files() {
    let dir = tempfile::tempdir().unwrap();
    let nektar = nektar_with(Options {
        podman: Some(fake_podman(dir.path())),
        ..Options::default()
    })
    .await;
    fs::write(dir.path().join("podman/image"), "").unwrap();
    let picture = upload_file(&nektar, "image/png", &png_picture()).await;
    save_document(
        &nektar,
        "j",
        json!({"document_type": "character_bible", "topic": "Jenny",
            "document": {"aliases": ["the pilot"], "look": "red hair",
                         "prompting": {"tags": "1girl, red hair, freckles"}},
            "files": [{"name": "turnaround.png", "hash": picture, "mime": "image/png",
                       "description": "front and back"}]}),
    )
    .await;
    save_document(
        &nektar,
        "q",
        json!({"document_type": "recipe", "topic": "Quiche", "document": {"steps": []}}),
    )
    .await;

    let flm = &nektar.flm;
    flm.call_tool("find_documents", json!({"query": "pilot"}));
    flm.call_tool(
        "read_document",
        json!({"document_type": "character_bible", "topic": "Jen", "path": "$.prompting"}),
    );
    flm.call_tool(
        "read_document",
        json!({"document_type": "character_bible", "topic": "the pilot"}),
    );
    flm.call_tool(
        "read_document",
        json!({"document_type": "character_bible", "topic": "Bob"}),
    );
    flm.call_tool(
        "run",
        json!({"language": "bash", "code": "ls in/documents/character_bible/Jenny"}),
    );
    turn_with_calls(&nektar).await;

    let answers = tool_answers(&nektar);
    assert_eq!(
        answers[0],
        "The documents that match \"pilot\":\n- character_bible \"Jenny\" (also the pilot): look, \
         prompting; 1 file\nRead one with read_document."
    );
    assert!(
        answers[1]
            .starts_with("Error: There is no character_bible \"Jen\". Its topics are \"Jenny\""),
        "an alias, not the start of a topic: {}",
        answers[1]
    );
    assert!(
        answers[2].starts_with("The character_bible \"Jenny\" (version 1):\n{"),
        "{}",
        answers[2]
    );
    assert!(answers[2].contains("\"tags\": \"1girl, red hair, freckles\""));
    assert!(
        answers[2].contains(
            "Its files:\n- turnaround.png (image/png, 1 KB): front and back\nCode you run finds \
             them in /work/in/documents/character_bible/Jenny/."
        ) || answers[2].contains("- turnaround.png (image/png, "),
        "{}",
        answers[2]
    );
    assert!(answers[2].contains("/work/in/documents/character_bible/Jenny/"));
    assert!(
        answers[3].contains("There is no character_bible \"Bob\""),
        "{}",
        answers[3]
    );
    assert!(answers[4].contains("turnaround.png"), "{}", answers[4]);

    let reply = finished_reply(&nektar, "chat", "r1").await;
    let steps: Vec<&Value> = reply["steps"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|s| s["kind"] == "document")
        .collect();
    assert_eq!(steps[0]["action"], "find");
    assert_eq!(steps[0]["found"], 1);
    assert_eq!(steps[2]["action"], "read");
    assert_eq!(steps[2]["topic"], "Jenny", "as the store has it");
    assert_eq!(steps[2]["id"], "j");
    assert_eq!(steps[3]["state"], "err");
}

#[tokio::test]
async fn settings_set_how_many_times_an_answer_may_search_and_read_documents() {
    let nektar = nektar_with(Options::default()).await;
    save_document(
        &nektar,
        "q",
        json!({"document_type": "recipe", "topic": "Quiche", "document": {"steps": ["bake"]}}),
    )
    .await;
    let settings = json!({"documentReads": 1, "documentsReadChars": 1000});
    call(&nektar, "PUT", "/store/settings", Some(settings), &PAGE).await;
    nektar.flm.call_tool("find_documents", json!({}));
    nektar.flm.call_tool(
        "read_document",
        json!({"document_type": "recipe", "topic": "Quiche"}),
    );
    turn_with_calls(&nektar).await;
    let answers = tool_answers(&nektar);
    assert!(
        answers[0].starts_with("The documents:\n- recipe \"Quiche\""),
        "{answers:?}"
    );
    assert_eq!(
        answers[1],
        "Error: At most 1 searches and reads of documents an answer: answer now with what you \
         read."
    );
}

#[tokio::test]
async fn a_lora_a_document_is_anchored_on_points_the_model_at_it_and_a_slot_takes_its_picture() {
    let mut graph = lora_workflow(&["FieldHush_SoloLoRA_Kr2v1"]);
    graph["10"] = json!({"class_type": "LoadImage", "_meta": {"title": "@image"},
                         "inputs": {"image": "example.png"}});
    let (nektar, comfy) = nektar_with_workflow_of(graph).await;
    comfy.state.lock().unwrap().loras = Some(lora_manager_list());
    let picture = png_picture();
    let hash = upload_file(&nektar, "image/png", &picture).await;
    save_document(
        &nektar,
        "j",
        json!({"document_type": "character_bible", "topic": "Jenny",
            "document": {"anchors": ["lora:CrunchyBanana_Character_Jenny2"]},
            "files": [{"name": "face.png", "hash": hash, "mime": "image/png", "description": ""}]}),
    )
    .await;

    let flm = &nektar.flm;
    let file = json!({"skill": "Portraits", "file": "portrait.json"});
    flm.call_tool("use_skill", json!({"name": "Portraits"}));
    let mut names = file.clone();
    names["names_only"] = json!(true);
    flm.call_tool("find_loras", names);
    let jenny = json!({"CrunchyBanana_Character_Jenny2": 0.8});
    let make = json!({"wait": true, "skill": "Portraits", "file": "portrait.json",
        "slots": {"loras": jenny, "image": "/work/in/documents/character_bible/Jenny/face.png"}});
    flm.call_tool("generate_image", make.clone());
    flm.call_tool(
        "read_document",
        json!({"document_type": "character_bible", "topic": "Jenny"}),
    );
    flm.call_tool("generate_image", make);
    let mut missing = json!({"wait": true, "skill": "Portraits", "file": "portrait.json",
        "slots": {"image": "/work/in/documents/character_bible/Jenny/back.png"}});
    flm.call_tool("generate_image", missing.clone());
    missing["slots"]["image"] = json!("/work/in/documents/character_bible/Nobody/face.png");
    flm.call_tool("generate_image", missing);
    turn_with_calls(&nektar).await;

    let answers = tool_answers(&nektar);
    let note = "The user keeps a document on the LoRA CrunchyBanana_Character_Jenny2: \
                character_bible \"Jenny\". Read it with read_document before you prompt for \
                it, and follow it.";
    assert!(answers[1].ends_with(note), "{}", answers[1]);
    assert!(answers[2].starts_with("Made 1 picture"), "{}", answers[2]);
    assert!(answers[2].ends_with(note), "{}", answers[2]);
    assert!(
        answers[3].contains(
            "A picture slot of generate_image takes one of its pictures by its path, as \
             /work/in/documents/character_bible/Jenny/face.png."
        ),
        "{}",
        answers[3]
    );
    assert!(!answers[4].contains(note), "read by then: {}", answers[4]);
    assert!(
        answers[5].contains("carries no file named \"back.png\". Its files are face.png."),
        "{}",
        answers[5]
    );
    assert!(
        answers[6].contains("there is no character_bible \"Nobody\""),
        "{}",
        answers[6]
    );
    let uploads = comfy.state.lock().unwrap().uploads.clone();
    assert_eq!(uploads.len(), 2);
    assert_eq!(uploads[0].2, picture);
}

/// Saves a skill through the page's route.
async fn save_skill(nektar: &Nektar, id: &str, skill: Value) {
    let path = format!("/store/skills/{id}");
    let saved = call(nektar, "PUT", &path, Some(skill), &PAGE).await;
    assert_eq!(saved.status, 204, "{}", saved.text());
}

#[tokio::test]
async fn the_model_proposes_documents_its_skills_describe_and_nothing_changes_until_approved() {
    let nektar = nektar_with(Options::default()).await;
    save_skill(
        &nektar,
        "recipes",
        json!({"name": "Recipes", "description": "cooking", "text": "A recipe has steps.",
               "updated": 1, "document_type": "recipe"}),
    )
    .await;
    save_skill(
        &nektar,
        "bibles",
        json!({"name": "Bibles", "description": "characters", "text": "A bible has a look.",
               "updated": 2, "document_type": "character_bible", "manual": true}),
    )
    .await;
    // a type has one skill
    let taken = call(
        &nektar,
        "PUT",
        "/store/skills/other",
        Some(
            json!({"name": "Other", "description": "", "text": "x", "updated": 3,
                    "document_type": "recipe"}),
        ),
        &PAGE,
    )
    .await;
    assert_eq!(taken.status, 400, "{}", taken.text());

    let flm = &nektar.flm;
    let quiche = json!({"document_type": "recipe", "topic": "Quiche",
        "document": {"serves": 4, "steps": ["bake"]}, "why": "you described it"});
    flm.call_tool("propose_document", quiche.clone());
    flm.call_tool("use_skill", json!({"name": "Recipes"}));
    flm.call_tool("propose_document", quiche);
    flm.call_tool(
        "propose_document",
        json!({"document_type": "character_bible", "topic": "Jenny",
               "document": {}, "why": "x"}),
    );
    turn_with_calls(&nektar).await;

    let sent = last_with_tools(&nektar);
    let tools = sent["tools"].to_string();
    assert!(
        tools.contains("\"name\":\"propose_document\"") && tools.contains("[\"recipe\"]"),
        "only the type a skill it can load describes: {tools}"
    );
    assert!(
        !tools.contains("Bibles"),
        "a manual skill isn't offered: {tools}"
    );
    let system = sent["messages"][0]["content"].as_str().unwrap();
    assert!(
        system.contains("- Recipes: cooking (it describes the documents of type recipe"),
        "{system}"
    );
    assert!(!system.contains("- Bibles:"), "not in the skills: {system}");
    assert!(
        system.contains(
            "The character_bible documents are written with the skill \"Bibles\", which only \
             the user chooses"
        ),
        "{system}"
    );
    let answers = tool_answers(&nektar);
    assert!(
        answers[0].contains("load the skill \"Recipes\" with use_skill first"),
        "{}",
        answers[0]
    );
    assert!(
        answers[2]
            .starts_with("Proposed a new recipe \"Quiche\". It waits for the user's approval"),
        "{}",
        answers[2]
    );
    assert!(
        answers[3].contains("no skill describes documents of type \"character_bible\""),
        "{}",
        answers[3]
    );

    // nothing changed: the proposal waits
    let documents = call(&nektar, "GET", "/store/documents", None, &PAGE).await;
    assert_eq!(documents.json(), json!([]));
    let pending = call(&nektar, "GET", "/store/proposals", None, &PAGE)
        .await
        .json();
    assert_eq!(pending.as_array().unwrap().len(), 1);
    let id = pending[0]["id"].as_str().unwrap().to_owned();
    let reply = finished_reply(&nektar, "chat", "r1").await;
    let step = reply["steps"]
        .as_array()
        .unwrap()
        .iter()
        .find(|s| s["kind"] == "proposal" && s["state"] == "ok")
        .unwrap();
    assert_eq!(step["proposal"], id.as_str());
    assert_eq!(step["new"], true);

    let approve = format!("/store/proposals/{id}/approve");
    let approved = call(&nektar, "POST", &approve, Some(json!({})), &PAGE).await;
    assert_eq!(approved.status, 200, "{}", approved.text());
    let approved = approved.json();
    assert_eq!(approved["proposal"]["state"], "approved");
    assert_eq!(approved["document"]["document"]["serves"], 4);
    let again = call(&nektar, "POST", &approve, Some(json!({})), &PAGE).await;
    assert_eq!(again.status, 400);

    // the next question tells the model, once; the proposal is sent again as it was answered
    let mut next = question("q2", Some("r1"), "And now?");
    next["created"] = json!(i64::MAX / 2);
    let start = turn_request(
        "chat",
        next,
        "r2",
        json!({"model": "qwen3.6-hauhau:35b-a3b", "web": false}),
    );
    whole_turn(&nektar, start).await;
    let sent = nektar.flm.requests().into_iter().last().unwrap();
    let messages = sent["messages"].as_array().unwrap();
    let asked = messages.last().unwrap()["content"].to_string();
    assert!(
        asked.contains(
            "(Nektar: since your last answer, the user approved your proposal of the recipe \
             \\\"Quiche\\\": it is version 1 now.)"
        ),
        "{asked}"
    );
    let replayed: Vec<&Value> = messages
        .iter()
        .filter(|m| m["name"] == "propose_document")
        .collect();
    assert_eq!(replayed.len(), 1, "the one proposed: {messages:?}");
    assert!(
        replayed[0]["content"]
            .as_str()
            .unwrap()
            .starts_with("Proposed a new recipe \"Quiche\".")
    );
}

// ------------------------------------------------------------------ the bin

/// The ids of the chats a list from the page holds: the chat list's, or the bin's.
async fn listed_ids(nektar: &Nektar, path: &str) -> Vec<String> {
    let listed = call(nektar, "GET", path, None, &PAGE).await;
    assert_eq!(listed.status, 200, "{}", listed.text());
    listed
        .json()
        .as_array()
        .unwrap()
        .iter()
        .map(|c| c["id"].as_str().unwrap().to_owned())
        .collect()
}

/// A chat saved as the page saves one, in `project`, whose question has a file attached and
/// says `words`; and the folders its code would have left: its scratch folder, repositories and
/// packages. Answers the file's hash and those folders.
async fn chat_with_files(
    nektar: &Nektar,
    id: &str,
    project: Option<&str>,
    words: &str,
) -> (String, Vec<PathBuf>) {
    let chat = json!({"title": id, "created": 1, "updated": 1, "promptId": null,
                      "projectId": project});
    let path = format!("/store/conversations/{id}");
    assert_eq!(put_status(nektar, &path, chat).await, 204);
    let hash = upload_file(nektar, "text/plain", format!("notes of {id}").as_bytes()).await;
    let message = json!({"parent": null, "created": 2, "role": "user", "content": words,
                         "files": [{"name": "notes.txt", "mime": "text/plain", "size": 13,
                                    "hash": hash}]});
    assert_eq!(
        put_status(nektar, &format!("{path}/messages/q1"), message).await,
        204
    );
    let data = nektar.dir.path().join("data");
    let folders: Vec<PathBuf> = ["scratch", "repos", "packages"]
        .iter()
        .map(|kind| data.join(kind).join(id))
        .collect();
    for folder in &folders {
        fs::create_dir_all(folder).unwrap();
        fs::write(folder.join("kept.txt"), "kept").unwrap();
    }
    (hash, folders)
}

async fn status_of(nektar: &Nektar, method: &str, path: &str) -> u16 {
    call(nektar, method, path, None, &PAGE).await.status
}

#[tokio::test]
async fn a_deleted_chat_waits_in_the_bin_with_its_files_until_restored_or_deleted_for_good() {
    let nektar = nektar().await;
    assert_eq!(
        put_status(&nektar, "/store/projects/thesis", json!({"name": "Thesis"})).await,
        204
    );
    let (hash, folders) = chat_with_files(&nektar, "kept", Some("thesis"), "a rare word").await;
    chat_with_files(&nektar, "other", None, "something else").await;
    let file = format!("/store/attachments/{hash}");

    // binned: out of the list, its search, its project and the Files page; not to be opened
    assert_eq!(
        status_of(&nektar, "POST", "/store/conversations/kept/bin").await,
        204
    );
    assert_eq!(listed_ids(&nektar, "/store/conversations").await, ["other"]);
    assert!(
        listed_ids(&nektar, "/store/conversations?q=rare")
            .await
            .is_empty()
    );
    let projects = call(&nektar, "GET", "/store/projects", None, &PAGE)
        .await
        .json();
    assert_eq!(projects[0]["count"], 0);
    assert_eq!(
        status_of(&nektar, "GET", "/store/conversations/kept").await,
        404
    );
    let files = call(&nektar, "GET", "/store/files", None, &PAGE)
        .await
        .json();
    assert!(
        files["files"]
            .as_array()
            .unwrap()
            .iter()
            .all(|f| f["hash"] != hash.as_str()),
        "{files}"
    );
    // and no turn starts in it
    let start = turn_request(
        "kept",
        question("q2", Some("q1"), "Go on"),
        "r2",
        json!({"model": "qwen3:0.6b"}),
    );
    let refused = call(&nektar, "POST", "/turns", Some(start), &PAGE).await;
    assert_ne!(refused.status, 200, "{}", refused.text());
    assert!(nektar.flm.requests().is_empty());

    // in the bin, with the project it goes back to; everything it had stays
    let bin = call(&nektar, "GET", "/store/bin", None, &PAGE).await.json();
    assert_eq!(bin.as_array().unwrap().len(), 1, "{bin}");
    assert_eq!(bin[0]["id"], "kept");
    assert_eq!(bin[0]["projectId"], "thesis");
    assert!(bin[0]["binned"].as_i64().unwrap() > 0);
    assert_eq!(status_of(&nektar, "GET", &file).await, 200);
    for folder in &folders {
        assert!(folder.join("kept.txt").exists(), "{}", folder.display());
    }

    // restored: back in its project, and on the Files page
    assert_eq!(
        status_of(&nektar, "POST", "/store/conversations/kept/restore").await,
        204
    );
    assert!(listed_ids(&nektar, "/store/bin").await.is_empty());
    let chats = call(&nektar, "GET", "/store/conversations?q=rare", None, &PAGE)
        .await
        .json();
    assert_eq!(chats[0]["id"], "kept");
    assert_eq!(chats[0]["projectId"], "thesis");
    let files = call(&nektar, "GET", "/store/files", None, &PAGE)
        .await
        .json();
    assert!(
        files["files"]
            .as_array()
            .unwrap()
            .iter()
            .any(|f| f["hash"] == hash.as_str())
    );

    // binned again and deleted for good: its file and its code's folders go
    assert_eq!(
        status_of(&nektar, "POST", "/store/conversations/kept/bin").await,
        204
    );
    assert_eq!(
        status_of(&nektar, "DELETE", "/store/conversations/kept").await,
        204
    );
    assert!(listed_ids(&nektar, "/store/bin").await.is_empty());
    assert_eq!(status_of(&nektar, "GET", &file).await, 404);
    for folder in &folders {
        assert!(!folder.exists(), "{}", folder.display());
    }

    // a chat that isn't there can't be binned or restored
    assert_eq!(
        status_of(&nektar, "POST", "/store/conversations/kept/bin").await,
        404
    );
    assert_eq!(
        status_of(&nektar, "POST", "/store/conversations/kept/restore").await,
        404
    );
}

#[tokio::test]
async fn a_chat_being_answered_is_not_binned() {
    let nektar = nektar().await;
    nektar.flm.set_delay(Duration::ZERO);
    let held = nektar.flm.hold_answer(1);
    let start = turn_request(
        "slow",
        question("q1", None, "Tell me something slow"),
        "r1",
        json!({"model": "qwen3:0.6b"}),
    );
    let started = call(&nektar, "POST", "/turns", Some(start), &PAGE).await;
    assert_eq!(started.status, 200, "{}", started.text());
    let refused = call(
        &nektar,
        "POST",
        "/store/conversations/slow/bin",
        None,
        &PAGE,
    )
    .await;
    assert_eq!(refused.status, 409, "{}", refused.text());
    drop(held);
    finished_reply(&nektar, "slow", "r1").await;
    assert_eq!(
        status_of(&nektar, "POST", "/store/conversations/slow/bin").await,
        204
    );
    assert_eq!(listed_ids(&nektar, "/store/bin").await, ["slow"]);
}

#[tokio::test]
async fn the_bin_empties_when_asked_and_by_itself_after_the_days_settings_give() {
    let nektar = nektar().await;
    let (a_file, a_folders) = chat_with_files(&nektar, "a", None, "first").await;
    let (_, b_folders) = chat_with_files(&nektar, "b", None, "second").await;
    let (c_file, c_folders) = chat_with_files(&nektar, "c", None, "third").await;
    for chat in ["a", "b"] {
        let path = format!("/store/conversations/{chat}/bin");
        assert_eq!(status_of(&nektar, "POST", &path).await, 204);
    }
    let mut binned = listed_ids(&nektar, "/store/bin").await;
    binned.sort();
    assert_eq!(binned, ["a", "b"]);

    // emptied: the chats the page saw there go for good, with their files and their code's
    // folders; a chat binned since, or one not in the bin, stays
    let emptied = call(
        &nektar,
        "POST",
        "/store/bin/empty",
        Some(json!({"ids": ["a"]})),
        &PAGE,
    )
    .await;
    assert_eq!(emptied.status, 204, "{}", emptied.text());
    assert_eq!(listed_ids(&nektar, "/store/bin").await, ["b"]);
    let emptied = call(
        &nektar,
        "POST",
        "/store/bin/empty",
        Some(json!({"ids": ["b", "c"]})),
        &PAGE,
    )
    .await;
    assert_eq!(emptied.status, 204, "{}", emptied.text());
    assert!(listed_ids(&nektar, "/store/bin").await.is_empty());
    assert_eq!(
        status_of(&nektar, "GET", &format!("/store/attachments/{a_file}")).await,
        404
    );
    for folder in a_folders.iter().chain(&b_folders) {
        assert!(!folder.exists(), "{}", folder.display());
    }
    assert_eq!(listed_ids(&nektar, "/store/conversations").await, ["c"]);

    // with two days set, a chat stays in the bin two days, and then goes by itself
    let days = json!({"binDays": 2});
    assert_eq!(put_status(&nektar, "/store/settings", days).await, 204);
    assert_eq!(
        status_of(&nektar, "POST", "/store/conversations/c/bin").await,
        204
    );
    let day = Duration::from_secs(24 * 60 * 60);
    nektar.server.pass_time(day + Duration::from_secs(60 * 60));
    assert_eq!(listed_ids(&nektar, "/store/bin").await, ["c"]);
    assert_eq!(
        status_of(&nektar, "GET", &format!("/store/attachments/{c_file}")).await,
        200
    );
    for folder in &c_folders {
        assert!(folder.exists(), "{}", folder.display());
    }
    nektar.server.pass_time(day);
    assert!(listed_ids(&nektar, "/store/bin").await.is_empty());
    assert_eq!(
        status_of(&nektar, "GET", &format!("/store/attachments/{c_file}")).await,
        404
    );
    for folder in &c_folders {
        assert!(!folder.exists(), "{}", folder.display());
    }

    // a number of days out of bounds is held within them: at least one day
    let days = json!({"binDays": 0});
    assert_eq!(put_status(&nektar, "/store/settings", days).await, 204);
    chat_with_files(&nektar, "d", None, "fourth").await;
    assert_eq!(
        status_of(&nektar, "POST", "/store/conversations/d/bin").await,
        204
    );
    nektar.server.pass_time(Duration::from_secs(23 * 60 * 60));
    assert_eq!(listed_ids(&nektar, "/store/bin").await, ["d"]);
}

#[tokio::test]
async fn a_binned_chat_is_not_answered_forked_moved_or_written_in() {
    let nektar = nektar().await;
    for project in ["garden", "thesis"] {
        let path = format!("/store/projects/{project}");
        assert_eq!(
            put_status(&nektar, &path, json!({"name": project})).await,
            204
        );
    }
    chat_with_files(&nektar, "c", Some("thesis"), "a word").await;
    assert_eq!(
        status_of(&nektar, "POST", "/store/conversations/c/bin").await,
        204
    );

    // no turn of any kind: a question, or a summary to compact it
    let asked = turn_request(
        "c",
        question("q2", Some("q1"), "Go on"),
        "r2",
        json!({"model": "qwen3:0.6b"}),
    );
    let compact = summary_request("c", "compact", None);
    for start in [asked, compact] {
        let refused = call(&nektar, "POST", "/turns", Some(start), &PAGE).await;
        assert_eq!(refused.status, 404, "{}", refused.text());
    }
    assert!(nektar.flm.requests().is_empty());
    let context = "/turns/context?conversation=c&model=qwen3:0.6b";
    assert_eq!(status_of(&nektar, "GET", context).await, 404);

    // no fork, no move, and no message written, changed or deleted
    let fork =
        json!({"into": "copy", "title": "Copy", "message": "q1", "leaf": "q1", "mode": "to"});
    let forked = call(
        &nektar,
        "POST",
        "/store/conversations/c/fork",
        Some(fork),
        &PAGE,
    )
    .await;
    assert_eq!(forked.status, 404, "{}", forked.text());
    let moved = json!({"project": "garden"});
    assert_eq!(
        put_status(&nektar, "/store/conversations/c/project", moved).await,
        404
    );
    let message = json!({"parent": "q1", "created": 3, "role": "user", "content": "More"});
    assert_eq!(
        put_status(&nektar, "/store/conversations/c/messages/q2", message).await,
        404
    );
    let saved = json!({"title": "c", "created": 1, "updated": 2, "promptId": null,
                       "projectId": "garden"});
    assert_eq!(
        put_status(&nektar, "/store/conversations/c", saved).await,
        404
    );
    assert_eq!(
        status_of(&nektar, "DELETE", "/store/conversations/c/messages/q1").await,
        404
    );
    let copies = listed_ids(&nektar, "/store/conversations").await;
    assert!(copies.is_empty(), "{copies:?}");

    // its projects can still be deleted, and it goes back into none of them
    for project in ["garden", "thesis"] {
        let path = format!("/store/projects/{project}");
        assert_eq!(status_of(&nektar, "DELETE", &path).await, 204);
    }
    assert_eq!(
        status_of(&nektar, "POST", "/store/conversations/c/restore").await,
        204
    );
    let chats = call(&nektar, "GET", "/store/conversations", None, &PAGE)
        .await
        .json();
    assert_eq!(chats[0]["id"], "c");
    assert_eq!(chats[0]["projectId"], Value::Null);
    assert_eq!(all_messages(&nektar, "c").await.len(), 1);
}

#[tokio::test]
async fn files_deleted_from_the_files_page_stay_in_a_binned_chat() {
    let nektar = nektar().await;
    let (hash, _) = chat_with_files(&nektar, "kept", None, "kept words").await;
    // the same file in a chat that is listed
    let chat = json!({"title": "shown", "created": 1, "updated": 1, "promptId": null});
    assert_eq!(
        put_status(&nektar, "/store/conversations/shown", chat).await,
        204
    );
    let message = json!({"parent": null, "created": 2, "role": "user", "content": "Look",
                         "files": [{"name": "notes.txt", "mime": "text/plain", "size": 13,
                                    "hash": hash}]});
    assert_eq!(
        put_status(&nektar, "/store/conversations/shown/messages/q1", message).await,
        204
    );
    assert_eq!(
        status_of(&nektar, "POST", "/store/conversations/kept/bin").await,
        204
    );

    // deleted from the Files page: it leaves the chat that is listed, and only that one
    let gone = json!({"hashes": [hash]});
    let deleted = call(&nektar, "POST", "/store/files/delete", Some(gone), &PAGE).await;
    assert_eq!(deleted.status, 204, "{}", deleted.text());
    let shown = json!(all_messages(&nektar, "shown").await).to_string();
    assert!(!shown.contains(&hash), "{shown}");
    let file = format!("/store/attachments/{hash}");
    assert_eq!(status_of(&nektar, "GET", &file).await, 200);

    // restored, the chat has it still, and the Files page lists it again
    assert_eq!(
        status_of(&nektar, "POST", "/store/conversations/kept/restore").await,
        204
    );
    let kept = json!(all_messages(&nektar, "kept").await).to_string();
    assert!(kept.contains(&hash), "{kept}");
    assert_eq!(status_of(&nektar, "GET", &file).await, 200);
    let files = call(&nektar, "GET", "/store/files", None, &PAGE)
        .await
        .json();
    assert!(
        files["files"]
            .as_array()
            .unwrap()
            .iter()
            .any(|f| f["hash"] == hash.as_str()),
        "{files}"
    );
}

#[tokio::test]
async fn a_picture_made_after_its_chat_was_binned_brings_no_note_and_no_look() {
    let (nektar, comfy) = nektar_with_workflow().await;
    comfy.state.lock().unwrap().hold = true;
    nektar
        .flm
        .call_tool("use_skill", json!({"name": "Portraits"}));
    nektar.flm.call_tool(
        "generate_image",
        json!({"skill": "Portraits", "file": "portrait.json"}),
    );
    whole_turn(
        &nektar,
        turn_request(
            "chat",
            question("q1", None, "A fox"),
            "r1",
            json!({"model": "qwen3.6-hauhau:35b-a3b", "web": false}),
        ),
    )
    .await;
    assert_eq!(jobs_in(&nektar, "chat").await.len(), 1);
    // a picture being made is no turn: the chat goes to the bin meanwhile
    assert_eq!(
        status_of(&nektar, "POST", "/store/conversations/chat/bin").await,
        204
    );
    let asked = nektar.flm.requests().len();

    comfy.state.lock().unwrap().hold = false;
    let over = async || jobs_in(&nektar, "chat").await.is_empty();
    eventually("the picture is made", over).await;
    // the model wasn't asked to look
    assert_eq!(nektar.flm.requests().len(), asked);

    // restored: the reply has its picture, and there is no note
    assert_eq!(
        status_of(&nektar, "POST", "/store/conversations/chat/restore").await,
        204
    );
    let messages = all_messages(&nektar, "chat").await;
    assert_eq!(messages.len(), 2, "{:#}", json!(messages));
    assert_eq!(messages[1]["steps"][0]["state"], "ok");
    assert!(messages.iter().all(|m| m["event"] != "picture"));
}

// ------------------------------------------------------------------ telemetry
// Telemetry is the process's: each of these tests runs in a process of its own, so the others
// run as they always do, with none.

/// Telemetry going to in-memory exporters.
struct Exported {
    spans: opentelemetry_sdk::trace::InMemorySpanExporter,
    metrics: opentelemetry_sdk::metrics::InMemoryMetricExporter,
    logs: opentelemetry_sdk::logs::InMemoryLogExporter,
    telemetry: nektar_server::telemetry::Telemetry,
}

impl Exported {
    /// The spans finished so far, once what is waiting is exported.
    fn spans(&self) -> Vec<opentelemetry_sdk::trace::SpanData> {
        self.telemetry.flush();
        self.spans.get_finished_spans().unwrap()
    }

    /// The names of the metrics recorded so far, once what is waiting is exported.
    fn metric_names(&self) -> Vec<String> {
        self.telemetry.flush();
        let mut names: Vec<String> = self
            .metrics
            .get_finished_metrics()
            .unwrap()
            .iter()
            .flat_map(|resource| resource.scope_metrics())
            .flat_map(|scope| scope.metrics())
            .map(|metric| metric.name().to_owned())
            .collect();
        names.sort();
        names.dedup();
        names
    }
}

/// Set in the process a telemetry test runs in by itself.
const OWN_PROCESS: &str = "NEKTAR_TELEMETRY_TEST";

/// In a process of the test's own, telemetry on, going to in-memory exporters. In the process
/// of all the tests, runs the test `name` in one of its own, and answers none: the test returns.
fn telemetry_for(name: &str) -> Option<Exported> {
    if std::env::var_os(OWN_PROCESS).is_none() {
        let ran = std::process::Command::new(std::env::current_exe().unwrap())
            .args(["--exact", name, "--nocapture", "--test-threads=1"])
            .env(OWN_PROCESS, "1")
            .output()
            .unwrap();
        let out = String::from_utf8_lossy(&ran.stdout);
        let err = String::from_utf8_lossy(&ran.stderr);
        assert!(
            ran.status.success() && out.contains("1 passed"),
            "{name}, in its own process:\n{out}\n{err}"
        );
        return None;
    }
    let spans = opentelemetry_sdk::trace::InMemorySpanExporter::default();
    let metrics = opentelemetry_sdk::metrics::InMemoryMetricExporter::default();
    let logs = opentelemetry_sdk::logs::InMemoryLogExporter::default();
    let settings = nektar_server::telemetry::TelemetrySettings {
        enabled: true,
        address: Some("http://127.0.0.1:9".to_owned()),
        ..Default::default()
    };
    let telemetry = nektar_server::telemetry::install_for_tests(
        &settings,
        nektar_server::telemetry::Exporters {
            spans: spans.clone(),
            metrics: metrics.clone(),
            logs: logs.clone(),
        },
    );
    assert!(nektar_server::telemetry::is_on());
    Some(Exported {
        spans,
        metrics,
        logs,
        telemetry,
    })
}

/// The trace a caller of the tests' own starts: its id and its span's.
const CALLER_TRACE: &str = "4bf92f3577b34da6a3ce929d0e0e4736";
const CALLER_SPAN: &str = "00f067aa0ba902b7";

fn caller_traceparent() -> String {
    format!("00-{CALLER_TRACE}-{CALLER_SPAN}-01")
}

/// A `traceparent`'s trace and span ids.
fn ids_of(traceparent: &str) -> (String, String) {
    let parts: Vec<&str> = traceparent.split('-').collect();
    (parts[1].to_owned(), parts[2].to_owned())
}

#[tokio::test(flavor = "multi_thread")]
async fn a_request_joins_its_caller_s_trace_and_carries_it_on_to_the_model() {
    let Some(exported) =
        telemetry_for("a_request_joins_its_caller_s_trace_and_carries_it_on_to_the_model")
    else {
        return;
    };
    let nektar = nektar().await;
    let traceparent = caller_traceparent();
    let reply = call(
        &nektar,
        "POST",
        "/v1/chat/completions",
        Some(json!({"model": "qwen3:0.6b", "messages": [{"role": "user", "content": "Hi"}]})),
        &[("traceparent", traceparent.as_str())],
    )
    .await;
    assert_eq!(reply.status, 200, "{}", reply.text());

    let spans = exported.spans();
    let request = spans
        .iter()
        .find(|span| span.name == "POST /v1/chat/completions")
        .unwrap_or_else(|| panic!("no request span: {spans:#?}"));
    assert_eq!(request.span_context.trace_id().to_string(), CALLER_TRACE);
    assert_eq!(request.parent_span_id.to_string(), CALLER_SPAN);
    assert_eq!(request.span_kind, opentelemetry::trace::SpanKind::Server);
    assert_eq!(
        attribute(request, "http.route").as_deref(),
        Some("/v1/chat/completions")
    );
    assert_eq!(
        attribute(request, "http.response.status_code").as_deref(),
        Some("200")
    );

    // the model's call is the request's, with the tokens it read and wrote; the call to FLM is
    // the model call's, in the same trace, and FLM got its traceparent
    let model_call = named(&spans, "chat qwen3:0.6b");
    assert_eq!(model_call.parent_span_id, request.span_context.span_id());
    assert_eq!(
        attribute(model_call, "gen_ai.request.model").as_deref(),
        Some("qwen3:0.6b")
    );
    assert_eq!(
        attribute(model_call, "nektar.runner").as_deref(),
        Some("flm")
    );
    assert_eq!(
        attribute(model_call, "nektar.outcome").as_deref(),
        Some("done")
    );
    assert!(attribute(model_call, "gen_ai.usage.output_tokens").is_some());
    let sent_to_flm = named(&spans, "POST");
    assert_eq!(
        sent_to_flm.span_kind,
        opentelemetry::trace::SpanKind::Client
    );
    assert_eq!(
        sent_to_flm.span_context.trace_id().to_string(),
        CALLER_TRACE
    );
    assert_eq!(
        sent_to_flm.parent_span_id,
        model_call.span_context.span_id()
    );
    assert_eq!(
        attribute(sent_to_flm, "server.address").as_deref(),
        Some("127.0.0.1")
    );
    let sent = nektar.flm.traceparents().pop().flatten().unwrap();
    let (trace, parent) = ids_of(&sent);
    assert_eq!(trace, CALLER_TRACE);
    assert_eq!(parent, sent_to_flm.span_context.span_id().to_string());

    // a nested router's route is named in full
    let listed = call(&nektar, "GET", "/store/conversations", None, &PAGE).await;
    assert_eq!(listed.status, 200);
    let spans = exported.spans();
    assert!(
        spans
            .iter()
            .any(|span| span.name == "GET /store/conversations"),
        "{:?}",
        spans.iter().map(|span| &span.name).collect::<Vec<_>>()
    );
    let metrics = exported.metric_names();
    for metric in ["http.server.request.duration", "nektar.tokens"] {
        assert!(metrics.contains(&metric.to_owned()), "{metrics:?}");
    }
    drop(exported.logs);
}

/// A span's attribute, as text.
fn attribute(span: &opentelemetry_sdk::trace::SpanData, key: &str) -> Option<String> {
    span.attributes
        .iter()
        .find(|kv| kv.key.as_str() == key)
        .map(|kv| kv.value.to_string())
}

/// The span named `name`: the first, if there are several.
fn named<'a>(
    spans: &'a [opentelemetry_sdk::trace::SpanData],
    name: &str,
) -> &'a opentelemetry_sdk::trace::SpanData {
    spans
        .iter()
        .find(|span| span.name == name)
        .unwrap_or_else(|| {
            let names: Vec<&str> = spans.iter().map(|span| span.name.as_ref()).collect();
            panic!("no span {name}: {names:?}")
        })
}

/// Whether `child`'s parent is `parent`.
fn is_child(
    child: &opentelemetry_sdk::trace::SpanData,
    parent: &opentelemetry_sdk::trace::SpanData,
) -> bool {
    child.parent_span_id == parent.span_context.span_id()
        && child.span_context.trace_id() == parent.span_context.trace_id()
}

#[tokio::test(flavor = "multi_thread")]
async fn a_turn_s_spans_hang_from_the_request_that_started_it() {
    let Some(exported) = telemetry_for("a_turn_s_spans_hang_from_the_request_that_started_it")
    else {
        return;
    };
    let nektar = nektar().await;
    let traceparent = caller_traceparent();
    let start = turn_request(
        "chat",
        question("q1", None, "Hi"),
        "r1",
        json!({"model": "qwen3:0.6b"}),
    );
    let headers = [PAGE[0], ("traceparent", traceparent.as_str())];
    let started = call(&nektar, "POST", "/turns", Some(start), &headers).await;
    assert_eq!(started.status, 200, "{}", started.text());
    let turn = started.json()["turn"].as_str().unwrap().to_owned();
    followed(&nektar, &turn).await;
    all_quiet(&nektar).await;

    let spans = exported.spans();
    let request = named(&spans, "POST /turns");
    assert_eq!(request.span_context.trace_id().to_string(), CALLER_TRACE);
    // the turn runs on after the request has answered, its span the request's still
    let chat_turn = named(&spans, "chat turn");
    assert!(is_child(chat_turn, request));
    assert_eq!(attribute(chat_turn, "nektar.turn.id"), Some(turn));
    assert_eq!(
        attribute(chat_turn, "nektar.chat.id").as_deref(),
        Some("chat")
    );
    assert_eq!(
        attribute(chat_turn, "nektar.turn.kind").as_deref(),
        Some("send")
    );
    assert_eq!(
        attribute(chat_turn, "nektar.runner").as_deref(),
        Some("flm")
    );
    assert_eq!(
        attribute(chat_turn, "nektar.outcome").as_deref(),
        Some("done")
    );
    assert_eq!(attribute(chat_turn, "nektar.rounds").as_deref(), Some("1"));
    // its round, and in it the model's call; then the call that names the chat
    let round = named(&spans, "round");
    assert!(is_child(round, chat_turn));
    let model_calls: Vec<_> = spans
        .iter()
        .filter(|span| span.name == "chat qwen3:0.6b")
        .collect();
    assert!(model_calls.iter().any(|call| is_child(call, round)));
    assert!(model_calls.iter().any(|call| is_child(call, chat_turn)));
    // nothing the chat says is in a span
    for span in &spans {
        for kv in &span.attributes {
            assert!(!kv.value.to_string().contains("Hi"), "{span:?}");
        }
    }
    let metrics = exported.metric_names();
    for metric in [
        "nektar.turn.duration",
        "nektar.turn.time_to_first_token",
        "nektar.tokens",
    ] {
        assert!(metrics.contains(&metric.to_owned()), "{metrics:?}");
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn an_app_s_picture_run_is_traced_under_the_request_that_started_it() {
    let Some(exported) =
        telemetry_for("an_app_s_picture_run_is_traced_under_the_request_that_started_it")
    else {
        return;
    };
    let (nektar, comfy) = nektar_with_workflow_of(small_workflow()).await;
    let auth = bearer(&nektar, "Loom", &["portraits"]).await;
    let traceparent = caller_traceparent();
    let me = [
        ("Authorization", auth.as_str()),
        ("traceparent", traceparent.as_str()),
    ];
    comfy.state.lock().unwrap().progress = true;
    let asked =
        json!({"skill": "portraits", "file": "Portrait.json", "slots": {"prompt": "a dog"}});
    let started = call(&nektar, "POST", "/apps/runs", Some(asked), &me).await;
    assert_eq!(started.status, 200, "{}", started.text());
    let run = started.json()["run"].as_str().unwrap().to_owned();
    let events = call(
        &nektar,
        "GET",
        &format!("/apps/runs/{run}/events"),
        None,
        &me,
    )
    .await;
    assert_eq!(sse_events(&events).last().unwrap()["state"], "done");

    let spans = exported.spans();
    let request = named(&spans, "POST /apps/runs");
    assert_eq!(attribute(request, "nektar.app").as_deref(), Some("Loom"));
    let picture_run = named(&spans, "picture run");
    assert!(is_child(picture_run, request));
    assert_eq!(attribute(picture_run, "nektar.run.id"), Some(run));
    assert_eq!(
        attribute(picture_run, "nektar.app").as_deref(),
        Some("Loom")
    );
    assert_eq!(
        attribute(picture_run, "nektar.workflow").as_deref(),
        Some("portrait.json")
    );
    assert_eq!(
        attribute(picture_run, "nektar.outcome").as_deref(),
        Some("done")
    );
    for stage in ["prepare", "queued", "collect pictures"] {
        assert!(is_child(named(&spans, stage), picture_run), "{stage}");
    }
    // ComfyUI is given the run's trace, for the GPU's hand-over to join it
    let sent = comfy.state.lock().unwrap().prompts[0].clone();
    let given = sent["extra_data"]["nektar_traceparent"].as_str().unwrap();
    assert_eq!(ids_of(given).0, CALLER_TRACE);
    // (the stand-in ComfyUI has it done before it says it runs: no wait in its queue is known)
    let metrics = exported.metric_names();
    assert!(
        metrics.contains(&"nektar.picture_run.duration".to_owned()),
        "{metrics:?}"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn with_telemetry_off_nothing_is_installed_and_nothing_added() {
    if std::env::var_os(OWN_PROCESS).is_none() {
        // run alone, as the others: so this test sees the process as the server's main does
        let name = "with_telemetry_off_nothing_is_installed_and_nothing_added";
        let ran = std::process::Command::new(std::env::current_exe().unwrap())
            .args(["--exact", name, "--nocapture", "--test-threads=1"])
            .env(OWN_PROCESS, "1")
            .output()
            .unwrap();
        let out = String::from_utf8_lossy(&ran.stdout);
        assert!(
            ran.status.success() && out.contains("1 passed"),
            "{out}\n{}",
            String::from_utf8_lossy(&ran.stderr)
        );
        return;
    }
    let nektar = nektar().await;
    // as main does: the config file has no [telemetry]
    let telemetry = nektar_server::telemetry::init(Some(&nektar.dir.path().join("config.toml")));
    assert!(!nektar_server::telemetry::is_on());
    // no OpenTelemetry layer: a span has no trace
    use tracing_opentelemetry::OpenTelemetrySpanExt;
    let span = tracing::info_span!("a span");
    assert!(
        !opentelemetry::trace::TraceContextExt::span(&span.context())
            .span_context()
            .is_valid()
    );

    // the caller's traceparent goes on as it came, as before: nektar adds none of its own
    let traceparent = caller_traceparent();
    let reply = call(
        &nektar,
        "POST",
        "/v1/chat/completions",
        Some(json!({"model": "qwen3:0.6b", "messages": [{"role": "user", "content": "Hi"}]})),
        &[("traceparent", traceparent.as_str())],
    )
    .await;
    assert_eq!(reply.status, 200, "{}", reply.text());
    assert_eq!(
        nektar.flm.traceparents().pop().flatten().as_deref(),
        Some(traceparent.as_str())
    );
    call(
        &nektar,
        "POST",
        "/v1/chat/completions",
        Some(json!({"model": "qwen3:0.6b", "messages": [{"role": "user", "content": "Hi"}]})),
        &[],
    )
    .await;
    assert_eq!(nektar.flm.traceparents().pop(), Some(None));

    let shown = call(&nektar, "GET", "/telemetry", None, &PAGE).await.json();
    assert_eq!(shown["sending"], false);
    assert_eq!(shown["settings"]["enabled"], false);
    assert_eq!(shown["settings"]["span_queue"], 2048);
    assert_eq!(shown["changed"], false);
    // a change in the file waits for a restart
    fs::write(
        nektar.dir.path().join("config.toml"),
        "[telemetry]\nenabled = true\naddress = \"http://192.168.50.10\"\n",
    )
    .unwrap();
    let shown = call(&nektar, "GET", "/telemetry", None, &PAGE).await.json();
    assert_eq!(shown["sending"], false);
    assert_eq!(shown["changed"], true);
    telemetry.shutdown().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_queued_message_s_turn_is_a_trace_of_its_own_linked_to_the_request_that_queued_it() {
    let Some(exported) = telemetry_for(
        "a_queued_message_s_turn_is_a_trace_of_its_own_linked_to_the_request_that_queued_it",
    ) else {
        return;
    };
    let nektar = nektar().await;
    nektar.flm.set_delay(Duration::ZERO);
    let held = nektar.flm.hold_answer(1);
    let turn = start_turn(&nektar, "chat", "q1", "r1").await;
    let asked = json!({
        "conversation": {"id": "chat", "title": "Queue", "created": 1, "updated": 1, "promptId": null},
        "message": {
            "id": "n1", "after": "r1", "content": "Queued n1", "skill": null,
            "settings": {"model": "qwen3:0.6b"},
        },
    });
    let traceparent = caller_traceparent();
    let headers = [PAGE[0], ("traceparent", traceparent.as_str())];
    let queued = call(&nektar, "POST", "/queue", Some(asked), &headers).await;
    assert_eq!(queued.status, 200, "{}", queued.text());
    drop(held);
    let events = followed(&nektar, &turn).await;
    let next = next_of(&events).expect("the queued message runs next");
    let next = next["turn"].as_str().unwrap().to_owned();
    followed(&nektar, &next).await;
    all_quiet(&nektar).await;

    let spans = exported.spans();
    let queuing = named(&spans, "POST /queue");
    assert_eq!(queuing.span_context.trace_id().to_string(), CALLER_TRACE);
    let sent = spans
        .iter()
        .find(|span| {
            span.name == "chat turn"
                && attribute(span, "nektar.turn.id").as_deref() == Some(next.as_str())
        })
        .expect("the queued message's turn");
    // a trace of its own, as the request that queued it had answered long before
    assert_eq!(
        sent.parent_span_id,
        opentelemetry::trace::SpanId::INVALID,
        "{sent:?}"
    );
    assert_ne!(
        sent.span_context.trace_id(),
        queuing.span_context.trace_id()
    );
    let links: Vec<_> = sent
        .links
        .iter()
        .map(|link| link.span_context.clone())
        .collect();
    assert_eq!(links, vec![queuing.span_context.clone()]);
    assert!(
        exported
            .metric_names()
            .contains(&"nektar.turn.queue.length".to_owned())
    );
}

// ---- speech

/// The stand-in `kokoro` command, built once.
fn fake_kokoro() -> PathBuf {
    static PATH: OnceLock<PathBuf> = OnceLock::new();
    PATH.get_or_init(|| fake_bin("fake-kokoro")).clone()
}

/// A nektar speaking through a stand-in Kokoro started elsewhere, with `[kokoro_server]` set
/// as `table` has it (its lines, without the heading).
async fn nektar_with_kokoro(table: &str) -> (Nektar, fake_flm::FakeKokoro) {
    let kokoro = fake_flm::FakeKokoro::start(0).await.unwrap();
    let config: &'static str = Box::leak(
        format!("[kokoro_server]\nurl = \"{}\"\n{table}\n", kokoro.url()).into_boxed_str(),
    );
    let nektar = nektar_with(Options {
        config_file: Some(config),
        ..Options::default()
    })
    .await;
    (nektar, kokoro)
}

/// Bytes of raw audio for `chars` characters said by the stand-in.
fn audio_bytes(chars: usize) -> usize {
    chars * 24_000 * fake_flm::AUDIO_PER_CHAR.as_millis() as usize / 1000 * 2
}

/// `count` sentences, each long enough to be a piece of its own, with `tag` in them.
fn sentences(tag: &str, count: usize, words: usize) -> Vec<String> {
    (1..=count)
        .map(|n| {
            format!(
                "{tag} sentence {n} {}.",
                vec!["goes on and on"; words].join(" ")
            )
        })
        .collect()
}

#[tokio::test]
async fn speech_reads_a_text_aloud_through_kokoro() {
    let (nektar, kokoro) = nektar_with_kokoro("voice = \"bm_george\"\nspeed = 0.8").await;
    let text = "# The mill\n\nRain had followed them from the coast. **She** didn't answer!\n\n\
                ```\nlet x = 1;\n```\n\nThe wheel was turning, slow and steady, in the rain.";
    let reply = call(
        &nektar,
        "POST",
        "/v1/audio/speech",
        Some(
            json!({"model": "tts-1", "input": text, "voice": "am_michael",
                    "response_format": "wav", "speed": 1.1}),
        ),
        &[],
    )
    .await;
    assert_eq!(reply.status, 200, "{}", reply.text());
    assert_eq!(reply.header("content-type"), Some("audio/wav"));
    let pieces = [
        "The mill.",
        "Rain had followed them from the coast. She didn't answer!",
        "The wheel was turning, slow and steady, in the rain.",
    ];
    assert_eq!(kokoro.inputs(), pieces);
    let said: usize = pieces.iter().map(|p| audio_bytes(p.chars().count())).sum();
    assert_eq!(reply.body.len(), 44 + said);
    assert_eq!(&reply.body[..4], b"RIFF");
    for request in kokoro.requests() {
        assert_eq!(request["voice"], "am_michael");
        assert_eq!(request["response_format"], "pcm");
        assert_eq!(request["stream"], true);
        assert_eq!(request["speed"], 1.1);
    }

    // raw audio, in the settings' voice, when the request names neither
    let reply = call(
        &nektar,
        "POST",
        "/v1/audio/speech",
        Some(json!({"input": "Hello there."})),
        &[],
    )
    .await;
    assert_eq!(reply.status, 200, "{}", reply.text());
    assert_eq!(reply.header("content-type"), Some("audio/pcm"));
    assert_eq!(reply.header("x-sample-rate"), Some("24000"));
    assert_eq!(reply.body.len(), audio_bytes("Hello there.".len()));
    assert_eq!(kokoro.requests().last().unwrap()["voice"], "bm_george");
    assert_eq!(kokoro.requests().last().unwrap()["speed"], 0.8);

    // the voices, the default marked
    let reply = call(&nektar, "GET", "/v1/audio/voices", None, &[]).await;
    assert_eq!(reply.status, 200, "{}", reply.text());
    assert_eq!(
        reply.json(),
        json!({"voices": [{"id": "af_heart", "default": false},
                          {"id": "af_nicole", "default": false},
                          {"id": "am_michael", "default": false},
                          {"id": "bm_george", "default": true}],
               "default": "bm_george"})
    );
    nektar.server.shutdown().await;
}

#[tokio::test]
async fn speech_says_what_it_can_t_do() {
    let (nektar, kokoro) = nektar_with_kokoro("max_chars = 100").await;
    let speak = |body: Value| call(&nektar, "POST", "/v1/audio/speech", Some(body), &[]);
    for (body, status, says) in [
        (json!({"voice": "af_heart"}), 400, "input"),
        (
            json!({"input": "Hi.", "response_format": "mp3"}),
            400,
            "pcm",
        ),
        (json!({"input": "Hi.", "speed": 5}), 400, "speed"),
        (json!({"input": "a".repeat(101)}), 400, "at most 100"),
        (
            json!({"input": "```\ncode only\n```"}),
            400,
            "nothing to say",
        ),
        (
            json!({"input": "Hi.", "voice": "zz_nobody"}),
            502,
            "Voice 'zz_nobody' not found",
        ),
        (json!({"input": "Then kokoro fails."}), 502, "500"),
    ] {
        let reply = speak(body.clone()).await;
        assert_eq!(reply.status, status, "{body}: {}", reply.text());
        let message = reply.json()["error"]["message"]
            .as_str()
            .unwrap()
            .to_owned();
        assert!(message.contains(says), "{body}: {message}");
    }
    assert_eq!(
        kokoro.requests().len(),
        2,
        "only the last two reached Kokoro"
    );
    nektar.server.shutdown().await;

    // no Kokoro at all
    let plain = crate::nektar().await;
    let reply = call(
        &plain,
        "POST",
        "/v1/audio/speech",
        Some(json!({"input": "Hello."})),
        &[],
    )
    .await;
    assert_eq!(reply.status, 503);
    assert!(reply.text().contains("--start-kokoro"), "{}", reply.text());
    plain.server.shutdown().await;
}

/// Sends a speech request on a connection of its own, and reads its head only.
async fn open_speech(nektar: &Nektar, body: Value) -> TcpStream {
    let body = body.to_string();
    let mut stream = TcpStream::connect(nektar.server.addr).await.unwrap();
    let request = request_bytes(
        nektar.port(),
        "POST",
        "/v1/audio/speech",
        Some(body.as_bytes()),
        &[],
    );
    stream.write_all(&request).await.unwrap();
    let mut head = Vec::new();
    while !head.ends_with(b"\r\n\r\n") {
        let mut byte = [0u8];
        stream.read_exact(&mut byte).await.unwrap();
        head.push(byte[0]);
    }
    assert!(
        head.starts_with(b"HTTP/1.1 200"),
        "{}",
        String::from_utf8_lossy(&head)
    );
    stream
}

/// How many pieces Kokoro was asked for, once it has been asked for no more for `still`.
async fn at_rest(kokoro: &fake_flm::FakeKokoro, still: Duration) -> usize {
    let asked = async || kokoro.inputs().len();
    comes_to_rest("what Kokoro is asked for", still, asked).await
}

#[tokio::test]
async fn kokoro_keeps_just_ahead_of_the_listener() {
    let (nektar, kokoro) = nektar_with_kokoro("ahead_seconds = 2").await;
    // twenty pieces of about 150 characters: 1.5 s of audio each, 30 s in all
    let text = sentences("Paced", 20, 9).join(" ");
    let opened = std::time::Instant::now();
    let stream = open_speech(&nektar, json!({"input": text})).await;
    // it goes on as the audio plays: the fifth piece is for 4 s of listening
    eventually("five pieces are made", async || kokoro.inputs().len() >= 5).await;
    // and none before the audio there is lasts no more than 2 s on, however soon it plays
    let mut there = Duration::ZERO;
    for (n, (input, came)) in kokoro.inputs().iter().zip(kokoro.came()).enumerate() {
        let played = came - opened;
        let ahead = there.saturating_sub(played);
        assert!(
            ahead <= Duration::from_secs(2),
            "piece {n}: {ahead:?} ahead, {played:?} in"
        );
        there += fake_flm::AUDIO_PER_CHAR * u32::try_from(input.chars().count()).unwrap();
    }

    // hanging up stops it
    let made = kokoro.inputs().len();
    drop(stream);
    let left = at_rest(&kokoro, Duration::from_secs(3)).await;
    assert!(
        left <= made + 1,
        "Kokoro went on after the listener left: {left} pieces, {made} before"
    );
    nektar.server.shutdown().await;
}

#[tokio::test]
async fn kokoro_makes_one_piece_at_a_time_in_turn() {
    let (nektar, kokoro) = nektar_with_kokoro("").await;
    kokoro.set_delay(Duration::from_millis(100));
    let speak = |tag: &'static str| {
        let text = sentences(tag, 4, 3).join(" ");
        call(
            &nektar,
            "POST",
            "/v1/audio/speech",
            Some(json!({"input": text})),
            &[],
        )
    };
    let held = kokoro.hold();
    let first = speak("First");
    let second = async {
        eventually("the first is being made", async || {
            !kokoro.inputs().is_empty()
        })
        .await;
        let second = speak("Second");
        let let_go = async {
            // sent after it, and answered: the server has read the second by then
            for _ in 0..3 {
                call(&nektar, "GET", "/health", None, &[]).await;
            }
            drop(held);
        };
        tokio::join!(second, let_go).0
    };
    let (first, second) = tokio::join!(first, second);
    assert_eq!((first.status, second.status), (200, 200));
    assert_eq!(kokoro.most_at_once(), 1);
    // the second text had its first piece before the first text was done
    let order: Vec<String> = kokoro
        .inputs()
        .iter()
        .map(|input| input.split(' ').next().unwrap().to_owned())
        .collect();
    let second_starts = order.iter().position(|t| t == "Second").unwrap();
    let first_ends = order.iter().rposition(|t| t == "First").unwrap();
    assert!(second_starts < first_ends, "{order:?}");
    nektar.server.shutdown().await;
}

#[tokio::test]
async fn kokoro_runs_once_its_voices_answer_without_being_asked_to_speak() {
    let config: &'static str = Box::leak(
        format!(
            "[kokoro_server]\ncommand = \"{} --port {{port}} --ready-after 1\"\n",
            fake_kokoro().display()
        )
        .into_boxed_str(),
    );
    let nektar = nektar_with(Options {
        config_file: Some(config),
        start_kokoro: true,
        ..Options::default()
    })
    .await;
    let mut seen = Vec::new();
    eventually("Kokoro runs", async || {
        let status = call(&nektar, "GET", "/kokoro/serve", None, &PAGE).await;
        let state = status.json()["state"]
            .as_str()
            .unwrap_or_default()
            .to_owned();
        if seen.last() != Some(&state) {
            seen.push(state.clone());
        }
        found_if(state == "running", state)
    })
    .await;
    // its port answers at once, its voices a second later
    assert_eq!(seen.last().map(String::as_str), Some("running"), "{seen:?}");
    assert!(seen.contains(&"starting".to_owned()), "{seen:?}");
    nektar.server.shutdown().await;
}

#[tokio::test]
async fn nektar_starts_kokoro_with_its_command() {
    let config: &'static str = Box::leak(
        format!(
            "[kokoro_server]\ncommand = \"{} --port {{port}} --ready-after 1\"\nthreads = 2\n",
            fake_kokoro().display()
        )
        .into_boxed_str(),
    );
    let nektar = nektar_with(Options {
        config_file: Some(config),
        start_kokoro: true,
        ..Options::default()
    })
    .await;
    // asked at once, it waits for Kokoro to start and answer
    let reply = call(
        &nektar,
        "POST",
        "/v1/audio/speech",
        Some(json!({"input": "Hello there."})),
        &[],
    )
    .await;
    assert_eq!(reply.status, 200, "{}", reply.text());
    assert_eq!(reply.body.len(), audio_bytes("Hello there.".len()));
    let log = fs::read_to_string(nektar.dir.path().join("kokoro.log")).unwrap();
    assert!(log.contains("started with --port "), "{log}");
    assert!(log.contains("--ready-after 1"), "{log}");
    assert!(log.contains("OMP_NUM_THREADS=2"), "{log}");

    let status = call(&nektar, "GET", "/kokoro/serve", None, &PAGE)
        .await
        .json();
    assert_eq!(status["state"], "running", "{status}");
    assert_eq!(status["applied"], true, "{status}");

    // the command is the config file's alone
    let reply = call(
        &nektar,
        "POST",
        "/kokoro/serve/settings",
        Some(json!({"command": "/bin/sh -c 'echo {port}'", "threads": 2})),
        &PAGE,
    )
    .await;
    assert_eq!(reply.status, 400);
    assert!(reply.text().contains("config file"), "{}", reply.text());

    // turned off, it stops
    let reply = call(
        &nektar,
        "POST",
        "/kokoro/serve/settings",
        Some(json!({"start": false, "threads": 2, "voice": "am_michael"})),
        &PAGE,
    )
    .await;
    assert_eq!(reply.status, 200, "{}", reply.text());
    let status = reply.json();
    assert_eq!(status["state"], "stopped", "{status}");
    assert_eq!(status["settings"]["voice"], "am_michael");
    let config = fs::read_to_string(nektar.dir.path().join("config.toml")).unwrap();
    assert!(
        config.contains("start = false") && config.contains("command = "),
        "{config}"
    );
    let reply = call(
        &nektar,
        "POST",
        "/v1/audio/speech",
        Some(json!({"input": "Hello."})),
        &[],
    )
    .await;
    assert_eq!(reply.status, 503);
    assert!(reply.text().contains("isn't running"), "{}", reply.text());

    // and on again, it starts
    let reply = call(
        &nektar,
        "POST",
        "/kokoro/serve/settings",
        Some(json!({"start": true, "threads": 2})),
        &PAGE,
    )
    .await;
    assert_eq!(reply.status, 200, "{}", reply.text());
    let reply = call(
        &nektar,
        "POST",
        "/v1/audio/speech",
        Some(json!({"input": "Hello again."})),
        &[],
    )
    .await;
    assert_eq!(reply.status, 200, "{}", reply.text());
    nektar.server.shutdown().await;
}

// ---- speech: a chat reply spoken as it's written

/// The pieces Kokoro is given for [`fake_flm::RECITAL`].
const RECITAL_PIECES: [&str; 6] = [
    "The mill stood where the river bent,",
    "and nobody spoke of it. Rain had followed them from the coast.",
    "Mara stopped at the bridge and listened for a while.",
    "Somewhere upstream, a dog was barking at nothing at all.",
    "The wheel turned slowly in the dark water below them.",
    "Then the lamp in the upper window went out.",
];

/// The `nektar.speech` object of a streamed reply's events.
fn speech_object(events: &[Value]) -> Value {
    let found: Vec<&Value> = events
        .iter()
        .filter(|event| event["object"] == "nektar.speech")
        .collect();
    assert_eq!(found.len(), 1, "{events:?}");
    found[0].clone()
}

#[tokio::test]
async fn a_spoken_reply_says_where_its_audio_is() {
    let (nektar, kokoro) = nektar_with_kokoro("").await;
    let asked = with(chat_body("Please recite."), json!({"speak": {}}));
    let reply = call(&nektar, "POST", "/v1/chat/completions", Some(asked), &[]).await;
    assert_eq!(reply.status, 200, "{}", reply.text());
    let events = sse_events(&reply);
    let speech = speech_object(&events);
    let id = speech["id"].as_str().unwrap().to_owned();
    assert!(id.starts_with("sp_") && id.len() > 30, "{speech}");
    assert_eq!(
        (&speech["format"], &speech["sample_rate"]),
        (&json!("pcm"), &json!(24000))
    );
    // before the reply's first piece, and the text goes on
    assert_eq!(events[0]["object"], "nektar.speech", "{events:?}");
    assert_eq!(content_of(&reply), fake_flm::RECITAL);
    assert!(nektar.flm.last().unwrap().get("speak").is_none());

    let audio = call(&nektar, "GET", &format!("/v1/audio/speech/{id}"), None, &[]).await;
    assert_eq!(audio.status, 200, "{}", audio.text());
    assert_eq!(audio.header("content-type"), Some("audio/pcm"));
    let said: usize = RECITAL_PIECES
        .iter()
        .map(|p| audio_bytes(p.chars().count()))
        .sum();
    assert_eq!(audio.body.len(), said);
    assert_eq!(kokoro.inputs(), RECITAL_PIECES);
    let spoken = kokoro.requests();
    assert_eq!(
        (&spoken[0]["voice"], &spoken[0]["speed"]),
        (&json!("af_nicole"), &json!(1.2))
    );

    // listened to once
    let again = call(&nektar, "GET", &format!("/v1/audio/speech/{id}"), None, &[]).await;
    assert_eq!(again.status, 404);

    // a voice and a speed of its own, as a WAV file
    let asked = with(
        chat_body("Please recite again."),
        json!({"speak": {"voice": "bm_george", "speed": 0.9}}),
    );
    let reply = call(&nektar, "POST", "/v1/chat/completions", Some(asked), &[]).await;
    let id = speech_object(&sse_events(&reply))["id"]
        .as_str()
        .unwrap()
        .to_owned();
    let path = format!("/v1/audio/speech/{id}?response_format=wav");
    let audio = call(&nektar, "GET", &path, None, &[]).await;
    assert_eq!(audio.header("content-type"), Some("audio/wav"));
    assert_eq!(audio.body.len(), 44 + said);
    let last = kokoro.requests().last().unwrap().clone();
    assert_eq!(
        (&last["voice"], &last["speed"]),
        (&json!("bm_george"), &json!(0.9))
    );
    nektar.server.shutdown().await;
}

#[tokio::test]
async fn a_reply_s_audio_is_the_app_s_that_asked_for_it() {
    let (nektar, _kokoro) = nektar_with_kokoro("").await;
    let loom = bearer(&nektar, "Loom", &[]).await;
    let other = bearer(&nektar, "Other", &[]).await;
    let asked = with(chat_body("Please recite."), json!({"speak": {}}));
    let reply = call(
        &nektar,
        "POST",
        "/v1/chat/completions",
        Some(asked),
        &[("Authorization", loom.as_str())],
    )
    .await;
    let id = speech_object(&sse_events(&reply))["id"]
        .as_str()
        .unwrap()
        .to_owned();
    let path = format!("/v1/audio/speech/{id}");
    for caller in [&[("Authorization", other.as_str())][..], &[]] {
        assert_eq!(call(&nektar, "GET", &path, None, caller).await.status, 404);
    }
    let mine = call(
        &nektar,
        "GET",
        &path,
        None,
        &[("Authorization", loom.as_str())],
    )
    .await;
    assert_eq!(mine.status, 200, "{}", mine.text());
    assert!(!mine.body.is_empty());
    nektar.server.shutdown().await;
}

#[tokio::test]
async fn without_kokoro_a_spoken_reply_says_why_and_goes_on() {
    let plain = crate::nektar().await;
    let asked = with(
        chat_body("Please recite."),
        json!({"speak": {"voice": "bm_george"}}),
    );
    let reply = call(&plain, "POST", "/v1/chat/completions", Some(asked), &[]).await;
    assert_eq!(reply.status, 200, "{}", reply.text());
    let events = sse_events(&reply);
    let speech = speech_object(&events);
    assert!(speech.get("id").is_none(), "{speech}");
    let why = speech["error"]["message"].as_str().unwrap();
    assert!(why.contains("Speech is off"), "{why}");
    assert_eq!(content_of(&reply), fake_flm::RECITAL);

    // speak needs a stream, and makes sense
    for (body, says) in [
        (
            with(chat_body("Hi."), json!({"speak": {}, "stream": false})),
            "stream",
        ),
        (
            with(chat_body("Hi."), json!({"speak": {"speed": 9}})),
            "speed",
        ),
        (with(chat_body("Hi."), json!({"speak": "yes"})), "object"),
    ] {
        let reply = call(&plain, "POST", "/v1/chat/completions", Some(body), &[]).await;
        assert_eq!(reply.status, 400, "{}", reply.text());
        assert!(reply.text().contains(says), "{}", reply.text());
    }
    // a reply that isn't spoken says nothing of speech
    let reply = call(
        &plain,
        "POST",
        "/v1/chat/completions",
        Some(chat_body("Hi.")),
        &[],
    )
    .await;
    assert!(!reply.text().contains("nektar.speech"));
    let unknown = call(&plain, "GET", "/v1/audio/speech/sp_nothing", None, &[]).await;
    assert_eq!(unknown.status, 404);
    plain.server.shutdown().await;
}

/// Sends a streamed chat request on a connection of its own, and reads it until its text says
/// `until`: what it read, and the connection, open.
async fn chat_until(nektar: &Nektar, body: Value, until: &str) -> (String, TcpStream) {
    let body = body.to_string();
    let mut stream = TcpStream::connect(nektar.server.addr).await.unwrap();
    let request = request_bytes(
        nektar.port(),
        "POST",
        "/v1/chat/completions",
        Some(body.as_bytes()),
        &[],
    );
    stream.write_all(&request).await.unwrap();
    let mut read = Vec::new();
    let mut text = String::new();
    while !text.contains(until) {
        let mut buffer = [0u8; 4096];
        let more = stream.read(&mut buffer);
        let n = in_time("the reply comes on", more).await.unwrap();
        assert!(n > 0, "the reply ended before {until:?}");
        read.extend_from_slice(&buffer[..n]);
        // the words, without the events' JSON around them
        text = String::from_utf8_lossy(&read)
            .lines()
            .filter_map(|line| line.strip_prefix("data: "))
            .filter_map(|data| serde_json::from_str::<Value>(data).ok())
            .filter_map(|event| {
                event["choices"][0]["delta"]["content"]
                    .as_str()
                    .map(str::to_owned)
            })
            .collect();
    }
    (String::from_utf8_lossy(&read).into_owned(), stream)
}

#[tokio::test]
async fn a_stopped_reply_ends_its_speech() {
    let (nektar, kokoro) = nektar_with_kokoro("").await;
    nektar.flm.set_delay(Duration::from_millis(60));
    let asked = with(chat_body("Please recite, slowly."), json!({"speak": {}}));
    let (read, stream) = chat_until(&nektar, asked, "coast.").await;
    let id = read
        .split("\"id\":\"")
        .find_map(|rest| rest.split('"').next().filter(|id| id.starts_with("sp_")))
        .expect("the speech object came first")
        .to_owned();
    // the reader stops the reply, whose first sentence is being said
    eventually("a piece is made", async || !kokoro.inputs().is_empty()).await;
    drop(stream);
    assert!(nektar.flm.stream_ended(PATIENCE).await);

    // what was made stays playable, to its end, and nothing more is made
    let audio = call(&nektar, "GET", &format!("/v1/audio/speech/{id}"), None, &[]).await;
    assert_eq!(audio.status, 200, "{}", audio.text());
    let inputs = kokoro.inputs();
    assert!(
        !inputs.is_empty() && inputs.len() <= 2,
        "{inputs:?} made of a reply stopped after its second sentence"
    );
    let said: usize = inputs.iter().map(|p| audio_bytes(p.chars().count())).sum();
    assert_eq!(audio.body.len(), said);
    let more = async || kokoro.inputs() != inputs;
    never_within("more is made", Duration::from_millis(500), more).await;
    nektar.server.shutdown().await;
}

#[tokio::test]
async fn hanging_up_a_reply_s_audio_stops_its_making() {
    let (nektar, kokoro) = nektar_with_kokoro("ahead_seconds = 2").await;
    kokoro.set_delay(Duration::from_millis(300));
    let asked = with(chat_body("Please recite."), json!({"speak": {}}));
    let reply = call(&nektar, "POST", "/v1/chat/completions", Some(asked), &[]).await;
    let id = speech_object(&sse_events(&reply))["id"]
        .as_str()
        .unwrap()
        .to_owned();
    // the reply has ended; its audio is opened, and left
    let mut stream = TcpStream::connect(nektar.server.addr).await.unwrap();
    let request = request_bytes(
        nektar.port(),
        "GET",
        &format!("/v1/audio/speech/{id}"),
        None,
        &[],
    );
    stream.write_all(&request).await.unwrap();
    let mut head = [0u8; 12];
    stream.read_exact(&mut head).await.unwrap();
    assert!(
        head.starts_with(b"HTTP/1.1 200"),
        "{}",
        String::from_utf8_lossy(&head)
    );
    let before = kokoro.inputs().len();
    drop(stream);
    let made = at_rest(&kokoro, Duration::from_millis(1500)).await;
    assert!(
        made <= before + 1,
        "Kokoro went on after the listener left: {made} pieces, {before} before"
    );
    assert!(made < RECITAL_PIECES.len(), "{made}");
    nektar.server.shutdown().await;
}

// ---- speech: a chat whose replies are read aloud

/// Starts a turn in `conversation`, whose entry has `fields` besides its own, and follows it.
async fn spoken_turn(nektar: &Nektar, conversation: &str, fields: Value, q: &str) -> Vec<Value> {
    let mut start = turn_request(
        conversation,
        question(q, None, "Please recite."),
        &format!("r{q}"),
        json!({"model": "qwen3:0.6b"}),
    );
    start["conversation"]
        .as_object_mut()
        .unwrap()
        .extend(fields.as_object().unwrap().clone());
    let started = call(nektar, "POST", "/turns", Some(start), &PAGE).await;
    assert_eq!(started.status, 200, "{}", started.text());
    let turn = started.json()["turn"].as_str().unwrap().to_owned();
    followed(nektar, &turn).await
}

#[tokio::test]
async fn a_chat_that_reads_aloud_speaks_each_reply() {
    let (nektar, kokoro) = nektar_with_kokoro("").await;
    let events = spoken_turn(&nektar, "aloud", json!({"speak": true}), "q1").await;
    let at = |kind: &str| events.iter().position(|e| e["type"] == kind);
    let speech = &events[at("speech").expect("a speech event")];
    assert!(
        at("start") < at("speech") && at("speech") < at("content"),
        "{events:?}"
    );
    let id = speech["id"].as_str().unwrap();
    let audio = call(
        &nektar,
        "GET",
        &format!("/v1/audio/speech/{id}"),
        None,
        &PAGE,
    )
    .await;
    assert_eq!(audio.status, 200, "{}", audio.text());
    let said: usize = RECITAL_PIECES
        .iter()
        .map(|p| audio_bytes(p.chars().count()))
        .sum();
    assert_eq!(audio.body.len(), said);
    assert_eq!(kokoro.inputs(), RECITAL_PIECES);

    // kept with the chat: a turn whose page says nothing of it speaks too
    let listed = call(&nektar, "GET", "/store/conversations", None, &PAGE)
        .await
        .json();
    let aloud = listed
        .as_array()
        .unwrap()
        .iter()
        .find(|c| c["id"] == "aloud")
        .unwrap();
    assert_eq!(aloud["speak"], true);
    let events = spoken_turn(&nektar, "aloud", json!({}), "q2").await;
    assert!(
        events
            .iter()
            .any(|e| e["type"] == "speech" && e["id"].is_string())
    );

    // turned off, and in another chat: no speech
    let events = spoken_turn(&nektar, "aloud", json!({"speak": false}), "q3").await;
    assert!(!events.iter().any(|e| e["type"] == "speech"), "{events:?}");
    let events = spoken_turn(&nektar, "quiet", json!({}), "q4").await;
    assert!(!events.iter().any(|e| e["type"] == "speech"), "{events:?}");
    nektar.server.shutdown().await;
}

#[tokio::test]
async fn without_kokoro_a_chat_that_reads_aloud_says_why_and_writes_on() {
    let plain = crate::nektar().await;
    let events = spoken_turn(&plain, "aloud", json!({"speak": true}), "q1").await;
    let speech = events
        .iter()
        .find(|e| e["type"] == "speech")
        .expect("a speech event");
    assert!(speech.get("id").is_none(), "{speech}");
    assert!(
        speech["error"].as_str().unwrap().contains("Speech is off"),
        "{speech}"
    );
    let reply = finished_reply(&plain, "aloud", "rq1").await;
    assert_eq!(reply["content"], fake_flm::RECITAL);
    plain.server.shutdown().await;
}

#[tokio::test]
async fn text_being_read_aloud_isn_t_taken_back_for_another_try() {
    let (nektar, _kokoro) = nektar_with_kokoro("").await;
    // broken off while it still thinks, which is tried again, and then in its fourth word
    nektar.flm.go_wrong(&[Fault::Cut(1), Fault::Short(4)]);
    let events = spoken_turn(&nektar, "aloud", json!({"speak": true}), "q1").await;
    assert_eq!(retried(&events), 1);
    let reply = finished_reply(&nektar, "aloud", "rq1").await;
    assert_eq!(reply["content"], "The mill stood ");
    assert_eq!(reply["finish"], "error");
    assert_eq!(
        reply["error"],
        "Error: the reply broke off before it was done"
    );
    assert_eq!(nektar.flm.requests().len(), 2);
    nektar.server.shutdown().await;
}
