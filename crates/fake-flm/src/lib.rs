//! A stand-in for FastFlowLM's `flm serve`, for tests and for working on the page without an
//! NPU. It answers the routes nektar uses, in FLM 1.0.14's shapes:
//!
//! - `GET /v1/version`, `/api/ps`, `/api/npu/status`
//! - `GET /v1/models`: every model in [`models`], installed or not, the way FLM lists them
//! - `POST /v1/chat/completions`: streamed reasoning (unless `think` is false), content, a
//!   finish chunk, a usage chunk with FLM's timings, and `[DONE]`; or one JSON reply when
//!   `stream` is false. Each request body is kept.
//!
//! A message containing "slow" streams 200 pieces [`FakeFlm::set_delay`] apart, so a test can
//! stop it midway; [`FakeFlm::disconnects`] counts streams the client left early. One containing
//! "in circles" thinks the same line over and over, at the same pace, as a model in a loop, or
//! with "in circles aloud" writes it; [`FakeFlm::circle_times`] has it stop doing so. One
//! containing "recite" answers [`RECITAL`] a word at a time, at that pace too with "slow".
//!
//! A test that does something while a reply is written holds it: [`FakeFlm::hold_answer`],
//! [`FakeFlm::hold_calls`].
//!
//! The usage chunk counts 42 prompt tokens, unless [`FakeFlm::count_prompts`] has it count them
//! as a tokenizer would ([`prompt_count`]).

mod broken;
mod hf;
mod hold;
mod kokoro;
mod llama;
mod openai;
mod ports;
mod runpod;

pub use broken::{Broken, BrokenService};
pub use hf::{FakeHf, HF_COMMIT};
pub use hold::Hold;
pub use kokoro::{AUDIO_PER_CHAR, FakeKokoro, KOKORO_VOICES};
pub use llama::{
    CALL_TOKEN, FakeLlama, LLAMA_HELP, LLAMA_MODELS, llama_usage, presets_from, timings,
};
pub use openai::{FakeOpenAi, OPENAI_KEY, OPENAI_MODELS, OPENAI_REPLY};
pub use ports::held_port;
pub use runpod::{Create, FakeJob, FakePod, FakeRunPod, FakeToolkit, RUNPOD_KEY, RUNPOD_TEMPLATE};

use hold::Held;

use std::net::{Ipv4Addr, SocketAddr};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use axum::Router;
use axum::body::Body;
use axum::extract::State;
use axum::http::{StatusCode, header};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use bytes::Bytes;
use serde_json::{Value, json};
use tokio::net::TcpListener;
use tokio::sync::Notify;
use tokio::task::JoinHandle;

/// The models FLM lists: hauhau reads images, qwen3:0.6b doesn't, and the 27b runs on the GPU.
pub fn models() -> Value {
    json!([
        {"id": "qwen3.6-hauhau:35b-a3b", "object": "model", "owned_by": "flm",
         "capabilities": ["completion", "vision", "tools"], "context_length": 32768,
         "architecture": {"input_modalities": ["text", "image"], "output_modalities": ["text"]},
         "backend": "npu", "device": "npu"},
        {"id": "qwen3:0.6b", "object": "model", "owned_by": "flm", "capabilities": ["completion"],
         "context_length": 32768,
         "architecture": {"input_modalities": ["text"], "output_modalities": ["text"]},
         "backend": "npu", "device": "npu"},
        {"id": "qwen3.6-oga-hipep:27b", "object": "model", "owned_by": "flm",
         "capabilities": ["completion", "vision"], "context_length": 32768,
         "architecture": {"input_modalities": ["text", "image"], "output_modalities": ["text"]},
         "backend": "oga", "device": "gpu"},
    ])
}

