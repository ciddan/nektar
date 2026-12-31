//! A stand-in for llama.cpp's `llama-server` in router mode, for tests and for working on the
//! page without a GPU. It answers the routes nektar uses, in the shapes llama.cpp b13028 gives:
//!
//! - `GET /health`
//! - `GET /v1/models` (and `/models`): each model with its status (`unloaded`, `loading`,
//!   `loaded`, `sleeping`, or `unloaded` with `failed` and an `exit_code`) and its preset. The
//!   models are [`LLAMA_MODELS`], or a preset file's ([`FakeLlama::start_with`]); one with a
//!   projector (`mmproj`) reads pictures. With `?reload=1` it reads its preset file again
//!   ([`FakeLlama::read_presets_from`]), as llama.cpp does: a loaded model whose preset changed
//!   is unloaded
//! - `POST /models/load`, `/models/unload` `{"model"}`: a load takes [`FakeLlama::set_load_time`];
//!   "broken" fails to load, out of memory, which [`FakeLlama::log_loads`] writes to stderr
//! - `POST /v1/chat/completions`: refused unless the model is loaded; streamed reasoning (unless
//!   `chat_template_kwargs.enable_thinking` is false), content, a finish chunk, and a last chunk
//!   with usage and timings; or one JSON reply when `stream` is false. Each request body is kept.
//!   [`OVERFULL`] runs out of memory at each streamed request, and [`UNSTEADY`] stops at the first
//!   one after its first load: the reply ends with nothing in it, and the model is `failed`.
//!   A streamed reply can be slowed, a pause before each piece ([`FakeLlama::set_reply_pause`]).
//! - `GET /slots?model=`: a loaded model's two slots, the second with the prompt
//!   [`FakeLlama::set_cached`] gave it; `POST /slots/{id}?action=save|restore` `{"model",
//!   "filename"}` write that count to the file in [`FakeLlama::keep_slots_in`]'s folder and read
//!   it back, and are refused without one, as llama.cpp does without `--slot-save-path`. With
//!   [`FakeLlama::cache_prompts`], a chat request's prompt becomes the model's cached one, as
//!   many tokens as its messages have characters

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use axum::Router;
use axum::body::Body;
use axum::extract::State;
use axum::http::{StatusCode, Uri, header};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use bytes::Bytes;
use futures_util::StreamExt;
use serde_json::{Value, json};

use crate::serve::{Record, Served, serve};

/// The models the router lists by default: gemma reads pictures and runs with an 8192 context,
/// qwen3-4b reads text, and broken can't load.
pub const LLAMA_MODELS: [&str; 3] = ["gemma-4-26b-a4b", "qwen3-4b", "broken"];

/// A model that loads, then runs out of the GPU's memory whenever it's to stream a reply.
pub const OVERFULL: &str = "overfull";
/// A model whose server stops as it's to stream its first reply, and works once loaded again.
pub const UNSTEADY: &str = "unsteady";

fn preset(model: &str) -> String {
    match model {
        "gemma-4-26b-a4b" => "[gemma-4-26b-a4b]\nmodel = /models/gemma.gguf\nmmproj = /models/mmproj.gguf\nctx-size = 8192\n".into(),
        other => format!("[{other}]\nmodel = /models/{other}.gguf\n"),
    }
}

/// What a server that runs out of memory loading a model writes, as llama.cpp does.
const OUT_OF_MEMORY: [&str; 5] = [
    "ggml_backend_cuda_buffer_type_alloc_buffer: allocating 9000.00 MiB on device 0: cudaMalloc failed: out of memory",
    "alloc_tensor_range: failed to allocate CUDA0 buffer of size 9437184000",
    "llama_model_load: error loading model: unable to allocate CUDA0 buffer",
    "llama_model_load_from_file_impl: failed to load model",
    "main: exiting due to model loading error",
];

/// What a server that runs out of memory answering a request writes, as llama.cpp does.
const OUT_OF_MEMORY_ANSWERING: [&str; 4] = [
    "/llama.cpp/ggml/src/ggml-cuda/ggml-cuda.cu:115: CUDA error",
    "0.32.500.227 E ggml_cuda_compute_forward: MUL_MAT failed",
    "0.32.500.236 E CUDA error: out of memory",
    "#3  0x00007f2c5e in ggml_abort () from /llama.cpp/libggml-base.so.0",
];
/// How long after a reply broke off the router says that the model's server exited.
const EXIT_TIME: Duration = Duration::from_millis(100);

