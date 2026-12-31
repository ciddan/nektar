//! Chat requests on their way to a model's runner: the request in the names the runner reads,
//! the reply passed back piece by piece, and the turn recorded for `/profile` from the usage
//! (and, from llama.cpp, the timings) the reply ends with.
//!
//! Three callers ask. `/v1/chat/completions` ([`chat`]) answers other programs, over HTTP, and so
//! does `/v1/responses` (responses.rs), which has the runner's answer as it is ([`forwarded`]) and
//! translates it. A turn nektar runs itself ([`ask`]) takes the same way without the HTTP: it gets
//! the reply as [`ChatEvent`]s, and says two things no outside caller can, in [`Own`].
//!
//! A llama.cpp model the router hasn't loaded takes seconds to load. A streamed reply starts at
//! once with word of it ([`Load`]), and again once the model is in memory, so its reader can
//! tell the load from the prompt reading. Over HTTP those are events of nektar's own,
//! `{"object": "nektar.load", "state": "loading"}` and `"loaded"` (with `load_s`). A failure
//! after that can't be an HTTP error any more: it's an event with an `error` in it, as OpenAI's
//! API sends one mid-stream.
//!
//! A llama.cpp model shares the GPU with ComfyUI (see [`crate::gpu`]). While ComfyUI has work,
//! a streamed reply starts with `{"object": "nektar.load", "state": "waiting", "for": "ComfyUI"}`,
//! and goes on once it's done.
//!
//! A model's sampling settings fill in the fields the request leaves out (see
//! [`crate::sampling`]). A model of the remote API that refuses a field it can do without, such
//! as `temperature`, is asked again without it (see [`crate::remote`]).
//!
//! A streamed request with `"speak": {}` (or a voice and a speed) has its reply spoken as it's
//! written: before its first piece, `{"object": "nektar.speech", "id": "sp_…", "format": "pcm",
//! "sample_rate": 24000}` says where its audio is ([`crate::speech::begin`]), or with an `error`
//! why there is none, and the text goes on either way.
//!
//! Stopping a reply needs nothing special: when its reader goes away, the server drops the reply
//! it was sending, which drops the runner's reply, which closes its connection, and it stops.

use std::fmt;
use std::io;
use std::net::SocketAddr;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant, SystemTime};

use axum::body::{Body, to_bytes};
use axum::extract::{ConnectInfo, Request, State};
use axum::http::{HeaderMap, HeaderValue, Method, StatusCode, header};
use axum::response::Response;
use bytes::Bytes;
use futures_util::future::ready;
use futures_util::stream::{self, BoxStream};
use futures_util::{Stream, StreamExt};
use serde_json::{Map, Value, json};
use tracing::Instrument;

use crate::downloads::ModelError;
use crate::flm::{Measured, Outcome, TurnFacts, UsageSniffer, translate, turn_record};
use crate::gpu::GpuShare;
use crate::guards::{
    CallerApp, has_page_header, is_from_page, not_from_page, own_auth, session_auth,
};
use crate::prompt_parts::{self, Prompt, Uncounted};
use crate::reasoning::{self, Effort};
use crate::removal::Admission;
use crate::runner::{Answered, Runner};
use crate::telemetry::metrics;
use crate::upstream::{Upstream, relay};
use crate::{App, json, speech, store_images};

/// A chat request with pictures and documents in it.
const MAX_CHAT_BODY: usize = 64 << 20;
/// Where a chat request goes on its runner.
const CHAT_PATH: &str = "/v1/chat/completions";

/// The id of the next turn whose parts a tokenizer counts.
static NEXT_TURN: AtomicU64 = AtomicU64::new(1);

/// The `object` of the events that tell an HTTP caller about a model's load.
const LOAD_EVENT: &str = "nektar.load";
/// The `object` of the event that tells an HTTP caller where a spoken reply's audio is.
const SPEECH_EVENT: &str = "nektar.speech";
/// How many fields a request to the remote API may go without: a model's sampling settings may
/// be several an API doesn't take.
const MAX_REFUSED: usize = 6;

/// What a reply says before its first piece, when its model isn't ready.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Load {
    /// ComfyUI has the GPU, and the reply waits for it
    Waiting,
    /// the model is loading
    Loading,
    /// the model is in memory, this many seconds later
    Loaded { load_s: f64 },
}

/// What a reply is made of, in the order it comes.
#[derive(Debug)]
pub enum ChatEvent {
    Load(Load),
    /// a piece of the runner's reply, as it sent it: server-sent events, split anywhere
    Piece(Bytes),
}

/// Why a reply ended before its end.
#[derive(Debug)]
pub enum Broken {
    /// it failed, and this says why: over HTTP, an event with the `error` in it
    Failed(String),
    /// as [`Broken::Failed`], but the same request may well work in a moment: the runner couldn't
    /// be reached, or is busy ([`may_pass`]); `after`, the wait it asks for (`Retry-After`)
    Unavailable {
        why: String,
        after: Option<Duration>,
    },
    /// the runner's reply broke off
    Cut(io::Error),
}

