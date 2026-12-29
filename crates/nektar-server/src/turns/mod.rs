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
//!
//! Messages written while Nektar answers wait in a queue, under `/queue` (see [`queue`]); the
//! server sends each when the runner is free, and the turn that ended says which turn it began.

pub mod again;
mod answer;
mod begin;
mod circles;
pub(crate) mod context;
mod events;
pub(crate) mod finish;
pub(crate) mod going_on;
pub mod jobs;
mod last_round;
pub(crate) mod memories;
pub mod notes;
mod progress;
pub mod queue;
mod replay;
mod reply;
pub mod request;
mod room;
mod run;
mod sent;
mod slots;
mod steer;
pub(crate) mod steps;
mod suggest;
mod summary;
mod title;
pub(crate) mod tools;
mod unread;

use std::convert::Infallible;
use std::sync::atomic::{AtomicU32, AtomicU64, Ordering};
use std::sync::{Arc, OnceLock};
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
use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};
use tokio::sync::watch;
use tracing::Instrument;

use answer::Stop;
use begin::{Begins, Chat, start_reply, stored_for, summarize_of};
use finish::Finish;

use crate::App;
use crate::json::reply;
use crate::model_facts::ModelFacts;
use crate::store::{Conversation, Error, Message, Prompt, Role, Steering, Store, now_ms};
use crate::store_routes::{check_page, failure};
pub use events::{End, Phase, TurnEvent};
use steer::SteeredWith;

/// How long a finished turn's events are kept for a page to catch up with.
const KEPT_FOR: Duration = Duration::from_secs(10 * 60);
/// How often a quiet stream of events says it's still there, so proxies keep it open.
const KEEP_ALIVE: Duration = Duration::from_secs(15);
const MAX_START: usize = 64 << 20;

/// What a turn does.
#[derive(Clone, Copy, PartialEq, Eq, Deserialize, Serialize, ts_rs::TS)]
#[serde(rename_all = "lowercase")]
#[ts(rename = "TurnKind")]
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
    /// Nektar's look at pictures it made in the background, after the note that they are done, or
    /// its answer to a note of a training: started by the server, not a page
    Event,
    /// pictures being made in the background: not a turn, but followed as one (see [`jobs`])
    Picture,
}

/// A reply being written, or written a moment ago, and what happened to it.
pub struct Turn {
    pub id: String,
    pub kind: Kind,
    pub conversation: String,
    /// the id of the reply it began with, for a turn that writes one
    first: String,
    /// that of the reply it writes now: another once the user has steered it (run.rs)
    reply: Mutex<String>,
    log: Mutex<Log>,
    /// the phase the pages were last told of
    phase: Mutex<Option<Phase>>,
    /// the newest preview of a picture being made, numbered, as the pages are sent it: not in
    /// the log, as each is soon old and a page that comes later needs only the last
    preview: Mutex<(u64, Option<String>)>,
    /// the number of events so far, for those following them
    changed: watch::Sender<usize>,
    /// what the user asked of it
    signal: watch::Sender<Signal>,
    /// what it is written with, for a turn that writes a reply: what a message that steers it
    /// must share
    with: OnceLock<SteeredWith>,
    /// held while a message is sent now to steer the turn, and while the turn takes one up: a
    /// signal to steer always comes with a message to take
    steering: tokio::sync::Mutex<()>,
    /// how many model calls were made again (again.rs), for telemetry
    retries: AtomicU32,
    /// the tokens its latest round has in the model's context, the turn's own work whole; 0 before
    /// that is known. Later turns are sent less of it, which is what [`context`] counts.
    in_context: AtomicU64,
}

/// What the user asked of a running turn.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Signal {
    GoOn,
    /// take up what the user sent now, leaving what is being done
    Steer,
    Stop,
}

#[derive(Default)]
struct Log {
    /// each as the pages are sent it
    events: Vec<String>,
    /// the end event is in: the turn's work is done, though naming the conversation may go on
    finished: bool,
    /// when the last event was in
    ended: Option<Instant>,
}

impl Turn {
    /// Its latest round has `tokens` in the model's context.
    fn now_has(&self, tokens: u64) {
        self.in_context.store(tokens, Ordering::Relaxed);
    }

