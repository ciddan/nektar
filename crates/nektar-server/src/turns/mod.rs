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

/// A reply being written, or written a moment ago, and what happened to it.
pub struct Turn {
    pub id: String,
    pub conversation: String,
    pub reply: String,
    log: Mutex<Log>,
    /// the number of events so far, for those following them
    changed: watch::Sender<usize>,
    stop: watch::Sender<bool>,
}

#[derive(Default)]
struct Log {
    events: Vec<Value>,
    /// when the turn ended
    ended: Option<Instant>,
}

impl Turn {
    fn new(conversation: &str, reply: &str) -> Self {
        Self {
            id: crate::random_hex(32),
            conversation: conversation.to_owned(),
            reply: reply.to_owned(),
            log: Mutex::default(),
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

    fn end(&self) {
        self.log().ended = Some(Instant::now());
        self.changed.send_modify(|_| {});
    }

    fn is_running(&self) -> bool {
        self.log().ended.is_none()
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

    /// A new turn, unless one is running: then that one.
    fn begin(&self, conversation: &str, reply: &str) -> Result<Arc<Turn>, Arc<Turn>> {
        let mut turns = self.turns();
        if let Some(running) = turns.iter().find(|t| t.is_running()) {
            return Err(running.clone());
        }
        turns.retain(|t| {
            t.conversation != conversation
                && t.log()
                    .ended
                    .is_some_and(|ended| ended.elapsed() < KEPT_FOR)
        });
        let turn = Arc::new(Turn::new(conversation, reply));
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
    kind: String,
    question: Message,
    /// the id the page made for the reply
    reply: String,
    /// the skill the user chose for this question
    #[serde(default)]
    skill: Option<String>,
    settings: TurnSettings,
}

fn refused(message: &str) -> Response {
    reply(StatusCode::BAD_REQUEST, json!({"error": message}))
}

async fn start(State(app): State<Arc<App>>, request: Request) -> Response {
    let Ok(bytes) = axum::body::to_bytes(request.into_body(), MAX_START).await else {
        return reply(
            StatusCode::PAYLOAD_TOO_LARGE,
            json!({"error": "Request too large."}),
        );
    };
    let Ok(start) = serde_json::from_slice::<Start>(&bytes) else {
        return refused("Invalid JSON body.");
    };
    if start.kind != "send" {
        return refused("Only a new question can be sent as a turn.");
    }
    if start.question.role != "user" {
        return refused("The question must be the user's.");
    }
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
    let conversation = start.conversation;
    let turn = match app.turns.begin(&conversation.id, &start.reply) {
        Ok(turn) => turn,
        Err(running) => {
            return reply(
                StatusCode::CONFLICT,
                json!({"error": "Nektar is answering in another chat.", "turn": running.describe()}),
            );
        }
    };

    let question = start.question;
    let created = now_ms().max(question.created + 1);
    let mut body = Map::new();
    body.insert("reasoning".into(), json!(""));
    body.insert("finish".into(), json!("running"));
    let reply_message = Message {
        id: start.reply,
        parent: Some(question.id.clone()),
        created,
        role: "assistant".into(),
        content: String::new(),
        body,
    };
    let conversation_id = conversation.id.clone();
    let prompt_id = conversation.prompt_id.clone();
    let chosen = start.skill;
    let first = reply_message.clone();
    let prepared = app
        .store
        .run(move |store| {
            let branch = store.start_turn(conversation, question, first)?;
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
            Ok::<_, Error>((branch, prompt.unwrap_or_default(), skills, chosen))
        })
        .await;
    let (branch, prompt, skills, chosen) = match prepared {
        Ok(prepared) => prepared,
        Err(error) => {
            app.turns.forget(&turn);
            return failure(error);
        }
    };
    let pictures = reads_pictures(&app, &settings.model).await;
    let setup = run::Setup {
        conversation: conversation_id,
        branch,
        reply: reply_message,
        prompt,
        skills,
        chosen,
        settings,
        pictures,
    };
    let running = tokio::spawn(run::run(app.clone(), turn.clone(), setup));
    tokio::spawn(failed_if_it_panics(app, turn.clone(), running));
    reply(StatusCode::OK, json!({"turn": turn.id}))
}

/// Ends a turn whose task panicked, its reply saved as failed, so the conversation isn't left
/// answering.
async fn failed_if_it_panics(app: Arc<App>, turn: Arc<Turn>, running: tokio::task::JoinHandle<()>) {
    if running.await.is_ok() {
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
            reply.body.insert(
                "error".into(),
                json!("Error: Nektar failed while writing the reply."),
            );
            store.save_reply(&conversation, &reply)?;
            Ok::<_, Error>(Some(reply))
        })
        .await;
    if let Ok(Some(reply)) = saved {
        turn.emit(json!({"type": "end", "reply": reply}));
    }
    turn.end();
}

/// The model reads pictures, as `/v1/models` lists it.
async fn reads_pictures(app: &Arc<App>, model: &str) -> bool {
    crate::routes::listed_models(app)
        .await
        .iter()
        .find(|m| m["id"] == model)
        .and_then(|m| m["input_modalities"].as_array())
        .is_some_and(|kinds| kinds.iter().any(|k| k == "image"))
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

/// The turn's events as server-sent events, `id:` numbering each from 1, after the one the page
/// last had.
async fn events(
    State(app): State<Arc<App>>,
    Path(id): Path<String>,
    Query(after): Query<After>,
    headers: HeaderMap,
) -> Response {
    let Some(turn) = app.turns.get(&id) else {
        return reply(StatusCode::NOT_FOUND, json!({"error": "No such turn."}));
    };
    let last = headers
        .get("last-event-id")
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.trim().parse().ok());
    let seen: usize = last.or(after.after).unwrap_or(0);
    let changes = turn.changed.subscribe();
    let frames = stream::unfold(
        (turn, seen, changes),
        |(turn, seen, mut changes)| async move {
            loop {
                let (events, ended) = turn.events_after(seen);
                if !events.is_empty() {
                    let mut frames = String::new();
                    for (k, event) in events.iter().enumerate() {
                        frames.push_str(&format!("id: {}\ndata: {event}\n\n", seen + k + 1));
                    }
                    let seen = seen + events.len();
                    return Some((
                        Ok::<_, Infallible>(Bytes::from(frames)),
                        (turn, seen, changes),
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
                            (turn, seen, changes),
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
            turn.stop.send_replace(true);
            StatusCode::NO_CONTENT.into_response()
        }
        None => reply(StatusCode::NOT_FOUND, json!({"error": "No such turn."})),
    }
}