impl fmt::Display for Broken {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Broken::Failed(why) | Broken::Unavailable { why, .. } => f.write_str(why),
            Broken::Cut(error) => error.fmt(f),
        }
    }
}

/// A reply, as it comes.
pub type ChatStream = BoxStream<'static, Result<ChatEvent, Broken>>;

/// What only a request of nektar's own says.
#[derive(Default)]
pub struct Own {
    /// one on the side, such as a conversation's title: counted, but not recorded as a turn, so
    /// the Monitor's turns stay the chat's
    pub aside: bool,
    /// a round of a conversation's turn: what the request's system message holds besides the
    /// conversation's prompt, for the Monitor (see [`crate::prompt_parts`])
    pub split: Option<Value>,
}

/// A chat request, and what its way to the runner takes from who asked.
struct Ask {
    /// the request, its pictures in it
    request: Map<String, Value>,
    /// the path asked, with its query
    path: String,
    /// the headers that go on to the runner
    headers: HeaderMap,
    /// FLM's key, for the page and for nektar
    auth: Option<String>,
    own: Own,
}

/// A chat request nektar makes itself, a turn's: its reply, streamed. It waits for ComfyUI and
/// the model's load, reads its pictures from the store, and is recorded for the Monitor.
pub async fn ask(app: &Arc<App>, request: &Value, own: Own) -> Result<ChatStream, String> {
    let Value::Object(request) = request.clone() else {
        return Err("the request is not a JSON object".to_owned());
    };
    let request = store_images::expand(app, request, MAX_CHAT_BODY)
        .await
        .map_err(|refusal| refusal.message)?;
    let mut headers = HeaderMap::new();
    headers.insert(
        header::CONTENT_TYPE,
        HeaderValue::from_static("application/json"),
    );
    let ask = Ask {
        request,
        path: CHAT_PATH.to_owned(),
        headers,
        auth: own_auth(app),
        own,
    };
    let call = Call::new(app, ask)
        .await
        .map_err(|refusal| refusal.message)?;
    let start = call.start().await;
    Ok(events(call, start))
}

/// `POST /v1/chat/completions`.
pub async fn chat(
    State(app): State<Arc<App>>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    request: Request,
) -> Response {
    let (parts, body) = request.into_parts();
    let Ok(raw) = to_bytes(body, MAX_CHAT_BODY).await else {
        return json::error(StatusCode::PAYLOAD_TOO_LARGE, "request too large");
    };
    let raw = if raw.is_empty() {
        Bytes::from_static(b"{}")
    } else {
        raw
    };
    let Ok(Value::Object(mut request)) = serde_json::from_slice(&raw) else {
        return json::error(StatusCode::BAD_REQUEST, "the body is not a JSON object");
    };
    // the page names its pictures by their address in the store, which only it may read
    if store_images::names_stored(&request) {
        if !is_from_page(&app, &parts.headers, peer) || !has_page_header(&parts.headers) {
            return not_from_page();
        }
        let budget = MAX_CHAT_BODY - raw.len();
        request = match store_images::expand(&app, request, budget).await {
            Ok(request) => request,
            Err(refusal) => return json::error(refusal.status, refusal.message),
        };
    }
    let streamed = request.get("stream") == Some(&Value::Bool(true));
    // Nektar's own: the reply spoken as it's written; never the runner's
    let speak = match request.remove("speak") {
        None | Some(Value::Null) => None,
        Some(_) if !streamed => {
            return json::error(
                StatusCode::BAD_REQUEST,
                "speak needs \"stream\": true: the stream says where the reply's audio is.",
            );
        }
        Some(speak) => match speech::read_speak(&speak, &app.kokoro_serve.settings()) {
            Ok(voice) => Some(voice),
            Err(why) => return json::error(StatusCode::BAD_REQUEST, why),
        },
    };
    let caller = parts
        .extensions
        .get::<CallerApp>()
        .map(|caller| caller.id.clone());
    let ask = Ask {
        request,
        path: parts
            .uri
            .path_and_query()
            .map_or(CHAT_PATH, |p| p.as_str())
            .to_owned(),
        auth: session_auth(&app, &parts.headers, peer),
        headers: parts.headers,
        own: Own::default(),
    };
    let call = match Call::new(&app, ask).await {
        Ok(call) => call,
        Err(refusal) => return json::error(refusal.status, refusal.message),
    };
    if let Some(voice) = speak {
        let start = call.start().await;
        let model = call.model.clone();
        let opened = speech::begin(&app, voice, caller);
        return event_stream(spoken(events(call, start), opened), model);
    }
    if streamed {
        let start = call.start().await;
        if start != Start::Ready {
            let model = call.model.clone();
            return event_stream(events(call, start), model);
        }
    }
    match call.answer().await {
        Ok(reply) => relay(
            reply.status,
            &reply.headers,
            Body::from_stream(reply.stream),
        ),
        Err(why) => json::error(StatusCode::BAD_GATEWAY, why),
    }
}