    fn new(kind: Kind, conversation: &str, reply: &str) -> Self {
        Self {
            id: crate::random_hex(32),
            kind,
            conversation: conversation.to_owned(),
            first: reply.to_owned(),
            reply: Mutex::new(reply.to_owned()),
            log: Mutex::default(),
            phase: Mutex::default(),
            preview: Mutex::default(),
            changed: watch::Sender::new(0),
            signal: watch::Sender::new(Signal::GoOn),
            with: OnceLock::new(),
            steering: tokio::sync::Mutex::default(),
            retries: AtomicU32::new(0),
            in_context: AtomicU64::new(0),
        }
    }

    /// The id of the reply the turn writes now; empty for a turn that writes none.
    pub fn reply(&self) -> String {
        self.reply.lock().clone()
    }

    /// The turn writes reply `id` from now on.
    fn goes_on_in(&self, id: &str) {
        id.clone_into(&mut self.reply.lock());
    }

    /// Adds an event, for those following and those to come.
    fn emit(&self, event: TurnEvent) {
        let count = {
            let mut log = self.log.lock();
            log.events.push(event.json());
            log.events.len()
        };
        self.changed.send_replace(count);
    }

    /// Sends the pages following a preview of the picture the reply's step `step` is making,
    /// in place of the one before; None once there is no picture being made.
    fn show_preview(&self, preview: Option<(usize, &str)>) {
        let preview = preview.map(|(step, src)| TurnEvent::Preview { step, src }.json());
        {
            let mut shown = self.preview.lock();
            *shown = (shown.0 + 1, preview);
        }
        self.changed.send_modify(|_| {});
    }

    /// The preview to send a page that was sent number `shown`, if there is a newer one.
    fn preview_after(&self, shown: u64) -> (u64, Option<String>) {
        let preview = self.preview.lock();
        match &*preview {
            (number, Some(value)) if *number > shown => (*number, Some(value.clone())),
            (number, _) => (*number, None),
        }
    }

    /// Tells the pages what the turn is doing, when that changes.
    fn phase(&self, phase: Phase) {
        let changed = {
            let mut last = self.phase.lock();
            last.replace(phase) != Some(phase)
        };
        if changed {
            self.emit(TurnEvent::Phase { phase });
        }
    }

    fn phase_now(&self) -> Option<Phase> {
        *self.phase.lock()
    }

    /// The end event: the turn's work is done, and another may start.
    fn finish(&self, end: End) {
        let count = {
            let mut log = self.log.lock();
            log.events.push(TurnEvent::End(end).json());
            log.finished = true;
            log.events.len()
        };
        self.changed.send_replace(count);
    }

    /// No more events: those following stop.
    fn end(&self) {
        {
            let mut log = self.log.lock();
            log.finished = true;
            log.ended = Some(Instant::now());
        }
        self.changed.send_modify(|_| {});
    }

    fn is_running(&self) -> bool {
        !self.log.lock().finished
    }

    /// Stops the turn, or the naming that follows it.
    fn stop(&self) {
        self.signal.send_replace(Signal::Stop);
    }

    /// The reply the turn writes now, and what a message that steers it must share; none for a
    /// turn that writes no reply.
    fn steering_now(&self) -> Option<Steering> {
        let with = self.with.get()?;
        Some(Steering {
            conversation: self.conversation.clone(),
            reply: self.reply(),
            model: with.model.clone(),
            web: with.web,
        })
    }

    /// Has the turn leave what it is doing, to take up the message the user sent now.
    fn steer_now(&self) {
        self.turn_signal(Signal::GoOn, Signal::Steer);
    }

    /// The turn has seen to what [`Turn::steer_now`] asked.
    fn steered(&self) {
        self.turn_signal(Signal::Steer, Signal::GoOn);
    }

    /// Changes the signal to `to` if it is `from`: a turn that was stopped stays so.
    fn turn_signal(&self, from: Signal, to: Signal) {
        self.signal.send_if_modified(|signal| {
            let is = *signal == from;
            if is {
                *signal = to;
            }
            is
        });
    }

    /// What tells the turn's work that the user stopped it.
    fn stopping(&self) -> Stop {
        Stop::new(self.signal.subscribe())
    }

    /// The events after the first `seen`, and whether the turn has ended.
    fn events_after(&self, seen: usize) -> (Vec<String>, bool) {
        let log = self.log.lock();
        let events = log.events.get(seen..).unwrap_or_default().to_vec();
        (events, log.ended.is_some())
    }

