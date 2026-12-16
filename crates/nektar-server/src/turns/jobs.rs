//! Pictures ComfyUI makes in the background, while the chat goes on. When ComfyUI shares the GPU
//! side by side with the chat model, `generate_image` hands ComfyUI the job, adds a job here, and
//! answers the model at once (see `tools::image`); the reply ends and the user can write again.
//! The job follows ComfyUI as the turn would have, and keeps the reply's step up to date, in the
//! store and on its events.
//!
//! When the job ends, a note says so: a user message the model reads, put at the end of the
//! branch the reply was written on, which marks the conversation unread. For pictures made, and
//! a model that reads pictures, the server then starts a turn of its own after the note: Nektar's
//! look at them. Both wait for the runner: a turn being written, in any conversation, ends
//! first (see `watch_turn`).
//!
//! - `GET /jobs?conversation=`: the jobs not yet over, in a conversation or in all.
//! - `GET /jobs/{job}/events`: the job's step as it changes, its previews, `landed` when ComfyUI
//!   is done, and at the end the note, with the look's turn and reply, if there is one.
//! - `POST /jobs/{job}/stop` stops it in ComfyUI.
//! - `POST /jobs/{job}/skip`: the note goes without the look.
//!
//! A job doesn't outlive the server: one running when it stops is marked failed when it starts
//! again (`Store::fail_background_pictures`).

use std::sync::Arc;
use std::time::{Duration, Instant};

use axum::Router;
use axum::extract::{Path, Query, State};
use axum::http::{HeaderMap, StatusCode};
use axum::middleware;
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use parking_lot::Mutex;
use serde_json::{Map, Value, json};

use super::steps::{ImageStep, State as StepState, Step};
use super::{
    After, Begun, End, KEPT_FOR, Kind, Turn, TurnEvent, TurnSettings, Which, empty_reply,
    event_stream, model_facts, reply_setup, run, stored_for, watch_turn,
};
use crate::App;
use crate::json::reply;
use crate::store::{Message, Role, now_ms};
use crate::store_routes::check_page;

/// Most pictures a conversation may have being made in the background at once.
pub const IN_FLIGHT: usize = 4;
/// How often a job's step is saved as its progress changes, at most.
const SAVE_EVERY: Duration = Duration::from_secs(1);

/// Pictures being made in the background for step `at` of a reply.
pub struct Job {
    /// its events, as a turn's: `feed.conversation`, `feed.reply`, and its id
    pub feed: Arc<Turn>,
    pub at: usize,
    /// what the reply was written with: Nektar's look is written with them too
    pub settings: TurnSettings,
    now: Mutex<Now>,
}

struct Now {
    step: ImageStep,
    /// the files it added to the reply: the pictures
    files: Vec<Value>,
    saved: Option<Instant>,
    /// ComfyUI is done: the note waits for the runner
    landed: Option<Landed>,
    skip_look: bool,
    /// the note is in the conversation, and the look started, if there is one
    posted: bool,
}

/// How a job ended, for the note that says so.
pub struct Landed {
    /// what the model reads
    pub note: String,
    /// ok, err or stopped
    pub state: StepState,
    /// the pictures made
    pub pictures: Vec<String>,
}

impl Landed {
    /// Pictures were made, for Nektar to look at.
    fn has_pictures(&self) -> bool {
        self.state == StepState::Ok
    }
}

impl Job {
    pub fn new(
        conversation: &str,
        reply: &str,
        at: usize,
        step: ImageStep,
        settings: TurnSettings,
    ) -> Arc<Self> {
        Arc::new(Self {
            feed: Arc::new(Turn::new(Kind::Picture, conversation, reply)),
            at,
            settings,
            now: Mutex::new(Now {
                step,
                files: Vec::new(),
                saved: None,
                landed: None,
                skip_look: false,
                posted: false,
            }),
        })
    }

    /// The step as it is now, and the files the job added: on the reply's turn, if it is still
    /// being written, on the pages following the job, and in the store, at once when `save`
    /// says so, else at most once a second.
    pub async fn set_step(
        &self,
        app: &Arc<App>,
        step: ImageStep,
        files: Option<Vec<Value>>,
        save: bool,
    ) {
        let due = {
            let mut now = self.now.lock();
            now.step = step;
            if let Some(files) = files {
                now.files = files;
            }
            let due = save || now.saved.is_none_or(|saved| saved.elapsed() >= SAVE_EVERY);
            if due {
                now.saved = Some(Instant::now());
            }
            due.then(|| (now.step.clone(), now.files.clone()))
        };
        self.emit_step();
        let Some((step, files)) = due else {
            return;
        };
        let (conversation, id, at) = (
            self.feed.conversation.clone(),
            self.feed.reply.clone(),
            self.at,
        );
        let saved = app
            .store
            .run(move |store| {
                store.update_reply(&conversation, &id, |reply| {
                    put_step(reply, at, &step, &files);
                    true
                })
            })
            .await;
        if let Err(error) = saved {
            eprintln!("nektar: saving a picture's step: {error}");
        }
    }