/// A catalog (`model_list.json`) for the models above; the folder names say what is installed.
pub fn catalog() -> Value {
    json!({"model_path": "models", "models": {
        "qwen3.6-hauhau": {"35b-a3b": {"name": "Qwen3.6-35B-A3B-Hauhau-NPU2", "default_context_length": 32768}},
        "qwen3": {"0.6b": {"name": "Qwen3-0.6B-NPU2", "default_context_length": 8192,
                           "details": {"family": "qwen3", "think": true, "think_toggleable": true}}},
        "qwen3.6-oga-hipep": {"27b": {"name": "Qwen3.6-27B_gpuep", "default_context_length": 32768,
                                      "files": ["config.json", "weights.bin", "vision.bin"],
                                      "vlm": true, "size": 120000}},
    }})
}

/// A stand-in tokenizer's count of a request's prompt: a token to four characters of its
/// messages' text, their tool calls and the tools, and four more for each message.
pub fn prompt_count(request: &Value) -> u64 {
    let messages = request["messages"]
        .as_array()
        .map_or(&[][..], Vec::as_slice);
    let mut chars = 0;
    for m in messages {
        chars += match &m["content"] {
            Value::String(text) => text.chars().count(),
            Value::Array(parts) => parts
                .iter()
                .filter_map(|p| p["text"].as_str())
                .map(|t| t.chars().count())
                .sum(),
            _ => 0,
        };
        chars += m["reasoning_content"]
            .as_str()
            .map_or(0, |r| r.chars().count());
        for call in m["tool_calls"].as_array().into_iter().flatten() {
            chars += call["function"]["arguments"]
                .as_str()
                .map_or(0, |a| a.chars().count());
        }
    }
    chars += request
        .get("tools")
        .map_or(0, |tools| tools.to_string().chars().count());
    (chars / 4 + messages.len() * 4) as u64
}

/// The usage chunk real `flm serve` 1.0.14 sends, with made-up numbers.
pub fn usage() -> Value {
    json!({
        "prompt_tokens": 42, "prompt_tokens_details": {"cached_tokens": 30},
        "completion_tokens": 3, "total_tokens": 45,
        "load_duration": 0.5, "prefill_duration_ttft": 0.25, "decoding_duration": 0.2,
        "prefill_speed_tps": 168.0, "decoding_speed_tps": 15.0,
        "flm_prefix_cache": {"lookup": "hit", "prompt_tokens": 42, "saved": [
            {"slot": 1, "slot_type": "end", "tokens": 42, "kv_from": 30, "bytes": 1048576}],
            "dropped": 0, "slots_used": 1, "slots_max": 8, "bytes_used": 1048576,
            "bytes_budget": 4294967296u64},
    })
}

/// How a chat request goes wrong (see [`FakeFlm::go_wrong`]).
#[derive(Clone, Copy, PartialEq)]
pub enum Fault {
    /// it doesn't: this one is answered as usual, before one that goes wrong
    Not,
    /// it is answered with this HTTP status and, with some, that many seconds of `Retry-After`
    Status(u16, Option<u64>),
    /// its reply's connection breaks after this many events
    Cut(usize),
    /// its reply says so after its first event: an error with this code, as an API behind others
    /// has when the one it asked fails
    Said(u16),
    /// its reply ends after this many events, as if that were all
    Short(usize),
}

/// The tool calls of one reply.
struct Calls {
    /// what the reply says before them
    said: String,
    /// each tool's name, and its arguments as they are written
    calls: Vec<(String, String)>,
    /// why the reply ended after them
    finish: &'static str,
}

#[derive(Default)]
struct Shared {
    state: Mutex<Recorded>,
    stream_ended: Notify,
}