/// What `fake-llama-server --help` prints: some of llama-server's options, as it lists them.
pub const LLAMA_HELP: &str = "\
----- common params -----

-h,    --help, --usage                  print usage and exit
--version                               show version and build info
-c,    --ctx-size N                     size of the prompt context (default: 0, 0 = loaded from model)
                                        (env: LLAMA_ARG_CTX_SIZE)
-fa,   --flash-attn [on|off|auto]       set Flash Attention use ('on', 'off', or 'auto', default: 'auto')
-ctk,  --cache-type-k TYPE              KV cache data type for K
-ctv,  --cache-type-v TYPE              KV cache data type for V
-dev,  --device <dev1,dev2,..>          comma-separated list of devices to use for offloading
-ngl,  --gpu-layers, --n-gpu-layers N   max. number of layers to store in VRAM
-cmoe, --cpu-moe                        keep all Mixture of Experts (MoE) weights in the CPU
-ncmoe, --n-cpu-moe N                   keep the Mixture of Experts (MoE) weights of the first N layers
                                        in the CPU
-m,    --model FNAME                    model path to load
-mm,   --mmproj FILE                    path to a multimodal projector file
--host HOST                             IP addresses to listen on
--port PORT                             port to listen (default: 8080)
--models-preset PATH                    path to INI file containing model presets for the router server
--models-max N                          for router server, maximum number of models to load simultaneously
--models-autoload, --no-models-autoload
--slot-save-path PATH                   path to save slot kv cache (default: disabled)
--sleep-idle-seconds SECONDS            number of seconds of idleness after which the server will sleep
-t,    --threads N                      number of CPU threads to use during generation
--lora FNAME                            path to LoRA adapter (use comma-separated values to load multiple adapters)
--chat-template-file JINJA_TEMPLATE_FILE
                                        set custom jinja chat template file
--log-file FNAME                        Log to file
--tools TOOL1,TOOL2,...                 experimental: whether to enable built-in tools for AI agents
--mcp-servers-json JSON                 experimental: inline JSON with MCP server definitions

----- sampling params -----

--temp N                                temperature (default: 0.80)
--top-k N                               top-k sampling (default: 40, 0 = disabled)
--jinja, --no-jinja                     whether to use jinja templates

----- speculative params -----

--spec-draft-model, -md, --model-draft FNAME
                                        draft model for speculative decoding (default: unused)
--spec-type none,draft-simple,draft-mtp comma-separated list of types of speculative decoding
";

/// The default models, each with its preset.
fn default_models() -> Vec<(String, String)> {
    LLAMA_MODELS
        .iter()
        .map(|id| ((*id).to_owned(), preset(id)))
        .collect()
}

/// The token that opens a tool call, to the stand-in's tokenizer.
pub const CALL_TOKEN: u64 = 77;

/// A preset file's models, each with its section: as llama-server reads `--models-preset`,
/// less the `[*]` section for all of them.
pub fn presets_from(text: &str) -> Vec<(String, String)> {
    let mut models: Vec<(String, String)> = Vec::new();
    for line in text.lines() {
        let line = line.trim();
        if line.is_empty() || line.starts_with(';') || line.starts_with('#') {
            continue;
        }
        if let Some(id) = line.strip_prefix('[').and_then(|l| l.strip_suffix(']')) {
            models.push((id.to_owned(), format!("{line}\n")));
        } else if let Some((_, section)) = models.last_mut() {
            section.push_str(line);
            section.push('\n');
        }
    }
    models.retain(|(id, _)| id != "*");
    models
}

/// The timings llama.cpp ends a reply with, with made-up numbers and a draft model's.
pub fn timings() -> Value {
    json!({
        "cache_n": 30, "prompt_n": 12, "prompt_ms": 250.0, "prompt_per_token_ms": 20.8,
        "prompt_per_second": 48.0, "predicted_n": 3, "predicted_ms": 200.0,
        "predicted_per_token_ms": 66.7, "predicted_per_second": 15.0,
        "draft_n": 4, "draft_n_accepted": 3,
    })
}

