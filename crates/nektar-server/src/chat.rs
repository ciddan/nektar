//! `/v1/chat/completions`: the page's request in the names its model's runner reads, the reply
//! streamed back piece by piece, and the turn recorded for `/profile` from the usage (and, from
//! llama.cpp, the timings) the reply ends with.
//!
//! A llama.cpp model the router hasn't loaded takes seconds to load. For a streamed request the
//! reply starts at once with an event saying so, `{"object": "nektar.load", "state": "loading"}`,
//! and another once the model is in memory (`"loaded"`, with `load_s`), so the page can tell the
//! load from the prompt reading. A failure after that can't be an HTTP error any more: it's an
//! event with an `error` in it, as OpenAI's API sends one mid-stream.
//!
//! A llama.cpp model shares the GPU with ComfyUI (see [`crate::gpu`]). While ComfyUI has work,
//! a streamed reply starts with `{"object": "nektar.load", "state": "waiting", "for": "ComfyUI"}`,
//! and goes on once it's done.
//!
//! A request with `X-Nektar-Aside: 1` is one the page makes on the side, such as a conversation's
//! title: it is counted, but not recorded as a turn, so the Monitor's turns stay the chat's.
//!
//! A model's sampling settings fill in the fields the request leaves out (see
//! [`crate::sampling`]). A model of the remote API that refuses a field it can do without, such
//! as `temperature`, is asked again without it (see [`crate::remote`]).
//!
//! Stopping a reply needs nothing special: when the page goes away, the server drops the reply
//! it was sending, which drops the runner's reply, which closes its connection, and it stops.

use std::io;
use std::net::{Ipv4Addr, SocketAddr};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Instant;

use axum::body::{Body, to_bytes};
use axum::extract::{ConnectInfo, Request, State};
use axum::http::{HeaderMap, HeaderValue, Method, StatusCode, Uri, header};
use axum::response::Response;
use bytes::Bytes;
use futures_util::future::ready;
use futures_util::stream::{self, BoxStream};
use futures_util::{Stream, StreamExt};
use serde_json::{Map, Value, json};

use crate::flm::{Outcome, TurnFacts, UsageSniffer, translate, turn_record};
use crate::gpu::GpuShare;
use crate::guards::{SESSION_COOKIE, session_auth};
use crate::prompt_parts::{self, Prompt, SYSTEM_SPLIT, Uncounted};
use crate::removal::Admission;
use crate::runner::Runner;
use crate::upstream::relay;
use crate::{App, json};

/// The headers of a request nektar makes to itself as the page would, from this machine: its
/// header, its address, and its session cookie, which gives FLM's key.
pub fn page_headers(app: &App) -> HeaderMap {
    let mut headers = HeaderMap::new();
    let host = HeaderValue::from_str(&format!("127.0.0.1:{}", app.port)).expect("an address");
    headers.insert(header::HOST, host);
    headers.insert("x-nektar-ui", HeaderValue::from_static("1"));
    let cookie = format!("{SESSION_COOKIE}={}", app.session_token);
    headers.insert(
        header::COOKIE,
        HeaderValue::from_str(&cookie).expect("a hex token"),
    );
    headers
}

/// Where a request nektar makes to itself comes from.
pub fn own_address(app: &App) -> SocketAddr {
    SocketAddr::from((Ipv4Addr::LOCALHOST, app.port))
}

/// A chat request nektar makes itself, as the page makes one: a turn's. It takes the same way as
/// the page's, so it waits for ComfyUI and the model's load, reads pictures from the store, and
/// is recorded for the Monitor. `aside`: counted, but not recorded as a turn.
pub async fn ask(app: Arc<App>, body: &Value, aside: bool) -> Response {
    let mut request = Request::new(Body::from(
        serde_json::to_vec(body).expect("a JSON value serializes"),
    ));
    *request.method_mut() = Method::POST;
    *request.uri_mut() = Uri::from_static("/v1/chat/completions");
    let mut headers = page_headers(&app);
    headers.insert(
        header::CONTENT_TYPE,
        HeaderValue::from_static("application/json"),
    );
    if aside {
        headers.insert("x-nektar-aside", HeaderValue::from_static("1"));
    }
    *request.headers_mut() = headers;
    let peer = own_address(&app);
    chat(State(app), ConnectInfo(peer), request).await
}

