//! Turns run by the server: the page asks for a reply and watches it being written, and the
//! reply goes on, and is saved, whether or not a page watches.
//!
//! - `POST /turns` starts one, with the question and the ids the page made for it and its reply,
//!   and the settings it is written with. The question is saved first, then the reply, empty,
//!   which is saved again as it grows (see [`run`]).
//! - `GET /turns/{turn}/events`: what happens to the reply, as numbered server-sent events. With
//!   `Last-Event-ID` (or `?after=`) they start after that one, so a page that lost the stream,
//!   or one opened later, catches up and follows on.
//! - `POST /turns/{turn}/stop` ends it.
//! - `GET /turns?conversation=`: the turn being written in a conversation, if one is.
//!
//! One turn runs at a time, as the page has always had it; another is refused with 409 and the
//! turn that runs. A turn's events stay until its conversation's next turn starts, or for ten
//! minutes after it ends; after that the saved reply has it all.
//!
//! Pictures ComfyUI makes in the background are followed the same way, under `/jobs` (see
//! [`jobs`]); when one is done, the server starts a turn of its own, Nektar's look at it.

pub(crate) mod context;
pub mod jobs;
pub mod request;
mod run;

use std::convert::Infallible;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use axum::Router;
use axum::body::Body;
use axum::extract::{Path, Query, Request, State};
use axum::http::{HeaderMap, HeaderValue, StatusCode, header};
use axum::middleware;
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use bytes::Bytes;
use futures_util::stream;
use serde::Deserialize;
use serde_json::{Map, Value, json};
use tokio::sync::watch;

use crate::App;
use crate::json::reply;
use crate::store::{Conversation, Error, Message, now_ms};
use crate::store_routes::{check_page, failure};

/// How long a finished turn's events are kept for a page to catch up with.
const KEPT_FOR: Duration = Duration::from_secs(10 * 60);
/// How often a quiet stream of events says it's still there, so proxies keep it open.
const KEEP_ALIVE: Duration = Duration::from_secs(15);
const MAX_START: usize = 64 << 20;

/// What a turn does.
#[derive(Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    /// a new question's reply, or an edited question's (a new question beside the old one); a
    /// conversation's first is then named
    Send,
    /// a question's reply written again, beside the others
    Again,
    /// a reply that was cut off, going on in the same message
    Continue,
    /// "Summarize now": everything before the last question summarized, and the summary kept
    Compact,
    /// a summary of what comes before a message, for a conversation forked from it
    Summary,
    /// Nektar's look at pictures it made in the background, after the note that they are done:
    /// started by the server, not a page
    #[serde(skip_deserializing)]
    Event,
    /// pictures being made in the background: not a turn, but followed as one (see [`jobs`])
    #[serde(skip_deserializing)]
    Picture,
}

/// A reply being written, or written a moment ago, and what happened to it.
pub struct Turn {
    pub id: String,
    pub kind: Kind,
    pub conversation: String,
    /// the reply's id, for a turn that writes one
    pub reply: String,
    log: Mutex<Log>,
    /// the phase the pages were last told of
    phase: Mutex<&'static str>,
    /// the newest preview of a picture being made, numbered, as the pages are sent it: not in
    /// the log, as each is soon old and a page that comes later needs only the last
    preview: Mutex<(u64, Option<Value>)>,
    /// the number of events so far, for those following them
    changed: watch::Sender<usize>,
    stop: watch::Sender<bool>,
}

#[derive(Default)]
struct Log {
    events: Vec<Value>,
    /// the end event is in: the turn's work is done, though naming the conversation may go on
    finished: bool,
    /// when the last event was in
    ended: Option<Instant>,
}

impl Turn {
    fn new(kind: Kind, conversation: &str, reply: &str) -> Self {
        Self {
            id: crate::random_hex(32),
            kind,
            conversation: conversation.to_owned(),
            reply: reply.to_owned(),
            log: Mutex::default(),
            phase: Mutex::new(""),
            preview: Mutex::default(),
            changed: watch::Sender::new(0),
            stop: watch::Sender::new(false),
        }
    }