/// The runner's answer to a chat request of another program's, whatever its status, for a caller
/// that translates it. Nothing is said of a wait: the answer comes once the model is ready.
pub(crate) async fn forwarded(
    app: &Arc<App>,
    request: Map<String, Value>,
    headers: HeaderMap,
    auth: Option<String>,
) -> Result<Forwarded<impl Stream<Item = io::Result<Bytes>> + Send + 'static>, ModelError> {
    let ask = Ask {
        request,
        path: CHAT_PATH.to_owned(),
        headers,
        auth,
        own: Own::default(),
    };
    let answer = Call::new(app, ask).await?.answer().await;
    answer.map_err(|why| ModelError::new(StatusCode::BAD_GATEWAY, why))
}

/// A chat request on its way to its model's runner.
struct Call {
    app: Arc<App>,
    model: Value,
    runner: Runner,
    admission: Admission,
    started: Instant,
    path: String,
    headers: HeaderMap,
    body: Bytes,
    auth: Option<String>,
    /// not recorded as a turn
    aside: bool,
    /// a round of a conversation's turn
    round: bool,
    /// what its prompt is made of, for the Monitor (see [`crate::prompt_parts`])
    prompt: Prompt,
    /// a llama.cpp request with pictures, as it goes, without them
    without_pictures: Option<Value>,
    /// the level Nektar's own `reasoning` field asks for, put in the runner's names once its
    /// model is ready (see [`crate::reasoning`])
    reasoning: Option<Effort>,
    /// Nektar's own `reasoning_room`: the room a turn's round has, which llama.cpp's thinking
    /// is held to
    room: Option<reasoning::Room>,
    /// Nektar's own `forbid_calls`: a llama.cpp model can't write a tool call in its reply
    forbid_calls: bool,
    /// the model call's span, from the model's load to the reply's end
    span: tracing::Span,
}

/// The runner's answer, read for usage as it streams.
pub(crate) struct Forwarded<S> {
    pub(crate) status: StatusCode,
    headers: HeaderMap,
    pub(crate) stream: S,
}

/// How a streamed reply starts.
#[derive(Clone, Copy, PartialEq)]
enum Start {
    /// with the runner's reply: its model is in memory
    Ready,
    /// with the model's load
    Loading,
    /// with ComfyUI's work on the GPU, then the load, if there is one
    Waiting,
}

impl Call {
    /// The request in the names its model's runner reads, admitted: until the call is dropped,
    /// a removal can't take its model away. Refused while one is doing so.
    async fn new(app: &Arc<App>, ask: Ask) -> Result<Self, ModelError> {
        let Ask {
            mut request,
            path,
            headers,
            auth,
            own,
        } = ask;
        let prompt = Prompt::of(&request, own.split.as_ref());
        let round = own.split.is_some();
        let model = request.get("model").cloned().unwrap_or(Value::Null);
        let runner = app.runner_for(model.as_str()).await;
        // Nektar's level, by its name; another API's `reasoning` object goes on as it is
        let reasoning = match request.get("reasoning") {
            Some(Value::String(name)) => Effort::named(name),
            _ => None,
        };
        if reasoning.is_some() {
            request.remove("reasoning");
        }
        let room = request
            .remove("reasoning_room")
            .and_then(|room| serde_json::from_value(room).ok());
        let forbid_calls = request.remove("forbid_calls") == Some(Value::Bool(true));
        if let Some(model) = model.as_str() {
            app.sampling.of(model).fill(&mut request, runner);
        }
        let mut request = translate(request, runner);
        if runner == Runner::Remote
            && let (Some(remote), Some(model)) = (app.runners.remote(), model.as_str())
        {
            remote.without_refused(model, &mut request);
        }
        let admission = app.removal.admit(model.as_str())?;
        // a llama.cpp model counts what pictures take by counting the request again without them
        let without_pictures = (runner == Runner::Llama && prompt.pictures() > 0)
            .then(|| prompt_parts::without_pictures(&request));
        let body = Bytes::from(serde_json::to_vec(&request).expect("a JSON object serializes"));
        let span = model_call_span(model.as_str(), runner);
        Ok(Call {
            app: app.clone(),
            model,
            runner,
            admission,
            started: Instant::now(),
            path,
            headers,
            body,
            auth,
            aside: own.aside,
            round,
            prompt,
            without_pictures,
            reasoning,
            room,
            forbid_calls,
            span,
        })
    }