    fn emit_step(&self) {
        let now = self.now.lock();
        self.feed.emit(TurnEvent::Step {
            reply: &self.feed.reply,
            at: self.at,
            step: Step::Image(&now.step),
            files: &now.files,
        });
    }

    /// ComfyUI is done: the note waits for the runner.
    pub fn land(&self, landed: Landed) {
        let look = landed.has_pictures();
        self.now.lock().landed = Some(landed);
        self.feed.emit(TurnEvent::Landed { look });
    }

    fn describe(&self) -> Value {
        let now = self.now.lock();
        let landed = now.landed.as_ref();
        json!({
            "job": self.feed.id,
            "conversation": self.feed.conversation,
            "reply": self.feed.reply,
            "at": self.at,
            "step": Step::Image(&now.step),
            "landed": landed.is_some(),
            "look": landed.is_some_and(Landed::has_pictures) && !now.skip_look,
        })
    }
}

/// Step `at` of `reply`, and the files that came with it, put in place: what a job has of it
/// is newer than what the reply's turn has.
fn put_step(reply: &mut Message, at: usize, step: &ImageStep, files: &[Value]) {
    if let Some(steps) = reply.body.get_mut("steps").and_then(Value::as_array_mut)
        && let Some(slot) = steps.get_mut(at)
    {
        *slot = json!(Step::Image(step));
    }
    if files.is_empty() {
        return;
    }
    let kept = reply.body.entry("files").or_insert_with(|| json!([]));
    if let Some(kept) = kept.as_array_mut() {
        for file in files {
            if !kept.iter().any(|k| k["hash"] == file["hash"]) {
                kept.push(file.clone());
            }
        }
    }
}

/// The jobs running, and those over a moment ago, for the pages to catch up with.
#[derive(Default)]
pub struct Jobs {
    jobs: Mutex<Vec<Arc<Job>>>,
    /// one at a time posts the notes that wait, so none is posted twice
    posting: tokio::sync::Mutex<()>,
}

impl Jobs {
    pub fn add(&self, job: Arc<Job>) {
        let mut jobs = self.jobs.lock();
        jobs.retain(|j| {
            let ended = j.feed.log.lock().ended;
            ended.is_none_or(|ended| ended.elapsed() < KEPT_FOR)
        });
        jobs.push(job);
    }

    fn get(&self, id: &str) -> Option<Arc<Job>> {
        self.jobs.lock().iter().find(|j| j.feed.id == id).cloned()
    }

    /// How many pictures are being made in the background in a conversation.
    pub fn making_in(&self, conversation: &str) -> usize {
        self.jobs
            .lock()
            .iter()
            .filter(|j| j.feed.conversation == conversation && j.now.lock().landed.is_none())
            .count()
    }

    /// The steps the jobs of `reply` have, newer than its own, and the files they added.
    pub fn merge_into(&self, reply: &mut Message) {
        let id = reply.id.clone();
        for job in self.jobs.lock().iter().filter(|j| j.feed.reply == id) {
            let now = job.now.lock();
            put_step(reply, job.at, &now.step, &now.files);
        }
    }

    /// The jobs whose notes wait for the runner, oldest first.
    fn waiting(&self) -> Vec<Arc<Job>> {
        self.jobs
            .lock()
            .iter()
            .filter(|j| {
                let now = j.now.lock();
                now.landed.is_some() && !now.posted
            })
            .cloned()
            .collect()
    }
}

/// Posts the notes that wait, while the runner is free: each with Nektar's look, if it has one,
/// which takes the runner until it ends (and then posts the next). (Boxed: the look's turn may
/// make pictures whose jobs post notes in turn.)
pub fn post_waiting(app: Arc<App>) -> futures_util::future::BoxFuture<'static, ()> {
    Box::pin(async move {
        let _posting = app.jobs.posting.lock().await;
        for job in app.jobs.waiting() {
            if !post_note(&app, &job).await {
                return;
            }
        }
    })
}