    fn log(&self) -> std::sync::MutexGuard<'_, Log> {
        self.log
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    /// Adds an event, for those following and those to come.
    fn emit(&self, event: Value) {
        let count = {
            let mut log = self.log();
            log.events.push(event);
            log.events.len()
        };
        self.changed.send_replace(count);
    }

    /// Sends the pages following a preview of the picture being made, in place of the one
    /// before; None once there is no picture being made.
    fn show_preview(&self, preview: Option<Value>) {
        {
            let mut shown = self
                .preview
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            *shown = (shown.0 + 1, preview);
        }
        self.changed.send_modify(|_| {});
    }

    /// The preview to send a page that was sent number `shown`, if there is a newer one.
    fn preview_after(&self, shown: u64) -> (u64, Option<Value>) {
        let preview = self
            .preview
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        match &*preview {
            (number, Some(value)) if *number > shown => (*number, Some(value.clone())),
            (number, _) => (*number, None),
        }
    }

    /// Tells the pages what the turn is doing, when that changes.
    fn phase(&self, phase: &'static str) {
        let changed = {
            let mut last = self
                .phase
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            std::mem::replace(&mut *last, phase) != phase
        };
        if changed {
            self.emit(json!({"type": "phase", "phase": phase}));
        }
    }

    fn phase_now(&self) -> &'static str {
        *self
            .phase
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    /// The end event: the turn's work is done, and another may start.
    fn finish(&self, event: Value) {
        let count = {
            let mut log = self.log();
            log.events.push(event);
            log.finished = true;
            log.events.len()
        };
        self.changed.send_replace(count);
    }

    /// No more events: those following stop.
    fn end(&self) {
        {
            let mut log = self.log();
            log.finished = true;
            log.ended = Some(Instant::now());
        }
        self.changed.send_modify(|_| {});
    }

    fn is_running(&self) -> bool {
        !self.log().finished
    }

    /// Stops the turn, or the naming that follows it.
    fn stop(&self) {
        self.stop.send_replace(true);
    }

    /// The events after the first `seen`, and whether the turn has ended.
    fn events_after(&self, seen: usize) -> (Vec<Value>, bool) {
        let log = self.log();
        let events = log.events.get(seen..).unwrap_or_default().to_vec();
        (events, log.ended.is_some())
    }

    fn describe(&self) -> Value {
        json!({
            "turn": self.id,
            "conversation": self.conversation,
            "kind": match self.kind {
                Kind::Send => "send",
                Kind::Again => "again",
                Kind::Continue => "continue",
                Kind::Compact => "compact",
                Kind::Summary => "summary",
                Kind::Event => "event",
                Kind::Picture => "picture",
            },
            "reply": self.reply,
            "running": self.is_running(),
        })
    }
}

/// The turns running and those kept a while after.
#[derive(Default)]
pub struct Turns {
    turns: Mutex<Vec<Arc<Turn>>>,
}

impl Turns {
    fn turns(&self) -> std::sync::MutexGuard<'_, Vec<Arc<Turn>>> {
        self.turns
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    /// A reply is being written in the conversation.
    pub fn running_in(&self, conversation: &str) -> bool {
        self.turns()
            .iter()
            .any(|t| t.conversation == conversation && t.is_running())
    }

    fn get(&self, id: &str) -> Option<Arc<Turn>> {
        self.turns().iter().find(|t| t.id == id).cloned()
    }

    /// A new turn, unless one is running: then that one. A conversation being named meanwhile
    /// isn't: the new turn needs the runner.
    fn begin(&self, kind: Kind, conversation: &str, reply: &str) -> Result<Arc<Turn>, Arc<Turn>> {
        let mut turns = self.turns();
        if let Some(running) = turns.iter().find(|t| t.is_running()) {
            return Err(running.clone());
        }
        for naming in turns.iter().filter(|t| t.log().ended.is_none()) {
            naming.stop();
        }
        turns.retain(|t| {
            let ended = t.log().ended;
            t.conversation != conversation && ended.is_none_or(|ended| ended.elapsed() < KEPT_FOR)
        });
        let turn = Arc::new(Turn::new(kind, conversation, reply));
        turns.push(turn.clone());
        Ok(turn)
    }