    /// How its reply would start now, streamed.
    async fn start(&self) -> Start {
        if self.app.comfy_has_gpu(self.runner).await {
            Start::Waiting
        } else if self
            .app
            .runners
            .will_load(self.runner, self.model.as_str())
            .await
        {
            Start::Loading
        } else {
            Start::Ready
        }
    }

    /// The runner's answer, once its model is ready.
    async fn answer(
        self,
    ) -> Result<Forwarded<impl Stream<Item = io::Result<Bytes>> + Send + 'static>, String> {
        let prepared = self
            .app
            .prepare(self.runner, self.model.as_str())
            .instrument(self.span.clone());
        let (load_s, share) = prepared.await?;
        self.forward(load_s, share).await
    }

    /// Sends the request on, its model ready (`load_s`: the load nektar waited for), with its
    /// share of the GPU to hold while it streams.
    async fn forward(
        self,
        load_s: f64,
        share: Option<GpuShare>,
    ) -> Result<Forwarded<impl Stream<Item = io::Result<Bytes>> + Send + 'static>, String> {
        let mut turn = Turn::begin(
            self.app.clone(),
            self.model.clone(),
            self.runner,
            Held {
                _admission: self.admission,
                _gpu: share,
            },
            self.started,
            load_s,
            self.aside,
        );
        turn.span = self.span.clone();
        turn.prompt = Some((self.prompt, self.auth.clone(), self.without_pictures));
        let upstream = self.app.upstream_for(self.runner);
        let mut body = self.body;
        if let (Some(asked), Some(model)) = (self.reasoning, self.model.as_str()) {
            let asked = Asked {
                level: asked,
                room: self.room,
            };
            body = with_reasoning(&self.app, self.runner, model, asked, &body).await;
        }
        if self.runner == Runner::Llama && self.forbid_calls {
            body = without_calls(&upstream, &self.model, &body).await;
        }
        if self.runner == Runner::Llama {
            turn.sent = Some((self.path.clone(), body.clone()));
            turn.round = self.round;
        }
        let mut refused = 0;
        loop {
            let sent = upstream
                .send(
                    Method::POST,
                    &self.path,
                    &self.headers,
                    body.clone(),
                    self.auth.clone(),
                )
                .instrument(self.span.clone())
                .await;
            let reply = match sent {
                Ok(reply) => reply,
                Err(error) => {
                    turn.end(Outcome::Failed);
                    return Err(upstream.unreachable_message(error));
                }
            };
            let status = reply.status();
            let headers = reply.headers().clone();
            let may_retry = self.runner == Runner::Remote
                && status == StatusCode::BAD_REQUEST
                && refused < MAX_REFUSED;
            if !may_retry {
                let end = match status {
                    StatusCode::OK if is_event_stream(&headers) => End::OnceSaidDone,
                    StatusCode::OK => End::Completed,
                    _ => End::Failed,
                };
                let stream = record_turn(reply.bytes_stream().boxed(), turn, end);
                return Ok(Forwarded {
                    status,
                    headers,
                    stream,
                });
            }
            // the API's answer, read to see whether it refused a field
            let answer = reply.bytes().await.unwrap_or_default();
            if let Some(retry) = without_refused_field(&self.app, &self.model, &body, &answer) {
                body = retry;
                refused += 1;
                continue;
            }
            let stream = stream::once(ready(Ok(answer))).boxed();
            return Ok(Forwarded {
                status,
                headers,
                stream: record_turn(stream, turn, End::Failed),
            });
        }
    }
}

/// What opens a tool call in the replies of models that have a token of its own for it.
const CALL_MARKS: [&str; 2] = ["<tool_call>", "<|tool_call>"];
/// How long llama-server may take to say which token a mark is.
const TOKENIZE_TIMEOUT: Duration = Duration::from_secs(10);

/// The request `body` with the token that opens a tool call forbidden: `tool_choice` "none" only
/// keeps llama.cpp from reading a call, not the model from writing one. The prompt stays as it is,
/// tools and all, for the runner's cache. Asked once `model` is loaded, whose tokenizer knows the
/// token; without an answer the request goes as it was.
async fn without_calls(upstream: &Upstream, model: &Value, body: &Bytes) -> Bytes {
    let mut forbidden = Vec::new();
    for mark in CALL_MARKS {
        let asked =
            json!({"model": model, "content": mark, "add_special": false, "parse_special": true});
        let told = upstream
            .post_json("/tokenize", &asked, TOKENIZE_TIMEOUT, None)
            .await;
        // more than one: plain text to this model, whose pieces other words need
        if let Ok((StatusCode::OK, told)) = told
            && let Some([token]) = told["tokens"].as_array().map(Vec::as_slice)
        {
            forbidden.push(json!([token, false]));
        }
    }
    match serde_json::from_slice::<Map<String, Value>>(body) {
        Ok(mut request) if !forbidden.is_empty() => {
            request.insert("logit_bias".into(), json!(forbidden));
            Bytes::from(serde_json::to_vec(&request).expect("a JSON object serializes"))
        }
        _ => body.clone(),
    }
}