struct Recorded {
    requests: Vec<Value>,
    /// each chat request's Authorization header, if it had one
    authorizations: Vec<Option<String>>,
    /// each chat request's traceparent header, if it had one
    traceparents: Vec<Option<String>>,
    disconnects: u32,
    loaded: Option<String>,
    npu_active: u64,
    delay: Duration,
    /// the tool calls to make, in order, each reply's together (see `FakeFlm::call_tools`)
    calls: std::collections::VecDeque<Calls>,
    /// the usage counts each prompt (see `FakeFlm::count_prompts`)
    counting: bool,
    /// calls are made whatever the request's `tool_choice` (see `FakeFlm::call_regardless`)
    regardless: bool,
    /// how many more replies go in circles, when not all (see `FakeFlm::circle_times`)
    circles: Option<usize>,
    /// how the next requests go wrong, in order
    faults: std::collections::VecDeque<Fault>,
    /// after how many events the next "slow" answer waits (see `FakeFlm::hold_answer`)
    answer_held: Option<(usize, Held)>,
    /// after how many the next reply that makes calls does
    calls_held: Option<(usize, Held)>,
}

impl Recorded {
    /// Whether a reply that was asked to goes in circles.
    fn circle(&mut self) -> bool {
        match &mut self.circles {
            Some(0) => false,
            Some(left) => {
                *left -= 1;
                true
            }
            None => true,
        }
    }

    /// The next queued calls, when `request` is one that a model would make them in.
    fn take_calls(&mut self, request: &Value) -> Option<Calls> {
        let offered = |name: &str| {
            request["tools"]
                .as_array()
                .is_some_and(|tools| tools.iter().any(|t| t["function"]["name"] == name))
        };
        let last = request["messages"]
            .as_array()
            .and_then(|m| m.last())
            .map(|m| m["role"].clone());
        let may_call = self.regardless || request["tool_choice"] != "none";
        let answers = last == Some(json!("user")) || last == Some(json!("tool"));
        match self.calls.front() {
            Some(calls) if answers && may_call && offered(&calls.calls[0].0) => {
                self.calls.pop_front()
            }
            _ => None,
        }
    }

    /// The headers of a chat request the tests look at.
    fn record_headers(&mut self, headers: &axum::http::HeaderMap) {
        let header = |name: &str| {
            headers
                .get(name)
                .and_then(|v| v.to_str().ok())
                .map(str::to_owned)
        };
        self.authorizations
            .push(header(header::AUTHORIZATION.as_str()));
        self.traceparents.push(header("traceparent"));
    }
}

impl Default for Recorded {
    fn default() -> Self {
        Self {
            requests: Vec::new(),
            authorizations: Vec::new(),
            traceparents: Vec::new(),
            disconnects: 0,
            loaded: None,
            npu_active: 0,
            delay: Duration::from_millis(50),
            calls: std::collections::VecDeque::new(),
            counting: false,
            regardless: false,
            circles: None,
            faults: std::collections::VecDeque::new(),
            answer_held: None,
            calls_held: None,
        }
    }
}

/// The stand-in, answering in the background until dropped.
pub struct FakeFlm {
    pub addr: SocketAddr,
    shared: Arc<Shared>,
    task: JoinHandle<()>,
}