    /// Forgets a turn that couldn't start.
    fn forget(&self, turn: &Turn) {
        self.turns().retain(|t| t.id != turn.id);
    }
}

pub fn router(app: Arc<App>) -> Router<Arc<App>> {
    Router::new()
        .route("/", get(running).post(start))
        .route("/{turn}/events", get(events))
        .route("/{turn}/stop", post(stop))
        .layer(middleware::from_fn_with_state(app, check_page))
}

/// What the reply is written with, as the page had them when it asked.
#[derive(Deserialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct TurnSettings {
    pub model: String,
    #[serde(default)]
    pub temperature: Option<f64>,
    #[serde(default)]
    pub reasoning: bool,
    #[serde(default)]
    pub web: bool,
    #[serde(default)]
    pub max_tokens: Option<u64>,
}

#[derive(Deserialize)]
struct Start {
    conversation: Conversation,
    kind: Kind,
    /// "send": the question
    question: Option<Message>,
    /// "send" and "again": the id the page made for the reply; "continue": the reply's
    reply: Option<String>,
    /// "again": the question answered again
    asked: Option<String>,
    /// "send": the skill the user chose for this question
    #[serde(default)]
    skill: Option<String>,
    /// "summary": the message a summary is made of what comes before
    message: Option<String>,
    settings: TurnSettings,
}

/// The files the branch's messages name (`files`), each once, that the store has: the originals
/// the questions attached, and those code wrote in earlier answers, the latest of each name.
fn originals_in(store: &crate::store::Store, branch: &[Message]) -> Vec<run::Attached> {
    let mut originals: Vec<run::Attached> = Vec::new();
    let files = branch.iter().flat_map(|m| {
        let written = m.role == "assistant";
        m.body
            .get("files")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .map(move |file| (file, written))
    });
    for (file, written) in files {
        let text = |field: &str| file.get(field).and_then(Value::as_str).unwrap_or_default();
        let (name, hash) = (text("name"), text("hash"));
        if originals.iter().any(|o| o.hash == hash) {
            continue;
        }
        let Some(path) = store.attachment_path(hash).filter(|path| path.is_file()) else {
            continue;
        };
        let file = run::Attached {
            name: name.to_owned(),
            hash: hash.to_owned(),
            path,
            written,
        };
        match originals
            .iter_mut()
            .find(|o| written && o.written && o.name == name)
        {
            Some(earlier) => *earlier = file,
            None => originals.push(file),
        }
    }
    originals
}

fn refused(message: &str) -> Response {
    reply(StatusCode::BAD_REQUEST, json!({"error": message}))
}

/// What the store holds for a turn: the shown branch, the prompt's text and the skills.
struct Stored {
    branch: Vec<Message>,
    /// the reply to write, as saved at the start
    reply: Option<Message>,
    prompt: String,
    skills: Vec<crate::store::Skill>,
    chosen: Option<crate::store::Skill>,
    /// Settings' "Advanced tool calling" is on
    advanced: bool,
    /// Settings' Auto-compaction: a turn summarizes the older messages first when the context
    /// is too full
    auto_compact: bool,
    /// the originals of what the branch's questions attached
    originals: Vec<run::Attached>,
}