/// What a request asks of its model's reasoning, in Nektar's own fields.
#[derive(Clone, Copy)]
struct Asked {
    level: Effort,
    room: Option<reasoning::Room>,
}

/// The request `body` with the level `asked` for in the names its runner reads, clamped to what
/// its model can do: asked once the model is ready, as llama.cpp says a model's levels only once
/// it has loaded it.
async fn with_reasoning(
    app: &App,
    runner: Runner,
    model: &str,
    asked: Asked,
    body: &Bytes,
) -> Bytes {
    let Ok(mut request) = serde_json::from_slice::<Map<String, Value>>(body) else {
        return body.clone();
    };
    let caps = reasoning::caps_of(app, runner, model, true).await;
    let used = reasoning::used(asked.level, &caps, runner);
    reasoning::apply(used, &caps, runner, &mut request);
    if runner == Runner::Llama
        && let Some(room) = asked.room
    {
        let thinking = reasoning::thinking(used, &caps, room);
        reasoning::apply_room(thinking, room, &mut request);
    }
    if runner == Runner::Remote
        && let Some(remote) = app.runners.remote()
    {
        remote.without_refused(model, &mut request);
    }
    Bytes::from(serde_json::to_vec(&request).expect("a JSON object serializes"))
}

/// The request again without the field the remote API's error `answer` says its model refused;
/// none when it refused none it can do without.
fn without_refused_field(app: &App, model: &Value, body: &Bytes, answer: &Bytes) -> Option<Bytes> {
    let remote = app.runners.remote()?;
    let model = model.as_str()?;
    let answer: Value = serde_json::from_slice(answer).ok()?;
    let mut request: Map<String, Value> = serde_json::from_slice(body).ok()?;
    let field = remote.refusal(model, &request, &answer)?;
    tracing::warn!(
        "{} refused {field} for {model}; asking without it",
        remote.name()
    );
    request.remove(&field);
    Some(Bytes::from(
        serde_json::to_vec(&request).expect("a JSON object serializes"),
    ))
}

/// A streamed reply from its `start`: word of ComfyUI's work and of the model's load, when the
/// reply waits for them, then the runner's reply. A reply that starts ready says nothing of a
/// load.
fn events(call: Call, start: Start) -> ChatStream {
    let model = call.model.clone();
    let runner = call.runner;
    let span = call.span.clone();
    let first = match start {
        Start::Ready => None,
        Start::Loading => Some(Load::Loading),
        Start::Waiting => Some(Load::Waiting),
    };
    let rest = stream::once(
        async move {
            let app = call.app.clone();
            let share = app.share_gpu(runner, model.as_str()).await;
            // once ComfyUI is done, the load, if there is one
            let loads =
                start == Start::Waiting && app.runners.will_load(runner, model.as_str()).await;
            let reply = stream::once(async move {
                match app.runners.prepare(&app, runner, model.as_str()).await {
                    Ok(load_s) => {
                        reply_after_load(call, start != Start::Ready, load_s, share).await
                    }
                    Err(why) => failed(why),
                }
            })
            .flatten();
            stream::iter(loads.then_some(Ok(ChatEvent::Load(Load::Loading)))).chain(reply)
        }
        .instrument(span),
    )
    .flatten();
    stream::iter(first.map(|load| Ok(ChatEvent::Load(load))))
        .chain(rest)
        .boxed()
}

/// The rest of a streamed reply, its model ready: word of that, when the reply started before
/// it was (`told`), then the runner's reply.
async fn reply_after_load(
    call: Call,
    told: bool,
    load_s: f64,
    share: Option<GpuShare>,
) -> ChatStream {
    let runner = call.runner;
    let loaded = told.then_some(Ok(ChatEvent::Load(Load::Loaded { load_s })));
    match call.forward(load_s, share).await {
        Ok(reply) if reply.status == StatusCode::OK => {
            let pieces = reply
                .stream
                .map(|piece| piece.map(ChatEvent::Piece).map_err(Broken::Cut));
            stream::iter(loaded).chain(pieces).boxed()
        }
        Ok(reply) => {
            let status = reply.status;
            let after = retry_after(&reply.headers, SystemTime::now());
            let pieces: Vec<Bytes> = reply.stream.filter_map(|p| ready(p.ok())).collect().await;
            let answer: Option<Value> = serde_json::from_slice(&pieces.concat()).ok();
            let message = answer.as_ref().and_then(|answer| match &answer["error"] {
                Value::String(message) => Some(message.clone()),
                error => error["message"].as_str().map(str::to_owned),
            });
            let why =
                message.unwrap_or_else(|| format!("{} answered HTTP {status}", runner.server()));
            if may_pass(status.as_u16(), runner == Runner::Remote) {
                broken(Broken::Unavailable { why, after })
            } else {
                failed(why)
            }
        }
        // it couldn't be reached
        Err(why) => broken(Broken::Unavailable { why, after: None }),
    }
}