/// Posts a job's note, and starts the look; false when the runner is busy.
async fn post_note(app: &Arc<App>, job: &Arc<Job>) -> bool {
    let (note_text, state, pictures, skip_look) = {
        let now = job.now.lock();
        let Some(landed) = &now.landed else {
            return true;
        };
        (
            landed.note.clone(),
            landed.state,
            landed.pictures.clone(),
            now.skip_look,
        )
    };
    let conversation = job.feed.conversation.clone();
    let look =
        state == StepState::Ok && !skip_look && model_facts(app, &job.settings.model).await.0;
    let answer_id = look.then(|| crate::random_hex(32));
    // the runner, held while the note goes in, so no question goes in beside it
    let Ok(turn) = app.turns.begin(
        Kind::Event,
        &conversation,
        answer_id.as_deref().unwrap_or(""),
    ) else {
        return false;
    };

    let (id, from) = (conversation.clone(), job.feed.reply.clone());
    let end = app
        .store
        .run(move |store| {
            // with the runner held: a chat binned since doesn't hear of its pictures
            store.refuse_binned(&id)?;
            store.branch_end_from(&id, &from)
        })
        .await;
    let Ok(Some(end)) = end else {
        // the reply is gone, or its chat is in the bin, and the note with it
        app.turns.forget(&turn);
        finish(job, End::default());
        return true;
    };
    let created = now_ms();
    let mut body = Map::new();
    body.insert("event".into(), json!("picture"));
    body.insert("about".into(), json!(job.feed.reply));
    body.insert("step".into(), json!(job.at));
    body.insert("state".into(), json!(state));
    if !pictures.is_empty() {
        body.insert("images".into(), json!(pictures));
    }
    let note = Message {
        id: crate::random_hex(32),
        parent: Some(end),
        created,
        role: Role::User,
        content: note_text,
        body,
    };

    let Some(answer_id) = answer_id else {
        let (id, saved) = (conversation.clone(), note.clone());
        let posted = app
            .store
            .run(move |store| store.add_event(&id, saved, None))
            .await;
        app.turns.forget(&turn);
        match posted {
            Ok(_) => finish(job, End::note(&note)),
            Err(error) => {
                eprintln!("nektar: saving the note of a picture made: {error}");
                finish(job, End::default());
            }
        }
        return true;
    };

    // the look: a reply to the note, written as the reply that asked for the pictures was
    let answer = empty_reply(answer_id, &note.id, created + 1);
    let begun = Begun::Event(note.clone(), answer.clone());
    let stored = app
        .store
        .run(move |store| {
            let (entry, _) = store.conversation(&conversation)?;
            stored_for(store, begun, entry, None)
        })
        .await;
    let stored = match stored {
        Ok(stored) => stored,
        Err(error) => {
            eprintln!("nektar: starting the look at a picture made: {error}");
            app.turns.forget(&turn);
            finish(job, End::default());
            return true;
        }
    };
    let settings = job.settings.clone();
    let setup = reply_setup(app, &turn, String::new(), stored, answer.clone(), settings).await;
    let work = tokio::spawn(run::run(app.clone(), turn.clone(), setup));
    tokio::spawn(watch_turn(app.clone(), turn.clone(), work));
    finish(job, End::look(&note, &answer, &turn.id));
    true
}

/// The job's last event: no more follow.
fn finish(job: &Job, end: End) {
    job.now.lock().posted = true;
    job.feed.finish(end);
    job.feed.end();
}

pub fn router(app: Arc<App>) -> Router<Arc<App>> {
    Router::new()
        .route("/", get(listed))
        .route("/{job}/events", get(events))
        .route("/{job}/stop", post(stop))
        .route("/{job}/skip", post(skip))
        .layer(middleware::from_fn_with_state(app, check_page))
}

/// The jobs whose notes aren't in yet: all, or a conversation's.
async fn listed(State(app): State<Arc<App>>, Query(which): Query<Which>) -> Response {
    let jobs: Vec<Value> = app
        .jobs
        .jobs
        .lock()
        .iter()
        .filter(|j| !j.now.lock().posted)
        .filter(|j| {
            which
                .conversation
                .as_ref()
                .is_none_or(|c| *c == j.feed.conversation)
        })
        .map(|j| j.describe())
        .collect();
    reply(StatusCode::OK, json!(jobs))
}

async fn events(
    State(app): State<Arc<App>>,
    Path(id): Path<String>,
    Query(after): Query<After>,
    headers: HeaderMap,
) -> Response {
    match app.jobs.get(&id) {
        Some(job) => event_stream(job.feed.clone(), after, &headers),
        None => reply(StatusCode::NOT_FOUND, json!({"error": "No such job."})),
    }
}

async fn stop(State(app): State<Arc<App>>, Path(id): Path<String>) -> Response {
    match app.jobs.get(&id) {
        Some(job) => {
            job.feed.stop();
            StatusCode::NO_CONTENT.into_response()
        }
        None => reply(StatusCode::NOT_FOUND, json!({"error": "No such job."})),
    }
}

async fn skip(State(app): State<Arc<App>>, Path(id): Path<String>) -> Response {
    match app.jobs.get(&id) {
        Some(job) => {
            let landed = {
                let mut now = job.now.lock();
                now.skip_look = true;
                now.landed.is_some()
            };
            if landed {
                job.feed.emit(TurnEvent::Landed { look: false });
            }
            StatusCode::NO_CONTENT.into_response()
        }
        None => reply(StatusCode::NOT_FOUND, json!({"error": "No such job."})),
    }
}