impl FakeFlm {
    /// Starts on `port` (0: a free one).
    pub async fn start(port: u16) -> std::io::Result<Self> {
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, port)).await?;
        let addr = listener.local_addr()?;
        let shared = Arc::new(Shared::default());
        let app = Router::new()
            .route(
                "/v1/version",
                get(|| async { axum::Json(json!({"version": "v1.0.14"})) }),
            )
            .route(
                "/v1/models",
                get(|| async { axum::Json(json!({"object": "list", "data": models()})) }),
            )
            .route("/api/ps", get(loaded_model))
            .route("/api/npu/status", get(npu_status))
            .route("/v1/chat/completions", post(chat))
            .fallback(|| async {
                (
                    StatusCode::NOT_FOUND,
                    axum::Json(json!({"error": "not found"})),
                )
            })
            .with_state(shared.clone());
        let task = tokio::spawn(async move {
            axum::serve(listener, app)
                .await
                .expect("the stand-in FLM serves");
        });
        Ok(Self { addr, shared, task })
    }

    pub fn url(&self) -> String {
        format!("http://{}", self.addr)
    }

    /// The chat requests received, in order.
    pub fn requests(&self) -> Vec<Value> {
        self.shared.state.lock().unwrap().requests.clone()
    }

    /// Forgets the chat requests it got so far, and answers them: for a test with many turns.
    pub fn take_requests(&self) -> Vec<Value> {
        std::mem::take(&mut self.shared.state.lock().unwrap().requests)
    }

    /// Each chat request's Authorization header, in order: `None` where it had none.
    pub fn authorizations(&self) -> Vec<Option<String>> {
        self.shared.state.lock().unwrap().authorizations.clone()
    }

    /// Each chat request's `traceparent` header, in order: `None` where it had none.
    pub fn traceparents(&self) -> Vec<Option<String>> {
        self.shared.state.lock().unwrap().traceparents.clone()
    }

    pub fn last(&self) -> Option<Value> {
        self.shared.state.lock().unwrap().requests.last().cloned()
    }

    /// Streams the client left before they ended.
    pub fn disconnects(&self) -> u32 {
        self.shared.state.lock().unwrap().disconnects
    }

    /// Sets the model `/api/ps` reports loaded.
    pub fn set_loaded(&self, model: Option<&str>) {
        self.shared.state.lock().unwrap().loaded = model.map(str::to_owned);
    }

    /// Sets the requests `/api/npu/status` reports in flight, as when something else uses FLM.
    pub fn set_npu_active(&self, requests: u64) {
        self.shared.state.lock().unwrap().npu_active = requests;
    }

    /// The time between the pieces of a "slow" reply.
    pub fn set_delay(&self, delay: Duration) {
        self.shared.state.lock().unwrap().delay = delay;
    }

    /// Has the next "slow" reply that makes no calls wait after its first `events` until what this
    /// answers is dropped: it is being written for as long as the test wants it to be.
    pub fn hold_answer(&self, events: usize) -> Hold {
        let (hold, held) = hold::hold();
        self.shared.state.lock().unwrap().answer_held = Some((events, held));
        hold
    }

    /// As [`FakeFlm::hold_answer`], for the next reply that makes calls.
    pub fn hold_calls(&self, events: usize) -> Hold {
        let (hold, held) = hold::hold();
        self.shared.state.lock().unwrap().calls_held = Some((events, held));
        hold
    }

    /// Has a later streamed reply call tool `name` with `args` instead of answering: the first
    /// that offers the tool, after the user's question or a tool's result. Calls queue up.
    pub fn call_tool(&self, name: &str, args: Value) {
        self.call_tools(&[(name, args)]);
    }

    /// As [`FakeFlm::call_tool`], with several calls in the one reply.
    pub fn call_tools(&self, calls: &[(&str, Value)]) {
        self.say_and_call("", calls);
    }

    /// As [`FakeFlm::call_tools`], the reply saying `said` before its calls.
    pub fn say_and_call(&self, said: &str, calls: &[(&str, Value)]) {
        let calls = calls
            .iter()
            .map(|(name, args)| ((*name).to_owned(), args.to_string()))
            .collect();
        self.queue_calls(said, calls, "tool_calls");
    }

    /// Makes the queued calls even in a request whose `tool_choice` is "none", as a model may
    /// whose runner doesn't hold it to that.
    pub fn call_regardless(&self) {
        self.shared.state.lock().unwrap().regardless = true;
    }

    /// As [`FakeFlm::call_tool`], with the arguments as `written`, which needn't be JSON.
    pub fn call_tool_badly(&self, name: &str, written: &str) {
        self.queue_calls(
            "",
            vec![(name.to_owned(), written.to_owned())],
            "tool_calls",
        );
    }

    /// As [`FakeFlm::call_tool`], the reply reaching its output limit once it has `written` that
    /// much of the arguments.
    pub fn cut_off_call(&self, name: &str, written: &str) {
        self.queue_calls("", vec![(name.to_owned(), written.to_owned())], "length");
    }

    fn queue_calls(&self, said: &str, calls: Vec<(String, String)>, finish: &'static str) {
        let said = said.to_owned();
        let calls = Calls {
            said,
            calls,
            finish,
        };
        self.shared.state.lock().unwrap().calls.push_back(calls);
    }

    /// Makes none of the queued calls that are left.
    pub fn forget_calls(&self) {
        self.shared.state.lock().unwrap().calls.clear();
    }

    /// Has only the next `times` replies asked to go "in circles" do so; those after answer.
    pub fn circle_times(&self, times: usize) {
        self.shared.state.lock().unwrap().circles = Some(times);
    }

    /// Has the next chat requests go wrong, one for each of `faults`.
    pub fn go_wrong(&self, faults: &[Fault]) {
        self.shared.state.lock().unwrap().faults.extend(faults);
    }

    /// Has the usage of later replies count their prompt's tokens ([`prompt_count`]) and those of
    /// the calls they make, as a real runner does, in place of the made-up 42 and 3.
    pub fn count_prompts(&self) {
        self.shared.state.lock().unwrap().counting = true;
    }

    /// Waits for a streamed reply to end, finished or left; false after `timeout`.
    pub async fn stream_ended(&self, timeout: Duration) -> bool {
        tokio::time::timeout(timeout, self.shared.stream_ended.notified())
            .await
            .is_ok()
    }
}