async fn start(State(app): State<Arc<App>>, request: Request) -> Response {
    let Ok(bytes) = axum::body::to_bytes(request.into_body(), MAX_START).await else {
        return reply(
            StatusCode::PAYLOAD_TOO_LARGE,
            json!({"error": "Request too large."}),
        );
    };
    let start = match serde_json::from_slice::<Start>(&bytes) {
        Ok(start) => start,
        Err(_) => return refused("Invalid JSON body."),
    };
    let settings = start.settings;
    if settings.model.trim().is_empty() {
        return refused("Choose a model first.");
    }
    if settings
        .temperature
        .is_some_and(|t| !(0.0..=2.0).contains(&t))
    {
        return refused("The temperature must be between 0 and 2.");
    }
    let kind = start.kind;
    let conversation = start.conversation;
    // what the turn begins with in the store
    let begun = match (kind, start.question, start.reply, start.asked) {
        (Kind::Send, Some(question), Some(reply), _) => {
            if question.role != "user" {
                return refused("The question must be the user's.");
            }
            let created = now_ms().max(question.created + 1);
            let answer = empty_reply(reply, &question.id, created);
            Begun::Send(question, answer)
        }
        (Kind::Again, _, Some(reply), Some(asked)) => {
            Begun::Again(empty_reply(reply, &asked, now_ms()))
        }
        (Kind::Continue, _, Some(reply), _) => Begun::Continue(reply),
        (Kind::Compact | Kind::Summary, ..) => Begun::Summary,
        _ => return refused("The turn's messages are missing."),
    };
    let reply_id = match &begun {
        Begun::Send(_, answer) | Begun::Again(answer) => answer.id.as_str(),
        Begun::Continue(reply) => reply.as_str(),
        Begun::Summary | Begun::Event(..) => "",
    };
    let turn = match app.turns.begin(kind, &conversation.id, reply_id) {
        Ok(turn) => turn,
        Err(running) => {
            return reply(
                StatusCode::CONFLICT,
                json!({"error": "Nektar is answering in another chat.", "turn": running.describe()}),
            );
        }
    };

    let conversation_id = conversation.id.clone();
    let given = conversation.title.clone();
    let stored = match stored_for(&app, conversation, begun, start.skill).await {
        Ok(stored) => stored,
        Err(error) => {
            app.turns.forget(&turn);
            return failure(error);
        }
    };
    let (pictures, size) = model_facts(&app, &settings.model).await;
    let summarize = run::Summarize {
        prompt: stored.prompt.clone(),
        model: settings.model.clone(),
        size,
        pictures,
        auto: stored.auto_compact,
    };
    let work = match stored.reply.clone() {
        Some(answer) => {
            let setup = reply_setup(
                &app,
                kind,
                conversation_id,
                given,
                stored,
                answer,
                settings,
                summarize,
            )
            .await;
            tokio::spawn(run::run(app.clone(), turn.clone(), setup))
        }
        None => {
            let branch = stored.branch;
            let cut = match kind {
                Kind::Compact => size
                    .and_then(|size| context::cut_for(&branch, branch.len(), size, true, pictures)),
                _ => start
                    .message
                    .and_then(|id| branch.iter().position(|m| m.id == id))
                    .filter(|&cut| cut > 0),
            };
            let Some(cut) = cut else {
                app.turns.forget(&turn);
                return refused(match kind {
                    Kind::Compact => "There is nothing to summarize.",
                    _ => "No message comes before that one.",
                });
            };
            let keep = kind == Kind::Compact;
            let job = run::summary_turn(
                app.clone(),
                turn.clone(),
                conversation_id,
                branch,
                cut,
                keep,
                summarize,
            );
            tokio::spawn(job)
        }
    };
    tokio::spawn(watch_turn(app, turn.clone(), work));
    reply(StatusCode::OK, json!({"turn": turn.id}))
}

/// What the store holds for a turn, its messages saved as it begins.
async fn stored_for(
    app: &Arc<App>,
    conversation: Conversation,
    begun: Begun,
    chosen: Option<String>,
) -> Result<Stored, Error> {
    let prompt_id = conversation.prompt_id.clone();
    app.store
        .run(move |store| {
            let (branch, reply) = match begun {
                Begun::Send(question, answer) => (
                    store.start_turn(conversation, question, answer.clone())?,
                    Some(answer),
                ),
                Begun::Again(answer) => (
                    store.start_again(&conversation, answer.clone())?,
                    Some(answer),
                ),
                Begun::Continue(reply) => {
                    let (branch, reply) = store.start_continue(&conversation, &reply)?;
                    (branch, Some(reply))
                }
                Begun::Summary => {
                    let (entry, mut messages) = store.conversation(&conversation.id)?;
                    (
                        crate::store::branch(&mut messages, entry.leaf.as_deref()),
                        None,
                    )
                }
                Begun::Event(note, answer) => (
                    store.add_event(&conversation.id, note, Some(answer.clone()))?,
                    Some(answer),
                ),
            };
            let prompt = match prompt_id {
                Some(id) => store
                    .prompts()?
                    .into_iter()
                    .find(|p| p.id == id)
                    .map(|p| p.text),
                None => None,
            };
            let skills = request::usable(store.skills()?);
            let chosen = chosen.and_then(|id| skills.iter().find(|s| s.id == id).cloned());
            let stored_settings = store.settings()?;
            let advanced = stored_settings.get("advancedTools") == Some(&Value::Bool(true));
            // on unless turned off
            let auto_compact = stored_settings.get("autoCompact") != Some(&Value::Bool(false));
            let originals = if advanced {
                originals_in(store, &branch)
            } else {
                Vec::new()
            };
            Ok::<_, Error>(Stored {
                branch,
                reply,
                prompt: prompt.unwrap_or_default(),
                skills,
                chosen,
                advanced,
                auto_compact,
                originals,
            })
        })
        .await
}