/// A chat request with pictures and documents in it.
const MAX_CHAT_BODY: usize = 64 << 20;

/// The id of the next turn whose parts a tokenizer counts.
static NEXT_TURN: AtomicU64 = AtomicU64::new(1);

/// The `object` of the events that tell the page about a model's load.
const LOAD_EVENT: &str = "nektar.load";
/// How many fields a request to the remote API may go without: a model's sampling settings may
/// be several an API doesn't take.
const MAX_REFUSED: usize = 6;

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
    let Ok(Value::Object(request)) = serde_json::from_slice(&raw) else {
        return json::error(StatusCode::BAD_REQUEST, "the body is not a JSON object");
    };
    // the page names its pictures by their address in the store
    let request = match crate::store_images::expand(
        &app,
        &parts.headers,
        peer,
        request,
        MAX_CHAT_BODY - raw.len(),
    )
    .await
    {
        Ok(request) => request,
        Err(response) => return *response,
    };
    let mut request = request;
    let split = request.remove(SYSTEM_SPLIT);
    let prompt = Prompt::of(&request, split.as_ref());
    let model = request.get("model").cloned().unwrap_or(Value::Null);
    let runner = app.runner_for(model.as_str()).await;
    let streamed = request.get("stream") == Some(&Value::Bool(true));
    if let Some(model) = model.as_str() {
        app.sampling.of(model).fill(&mut request, runner);
    }
    let mut request = translate(request, runner);
    if runner == Runner::Remote
        && let (Some(remote), Some(model)) = (app.runners.remote(), model.as_str())
    {
        remote.without_refused(model, &mut request);
    }
    let admission = match app.removal.admit(model.as_str()) {
        Ok(admission) => admission,
        Err(refusal) => return refusal,
    };
    // a llama.cpp model counts what pictures take by counting the request again without them
    let without_pictures = (runner == Runner::Llama && prompt.pictures() > 0)
        .then(|| prompt_parts::without_pictures(&request));
    let body = Bytes::from(serde_json::to_vec(&request).expect("a JSON object serializes"));
    let started = Instant::now();
    let auth = session_auth(&app, &parts.headers, peer);
    let aside = parts
        .headers
        .get("x-nektar-aside")
        .is_some_and(|value| value == "1");
    let path = parts
        .uri
        .path_and_query()
        .map_or("/v1/chat/completions", |p| p.as_str())
        .to_owned();
    let call = Call {
        app: app.clone(),
        model,
        runner,
        admission,
        started,
        path,
        headers: parts.headers,
        body,
        auth,
        aside,
        prompt,
        without_pictures,
    };
    if streamed {
        let waits = app.comfy_has_gpu(runner).await;
        if waits || app.runners.will_load(runner, call.model.as_str()).await {
            return loading_reply(call, waits);
        }
    }
    let (load_s, share) = match app.prepare(runner, call.model.as_str()).await {
        Ok(prepared) => prepared,
        Err(why) => return json::error(StatusCode::BAD_GATEWAY, why),
    };
    match call.forward(load_s, share).await {
        Ok(reply) => relay(
            reply.status,
            &reply.headers,
            Body::from_stream(reply.stream),
        ),
        Err(why) => json::error(StatusCode::BAD_GATEWAY, why),
    }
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
    /// what its prompt is made of, for the Monitor (see [`crate::prompt_parts`])
    prompt: Prompt,
    /// a llama.cpp request with pictures, as it goes, without them
    without_pictures: Option<Value>,
}

/// The runner's answer, read for usage as it streams.
struct Forwarded<S> {
    status: StatusCode,
    headers: HeaderMap,
    stream: S,
}

impl Call {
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
        turn.prompt = Some((self.prompt, self.auth.clone(), self.without_pictures));
        let upstream = self.app.upstream_for(self.runner);
        let mut body = self.body;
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
                let stream =
                    record_turn(reply.bytes_stream().boxed(), turn, status == StatusCode::OK);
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
                stream: record_turn(stream, turn, false),
            });
        }
    }
}