impl Drop for FakeFlm {
    fn drop(&mut self) {
        self.task.abort();
    }
}

async fn loaded_model(State(shared): State<Arc<Shared>>) -> axum::Json<Value> {
    let loaded = shared.state.lock().unwrap().loaded.clone();
    let models: Vec<Value> = loaded
        .into_iter()
        .map(|m| json!({"name": m, "model": m}))
        .collect();
    axum::Json(json!({"models": models}))
}

async fn npu_status(State(shared): State<Arc<Shared>>) -> axum::Json<Value> {
    let active = shared.state.lock().unwrap().npu_active;
    axum::Json(json!({"active_requests": active}))
}

async fn chat(
    State(shared): State<Arc<Shared>>,
    headers: axum::http::HeaderMap,
    body: Bytes,
) -> Response {
    let Ok(request) = serde_json::from_slice::<Value>(&body) else {
        return (
            StatusCode::BAD_REQUEST,
            axum::Json(json!({"error": {"message": "bad json"}})),
        )
            .into_response();
    };
    let model = request.get("model").cloned().unwrap_or(Value::Null);
    let (delay, calls, counting, fault) = {
        let mut state = shared.state.lock().unwrap();
        state.requests.push(request.clone());
        state.record_headers(&headers);
        let fault = state.faults.pop_front();
        if let Some(Fault::Status(status, after)) = fault {
            return refused(status, after);
        }
        state.loaded = model.as_str().map(str::to_owned);
        let calls = state.take_calls(&request);
        (state.delay, calls, state.counting, fault)
    };
    let mut usage = usage();
    if counting {
        usage["prompt_tokens"] = json!(prompt_count(&request));
        usage["prompt_tokens_details"]["cached_tokens"] = json!(0);
        if let Some(calls) = &calls {
            let args = calls.calls.iter().map(|(_, args)| args.chars().count());
            usage["completion_tokens"] = json!((args.sum::<usize>() / 4).max(3));
        }
    }

    if !request
        .get("stream")
        .and_then(Value::as_bool)
        .unwrap_or(false)
    {
        let message =
            json!({"role": "assistant", "content": "Hello there", "reasoning_content": "thinking"});
        return axum::Json(json!({
            "id": "c1", "object": "chat.completion", "model": model,
            "choices": [{"index": 0, "finish_reason": "stop", "message": message}],
            "usage": usage,
        }))
        .into_response();
    }

    let said = request
        .get("messages")
        .map(Value::to_string)
        .unwrap_or_default();
    let slow = said.contains("slow");
    let circles =
        calls.is_none() && said.contains("in circles") && shared.state.lock().unwrap().circle();
    let held = {
        let mut state = shared.state.lock().unwrap();
        match &calls {
            Some(_) => state.calls_held.take(),
            None if slow => state.answer_held.take(),
            None => None,
        }
    };
    let events = match calls {
        Some(calls) => call_events(&request, &model, &calls, usage),
        None if circles => circle_events(&model, said.contains("in circles aloud")),
        None => reply_events(&request, &model, &said, usage),
    };
    let events = gone_wrong(events, fault);
    let pace = if slow || circles {
        delay
    } else {
        Duration::ZERO
    };
    streamed(events, pace, held, shared)
}