/// What a reply is written from, as the store has it.
#[allow(clippy::too_many_arguments)]
async fn reply_setup(
    app: &Arc<App>,
    kind: Kind,
    conversation: String,
    given: String,
    stored: Stored,
    reply: Message,
    settings: TurnSettings,
    summarize: run::Summarize,
) -> run::Setup {
    // the sandbox, for a reply written anew with Advanced tool calling on, once it's built
    let sandboxed = match kind {
        Kind::Send | Kind::Again | Kind::Event if stored.advanced && app.sandbox.ready().await => {
            app.sandbox
                .inventory()
                .await
                .map(|inventory| run::Sandboxed {
                    inventory,
                    originals: stored.originals,
                })
        }
        _ => None,
    };
    run::Setup {
        kind,
        conversation,
        given,
        branch: stored.branch,
        reply,
        skills: stored.skills,
        chosen: stored.chosen,
        settings,
        summarize,
        sandboxed,
    }
}

/// What a turn begins with in the store.
enum Begun {
    /// the question, and its reply
    Send(Message, Message),
    /// the reply written again
    Again(Message),
    /// the id of the reply going on
    Continue(String),
    /// nothing: the summary is of what is there
    Summary,
    /// a note of pictures made in the background, and the reply that looks at them
    Event(Message, Message),
}

/// A reply to `question` as saved when it starts: empty, and being written.
fn empty_reply(id: String, question: &str, created: i64) -> Message {
    let mut body = Map::new();
    body.insert("reasoning".into(), json!(""));
    body.insert("finish".into(), json!("running"));
    Message {
        id,
        parent: Some(question.to_owned()),
        created,
        role: "assistant".into(),
        content: String::new(),
        body,
    }
}

/// Waits for a turn's task: then the runner is free for a note of pictures made in the
/// background that waited for it, and Nektar's look at them (see [`jobs`]).
fn watch_turn(
    app: Arc<App>,
    turn: Arc<Turn>,
    running: tokio::task::JoinHandle<()>,
) -> futures_util::future::BoxFuture<'static, ()> {
    Box::pin(async move {
        if running.await.is_err() {
            failed(&app, &turn).await;
        }
        jobs::post_waiting(app.clone()).await;
    })
}

/// Ends a turn whose task panicked, its reply saved as failed, so the conversation isn't left
/// answering.
async fn failed(app: &Arc<App>, turn: &Turn) {
    let failed = "Error: Nektar failed while writing the reply.";
    if matches!(turn.kind, Kind::Compact | Kind::Summary) {
        turn.finish(json!({"type": "end", "error": failed}));
        turn.end();
        return;
    }
    let (conversation, id) = (turn.conversation.clone(), turn.reply.clone());
    let saved = app
        .store
        .run(move |store| {
            let (_, messages) = store.conversation(&conversation)?;
            let Some(mut reply) = messages.into_iter().find(|m| m.id == id) else {
                return Ok(None);
            };
            reply.body.insert("finish".into(), json!("error"));
            reply.body.insert("error".into(), json!(failed));
            store.save_reply(&conversation, &reply)?;
            Ok::<_, Error>(Some(reply))
        })
        .await;
    match saved {
        Ok(Some(reply)) => turn.finish(json!({"type": "end", "reply": reply})),
        _ => turn.finish(json!({"type": "end", "error": failed})),
    }
    turn.end();
}

