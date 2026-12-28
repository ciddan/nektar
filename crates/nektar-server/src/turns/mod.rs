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
mod circles;
pub(crate) mod context;
mod events;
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

use answer::Stop;

use crate::App;
use crate::json::reply;
use crate::reasoning::{Effort, chat_level};
use crate::store::{
    Conversation, Error, MemoryLimits, Message, Prompt, Role, Skill, Steering, Store, now_ms,
};
use crate::store_routes::{check_page, failure};
pub use events::{End, Phase, TurnEvent};
use memories::Remembered;
use slots::Slots;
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
    fn idle(&self) -> bool {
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

    /// Forgets a turn that couldn't start.
    fn forget(&self, turn: &Turn) {
        self.turns.lock().retain(|t| t.id != turn.id);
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
#[derive(Deserialize, Serialize, Clone)]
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

/// The files the branch's messages name (`files`), each once, that the store has: the originals
/// the questions attached, those code wrote in earlier answers, the latest of each name, and
/// those downloaded. A file downloaded neither replaces nor is replaced by another of its name:
/// each is its own, and `/work/in` names them apart ([`crate::sandbox::in_names`]).
fn originals_in(store: &Store, branch: &[Message]) -> Vec<tools::Attached> {
    let mut originals: Vec<tools::Attached> = Vec::new();
    // the hashes among them of the files downloaded
    let mut downloaded: Vec<String> = Vec::new();
    let files = branch.iter().flat_map(|m| {
        let written = m.role == Role::Assistant;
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
        let from_web = file.get("url").is_some_and(Value::is_string);
        let Some(path) = store.attachment_path(hash).filter(|path| path.is_file()) else {
            continue;
        };
        let file = tools::Attached {
            name: name.to_owned(),
            hash: hash.to_owned(),
            path,
            written,
        };
        let replaces = |o: &tools::Attached| {
            written && !from_web && o.written && o.name == name && !downloaded.contains(&o.hash)
        };
        match originals.iter().position(replaces) {
            Some(k) => originals[k] = file,
            None => originals.push(file),
        }
        if from_web {
            downloaded.push(hash.to_owned());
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
    /// the conversation's system prompt, as written: its slots are filled in for the turn
    /// ([`filled_prompt`])
    prompt: String,
    /// the conversation's title, and the project it is in, for the prompt's slots
    title: String,
    project: Option<String>,
    /// what steers the reply suggestions, when the prompt has the model suggest replies
    suggest: Option<String>,
    skills: Vec<Skill>,
    chosen: Option<Skill>,
    /// Settings' "Running code" is on
    advanced: bool,
    /// Settings' Auto-compaction: a turn summarizes the older messages first when the context
    /// is too full
    auto_compact: bool,
    /// the originals of what the branch's questions attached
    originals: Vec<tools::Attached>,
    /// Settings' git hosts of the user's own, which the sandbox's repositories may be cloned
    /// from besides GitHub and GitLab
    git_hosts: Vec<String>,
    /// Settings' limits on the code one answer runs
    code_limits: tools::CodeLimits,
    /// Settings' "Workflow runs in one answer"
    image_runs: usize,
    /// Settings' rounds of searches and pages in one answer
    web_rounds: usize,
    /// Settings' image search: how many pictures, safe search, and looks at them
    image_search: tools::ImageSearching,
    /// the level the conversation asks its model to reason at, before it's clamped to what the
    /// model can do
    reasoning: Effort,
    /// the conversation's replies are read aloud as they're written
    speak: bool,
    /// Settings' limits on memories, where the conversation has them on
    memories: Option<MemoryLimits>,
}

/// Starts a turn: what it begins with is saved, and the reply (or the summary) is written by a
/// task of its own, which the page follows by the turn's id.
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
    let begun = match Begun::of(kind, question, reply_id, asked) {
        Ok(begun) => begun,
        Err(why) => return refused(why),
    };
    let turn = match app.turns.begin(kind, &conversation.id, begun.reply_id()) {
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
    let stored = app
        .store
        .run(move |store| stored_for(store, begun, conversation, skill))
        .await;
    let stored = match stored {
        Ok(stored) => stored,
        Err(error) => {
            app.turns.forget(&turn);
            return failure(error);
        }
    };
    let work = match stored.reply.clone() {
        Some(answer) => {
            let setup = reply_setup(&app, &turn, given, stored, answer, settings).await;
            tokio::spawn(run::run(app.clone(), turn.clone(), setup, None))
        }
        None => {
            let (pictures, size) = model_facts(&app, &settings.model).await;
            let memories = Remembered::of(
                &app,
                stored.memories,
                &settings.model,
                &conversation_id,
                &stored.branch,
            )
            .await;
            let summarize = summary::Summarize {
                prompt: filled_prompt(&app, &stored, &settings),
                memories,
                model: settings.model.clone(),
                size,
                pictures,
                auto: stored.auto_compact,
            };
            let branch = stored.branch;
            let cut = match summary_cut(kind, &branch, message, size, pictures) {
                Ok(cut) => cut,
                Err(why) => {
                    app.turns.forget(&turn);
                    return refused(why);
                }
            };
            let keep = kind == Kind::Compact;
            let job = summary::summary_turn(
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

/// What a reply is written from: what the store has for the turn, the reply `answer` as it was
/// saved at the start, and what its model is.
async fn reply_setup(
    app: &Arc<App>,
    turn: &Turn,
    given: String,
    stored: Stored,
    answer: Message,
    settings: TurnSettings,
) -> run::Setup {
    let (pictures, size) = model_facts(app, &settings.model).await;
    let memories = Remembered::of(
        app,
        stored.memories,
        &settings.model,
        &turn.conversation,
        &stored.branch,
    )
    .await;
    let summarize = summary::Summarize {
        prompt: filled_prompt(app, &stored, &settings),
        memories,
        model: settings.model.clone(),
        size,
        pictures,
        auto: stored.auto_compact,
    };
    let sandboxed = sandbox_for(
        app,
        turn,
        stored.advanced,
        stored.originals,
        stored.git_hosts,
        stored.code_limits,
    )
    .await;
    run::Setup {
        kind: turn.kind,
        conversation: turn.conversation.clone(),
        given,
        branch: stored.branch,
        reply: answer,
        skills: stored.skills,
        chosen: stored.chosen,
        settings,
        reasoning: stored.reasoning,
        suggest: stored.suggest,
        summarize,
        sandboxed,
        image_runs: stored.image_runs,
        web_rounds: stored.web_rounds,
        image_search: stored.image_search,
        speak: stored.speak.then(|| {
            let kokoro = app.kokoro_serve.settings();
            crate::speech::Voice {
                name: kokoro.voice().to_owned(),
                speed: kokoro.speed,
            }
        }),
    }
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

/// Begins a turn in the store, and reads what it is written with: the prompt, the skills, and
/// what Settings say of tools and compaction.
fn stored_for(
    store: &Store,
    begun: Begun,
    conversation: Conversation,
    chosen: Option<String>,
) -> Result<Stored, Error> {
    let chat = Chat::of(&conversation);
    let (branch, reply) = begun.save(store, conversation)?;
    stored_from(store, branch, reply, &chat, chosen)
}

/// What a turn takes of its conversation as the store or the page has it: its prompt, its
/// reasoning level, whether its replies are read aloud, and whether it has memories.
pub(super) struct Chat {
    id: String,
    prompt_id: Option<String>,
    reasoning: Option<Effort>,
    /// none: as the store has it
    speak: Option<bool>,
    /// none: as the store has it
    memories: Option<bool>,
}

impl Chat {
    pub(super) fn of(conversation: &Conversation) -> Self {
        Chat {
            id: conversation.id.clone(),
            prompt_id: conversation.prompt_id.clone(),
            reasoning: conversation.reasoning,
            speak: conversation.speak,
            memories: conversation.memories,
        }
    }
}

/// What a turn begun in the store is written with, of its branch and its reply.
fn stored_from(
    store: &Store,
    branch: Vec<Message>,
    reply: Option<Message>,
    chat: &Chat,
    chosen: Option<String>,
) -> Result<Stored, Error> {
    let prompt = prompt_of(store, chat.prompt_id.as_deref())?;
    let suggest = prompt.as_ref().and_then(suggest::steering);
    let prompt = prompt.map(|p| p.text).unwrap_or_default();
    let (title, project) = store.conversation_place(&chat.id)?;
    let settings = store.settings()?;
    let reasoning = chat_level(chat.reasoning, &settings);
    let speak = match chat.speak {
        Some(speak) => speak,
        None => store.speaks(&chat.id)?,
    };
    let memories = memories::limits_for(store, &chat.id, chat.memories)?;
    // Settings' skills turned off: those that come with Nektar, which can't be deleted
    let off: Vec<&str> = settings
        .get("skillsOff")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .collect();
    let mut skills = store.all_skills()?;
    skills.retain(|skill| !off.contains(&skill.id.as_str()));
    let skills = request::usable(skills);
    let chosen = chosen.and_then(|id| skills.iter().find(|s| s.id == id).cloned());
    // "Running code": on unless turned off; without Podman there's no sandbox all the same
    let advanced = settings.get("advancedTools") != Some(&Value::Bool(false));
    // on unless turned off
    let auto_compact = settings.get("autoCompact") != Some(&Value::Bool(false));
    let originals = if advanced {
        originals_in(store, &branch)
    } else {
        Vec::new()
    };
    let git_hosts = settings
        .get("gitHosts")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .map(str::trim)
        .filter(|h| !h.is_empty())
        .map(str::to_owned)
        .collect();
    let code_limits = tools::CodeLimits::from_settings(&settings);
    let image_runs = tools::image_runs(&settings);
    let web_rounds = tools::web_rounds(&settings);
    let image_search = tools::ImageSearching::from_settings(&settings);
    Ok(Stored {
        branch,
        reply,
        prompt,
        title,
        project,
        suggest,
        skills,
        chosen,
        advanced,
        auto_compact,
        originals,
        git_hosts,
        code_limits,
        image_runs,
        web_rounds,
        image_search,
        reasoning,
        speak,
        memories,
    })
}

/// The sandbox, for a reply written with Running code on, once it's built: with
/// the files attached, the conversation's repositories and packages, and the hosts the
/// repositories may be cloned from. An image that isn't there is built, for a later reply.
async fn sandbox_for(
    app: &Arc<App>,
    turn: &Turn,
    advanced: bool,
    originals: Vec<tools::Attached>,
    git_hosts: Vec<String>,
    limits: tools::CodeLimits,
) -> Option<tools::Sandboxed> {
    if !advanced || !app.sandbox.ready_or_build().await {
        return None;
    }
    let inventory = app.sandbox.inventory().await?;
    let repos = {
        let (app, conversation) = (app.clone(), turn.conversation.clone());
        tokio::task::spawn_blocking(move || app.repos.of(&conversation))
            .await
            .unwrap_or_default()
            .into_iter()
            .map(|(name, _)| name)
            .collect()
    };
    let packages = {
        let (app, conversation) = (app.clone(), turn.conversation.clone());
        tokio::task::spawn_blocking(move || app.packages.languages(&conversation))
            .await
            .unwrap_or_default()
            .into_iter()
            .map(|language| crate::packages::language_name(language).to_owned())
            .collect()
    };
    Some(tools::Sandboxed {
        inventory,
        originals,
        repos,
        git_hosts,
        packages,
        limits,
    })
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
            (Kind::Compact | Kind::Summary, ..) => Ok(Begun::Summary),
            (Kind::Event | Kind::Picture, ..) => Err("Only Nektar starts a turn of that kind."),
            _ => Err("The turn's messages are missing."),
        }
    }

    /// The id of the reply the turn writes; empty for a summary, which writes none.
    fn reply_id(&self) -> &str {
        match self {
            Begun::Send(_, answer) | Begun::Again(answer) | Begun::Event(_, answer) => &answer.id,
            Begun::Continue(reply) => reply,
            Begun::Summary => "",
        }
    }

    /// Saves what the turn begins with. Answers the branch shown, and the reply to write as it
    /// is saved.
    fn save(
        self,
        store: &Store,
        conversation: Conversation,
    ) -> Result<(Vec<Message>, Option<Message>), Error> {
        // the turn has begun: a chat binned before it is refused, and none is binned after it
        store.refuse_binned(&conversation.id)?;
        Ok(match self {
            Begun::Send(question, answer) => (
                store.start_turn(conversation, question, answer.clone())?,
                Some(answer),
            ),
            Begun::Again(answer) => (
                store.start_again(&conversation, answer.clone())?,
                Some(answer),
            ),
            Begun::Continue(reply) => {
                let (branch, reply) =
                    store.start_continue(&conversation, &reply, going_on::take_up)?;
                (branch, Some(reply))
            }
            Begun::Summary => {
                let (entry, mut messages) = store.conversation(&conversation.id)?;
                let branch = crate::store::branch(&mut messages, entry.leaf.as_deref());
                (branch, None)
            }
            Begun::Event(note, answer) => (
                store.add_event(&conversation.id, note, Some(answer.clone()))?,
                Some(answer),
            ),
        })
    }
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
        role: Role::Assistant,
        content: String::new(),
        body,
    }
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
            reply.body.insert("finish".into(), json!("error"));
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

/// The conversation's system prompt with its slots filled in for a turn written by
/// `settings.model` (slots.rs). The tools it names are those Settings give a turn, whatever this
/// one offers, so that the prompt, and the runner's cache of it, stay as they are from turn to
/// turn.
fn filled_prompt(app: &App, stored: &Stored, settings: &TurnSettings) -> String {
    if !stored.prompt.contains("{{") {
        return stored.prompt.clone();
    }
    let slots = Slots {
        model: settings.model.clone(),
        chat_title: stored.title.clone(),
        project: stored.project.clone(),
        web: settings.web,
        code: stored.advanced && app.sandbox.installed(),
        pictures: app.comfy_address().is_some(),
        ..Slots::now()
    };
    slots::fill(&stored.prompt, &slots)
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
            let limits = memories::limits_for(store, &conversation, None)?;
            Ok((branch, prompt_text(store, prompt.as_deref())?, limits))
        })
        .await;
    let (branch, prompt, limits) = match stored {
        Ok(stored) => stored,
        Err(error) => return failure(error),
    };
    let (pictures, size) = model_facts(&app, &model).await;
    let given = memories::counted(&app, limits, &model, chat, &branch).await;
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

/// Whether a model reads pictures, and its context in tokens: as `/v1/models` lists it, or as
/// `/health` has it for the model loaded.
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
        size = crate::routes::health_now(app)
            .await
            .filter(|health| health.model.as_deref() == Some(model))
            .map(|health| health.context_tokens)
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