/// A reply of these `events`, each `pace` after the one before, which waits where it is `held`.
fn streamed(
    events: Vec<std::io::Result<Bytes>>,
    pace: Duration,
    held: Option<(usize, Held)>,
    shared: Arc<Shared>,
) -> Response {
    let stream = futures_util::stream::unfold(
        (
            events.into_iter().enumerate(),
            StreamEnd {
                shared,
                finished: false,
            },
            held,
        ),
        move |(mut events, mut end, mut held)| async move {
            let next = events.next();
            let at = next.as_ref().map_or(usize::MAX, |(at, _)| *at);
            if let Some((_, held)) = held.take_if(|(after, _)| at >= *after) {
                held.let_go().await;
            }
            let Some((_, event)) = next else {
                end.finish();
                return None;
            };
            if !pace.is_zero() {
                tokio::time::sleep(pace).await;
            }
            if event.is_err() {
                // what was sent before is on its way: a connection reset at once may lose it
                tokio::time::sleep(Duration::from_millis(20)).await;
                end.finish();
            }
            Some((event, (events, end, held)))
        },
    );
    (
        [(header::CONTENT_TYPE, "text/event-stream")],
        Body::from_stream(stream),
    )
        .into_response()
}

/// A reply's `events` as they come when it goes wrong as `fault` says.
fn gone_wrong(events: Vec<String>, fault: Option<Fault>) -> Vec<std::io::Result<Bytes>> {
    let mut events: Vec<_> = events.into_iter().map(|e| Ok(Bytes::from(e))).collect();
    match fault {
        Some(Fault::Cut(after)) => {
            events.truncate(after);
            events.push(Err(std::io::Error::other("the stand-in broke off")));
        }
        Some(Fault::Short(after)) => events.truncate(after),
        Some(Fault::Said(code)) => {
            events.truncate(1);
            let error = json!({"error": {"message": "The stand-in gave up", "code": code}});
            events.push(Ok(Bytes::from(format!("data: {error}\n\n"))));
        }
        Some(Fault::Not | Fault::Status(..)) | None => {}
    }
    events
}

/// A request that goes wrong at once.
fn refused(status: u16, after: Option<u64>) -> Response {
    let error = json!({"error": {"message": format!("The stand-in says {status}")}});
    let status = StatusCode::from_u16(status).expect("an HTTP status");
    let mut response = (status, axum::Json(error)).into_response();
    if let Some(after) = after {
        response
            .headers_mut()
            .insert(header::RETRY_AFTER, after.into());
    }
    response
}

/// The SSE events of a reply that calls tools, as FLM streams one.
fn call_events(
    request: &Value,
    model: &Value,
    Calls {
        said,
        calls,
        finish,
    }: &Calls,
    usage: Value,
) -> Vec<String> {
    let chunk = |delta: Value, finish: Value| {
        json!({"id": "c1", "object": "chat.completion.chunk", "model": model,
               "choices": [{"index": 0, "delta": delta, "finish_reason": finish}]})
    };
    let calls: Vec<Value> = calls
        .iter()
        .enumerate()
        .map(|(i, (name, args))| {
            json!({"index": i, "id": format!("call_{}", i + 1), "type": "function",
                   "function": {"name": name, "arguments": args}})
        })
        .collect();
    let mut data = vec![
        chunk(
            json!({"role": "assistant", "tool_calls": calls}),
            Value::Null,
        ),
        chunk(json!({}), json!(finish)),
    ];
    if !said.is_empty() {
        data.insert(0, chunk(json!({"content": said}), Value::Null));
    }
    if request.pointer("/stream_options/include_usage") == Some(&Value::Bool(true)) {
        data.push(
            json!({"id": "c1", "object": "chat.completion.chunk", "choices": [], "usage": usage}),
        );
    }
    let mut events: Vec<String> = data.iter().map(|d| format!("data: {d}\n\n")).collect();
    events.push("data: [DONE]\n\n".to_owned());
    events
}