    fn describe(&self) -> Value {
        json!({
            "turn": self.id,
            "conversation": self.conversation,
            "kind": self.kind,
            "reply": self.reply(),
            // its events begin with this one's
            "first": self.first,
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
    /// A reply is being written in the conversation.
    pub fn running_in(&self, conversation: &str) -> bool {
        self.turns
            .lock()
            .iter()
            .any(|t| t.conversation == conversation && t.is_running())
    }

    /// How many tokens the running turn that writes `reply` with `model` has in the context, once
    /// it knows.
    fn in_context(&self, reply: &str, model: &str) -> Option<u64> {
        let turn = self.running()?;
        let writes =
            *turn.reply.lock() == reply && turn.with.get().is_some_and(|with| with.model == model);
        let tokens = turn.in_context.load(Ordering::Relaxed);
        (writes && tokens > 0).then_some(tokens)
    }

    fn get(&self, id: &str) -> Option<Arc<Turn>> {
        self.turns.lock().iter().find(|t| t.id == id).cloned()
    }

    /// A new turn, unless one is running: then that one. A conversation being named meanwhile
    /// isn't: the new turn needs the runner.
    /// No turn is running, nor is one that ended still at its last work (naming its
    /// conversation, saying what runs next).
    pub fn idle(&self) -> bool {
        self.turns
            .lock()
            .iter()
            .all(|t| t.log.lock().ended.is_some())
    }

    /// The turn running, if one is.
    fn running(&self) -> Option<Arc<Turn>> {
        self.turns.lock().iter().find(|t| t.is_running()).cloned()
    }

    fn begin(&self, kind: Kind, conversation: &str, reply: &str) -> Result<Arc<Turn>, Arc<Turn>> {
        let mut turns = self.turns.lock();
        if let Some(running) = turns.iter().find(|t| t.is_running()) {
            return Err(running.clone());
        }
        for naming in turns.iter().filter(|t| t.log.lock().ended.is_none()) {
            naming.stop();
        }
        turns.retain(|t| {
            let ended = t.log.lock().ended;
            t.conversation != conversation && ended.is_none_or(|ended| ended.elapsed() < KEPT_FOR)
        });
        let turn = Arc::new(Turn::new(kind, conversation, reply));
        turns.push(turn.clone());
        Ok(turn)
    }

    /// Forgets a turn that couldn't start, or one that had only a note to save. A page may read
    /// its events already: they stop without an "end", as no reply ended, and when the page
    /// asks for them again there is no such turn, so it reads what is saved.
    fn forget(&self, turn: &Turn) {
        self.turns.lock().retain(|t| t.id != turn.id);
        // (after that, or the page could ask again while the turn is still here)
        turn.end();
    }
}

pub fn router(app: Arc<App>) -> Router<Arc<App>> {
    Router::new()
        .route("/", get(running).post(start))
        .route("/context", get(context_use))
        .route("/{turn}/events", get(events))
        .route("/{turn}/stop", post(stop))
        .layer(middleware::from_fn_with_state(app, check_page))
}

/// What the reply is written with, as the page had them when it asked.
#[derive(Deserialize, Serialize, Clone, Debug, Default, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct TurnSettings {
    pub model: String,
    #[serde(default)]
    pub temperature: Option<f64>,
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

fn refused(message: &str) -> Response {
    reply(StatusCode::BAD_REQUEST, json!({"error": message}))
}

/// Starts a turn: what it begins with is saved, and the reply ([`start_reply`]) or the summary is
/// written by a task of its own, which the page follows by the turn's id.
async fn start(State(app): State<Arc<App>>, request: Request) -> Response {
    let start = match read_start(request).await {
        Ok(start) => start,
        Err(refusal) => return refusal,
    };
    let Start {
        conversation,
        kind,
        question,
        reply: reply_id,
        asked,
        skill,
        message,
        settings,
    } = start;
    let begun = match kind {
        Kind::Compact | Kind::Summary => None,
        _ => match Begun::of(kind, question, reply_id, asked) {
            Ok(begun) => Some(begun),
            Err(why) => return refused(why),
        },
    };
    let reply_id = begun.as_ref().map_or("", Begun::reply_id);
    let turn = match app.turns.begin(kind, &conversation.id, reply_id) {
        Ok(turn) => turn,
        Err(running) => {
            return reply(
                StatusCode::CONFLICT,
                json!({"error": "Nektar is answering in another chat.", "turn": running.describe()}),
            );
        }
    };
    // a task of its own: a page that goes away meanwhile ends this request, and would leave the
    // turn with the runner and no one writing it
    let begins = {
        let (app, turn) = (app.clone(), turn.clone());
        let starting = async move {
            match begun {
                Some(begun) => {
                    let save =
                        move |store: &Store| Ok((begun.save(store, conversation, skill)?, ()));
                    let started = start_reply(&app, &turn, settings, None, save).await;
                    started.map_err(failure)
                }
                None => start_summary(&app, &turn, conversation, message, &settings).await,
            }
        };
        // (in the request's span, under which the turn's is)
        tokio::spawn(starting.in_current_span())
    };
    match begins.await {
        Ok(Ok(())) => reply(StatusCode::OK, json!({"turn": turn.id})),
        Ok(Err(refusal)) => refusal,
        Err(error) => {
            tracing::error!("starting a turn: {error}");
            give_up(&app, &turn);
            let error = json!({"error": "Nektar failed while starting the reply."});
            reply(StatusCode::INTERNAL_SERVER_ERROR, error)
        }
    }
}

/// Starts a turn that writes a summary and no reply: "Summarize now", or a fork's, of what comes
/// before `message`. Or answers why there is none to write, and then the runner is free again.
async fn start_summary(
    app: &Arc<App>,
    turn: &Arc<Turn>,
    conversation: Conversation,
    message: Option<String>,
    settings: &TurnSettings,
) -> Result<(), Response> {
    let stored = app
        .store
        .run(move |store| {
            // (as a reply's turn, once it has begun)
            store.refuse_binned(&conversation.id)?;
            let (entry, mut messages) = store.conversation(&conversation.id)?;
            let branch = crate::store::branch(&mut messages, entry.leaf.as_deref());
            Ok(stored_for(store, &Chat::of(&conversation), None)?.on(store, branch))
        })
        .await;
    let stored = stored.map_err(|error| {
        give_up(app, turn);
        failure(error)
    })?;
    let summarize = summarize_of(app, &turn.conversation, &stored, settings).await;
    let branch = stored.branch;
    let (size, pictures) = (summarize.size, summarize.pictures);
    let cut = summary_cut(turn.kind, &branch, message, size, pictures).map_err(|why| {
        give_up(app, turn);
        refused(why)
    })?;
    let job = summary::summary_turn(
        app.clone(),
        turn.clone(),
        turn.conversation.clone(),
        branch,
        cut,
        turn.kind == Kind::Compact,
        summarize,
    );
    let work = tokio::spawn(job);
    tokio::spawn(watch_turn(app.clone(), turn.clone(), work));
    Ok(())
}

/// Reads what the page asks a turn with, or answers why it can't be one.
async fn read_start(request: Request) -> Result<Start, Response> {
    let Ok(bytes) = axum::body::to_bytes(request.into_body(), MAX_START).await else {
        return Err(reply(
            StatusCode::PAYLOAD_TOO_LARGE,
            json!({"error": "Request too large."}),
        ));
    };
    let start: Start = serde_json::from_slice(&bytes).map_err(|_| refused("Invalid JSON body."))?;
    start.settings.check().map_err(refused)?;
    Ok(start)
}

impl TurnSettings {
    /// Why a reply can't be written with these, if it can't.
    fn check(&self) -> Result<(), &'static str> {
        if self.model.trim().is_empty() {
            return Err("Choose a model first.");
        }
        if self.temperature.is_some_and(|t| !(0.0..=2.0).contains(&t)) {
            return Err("The temperature must be between 0 and 2.");
        }
        Ok(())
    }
}

/// Where a summary turn cuts the branch, the messages before it being the ones summarized:
/// "Summarize now" where the context has room again, a fork's summary at the `message` it
/// names. Or why there is nothing to summarize.
fn summary_cut(
    kind: Kind,
    branch: &[Message],
    message: Option<String>,
    size: Option<u64>,
    pictures: bool,
) -> Result<usize, &'static str> {
    match kind {
        Kind::Compact => size
            .and_then(|size| context::cut_for(branch, branch.len(), size, true, pictures))
            .ok_or("There is nothing to summarize."),
        _ => message
            .and_then(|id| branch.iter().position(|m| m.id == id))
            .filter(|&cut| cut > 0)
            .ok_or("No message comes before that one."),
    }
}

/// What a turn that writes a reply begins with in the store.
enum Begun {
    /// the question, and its reply
    Send(Message, Message),
    /// the reply written again
    Again(Message),
    /// the id of the reply going on
    Continue(String),
    /// a note of pictures made in the background, and the reply that looks at them
    Event(Message, Message),
}

impl Begun {
    /// What a turn of `kind` begins with, of the messages the page sent; or why it can't begin.
    fn of(
        kind: Kind,
        question: Option<Message>,
        reply: Option<String>,
        asked: Option<String>,
    ) -> Result<Self, &'static str> {
        match (kind, question, reply, asked) {
            (Kind::Send, Some(question), Some(reply), _) => {
                if question.role != Role::User {
                    return Err("The question must be the user's.");
                }
                let created = now_ms().max(question.created + 1);
                let answer = empty_reply(reply, &question.id, created);
                Ok(Begun::Send(question, answer))
            }
            (Kind::Again, _, Some(reply), Some(asked)) => {
                Ok(Begun::Again(empty_reply(reply, &asked, now_ms())))
            }
            (Kind::Continue, _, Some(reply), _) => Ok(Begun::Continue(reply)),
            (Kind::Event | Kind::Picture, ..) => Err("Only Nektar starts a turn of that kind."),
            _ => Err("The turn's messages are missing."),
        }
    }