/// Whether an error with this HTTP `status` may be gone in a moment: the runner has too much to
/// do, or what is behind it doesn't answer. A 500 may be only from a `remote` API: llama-server
/// answers a request that will never work with one too.
pub(crate) fn may_pass(status: u16, remote: bool) -> bool {
    matches!(status, 429 | 502 | 503 | 504 | 529) || (status == 500 && remote)
}

/// The wait an answer's `Retry-After` asks for: a number of seconds, or until a time.
fn retry_after(headers: &HeaderMap, now: SystemTime) -> Option<Duration> {
    let asked = headers.get(header::RETRY_AFTER)?.to_str().ok()?.trim();
    if let Ok(seconds) = asked.parse() {
        return Some(Duration::from_secs(seconds));
    }
    let until = httpdate::parse_http_date(asked).ok()?;
    Some(until.duration_since(now).unwrap_or_default())
}

/// A streamed reply spoken as it's written: before its first piece, after any word of a load,
/// where its audio is (or why there is none), and its text read into its session as it passes.
fn spoken(events: ChatStream, opened: Result<(String, speech::Feed), String>) -> ChatStream {
    let (told, feed) = match opened {
        Ok((id, feed)) => (
            json!({
                "object": SPEECH_EVENT, "id": id, "format": "pcm",
                "sample_rate": speech::SAMPLE_RATE,
            }),
            Some(feed),
        ),
        Err(why) => (
            json!({"object": SPEECH_EVENT, "error": {"message": why}}),
            None,
        ),
    };
    stream::unfold(
        (events, Some(told), feed),
        |(mut events, mut told, mut feed)| async move {
            match events.next().await {
                Some(Ok(ChatEvent::Piece(piece))) => {
                    if let Some(feed) = feed.as_mut() {
                        feed.read(&piece);
                    }
                    // the speech object goes before the first piece, whole: nothing's split yet
                    let out: Vec<Result<ChatEvent, Broken>> = told
                        .take()
                        .map(|told| Ok(ChatEvent::Piece(sse(&told))))
                        .into_iter()
                        .chain([Ok(ChatEvent::Piece(piece))])
                        .collect();
                    Some((stream::iter(out), (events, told, feed)))
                }
                Some(other) => {
                    if other.is_err() {
                        // a failed reply ends its speech, as dropped
                        feed = None;
                    }
                    Some((stream::iter(vec![other]), (events, told, feed)))
                }
                None => {
                    if let Some(feed) = feed.take() {
                        feed.end();
                    }
                    None
                }
            }
        },
    )
    .flatten()
    .boxed()
}

/// A reply that fails, and says why.
fn failed(why: String) -> ChatStream {
    broken(Broken::Failed(why))
}

fn broken(why: Broken) -> ChatStream {
    stream::once(ready(Err(why))).boxed()
}

/// A streamed reply for an HTTP caller: the runner's events as they are, with nektar's own for
/// the load and for a failure.
fn event_stream(events: ChatStream, model: Value) -> Response {
    let body = events.map(move |event| match event {
        Ok(ChatEvent::Piece(piece)) => Ok(piece),
        Ok(ChatEvent::Load(load)) => Ok(sse(&load_event(load, &model))),
        Err(Broken::Failed(why) | Broken::Unavailable { why, .. }) => Ok(sse(
            &json!({"error": {"message": why, "type": "nektar_error"}}),
        )),
        Err(Broken::Cut(error)) => Err(error),
    });
    let mut response = Response::new(Body::from_stream(body));
    let headers = response.headers_mut();
    headers.insert(
        header::CONTENT_TYPE,
        HeaderValue::from_static("text/event-stream"),
    );
    headers.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    response
}

fn load_event(load: Load, model: &Value) -> Value {
    match load {
        Load::Waiting => json!({
            "object": LOAD_EVENT, "model": model, "state": "waiting", "for": "ComfyUI",
        }),
        Load::Loading => json!({"object": LOAD_EVENT, "model": model, "state": "loading"}),
        Load::Loaded { load_s } => json!({
            "object": LOAD_EVENT, "model": model, "state": "loaded", "load_s": load_s,
        }),
    }
}