/// Whether a model reads pictures, and its context in tokens: as `/v1/models` lists it, or as
/// `/health` has it for the model loaded, as the page has them.
async fn model_facts(app: &Arc<App>, model: &str) -> (bool, Option<u64>) {
    let listed = crate::routes::listed_models(app).await;
    let entry = listed.iter().find(|m| m["id"] == model);
    let pictures = entry
        .and_then(|m| m["input_modalities"].as_array())
        .is_some_and(|kinds| kinds.iter().any(|k| k == "image"));
    let mut size = entry
        .and_then(|m| m["context_length"].as_u64())
        .filter(|&size| size > 0);
    if size.is_none() {
        let health = crate::routes::health_now(app).await;
        size = Some(&health)
            .filter(|h| h["model"] == model)
            .and_then(|h| h["context_tokens"].as_u64())
            .filter(|&size| size > 0);
    }
    (pictures, size)
}

#[derive(Deserialize)]
struct Which {
    conversation: Option<String>,
}

/// The turns running: all, or the one in a conversation.
async fn running(State(app): State<Arc<App>>, Query(which): Query<Which>) -> Response {
    let turns: Vec<Value> = app
        .turns
        .turns()
        .iter()
        .filter(|t| t.is_running())
        .filter(|t| {
            which
                .conversation
                .as_ref()
                .is_none_or(|c| *c == t.conversation)
        })
        .map(|t| t.describe())
        .collect();
    reply(StatusCode::OK, json!(turns))
}

#[derive(Deserialize)]
struct After {
    after: Option<usize>,
}

/// The turn's events as server-sent events (see [`event_stream`]).
async fn events(
    State(app): State<Arc<App>>,
    Path(id): Path<String>,
    Query(after): Query<After>,
    headers: HeaderMap,
) -> Response {
    match app.turns.get(&id) {
        Some(turn) => event_stream(turn, after, &headers),
        None => reply(StatusCode::NOT_FOUND, json!({"error": "No such turn."})),
    }
}

/// A turn's events (or a job's) as server-sent events, `id:` numbering each from 1, after the
/// one the page last had; and the newest preview of a picture being made, with no `id:`, as it
/// isn't one of them.
fn event_stream(turn: Arc<Turn>, after: After, headers: &HeaderMap) -> Response {
    let last = headers
        .get("last-event-id")
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.trim().parse().ok());
    let seen: usize = last.or(after.after).unwrap_or(0);
    let changes = turn.changed.subscribe();
    let frames = stream::unfold(
        (turn, seen, 0, changes),
        |(turn, seen, shown, mut changes)| async move {
            loop {
                let (events, ended) = turn.events_after(seen);
                let (number, preview) = turn.preview_after(shown);
                let mut frames = String::new();
                for (k, event) in events.iter().enumerate() {
                    frames.push_str(&format!("id: {}\ndata: {event}\n\n", seen + k + 1));
                }
                if let Some(preview) = preview.filter(|_| !ended) {
                    frames.push_str(&format!("data: {preview}\n\n"));
                }
                if !frames.is_empty() {
                    let seen = seen + events.len();
                    return Some((
                        Ok::<_, Infallible>(Bytes::from(frames)),
                        (turn, seen, number, changes),
                    ));
                }
                if ended {
                    return None;
                }
                match tokio::time::timeout(KEEP_ALIVE, changes.changed()).await {
                    Ok(Ok(())) => {}
                    // the turn is gone: what it wrote is saved
                    Ok(Err(_)) => return None,
                    Err(_) => {
                        return Some((
                            Ok(Bytes::from_static(b": still here\n\n")),
                            (turn, seen, shown, changes),
                        ));
                    }
                }
            }
        },
    );
    let mut response = Response::new(Body::from_stream(frames));
    let headers = response.headers_mut();
    headers.insert(
        header::CONTENT_TYPE,
        HeaderValue::from_static("text/event-stream"),
    );
    headers.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    response
}

async fn stop(State(app): State<Arc<App>>, Path(id): Path<String>) -> Response {
    match app.turns.get(&id) {
        Some(turn) => {
            turn.stop();
            StatusCode::NO_CONTENT.into_response()
        }
        None => reply(StatusCode::NOT_FOUND, json!({"error": "No such turn."})),
    }
}