/// The SSE events of a model in a loop: it thinks one line 40 times, or says it `aloud`, and then
/// answers.
fn circle_events(model: &Value, aloud: bool) -> Vec<String> {
    let says = |text: &str| match aloud {
        true => json!({"content": text}),
        false => json!({"reasoning_content": text}),
    };
    let chunk = |delta: Value| {
        json!({"id": "c1", "object": "chat.completion.chunk", "model": model,
               "choices": [{"index": 0, "delta": delta, "finish_reason": null}]})
    };
    let mut data = vec![chunk(
        json!({"role": "assistant", "reasoning_content": "Let me think.\n\n"}),
    )];
    for _ in 0..40 {
        data.push(chunk(says("Wait, I'll call the tool for the first one.")));
        data.push(chunk(says("\n\n")));
    }
    data.push(chunk(json!({"content": "Done."})));
    let mut events: Vec<String> = data.iter().map(|d| format!("data: {d}\n\n")).collect();
    events.push("data: [DONE]\n\n".to_owned());
    events
}

/// What a reply to "recite" says, a word at a time: six sentences of Markdown.
pub const RECITAL: &str = "The mill stood where the river bent, and nobody spoke of it. **Rain** \
    had followed them from the coast. Mara stopped at the bridge and listened for a while. \
    Somewhere upstream, a dog was barking at nothing at all. The wheel turned slowly in the dark \
    water below them. Then the lamp in the upper window went out.";

/// The SSE events of a streamed reply.
fn reply_events(request: &Value, model: &Value, said: &str, usage: Value) -> Vec<String> {
    let chunk = |delta: Value, finish: Value| {
        json!({"id": "c1", "object": "chat.completion.chunk", "model": model,
               "choices": [{"index": 0, "delta": delta, "finish_reason": finish}]})
    };
    let mut data = Vec::new();
    if request.get("think") != Some(&Value::Bool(false)) {
        data.push(chunk(
            json!({"role": "assistant", "reasoning_content": "Let me think."}),
            Value::Null,
        ));
    }
    let words: Vec<&str> = if said.contains("recite") {
        RECITAL.split_inclusive(' ').collect()
    } else if said.contains("slow") {
        vec!["x"; 200]
    } else {
        vec!["Hello", " there", "!"]
    };
    data.extend(
        words
            .into_iter()
            .map(|word| chunk(json!({"content": word}), Value::Null)),
    );
    data.push(chunk(json!({}), json!("stop")));
    let include_usage =
        request.pointer("/stream_options/include_usage") == Some(&Value::Bool(true));
    if include_usage {
        data.push(
            json!({"id": "c1", "object": "chat.completion.chunk", "choices": [], "usage": usage}),
        );
    }
    let mut events: Vec<String> = data.iter().map(|d| format!("data: {d}\n\n")).collect();
    events.push("data: [DONE]\n\n".to_owned());
    events
}

/// Dropped with the reply's stream: counts a client that left before the end.
struct StreamEnd {
    shared: Arc<Shared>,
    finished: bool,
}

impl StreamEnd {
    fn finish(&mut self) {
        self.finished = true;
    }
}

impl Drop for StreamEnd {
    fn drop(&mut self) {
        if !self.finished {
            self.shared.state.lock().unwrap().disconnects += 1;
        }
        self.shared.stream_ended.notify_one();
    }
}