/// A model call's span, under the one it's made in: an app's request, or a turn's round. It holds
/// the model's load, if there is one, and ends with the reply.
fn model_call_span(model: Option<&str>, runner: Runner) -> tracing::Span {
    let model = model.unwrap_or_default();
    tracing::info_span!(
        "model call",
        otel.name = format!("chat {model}").as_str(),
        otel.kind = "client",
        gen_ai.operation.name = "chat",
        gen_ai.request.model = model,
        nektar.runner = runner.id(),
        nektar.load_s = tracing::field::Empty,
        nektar.first_token_s = tracing::field::Empty,
        gen_ai.usage.input_tokens = tracing::field::Empty,
        gen_ai.usage.output_tokens = tracing::field::Empty,
        nektar.outcome = tracing::field::Empty,
    )
}

fn sse(data: &Value) -> Bytes {
    Bytes::from(format!("data: {data}\n\n"))
}

/// What a reply holds while it's in flight: its admission, so a removal can't take its model
/// away, and a reply from llama.cpp its share of the GPU.
struct Held {
    _admission: Admission,
    _gpu: Option<GpuShare>,
}

/// One chat request in flight. Dropped before it ends, it ends as cancelled: the page went away.
struct Turn {
    app: Arc<App>,
    _held: Held,
    model: Value,
    runner: Runner,
    /// when the request came in, the model's load included
    started: Instant,
    /// the load nektar waited for, in seconds
    load_s: f64,
    usage: UsageSniffer,
    ended: bool,
    /// counted, but not recorded
    aside: bool,
    /// what its prompt is made of, the credential to count it with, and with pictures, the
    /// request without them (see [`prompt_parts::without_pictures`])
    prompt: Option<(Prompt, Option<String>, Option<Value>)>,
    /// a llama.cpp request as it went, by its path: once answered, noted for a hand-over to
    /// keep its prompt cache (see [`crate::runner::Runners::note_request`])
    sent: Option<(String, Bytes)>,
    /// that request is a round of a conversation's turn, whose next one begins as it does
    round: bool,
    /// the model call's span, which ends with the reply
    span: tracing::Span,
}

impl Turn {
    fn begin(
        app: Arc<App>,
        model: Value,
        runner: Runner,
        held: Held,
        started: Instant,
        load_s: f64,
        aside: bool,
    ) -> Self {
        app.activity.begin(model.as_str(), runner);
        Self {
            app,
            _held: held,
            model,
            runner,
            started,
            load_s,
            usage: UsageSniffer::default(),
            ended: false,
            aside,
            prompt: None,
            sent: None,
            round: false,
            span: tracing::Span::none(),
        }
    }

    fn end(mut self, outcome: Outcome) {
        self.record(outcome);
    }

    fn record(&mut self, outcome: Outcome) {
        if std::mem::replace(&mut self.ended, true) {
            return;
        }
        let measured = self.usage.finish();
        if outcome == Outcome::Completed {
            self.note_sent(&measured);
        }
        self.trace(&measured, outcome);
        let facts = TurnFacts {
            model: &self.model,
            runner: self.runner,
            wall_s: self.started.elapsed().as_secs_f64(),
            load_s: self.load_s,
            first_token_s: measured
                .first_token
                .map(|at| at.duration_since(self.started).as_secs_f64()),
        };
        let mut record = turn_record(&measured, &facts).filter(|_| !self.aside);
        let prompt = self.prompt.take();
        if let (Some(record), Some((prompt, ..))) = (record.as_mut(), &prompt) {
            record["parts"] = prompt.guess();
        }
        // A llama.cpp model's tokenizer can count the parts exactly: when the Monitor asks for
        // the turn, which has the guess until then.
        let uncounted = match (record.as_mut(), prompt, self.model.as_str()) {
            (Some(record), Some((prompt, auth, without_pictures)), Some(model))
                if self.runner == Runner::Llama =>
            {
                let id = NEXT_TURN.fetch_add(1, Ordering::Relaxed);
                record["id"] = json!(id);
                Some(Uncounted {
                    id,
                    model: model.to_owned(),
                    auth,
                    prompt,
                    without_pictures,
                })
            }
            _ => None,
        };
        self.app.activity.end(outcome, record, uncounted);
    }
}

impl Turn {
    /// Tells telemetry what the call took and how it ended: its span, and the tokens in and out.
    fn trace(&self, measured: &Measured, outcome: Outcome) {
        let tokens = |key: &str| measured.usage.as_ref().and_then(|u| u.get(key)?.as_u64());
        let (input, output) = (tokens("prompt_tokens"), tokens("completion_tokens"));
        let span = &self.span;
        if let Some(input) = input {
            span.record("gen_ai.usage.input_tokens", input);
        }
        if let Some(output) = output {
            span.record("gen_ai.usage.output_tokens", output);
        }
        if let Some(first) = measured.first_token {
            let first = first.saturating_duration_since(self.started).as_secs_f64();
            span.record("nektar.first_token_s", first);
        }
        span.record("nektar.load_s", self.load_s);
        let outcome = match outcome {
            Outcome::Completed => "done",
            Outcome::Failed => "failed",
            Outcome::Cancelled => "stopped",
        };
        span.record("nektar.outcome", outcome);
        if outcome == "failed" {
            crate::telemetry::fail(span, "the model call failed");
        }
        if let Some(model) = self.model.as_str() {
            metrics::tokens(model, self.runner.id(), input, output);
        }
    }