    /// The id of the reply the turn writes.
    fn reply_id(&self) -> &str {
        match self {
            Begun::Send(_, answer) | Begun::Again(answer) | Begun::Event(_, answer) => &answer.id,
            Begun::Continue(reply) => reply,
        }
    }

    /// Reads what the turn's reply is written from, with the skill `chosen` for it, and saves what
    /// the turn begins with.
    fn save(
        self,
        store: &Store,
        conversation: Conversation,
        chosen: Option<String>,
    ) -> Result<Begins, Error> {
        // the turn has begun: a chat binned before it is refused, and none is binned after it
        store.refuse_binned(&conversation.id)?;
        let stored = stored_for(store, &Chat::of(&conversation), chosen)?;
        let given = conversation.title.clone();
        let (branch, reply) = match self {
            Begun::Send(question, answer) => (
                store.start_turn(conversation, question, answer.clone())?,
                answer,
            ),
            Begun::Again(answer) => (store.start_again(&conversation, answer.clone())?, answer),
            Begun::Continue(reply) => {
                store.start_continue(&conversation, &reply, going_on::take_up)?
            }
            Begun::Event(note, answer) => (
                store.add_event(&conversation.id, note, Some(answer.clone()))?,
                answer,
            ),
        };
        Ok(Begins {
            given,
            reply,
            stored: stored.on(store, branch),
        })
    }
}