/// The request again without the field the remote API's error `answer` says its model refused;
/// none when it refused none it can do without.
fn without_refused_field(app: &App, model: &Value, body: &Bytes, answer: &Bytes) -> Option<Bytes> {
    let remote = app.runners.remote()?;
    let model = model.as_str()?;
    let answer: Value = serde_json::from_slice(answer).ok()?;
    let mut request: Map<String, Value> = serde_json::from_slice(body).ok()?;
    let field = remote.refusal(model, &request, &answer)?;
    eprintln!(
        "nektar: {} refused {field} for {model}; asking without it",
        remote.name()
    );
    request.remove(&field);
    Some(Bytes::from(
        serde_json::to_vec(&request).expect("a JSON object serializes"),
    ))
}

type Events = BoxStream<'static, io::Result<Bytes>>;

/// A streamed reply that starts before the model's load, or before ComfyUI is done with the GPU
/// (`waits`): their events, then the runner's reply, or an error event.
fn loading_reply(call: Call, waits: bool) -> Response {
    let model = call.model.clone();
    let runner = call.runner;
    let loading = event(&json!({"object": LOAD_EVENT, "model": model, "state": "loading"}));
    let first = if waits {
        event(&json!({
            "object": LOAD_EVENT, "model": model, "state": "waiting", "for": "ComfyUI",
        }))
    } else {
        loading.clone()
    };
    let rest = stream::once(async move {
        let app = call.app.clone();
        let share = app.share_gpu(runner, model.as_str()).await;
        // once ComfyUI is done, the load, if there is one
        let loads = waits && app.runners.will_load(runner, model.as_str()).await;
        let reply = stream::once(async move {
            let load_s = match app.runners.prepare(&app, runner, model.as_str()).await {
                Ok(load_s) => load_s,
                Err(why) => return error_event(&why),
            };
            reply_after_load(call, load_s, share).await
        })
        .flatten();
        stream::iter(loads.then_some(Ok(loading))).chain(reply)
    })
    .flatten();
    let mut response = Response::new(Body::from_stream(
        stream::once(ready(Ok(first))).chain(rest),
    ));
    let headers = response.headers_mut();
    headers.insert(
        header::CONTENT_TYPE,
        HeaderValue::from_static("text/event-stream"),
    );
    headers.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    response
}

/// The rest of a [`loading_reply`], its model ready: the event saying so, then the runner's
/// reply, or an error event.
async fn reply_after_load(call: Call, load_s: f64, share: Option<GpuShare>) -> Events {
    let runner = call.runner;
    let loaded = event(&json!({
        "object": LOAD_EVENT, "model": call.model, "state": "loaded", "load_s": load_s,
    }));
    match call.forward(load_s, share).await {
        Ok(reply) if reply.status == StatusCode::OK => {
            stream::once(ready(Ok(loaded))).chain(reply.stream).boxed()
        }
        Ok(reply) => {
            let status = reply.status;
            let pieces: Vec<Bytes> = reply.stream.filter_map(|p| ready(p.ok())).collect().await;
            let answer: Option<Value> = serde_json::from_slice(&pieces.concat()).ok();
            let message = answer
                .as_ref()
                .and_then(|a| a.pointer("/error/message")?.as_str())
                .map_or_else(
                    || format!("{} answered HTTP {status}", runner.server()),
                    str::to_owned,
                );
            error_event(&message)
        }
        Err(why) => error_event(&why),
    }
}

fn event(data: &Value) -> Bytes {
    Bytes::from(format!("data: {data}\n\n"))
}

fn error_event(message: &str) -> Events {
    let error = json!({"error": {"message": message, "type": "nektar_error"}});
    stream::once(ready(Ok(event(&error)))).boxed()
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

impl Drop for Turn {
    fn drop(&mut self) {
        self.record(Outcome::Cancelled);
    }
}

/// The runner's reply, passed on piece by piece and read for usage on the way. `completed`: it
/// answered 200, so the turn completes when its reply ends.
fn record_turn(
    reply: impl Stream<Item = reqwest::Result<Bytes>> + Send + 'static,
    turn: Turn,
    completed: bool,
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