    /// Notes the request as it went to llama-server, with its prompt's length.
    fn note_sent(&mut self, measured: &Measured) {
        let (Some((path, body)), Some(model)) = (self.sent.take(), self.model.as_str()) else {
            return;
        };
        let count = |map: &Option<Map<String, Value>>, key: &str| {
            map.as_ref().and_then(|m| m.get(key)?.as_u64())
        };
        let prompt_tokens = count(&measured.usage, "prompt_tokens").or_else(|| {
            Some(count(&measured.timings, "cache_n")? + count(&measured.timings, "prompt_n")?)
        });
        let (Some(prompt_tokens), Ok(body)) = (prompt_tokens, serde_json::from_slice(&body)) else {
            return;
        };
        let answered = Answered {
            prompt_tokens,
            reply_tokens: count(&measured.usage, "completion_tokens")
                .or_else(|| count(&measured.timings, "predicted_n")),
            round: self.round,
        };
        let keep = self.app.llama_serve.settings().keep_cache_from as usize;
        self.app
            .runners
            .note_request(model, answered, &path, body, keep);
    }
}

impl Drop for Turn {
    fn drop(&mut self) {
        self.record(Outcome::Cancelled);
    }
}

/// What the end of a runner's reply makes of its turn.
#[derive(Clone, Copy)]
enum End {
    Completed,
    /// completed when the stream said that the reply is done; otherwise it broke off, as when
    /// llama.cpp's server stops while it answers, and the turn failed
    OnceSaidDone,
    /// the reply is an error
    Failed,
}

fn is_event_stream(headers: &HeaderMap) -> bool {
    headers
        .get(header::CONTENT_TYPE)
        .and_then(|value| value.to_str().ok())
        .is_some_and(|value| value.starts_with("text/event-stream"))
}

/// The runner's reply, passed on piece by piece and read for usage on the way. `end`: what its
/// turn is recorded as when it ends.
fn record_turn(
    reply: impl Stream<Item = reqwest::Result<Bytes>> + Send + 'static,
    turn: Turn,
    end: End,
) -> impl Stream<Item = io::Result<Bytes>> + Send + 'static {
    let reply = Box::pin(reply);
    futures_util::stream::unfold(Some((reply, turn)), move |state| async move {
        let (mut reply, mut turn) = state?;
        match reply.next().await {
            Some(Ok(piece)) => {
                turn.usage.feed(&piece);
                Some((Ok(piece), Some((reply, turn))))
            }
            Some(Err(error)) => {
                turn.end(Outcome::Failed);
                Some((Err(io::Error::other(error)), None))
            }
            None => {
                let completed = match end {
                    End::Completed => true,
                    End::OnceSaidDone => turn.usage.said_done(),
                    End::Failed => false,
                };
                turn.end(if completed {
                    Outcome::Completed
                } else {
                    Outcome::Failed
                });
                None
            }
        }
    })
}

#[cfg(test)]
mod tests {
    use std::time::{Duration, SystemTime};

    use axum::http::{HeaderMap, HeaderValue, header};

    use super::{may_pass, retry_after};

    #[test]
    fn an_answer_that_says_busy_or_gone_may_be_another_in_a_moment() {
        for status in [429, 502, 503, 504, 529] {
            assert!(may_pass(status, false), "{status}");
            assert!(may_pass(status, true), "{status}");
        }
        for status in [200, 400, 401, 402, 403, 404, 413, 422, 501] {
            assert!(!may_pass(status, true), "{status}");
        }
        // llama-server's 500 is also for a request that will never work
        assert!(may_pass(500, true));
        assert!(!may_pass(500, false));
    }

    #[test]
    fn the_wait_an_answer_asks_for_is_in_seconds_or_until_a_time() {
        let now = SystemTime::UNIX_EPOCH + Duration::from_secs(1_700_000_000);
        let asked = |value: &str| {
            let value = HeaderValue::from_str(value).unwrap();
            let headers = HeaderMap::from_iter([(header::RETRY_AFTER, value)]);
            retry_after(&headers, now)
        };
        assert_eq!(asked("20"), Some(Duration::from_secs(20)));
        let later = httpdate::fmt_http_date(now + Duration::from_secs(90));
        assert_eq!(asked(&later), Some(Duration::from_secs(90)));
        // a time that has passed is now
        let before = httpdate::fmt_http_date(now - Duration::from_secs(90));
        assert_eq!(asked(&before), Some(Duration::ZERO));
        assert_eq!(asked("soon"), None);
        assert_eq!(retry_after(&HeaderMap::new(), now), None);
    }
}