/// A reply to `question` as saved when it starts: empty, and being written.
fn empty_reply(id: String, question: &str, created: i64) -> Message {
    let mut body = Map::new();
    body.insert("reasoning".into(), json!(""));
    Finish::Running.set(&mut body);
    Message {
        id,
        parent: Some(question.to_owned()),
        created,
        role: Role::Assistant,
        content: String::new(),
        body,
    }
}

/// Forgets a turn that writes no reply after all ([`Turns::forget`]), and sends what was queued
/// while it had the runner, which waits for the end of the turn it found running: this one has no
/// other. The notes that are being put in their chats go first, as after a reply.
fn give_up(app: &Arc<App>, turn: &Turn) {
    app.turns.forget(turn);
    let app = app.clone();
    tokio::spawn(async move {
        app.jobs.notes_are_in().await;
        queue::go_on(&app);
    });
}

/// Waits for a turn's task: then the runner is free for a note of pictures made in the
/// background that waited for it, and Nektar's look at them (see [`jobs`]), and then for the
/// next queued message (see [`queue`]), which the turn's last event names. A reply stopped or
/// failed holds the queue that follows it. (Boxed: the look and the next message are turns,
/// watched in turn.)
fn watch_turn(
    app: Arc<App>,
    turn: Arc<Turn>,
    running: tokio::task::JoinHandle<()>,
) -> futures_util::future::BoxFuture<'static, ()> {
    Box::pin(async move {
        if running.await.is_err() {
            failed(&app, &turn).await;
        }
        queue::hold_if_cut_short(&app, &turn).await;
        jobs::post_waiting(app.clone()).await;
        let next = queue::start_next(&app).await;
        if let Some(next) = &next {
            turn.emit(TurnEvent::Next {
                turn: &next.turn,
                conversation: &next.conversation,
                question: &next.question,
                reply: &next.reply,
            });
        }
        turn.end();
        // a message queued while this turn ended, after the look above for one
        if next.is_none() {
            queue::start_next(&app).await;
        }
    })
}

