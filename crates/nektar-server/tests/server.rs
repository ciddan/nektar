//! nektar's server in front of a stand-in `flm serve` (the fake-flm crate).

use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::time::Duration;

use fake_flm::FakeFlm;
use nektar_server::{Config, Running};
use serde_json::{Value, json};
use tempfile::TempDir;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;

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
}

impl Nektar {
    fn port(&self) -> u16 {
        self.server.addr.port()
    }
}

/// How a test's nektar differs from the default.
#[derive(Default)]
struct Options {
    ctx: u64,
    all_models: bool,
    /// the `flm` command; by default one that doesn't exist, so the files on disk decide
    flm_bin: Option<String>,
    /// FLM's address; by default the stand-in's
    flm_url: Option<String>,
    /// the built page; by default `static/` in the test's folder
    static_dir: Option<PathBuf>,
}

async fn nektar_with(options: Options) -> Nektar {
    let flm = FakeFlm::start(0).await.unwrap();
    flm.set_delay(Duration::from_millis(50));
    let dir = tempfile::tempdir().unwrap();
    let (list, models) = write_catalog(dir.path());
    let config = Config {
        port: 0,
        flm_url: options.flm_url.unwrap_or_else(|| flm.url()),
        model_lists: vec![list],
        models_dirs: vec![models],
        flm_bin: options
            .flm_bin
            .unwrap_or_else(|| dir.path().join("no-flm").display().to_string()),
        ctx: options.ctx,
        all_models: options.all_models,
        api_key: String::new(),
        static_dir: options
            .static_dir
            .unwrap_or_else(|| dir.path().join("static")),
    };
    let server = nektar_server::start(config).await.unwrap();
    Nektar { server, flm, dir }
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
        head += &format!(
            "Content-Type: application/json\r\nContent-Length: {}\r\n",
            body.len()
        );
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
    let mut stream = TcpStream::connect(nektar.server.addr).await.unwrap();
    stream
        .write_all(&request_bytes(nektar.port(), method, path, body, headers))
        .await
        .unwrap();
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
    for _ in 0..100 {
        let turns = call(nektar, "GET", "/profile", None, &[]).await.json()["turns"].clone();
        if turns.as_array().is_some_and(|t| !t.is_empty()) {
            return turns.as_array().unwrap().clone();
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    Vec::new()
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
}

#[tokio::test]
async fn health_is_502_when_flm_is_down() {
    let nobody = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let address = format!("http://{}", nobody.local_addr().unwrap());
    drop(nobody);
    let nektar = nektar_with(Options {
        flm_url: Some(address),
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

/// A stand-in `flm` command whose `list` reports only hauhau installed.
fn flm_command_with_only_hauhau(dir: &Path) -> String {
    let script = dir.join("flm");
    fs::write(
        &script,
        r#"#!/bin/sh
case "$1" in
  version) echo "FLM v1.0.14" ;;
  list) echo '{"models": [
    {"name": "qwen3.6-hauhau:35b-a3b", "model": "qwen3.6-hauhau:35b-a3b", "installed": true},
    {"name": "qwen3:0.6b", "model": "qwen3:0.6b", "installed": false},
    {"name": "qwen3.6-oga-hipep:27b", "model": "qwen3.6-oga-hipep:27b", "installed": false}]}' ;;
  *) exit 2 ;;
esac
"#,
    )
    .unwrap();
    fs::set_permissions(&script, fs::Permissions::from_mode(0o755)).unwrap();
    script.display().to_string()
}

#[tokio::test]
async fn chat_picker_uses_the_cli_readiness() {
    let commands = tempfile::tempdir().unwrap();
    let flm_bin = flm_command_with_only_hauhau(commands.path());
    let nektar = nektar_with(Options {
        flm_bin: Some(flm_bin),
        ..Options::default()
    })
    .await;
    // qwen3:0.6b's files are there, but the command has the last word
    let reply = call(&nektar, "GET", "/v1/models", None, &[]).await;
    assert_eq!(model_ids(&reply), ["qwen3.6-hauhau:35b-a3b"]);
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
        nektar.flm.stream_ended(Duration::from_secs(5)).await,
        "FLM kept streaming after the page went away"
    );
    assert_eq!(nektar.flm.disconnects(), 1);
    let mut scheduler = Value::Null;
    for _ in 0..50 {
        scheduler = call(&nektar, "GET", "/health", None, &[]).await.json()["scheduler"].clone();
        if scheduler["cancelled"] == 1 {
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    assert_eq!(scheduler["cancelled"], 1);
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