/// The usage llama.cpp gives with them.
pub fn llama_usage() -> Value {
    json!({"completion_tokens": 3, "prompt_tokens": 42, "total_tokens": 45,
           "prompt_tokens_details": {"cached_tokens": 30}})
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Status {
    Unloaded,
    Loading,
    Loaded,
    Sleeping,
    Failed,
}

struct Recorded {
    /// the models it lists, in order, each with its preset
    models: Vec<(String, String)>,
    loads: Vec<String>,
    unloads: Vec<String>,
    status: HashMap<String, Status>,
    load_time: Duration,
    /// before each piece of a streamed reply
    reply_pause: Duration,
    /// the preset file `?reload=1` reads again, and how many times it did
    presets_file: Option<PathBuf>,
    reloads: usize,
    /// the texts `/tokenize` was asked to count
    tokenized: Vec<String>,
    /// the requests `/v1/chat/completions/input_tokens` was asked to count
    input_counted: Vec<Value>,
    /// `--slot-save-path`; none: slots can't be saved
    slot_dir: Option<PathBuf>,
    /// each loaded model's cached prompt, in tokens
    cached: HashMap<String, u64>,
    /// whether a chat request's prompt becomes its model's cached one
    cache_prompts: bool,
    /// the slot actions asked for: `{"action", "slot", "model", "filename"}`
    slot_actions: Vec<Value>,
    /// whether a load is written to stderr, as llama.cpp's router logs it
    log_loads: bool,
    /// each model's `chat_template_caps` in `/props`, and the level its template uses when sent
    /// none (`/apply-template` renders that one alike)
    template_caps: HashMap<String, (Value, Option<String>)>,
    /// the models `/props` was asked of
    props_asked: Vec<String>,
}

/// The stand-in, answering in the background until dropped.
pub struct FakeLlama {
    state: Arc<Mutex<Recorded>>,
    requests: Record,
    served: Served,
}

impl FakeLlama {
    /// Starts on `port` (0: a free one), with [`LLAMA_MODELS`].
    pub async fn start(port: u16) -> std::io::Result<Self> {
        Self::start_with(port, default_models()).await
    }

    /// Starts on `port` (0: a free one), listing `models`, each with its preset.
    pub async fn start_with(port: u16, models: Vec<(String, String)>) -> std::io::Result<Self> {
        let state = Arc::new(Mutex::new(Recorded {
            status: models
                .iter()
                .map(|(id, _)| (id.clone(), Status::Unloaded))
                .collect(),
            models,
            loads: Vec::new(),
            unloads: Vec::new(),
            load_time: Duration::from_millis(300),
            reply_pause: Duration::ZERO,
            presets_file: None,
            reloads: 0,
            tokenized: Vec::new(),
            input_counted: Vec::new(),
            slot_dir: None,
            cached: HashMap::new(),
            cache_prompts: false,
            slot_actions: Vec::new(),
            log_loads: false,
            template_caps: HashMap::new(),
            props_asked: Vec::new(),
        }));
        let requests = Record::default();
        let app = Router::new()
            .route("/health", get(|| async { axum::Json(json!({"status": "ok"})) }))
            .route("/v1/models", get(list))
            .route("/models", get(list))
            .route("/models/load", post(load))
            .route("/models/unload", post(unload))
            .route(crate::CHAT, post(chat))
            .route("/tokenize", post(tokenize))
            .route("/props", get(props))
            .route("/apply-template", post(apply_template))
            .route("/slots", get(slots))
            .route("/slots/{id}", post(slot_action))
            .route("/v1/chat/completions/input_tokens", post(input_tokens))
            .fallback(|| async {
                let error = json!({"error": {"code": 404, "message": "File Not Found", "type": "not_found_error"}});
                (StatusCode::NOT_FOUND, axum::Json(error))
            })
            .with_state(state.clone());
        let served = serve(port, requests.of(app)).await?;
        Ok(Self {
            state,
            requests,
            served,
        })
    }

    pub fn url(&self) -> String {
        self.served.url()
    }

    /// The path of every request received, in order.
    pub fn asked(&self) -> Vec<String> {
        self.requests.each(|asked| Some(asked.path.clone()))
    }

    /// The chat requests received, in order.
    pub fn requests(&self) -> Vec<Value> {
        self.requests.posted(crate::CHAT, |_, body| body.clone())
    }

    /// The texts `/tokenize` counted, in order.
    pub fn tokenized(&self) -> Vec<String> {
        self.state.lock().unwrap().tokenized.clone()
    }

    /// The requests `/v1/chat/completions/input_tokens` counted, in order.
    pub fn input_counted(&self) -> Vec<Value> {
        self.state.lock().unwrap().input_counted.clone()
    }

    /// Lets slots be saved to and restored from `dir`, as `--slot-save-path` does.
    pub fn keep_slots_in(&self, dir: PathBuf) {
        self.state.lock().unwrap().slot_dir = Some(dir);
    }

    /// Gives a loaded `model` a prompt of `tokens` in its cache.
    pub fn set_cached(&self, model: &str, tokens: u64) {
        let mut state = self.state.lock().unwrap();
        state.cached.insert(model.to_owned(), tokens);
    }

    /// The prompt `model` has cached, in tokens.
    pub fn cached(&self, model: &str) -> u64 {
        let state = self.state.lock().unwrap();
        state.cached.get(model).copied().unwrap_or(0)
    }

    /// The slot actions asked for, in order.
    pub fn slot_actions(&self) -> Vec<Value> {
        self.state.lock().unwrap().slot_actions.clone()
    }

    /// The models asked to load, in order.
    pub fn loads(&self) -> Vec<String> {
        self.state.lock().unwrap().loads.clone()
    }

    /// The models asked to unload, in order.
    pub fn unloads(&self) -> Vec<String> {
        self.state.lock().unwrap().unloads.clone()
    }

    /// The models loaded now.
    pub fn loaded(&self) -> Vec<String> {
        let state = self.state.lock().unwrap();
        let mut loaded: Vec<String> = state
            .status
            .iter()
            .filter(|(_, s)| **s == Status::Loaded)
            .map(|(m, _)| m.clone())
            .collect();
        loaded.sort();
        loaded
    }

    /// Loads a model at once, as if something else had asked for it.
    pub fn set_loaded(&self, model: &str) {
        self.state
            .lock()
            .unwrap()
            .status
            .insert(model.to_owned(), Status::Loaded);
    }

    /// What `model`'s template says of reasoning in `/props` (`chat_template_caps`), and the
    /// level it uses when sent none.
    pub fn set_template_caps(&self, model: &str, caps: Value, default: Option<&str>) {
        self.state
            .lock()
            .unwrap()
            .template_caps
            .insert(model.to_owned(), (caps, default.map(str::to_owned)));
    }

    /// The models `/props` was asked of, in order.
    pub fn props_asked(&self) -> Vec<String> {
        self.state.lock().unwrap().props_asked.clone()
    }

    /// Frees a loaded model's memory, as `--sleep-idle-seconds` does; a chat wakes it.
    pub fn set_sleeping(&self, model: &str) {
        self.state
            .lock()
            .unwrap()
            .status
            .insert(model.to_owned(), Status::Sleeping);
    }

    /// How long a load takes.
    pub fn set_load_time(&self, time: Duration) {
        self.state.lock().unwrap().load_time = time;
    }

    /// Writes each load to stderr as llama.cpp's router logs it: the server it starts on a port
    /// of its own, and what that server says, tagged with the port. "broken" runs out of memory.
    pub fn log_loads(&self) {
        self.state.lock().unwrap().log_loads = true;
    }

    /// How long a streamed reply pauses before each piece.
    pub fn set_reply_pause(&self, pause: Duration) {
        self.state.lock().unwrap().reply_pause = pause;
    }

    /// From now on, a chat request's prompt becomes its model's cached one: as many tokens as
    /// its messages have characters.
    pub fn cache_prompts(&self) {
        self.state.lock().unwrap().cache_prompts = true;
    }

    /// The preset file `GET /models?reload=1` reads again.
    pub fn read_presets_from(&self, file: PathBuf) {
        self.state.lock().unwrap().presets_file = Some(file);
    }

    /// How many times it read its preset file again.
    pub fn reloads(&self) -> usize {
        self.state.lock().unwrap().reloads
    }
}

type Shared = Arc<Mutex<Recorded>>;

/// Reads the preset file again: the models added are listed, those removed forgotten, and a
/// model in memory whose preset changed is unloaded.
fn reload(state: &mut Recorded) -> Result<(), String> {
    let Some(file) = &state.presets_file else {
        return Ok(());
    };
    let text = std::fs::read_to_string(file).map_err(|e| format!("{}: {e}", file.display()))?;
    let models = presets_from(&text);
    let mut status = HashMap::new();
    for (id, preset) in &models {
        let before = state.models.iter().find(|(old, _)| old == id);
        let mut now = state.status.get(id).copied().unwrap_or(Status::Unloaded);
        if before.is_some_and(|(_, old)| old != preset) && now != Status::Unloaded {
            state.unloads.push(id.clone());
            now = Status::Unloaded;
        }
        status.insert(id.clone(), now);
    }
    state.models = models;
    state.status = status;
    state.reloads += 1;
    Ok(())
}

async fn list(State(state): State<Shared>, uri: Uri) -> Response {
    let mut state = state.lock().unwrap();
    let reloading = uri.query().is_some_and(|query| {
        query
            .split('&')
            .any(|pair| pair.strip_prefix("reload=").is_some_and(|v| !v.is_empty()))
    });
    if reloading && let Err(why) = reload(&mut state) {
        let error = json!({"error": {"code": 500, "message": why, "type": "server_error"}});
        return (StatusCode::INTERNAL_SERVER_ERROR, axum::Json(error)).into_response();
    }
    let models: Vec<Value> = state
        .models
        .iter()
        .map(|(id, preset)| {
            let status = state.status[id];
            let value = match status {
                Status::Loaded => "loaded",
                Status::Loading => "loading",
                Status::Sleeping => "sleeping",
                Status::Unloaded | Status::Failed => "unloaded",
            };
            let mut entry_status =
                json!({"value": value, "args": ["llama-server"], "preset": preset});
            if status == Status::Failed {
                entry_status["failed"] = json!(true);
                entry_status["exit_code"] = json!(1);
            }
            let reads_pictures = preset.lines().any(|l| l.starts_with("mmproj"));
            let inputs = if reads_pictures {
                json!(["text", "image"])
            } else {
                json!(["text"])
            };
            let mut entry = json!({
                "id": id, "aliases": [], "tags": [], "object": "model", "owned_by": "llamacpp",
                "created": 1796563406, "status": entry_status,
                "architecture": {"input_modalities": inputs, "output_modalities": ["text"]},
                "source": "preset", "can_remove": false, "context_length": 262144,
            });
            if status == Status::Loaded {
                entry["meta"] = json!({"n_ctx": 8192, "n_ctx_train": 262144});
            }
            entry
        })
        .collect();
    axum::Json(json!({"object": "list", "data": models})).into_response()
}

fn model_of(body: &Bytes) -> Option<String> {
    let request: Value = serde_json::from_slice(body).ok()?;
    request.get("model")?.as_str().map(str::to_owned)
}

fn not_found() -> Response {
    let error =
        json!({"error": {"code": 404, "message": "File Not Found", "type": "not_found_error"}});
    (StatusCode::NOT_FOUND, axum::Json(error)).into_response()
}

async fn load(State(state): State<Shared>, body: Bytes) -> Response {
    let load_time = {
        let mut state = state.lock().unwrap();
        let Some(model) = model_of(&body).filter(|m| state.status.contains_key(m)) else {
            return not_found();
        };
        state.loads.push(model.clone());
        state.status.insert(model.clone(), Status::Loading);
        let port = 41000 + state.loads.len();
        if state.log_loads {
            eprintln!(
                "srv          load: spawning server instance with name={model} on port {port}"
            );
            eprintln!(
                "[{port:>5}] load_tensors: tensor 'token_embd.weight' (q4_K) cannot be used with \
                 preferred buffer type CUDA_Host, using CPU instead"
            );
        }
        (model, state.load_time, port)
    };
    let (model, load_time, port) = load_time;
    tokio::spawn(async move {
        tokio::time::sleep(load_time).await;
        let mut state = state.lock().unwrap();
        if state.status.get(&model) == Some(&Status::Loading) {
            let done = if model == "broken" {
                Status::Failed
            } else {
                Status::Loaded
            };
            if state.log_loads && done == Status::Failed {
                for line in OUT_OF_MEMORY {
                    eprintln!("[{port:>5}] {line}");
                }
                eprintln!("srv  operator(): instance name={model} exited with status 1");
            }
            state.status.insert(model, done);
        }
    });
    axum::Json(json!({"success": true})).into_response()
}

async fn unload(State(state): State<Shared>, body: Bytes) -> Response {
    let mut state = state.lock().unwrap();
    let Some(model) = model_of(&body).filter(|m| state.status.contains_key(m)) else {
        return not_found();
    };
    state.unloads.push(model.clone());
    state.cached.remove(&model);
    state.status.insert(model, Status::Unloaded);
    axum::Json(json!({"success": true})).into_response()
}

/// `GET /slots?model=`, as the router passes it to a loaded model: slot 0 empty, slot 1 with the
/// cached prompt.
async fn slots(State(state): State<Shared>, uri: Uri) -> Response {
    let state = state.lock().unwrap();
    let model = uri
        .query()
        .and_then(|q| q.split('&').find_map(|pair| pair.strip_prefix("model=")))
        .unwrap_or_default();
    if state.status.get(model) != Some(&Status::Loaded) {
        return refuse("model is not loaded");
    }
    let cached = state.cached.get(model).copied().unwrap_or(0);
    axum::Json(json!([
        {"id": 0, "n_ctx": 8192, "is_processing": false},
        {"id": 1, "n_ctx": 8192, "is_processing": false, "id_task": 7,
         "n_prompt_tokens": cached, "prompt": "…"},
    ]))
    .into_response()
}

/// `POST /slots/{id}?action=save|restore`: the cached prompt's count, in a file.
async fn slot_action(
    State(state): State<Shared>,
    axum::extract::Path(slot): axum::extract::Path<u64>,
    uri: Uri,
    body: Bytes,
) -> Response {
    let mut state = state.lock().unwrap();
    let request: Value = serde_json::from_slice(&body).unwrap_or_default();
    let model = request["model"].as_str().unwrap_or_default().to_owned();
    let filename = request["filename"].as_str().unwrap_or_default().to_owned();
    let action = uri
        .query()
        .and_then(|q| q.split('&').find_map(|pair| pair.strip_prefix("action=")))
        .unwrap_or_default()
        .to_owned();
    state
        .slot_actions
        .push(json!({"action": action, "slot": slot, "model": model, "filename": filename}));
    let Some(dir) = state.slot_dir.clone() else {
        let error = json!({"error": {"code": 501, "type": "not_supported_error", "message":
            "This server does not support slots action. Start it with `--slot-save-path`"}});
        return (StatusCode::NOT_IMPLEMENTED, axum::Json(error)).into_response();
    };
    if state.status.get(&model) != Some(&Status::Loaded) {
        return refuse("model is not loaded");
    }
    let path = dir.join(&filename);
    match action.as_str() {
        "save" => {
            let tokens = state.cached.get(&model).copied().unwrap_or(0);
            std::fs::write(&path, tokens.to_string()).expect("the slot folder takes the file");
            axum::Json(
                json!({"id_slot": slot, "filename": filename, "n_saved": tokens,
                              "n_written": tokens * 1024, "timings": {"save_ms": 12.5}}),
            )
            .into_response()
        }
        "restore" => {
            let Some(tokens) = std::fs::read_to_string(&path)
                .ok()
                .and_then(|text| text.parse::<u64>().ok())
            else {
                return refuse("Unable to restore slot: invalid slot save file");
            };
            state.cached.insert(model, tokens);
            axum::Json(
                json!({"id_slot": slot, "filename": filename, "n_restored": tokens,
                              "n_read": tokens * 1024, "timings": {"restore_ms": 8.0}}),
            )
            .into_response()
        }
        _ => refuse("Invalid action"),
    }
}

fn refuse(message: &str) -> Response {
    let error =
        json!({"error": {"code": 400, "message": message, "type": "invalid_request_error"}});
    (StatusCode::BAD_REQUEST, axum::Json(error)).into_response()
}

/// `/v1/chat/completions/input_tokens` as the router passes it to a loaded model: the stand-in's
/// template puts 3 tokens around each message, and its tokenizer makes a token of each word. A
/// picture would be 100 more, but nektar asks without them.
async fn input_tokens(State(state): State<Shared>, body: Bytes) -> Response {
    let Ok(request) = serde_json::from_slice::<Value>(&body) else {
        return refuse("bad json");
    };
    let model = request["model"].as_str().unwrap_or_default();
    let mut state = state.lock().unwrap();
    if state.status.get(model) != Some(&Status::Loaded) {
        return refuse("model is not loaded");
    }
    let words = |text: &str| text.split_whitespace().count();
    let tokens: usize = request["messages"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|m| {
            3 + match &m["content"] {
                Value::String(text) => words(text),
                Value::Array(pieces) => pieces
                    .iter()
                    .map(|p| match p["type"].as_str() {
                        Some("image_url") => 100,
                        _ => words(p["text"].as_str().unwrap_or_default()),
                    })
                    .sum(),
                _ => 0,
            }
        })
        .sum();
    state.input_counted.push(request);
    axum::Json(json!({"object": "response.input_tokens", "input_tokens": tokens})).into_response()
}

/// `/tokenize` as the router passes it to a loaded model: its stand-in tokenizer makes a token of
/// each word, so a count from it differs from nektar's guess.
/// `GET /props?model=`: a loaded model's chat template caps, as the router forwards it.
async fn props(State(state): State<Shared>, uri: Uri) -> Response {
    let model = uri
        .query()
        .into_iter()
        .flat_map(|query| query.split('&'))
        .find_map(|pair| pair.strip_prefix("model="))
        .map(percent_decode)
        .unwrap_or_default();
    let mut state = state.lock().unwrap();
    state.props_asked.push(model.clone());
    if state.status.get(&model) != Some(&Status::Loaded) {
        return refuse("model is not loaded");
    }
    let caps = state.template_caps.get(&model).map_or_else(
        || json!({"supports_reasoning_effort": false}),
        |(caps, _)| caps.clone(),
    );
    axum::Json(json!({"model_path": format!("{model}.gguf"), "chat_template_caps": caps}))
        .into_response()
}

/// `POST /apply-template`: the prompt a loaded model's template makes, here only of the level
/// it reasons at and whether it thinks.
async fn apply_template(State(state): State<Shared>, body: Bytes) -> Response {
    let Ok(request) = serde_json::from_slice::<Value>(&body) else {
        return refuse("bad json");
    };
    let model = request["model"].as_str().unwrap_or_default();
    let state = state.lock().unwrap();
    if state.status.get(model) != Some(&Status::Loaded) {
        return refuse("model is not loaded");
    }
    let default = state.template_caps.get(model).and_then(|(_, d)| d.clone());
    let level = request["reasoning_effort"]
        .as_str()
        .map(str::to_owned)
        .or(default);
    // thinking turns off only in a template that reads enable_thinking: one with levels here
    let thinking = state.template_caps.contains_key(model)
        && request["chat_template_kwargs"]["enable_thinking"] != false;
    let level = level.unwrap_or_default();
    let prompt = format!("<think level={level} on={thinking}>");
    axum::Json(json!({"prompt": prompt})).into_response()
}

/// `%xx` in a query's value, decoded.
fn percent_decode(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        let hex = bytes
            .get(i + 1..i + 3)
            .and_then(|h| std::str::from_utf8(h).ok());
        match (bytes[i], hex.and_then(|h| u8::from_str_radix(h, 16).ok())) {
            (b'%', Some(byte)) => {
                out.push(byte);
                i += 3;
            }
            (byte, _) => {
                out.push(byte);
                i += 1;
            }
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

async fn tokenize(State(state): State<Shared>, body: Bytes) -> Response {
    let Ok(request) = serde_json::from_slice::<Value>(&body) else {
        return refuse("bad json");
    };
    let model = request["model"].as_str().unwrap_or_default();
    let content = request["content"].as_str().unwrap_or_default().to_owned();
    let mut state = state.lock().unwrap();
    if state.status.get(model) != Some(&Status::Loaded) {
        return refuse("model is not loaded");
    }
    if request["parse_special"] == true {
        // the marks of its models' templates: Qwen's is one token to them, Gemma's is plain text
        let tokens = if content == "<tool_call>" {
            json!([CALL_TOKEN])
        } else {
            json!([1, 2, 3])
        };
        return axum::Json(json!({"tokens": tokens})).into_response();
    }
    let tokens: Vec<usize> = (0..content.split_whitespace().count()).collect();
    state.tokenized.push(content);
    axum::Json(json!({"tokens": tokens})).into_response()
}

/// Whether `model`'s server stops at this request, as [`OVERFULL`] and [`UNSTEADY`] do: it's
/// marked failed, and the log says what llama.cpp's would.
fn stops_answering(state: &Shared, model: &str) -> bool {
    let mut state = state.lock().unwrap();
    let loads = state.loads.iter().filter(|m| *m == model).count();
    let lines: &[&str] = match model {
        OVERFULL => &OUT_OF_MEMORY_ANSWERING,
        UNSTEADY if loads == 1 => &["Segmentation fault (core dumped)"],
        _ => return false,
    };
    state.status.insert(model.to_owned(), Status::Failed);
    if state.log_loads {
        let last = state.loads.iter().rposition(|m| m == model);
        let port = 41001 + last.unwrap_or_default();
        for line in lines {
            eprintln!("[{port:>5}] {line}");
        }
        eprintln!("srv    operator(): http client error: Failed to read connection");
        let model = model.to_owned();
        tokio::spawn(async move {
            tokio::time::sleep(EXIT_TIME).await;
            eprintln!("srv           run: instance name={model} exited with status 1");
        });
    }
    true
}

async fn chat(State(state): State<Shared>, body: Bytes) -> Response {
    let Ok(request) = serde_json::from_slice::<Value>(&body) else {
        return refuse("bad json");
    };
    let model = request["model"].as_str().unwrap_or_default().to_owned();
    {
        let mut state = state.lock().unwrap();
        match state.status.get(&model) {
            None => return refuse(&format!("model '{model}' not found")),
            Some(Status::Loaded) => {}
            // a request wakes a sleeping model
            Some(Status::Sleeping) => {
                state.status.insert(model.clone(), Status::Loaded);
            }
            Some(_) => return refuse("model is not loaded"),
        }
        if state.cache_prompts {
            let tokens = request["messages"].to_string().len() as u64;
            state.cached.insert(model.clone(), tokens);
        }
    }
    if request["stream"] == true && stops_answering(&state, &model) {
        return ([(header::CONTENT_TYPE, "text/event-stream")], Body::empty()).into_response();
    }
    // a budget of nothing ends the thinking as it begins
    let thinks = request.pointer("/chat_template_kwargs/enable_thinking") != Some(&json!(false))
        && request["reasoning_budget_tokens"] != 0;
    if request["stream"] != true {
        let mut message = json!({"role": "assistant", "content": "Hello there"});
        if thinks {
            message["reasoning_content"] = json!("thinking");
        }
        return axum::Json(json!({
            "id": "chatcmpl-1", "object": "chat.completion", "model": model,
            "choices": [{"index": 0, "finish_reason": "stop", "message": message}],
            "usage": llama_usage(), "timings": timings(),
        }))
        .into_response();
    }
    let chunk = |delta: Value, finish: Value| {
        json!({"id": "chatcmpl-1", "object": "chat.completion.chunk", "model": model,
               "choices": [{"index": 0, "delta": delta, "finish_reason": finish}]})
    };
    let mut data = Vec::new();
    if thinks {
        data.push(chunk(
            json!({"role": "assistant", "reasoning_content": "Let me think."}),
            Value::Null,
        ));
    }
    for word in ["Hello", " from", " llama"] {
        data.push(chunk(json!({"content": word}), Value::Null));
    }
    data.push(chunk(json!({}), json!("stop")));
    let mut last = json!({"id": "chatcmpl-1", "object": "chat.completion.chunk", "model": model,
                          "choices": [], "timings": timings()});
    if request.pointer("/stream_options/include_usage") == Some(&json!(true)) {
        last["usage"] = llama_usage();
    }
    data.push(last);
    let mut events: Vec<String> = data.iter().map(|d| format!("data: {d}\n\n")).collect();
    events.push("data: [DONE]\n\n".to_owned());
    let pause = state.lock().unwrap().reply_pause;
    let stream = futures_util::stream::iter(events).then(move |e| async move {
        tokio::time::sleep(pause).await;
        Ok::<_, std::convert::Infallible>(Bytes::from(e))
    });
    (
        [(header::CONTENT_TYPE, "text/event-stream")],
        Body::from_stream(stream),
    )
        .into_response()
}