/// Ends a turn whose task panicked, its reply saved as failed, so the conversation isn't left
/// answering.
async fn failed(app: &Arc<App>, turn: &Turn) {
    let failed = "Error: Nektar failed while writing the reply.";
    if matches!(turn.kind, Kind::Compact | Kind::Summary) {
        turn.finish(End::failed(failed));
        return;
    }
    let (conversation, id) = (turn.conversation.clone(), turn.reply());
    let saved = app
        .store
        .run(move |store| {
            let (_, messages) = store.conversation(&conversation)?;
            let Some(mut reply) = messages.into_iter().find(|m| m.id == id) else {
                return Ok(None);
            };
            Finish::Error.set(&mut reply.body);
            reply.body.insert("error".into(), json!(failed));
            store.save_reply(&conversation, &reply)?;
            Ok::<_, Error>(Some(reply))
        })
        .await;
    match saved {
        Ok(Some(reply)) => turn.finish(End::reply(&reply)),
        _ => turn.finish(End::failed(failed)),
    }
}

/// The text of the system prompt `id` names; empty for none, or one deleted since.
fn prompt_text(store: &Store, id: Option<&str>) -> Result<String, Error> {
    Ok(prompt_of(store, id)?.map(|p| p.text).unwrap_or_default())
}

/// The system prompt `id`, if there is one of that id.
fn prompt_of(store: &Store, id: Option<&str>) -> Result<Option<Prompt>, Error> {
    let Some(id) = id else {
        return Ok(None);
    };
    Ok(store.prompts()?.into_iter().find(|p| p.id == id))
}

#[derive(Deserialize)]
struct Counted {
    conversation: String,
    model: String,
    /// the conversation's system prompt, as the page has it
    prompt: Option<String>,
}

/// `GET /turns/context?conversation=&model=&prompt=`: how full the conversation's shown branch
/// leaves the model's context, as a turn in it would count it ([`context::Use`]); while its reply is
/// written, how full that turn has it now. A conversation not saved yet has no messages.
async fn context_use(State(app): State<Arc<App>>, Query(counted): Query<Counted>) -> Response {
    let Counted {
        conversation,
        model,
        prompt,
    } = counted;
    let chat = conversation.clone();
    let stored = app
        .store
        .run(move |store| {
            store.not_in_bin(&conversation)?;
            let branch = match store.conversation(&conversation) {
                Ok((entry, mut messages)) => {
                    crate::store::branch(&mut messages, entry.leaf.as_deref())
                }
                Err(Error::Missing(_)) => Vec::new(),
                Err(error) => return Err(error),
            };
            let memories = memories::settings_for(store, &conversation, None)?;
            Ok((branch, prompt_text(store, prompt.as_deref())?, memories))
        })
        .await;
    let (branch, prompt, settings) = match stored {
        Ok(stored) => stored,
        Err(error) => return failure(error),
    };
    let ModelFacts {
        sees: pictures,
        context: size,
    } = ModelFacts::of(&app, &model).await;
    let given = memories::counted(&app, settings, &model, chat, &branch).await;
    let mut told = context::Use::of(&branch, &format!("{prompt}{given}"), size, pictures);
    // while a reply is written, what the model has before it now
    if let Some(now) = branch
        .last()
        .and_then(|m| app.turns.in_context(&m.id, &model))
    {
        told.used = now;
    }
    reply(StatusCode::OK, json!(told))
}

#[derive(Deserialize)]
struct Which {
    conversation: Option<String>,
}

/// The turns running: all, or the one in a conversation.
async fn running(State(app): State<Arc<App>>, Query(which): Query<Which>) -> Response {
    let turns: Vec<Value> = app
        .turns
        .turns
        .lock()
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
                    // (it can't be: the turn, which has the sender, is held here)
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
