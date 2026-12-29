//! Routes for other apps, such as Loom: what they may rely on, and runs of a skill's ComfyUI
//! workflow, filled in with the values an app gives its slots, as the chat's `generate_image`
//! fills one for the model, and checked the same way. Every request brings an app's key, from
//! this machine too ([`crate::guards`]); an app sees and runs only the skills offered to it, and
//! follows only its own runs. They are written down in `docs/apps.md`, and a change an app would
//! notice raises [`VERSION`].
//!
//! - `GET /apps`: `{"version": 5, "app": "<its name>"}`.
//! - `GET /apps/workflows`: the workflows of the skills offered to the app, with their slots and
//!   what each takes as ComfyUI says, and the base models their LoRAs are for, as `find_loras`
//!   tells them; a workflow that can't run, with why.
//! - `GET /apps/loras`: the LoRAs LoraManager knows, those the user excludes left out, each with
//!   its title, base model, folder, trigger words, tags and usage tips.
//! - `POST /apps/pictures`: a picture's bytes, kept for a picture slot to take by the id it
//!   answers (see [`crate::app_pictures`]).
//! - `POST /apps/runs {"skill", "file", "slots"}`: fills the workflow and queues it in ComfyUI.
//!   `skill` is a skill's name or id; a picture slot takes the id of a picture the app sent.
//!   Answers `{"run", "slots"}`: the run's id, and the values set, the seeds Nektar picked among
//!   them.
//! - `GET /apps/runs/{run}/events`: server-sent events, from where the run is now until it ends:
//!   `{"state": "queued", "ahead"}`, `{"state": "running", "node", "steps"}`, `{"preview"}` (a
//!   data URL), and last `{"state": "done", "pictures"}`, `{"state": "failed", "error"}` or
//!   `{"state": "stopped"}`.
//! - `GET /apps/runs/{run}/pictures/{n}`: the run's `n`th picture.
//! - `POST /apps/runs/{run}/stop`: takes it off ComfyUI's queue, or interrupts it.
//!
//! A run is kept for [`KEPT`] after it ends, its pictures with it, in memory: the app fetches
//! them, and Nektar's chats don't see them.

use std::collections::HashMap;
use std::convert::Infallible;
use std::sync::Arc;
use std::time::{Duration, Instant};

use axum::Router;
use axum::body::{Body, Bytes, to_bytes};
use axum::extract::{Extension, Path, State};
use axum::http::{StatusCode, header};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use parking_lot::Mutex;
use serde_json::{Map, Value, json};
use tokio::sync::watch;
use tracing::Instrument;
use tracing::field::Empty;

use crate::App;
use crate::comfy::{self, JobState, Kind, Workflow};
use crate::fs_util::mime_for;
use crate::guards::CallerApp;
use crate::json::{error, reply};
use crate::page_limits::{AppPictureLimits, ImageLimits};
use crate::store::Skill;
use crate::telemetry::metrics;
use crate::turns::request::UsedSkill;
use crate::turns::tools::image::{fill_for_app, next_progress, previews_from};

/// The version of the routes here: raised when one changes in a way an app would notice.
pub const VERSION: u32 = 5;
/// How long a run is kept after it ends, for its pictures to be fetched.
pub const KEPT: Duration = Duration::from_secs(10 * 60);
/// The largest request to start a run.
const MAX_BODY: usize = 1 << 20;

pub fn router(app: Arc<App>) -> Router<Arc<App>> {
    Router::new()
        .route("/", get(version))
        .route("/workflows", get(workflows))
        .route("/loras", get(loras))
        .route("/pictures", post(put_picture))
        .route("/runs", post(start))
        .route("/runs/{run}/events", get(events))
        .route("/runs/{run}/pictures/{n}", get(picture))
        .route("/runs/{run}/stop", post(stop))
        .with_state(app)
}

/// The runs apps started, by id.
#[derive(Default)]
pub struct Runs {
    runs: Mutex<HashMap<String, Arc<Run>>>,
}

impl Runs {
    /// A run, if `caller` started it: another app's is not there for it.
    fn get(&self, id: &str, caller: &CallerApp) -> Option<Arc<Run>> {
        self.runs
            .lock()
            .get(id)
            .filter(|run| run.app == caller.id)
            .cloned()
    }
}

/// A run: the app that started it, how it goes, the stop its follower waits for, and the
/// pictures it made.
struct Run {
    app: String,
    news: watch::Sender<News>,
    stop: watch::Sender<bool>,
    pictures: Mutex<Vec<Picture>>,
}

struct Picture {
    mime: &'static str,
    bytes: Bytes,
}

/// How a run goes, as its events tell it.
#[derive(Clone, Default)]
struct News {
    state: RunState,
    /// jobs ahead of it in ComfyUI's queue
    ahead: Option<usize>,
    /// the node it is on, by its title
    node: Option<String>,
    /// the node's steps done, of so many
    steps: Option<[u64; 2]>,
    /// the latest preview, as a data URL, and how many there have been
    preview: Option<Arc<str>>,
    previews: u64,
    error: Option<String>,
    pictures: Vec<Value>,
}

#[derive(Clone, Copy, Default, PartialEq)]
enum RunState {
    #[default]
    Queued,
    Running,
    Done,
    Failed,
    Stopped,
}

impl News {
    fn is_over(&self) -> bool {
        matches!(
            self.state,
            RunState::Done | RunState::Failed | RunState::Stopped
        )
    }

    /// The event that says where the run is.
    fn event(&self) -> Value {
        match self.state {
            RunState::Queued => json!({"state": "queued", "ahead": self.ahead}),
            RunState::Running => {
                json!({"state": "running", "node": self.node, "steps": self.steps})
            }
            RunState::Done => json!({"state": "done", "pictures": self.pictures}),
            RunState::Failed => json!({"state": "failed", "error": self.error}),
            RunState::Stopped => json!({"state": "stopped"}),
        }
    }
}

async fn version(Extension(caller): Extension<CallerApp>) -> Response {
    reply(
        StatusCode::OK,
        json!({"version": VERSION, "app": caller.name}),
    )
}

/// The skills offered to `caller`.
async fn offered_skills(app: &App, caller: &CallerApp) -> Result<Vec<Skill>, Response> {
    let id = caller.id.clone();
    let found = app
        .store
        .run(move |store| {
            let offered = store
                .apps()?
                .into_iter()
                .find(|app| app.id == id)
                .map(|app| app.skills)
                .unwrap_or_default();
            let skills = store.all_skills()?;
            Ok(skills
                .into_iter()
                .filter(|skill| offered.contains(&skill.id))
                .collect())
        })
        .await;
    found.map_err(|why| error(StatusCode::INTERNAL_SERVER_ERROR, why.to_string()))
}

/// `GET /apps/workflows`.
async fn workflows(
    State(app): State<Arc<App>>,
    Extension(caller): Extension<CallerApp>,
) -> Response {
    let skills = match offered_skills(&app, &caller).await {
        Ok(skills) => skills,
        Err(refusal) => return refusal,
    };
    let base = app.comfy_address();
    let info = match &base {
        Some(base) => app.comfy.object_info(base).await,
        None => Err("ComfyUI's address isn't set in Settings".to_owned()),
    };
    // LoraManager's list, for the base models of the LoRAs a workflow's lists name
    let library = match &base {
        Some(base) if info.is_ok() => app.comfy.loras(base).await.ok(),
        _ => None,
    };
    let library = library.as_deref().map_or(&[][..], Vec::as_slice);
    let mut listed = Vec::new();
    for skill in &skills {
        for file in &skill.files {
            let Some(path) = app.store.attachment_path(&file.hash) else {
                continue;
            };
            let Ok(bytes) = tokio::fs::read(&path).await else {
                continue;
            };
            let info = info.as_deref().map_err(String::as_str);
            let Some(recognized) = comfy::recognize(&bytes, info) else {
                continue;
            };
            let mut entry = json!({"skill": skill.name, "skill_id": skill.id,
                                   "manual": skill.manual, "file": file.name});
            match recognized.and_then(|_| slots(&bytes, info)) {
                Ok(slots) => {
                    entry["slots"] = slots;
                    let bases = base_models(&bytes, info, &file.description, library);
                    entry["base_models"] = json!(bases);
                }
                Err(why) => entry["error"] = json!(why),
            }
            listed.push(entry);
        }
    }
    reply(
        StatusCode::OK,
        json!({"comfyui": info.is_ok(), "workflows": listed}),
    )
}

/// A workflow's slots: each one's name and the value the file has, and what it takes when
/// ComfyUI's nodes are known.
fn slots(bytes: &[u8], info: Result<&Value, &str>) -> Result<Value, String> {
    let workflow = Workflow::read(bytes)?;
    let kinds = match info {
        Ok(info) => Some(workflow.kinds(info)?),
        Err(_) => None,
    };
    let slots = workflow.slots.iter().enumerate().map(|(n, slot)| {
        let mut entry = json!({"name": slot.name, "default": slot.default});
        if let Some(kind) = kinds.as_ref().and_then(|kinds| kinds.get(n)) {
            entry["takes"] = json!(match kind {
                Kind::Picture => PICTURE_TAKES.to_owned(),
                kind => comfy::kind_text(kind),
            });
            entry["kind"] = kind_json(kind);
        }
        entry
    });
    Ok(Value::Array(slots.collect()))
}

/// The base models a workflow's LoRAs are for: its description's "Base model:" lines, else
/// those of the LoRAs its slots of LoRAs name, as LoraManager's `library` knows them. None when
/// it says none and has no such slot, or ComfyUI's nodes aren't known.
fn base_models(
    bytes: &[u8],
    info: Result<&Value, &str>,
    description: &str,
    library: &[comfy::LoraInfo],
) -> Vec<String> {
    let nominated = info
        .ok()
        .and_then(|info| {
            let workflow = Workflow::read(bytes).ok()?;
            let kinds = workflow.kinds(info).ok()?;
            workflow.nominated_loras(&kinds)
        })
        .unwrap_or_default();
    comfy::base_models(description, &nominated, library)
}

/// What a picture slot takes from an app, in words.
const PICTURE_TAKES: &str = "a picture, by the id POST /apps/pictures answered for it; left out, \
    its node is bypassed";

/// What a slot takes, for a program: its kind, and its bounds or choices.
fn kind_json(kind: &Kind) -> Value {
    match kind {
        Kind::Whole { min, max } => json!({"type": "whole", "min": min, "max": max}),
        Kind::Number { min, max } => json!({"type": "number", "min": min, "max": max}),
        Kind::Text => json!({"type": "text"}),
        Kind::YesNo => json!({"type": "yes_no"}),
        Kind::Choice(names) => json!({"type": "choice", "choices": names}),
        Kind::Loras(_) => json!({"type": "loras"}),
        Kind::Picture => json!({"type": "picture"}),
    }
}

/// `GET /apps/loras`.
async fn loras(State(app): State<Arc<App>>) -> Response {
    let Some(base) = app.comfy_address() else {
        return error(
            StatusCode::CONFLICT,
            "ComfyUI's address isn't set in Nektar's Settings.",
        );
    };
    let loras = match app.comfy.loras(&base).await {
        Ok(loras) => loras,
        Err(why) => return error(StatusCode::BAD_GATEWAY, why),
    };
    let listed: Vec<Value> = loras
        .iter()
        .filter(|lora| !lora.excluded)
        .map(|lora| {
            json!({"name": lora.name, "title": lora.title, "base_model": lora.base_model,
                   "folder": lora.folder, "trigger_words": lora.trigger_words,
                   "tags": lora.tags, "usage_tips": lora.usage_tips})
        })
        .collect();
    reply(StatusCode::OK, json!({"loras": listed}))
}

/// `POST /apps/pictures`: keeps the picture the body is, and answers its id and when it goes,
/// unless it is used or sent again first.
async fn put_picture(
    State(app): State<Arc<App>>,
    Extension(caller): Extension<CallerApp>,
    headers: axum::http::HeaderMap,
    body: Body,
) -> Response {
    let limits = AppPictureLimits::now(&app).await;
    let too_large = || {
        error(
            StatusCode::PAYLOAD_TOO_LARGE,
            format!(
                "The picture is larger than {} MB, the most Nektar takes (Settings → Apps).",
                limits.megabytes
            ),
        )
    };
    let said = headers
        .get(header::CONTENT_LENGTH)
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.parse::<u64>().ok());
    if said.is_some_and(|length| length > limits.most_bytes()) {
        return too_large();
    }
    let most = usize::try_from(limits.most_bytes()).unwrap_or(usize::MAX);
    let Ok(bytes) = to_bytes(body, most).await else {
        return too_large();
    };
    if bytes.is_empty() {
        return error(
            StatusCode::BAD_REQUEST,
            "Send the picture's bytes as the body.",
        );
    }
    match app.app_pictures.keep(&caller.id, bytes.to_vec()).await {
        Ok(id) => {
            let keep = i64::try_from(limits.keep().as_millis()).unwrap_or(i64::MAX);
            let expires = app.clock.now_ms().saturating_add(keep);
            reply(StatusCode::OK, json!({"picture": id, "expires": expires}))
        }
        Err(why) => error(StatusCode::BAD_REQUEST, why),
    }
}

/// `POST /apps/runs`.
async fn start(
    State(app): State<Arc<App>>,
    Extension(caller): Extension<CallerApp>,
    body: Body,
) -> Response {
    let Ok(body) = to_bytes(body, MAX_BODY).await else {
        return error(StatusCode::PAYLOAD_TOO_LARGE, "request too large");
    };
    let Ok(Value::Object(asked)) = serde_json::from_slice::<Value>(&body) else {
        return error(
            StatusCode::BAD_REQUEST,
            "Send {\"skill\", \"file\", \"slots\"} as JSON.",
        );
    };
    let text = |key: &str| asked.get(key).and_then(Value::as_str).map(str::trim);
    let (Some(skill), Some(file)) = (text("skill"), text("file")) else {
        return error(StatusCode::BAD_REQUEST, "Name the skill and its file.");
    };
    let values = match asked.get("slots") {
        Some(Value::Object(values)) => values.clone(),
        None | Some(Value::Null) => Map::new(),
        Some(_) => return error(StatusCode::BAD_REQUEST, "slots is an object of values."),
    };
    let Some(base) = app.comfy_address() else {
        return error(
            StatusCode::CONFLICT,
            "ComfyUI's address isn't set in Nektar's Settings.",
        );
    };
    // a skill not offered to the app is, for it, not there
    let skills = match offered_skills(&app, &caller).await {
        Ok(skills) => skills,
        Err(refusal) => return refusal,
    };
    let Some(skill) = find_skill(&skills, skill) else {
        return error(
            StatusCode::NOT_FOUND,
            format!("There is no skill \"{skill}\"."),
        );
    };
    let used = UsedSkill::of(skill, &HashMap::new());
    let Some(carried) = used.file(file) else {
        return error(
            StatusCode::NOT_FOUND,
            format!("The skill \"{}\" carries no file \"{file}\".", used.name),
        );
    };
    let id = crate::random_hex(16);
    // the run's span: under the request's, though it lasts past it
    let span = tracing::info_span!(
        "picture run",
        nektar.run.id = id.as_str(),
        nektar.app = caller.name.as_str(),
        nektar.workflow = carried.name.as_str(),
        comfy.prompt_id = Empty,
        nektar.outcome = Empty,
    );
    let traced = Traced {
        span: span.clone(),
        app: caller.name.clone(),
        workflow: carried.name.clone(),
        started: Instant::now(),
    };
    let prepared = prepare(&app, &base, carried, &values, &caller.id, &id);
    let prepared = prepared.instrument(tracing::info_span!(parent: &span, "prepare"));
    let (filled, following, prompt) = match prepared.await {
        Ok(prepared) => prepared,
        Err(refusal) => {
            span.record("nektar.outcome", "refused");
            return refusal;
        }
    };
    span.record("comfy.prompt_id", prompt.as_str());
    let settings = app.store.run(|store| store.settings()).await;
    let limit = ImageLimits::from_settings(&settings.unwrap_or_default()).time();
    let run = Arc::new(Run {
        app: caller.id.clone(),
        news: watch::Sender::new(News::default()),
        stop: watch::Sender::new(false),
        pictures: Mutex::new(Vec::new()),
    });
    app.app_runs.runs.lock().insert(id.clone(), run.clone());
    let queued = Queued {
        base,
        prompt,
        following,
        graph: filled.graph,
        limit,
    };
    let following = follow(app.clone(), id.clone(), run, queued, traced).instrument(span);
    tokio::spawn({
        let (app, id) = (app.clone(), id.clone());
        async move {
            following.await;
            tokio::time::sleep(KEPT).await;
            app.app_runs.runs.lock().remove(&id);
        }
    });
    reply(StatusCode::OK, json!({"run": id, "slots": filled.set}))
}

/// A run's workflow filled in and given to ComfyUI: the graph and the values set, what ComfyUI
/// says of the run as it goes, and its job's id there.
async fn prepare(
    app: &Arc<App>,
    base: &str,
    carried: &crate::turns::request::UsedFile,
    values: &Map<String, Value>,
    caller: &str,
    id: &str,
) -> Result<(comfy::Filled, Option<comfy::Following>, String), Response> {
    let filled = fill_for_app(app, base, carried, values, caller)
        .await
        .map_err(|why| error(StatusCode::BAD_REQUEST, why))?;
    let client_id = format!("nektar-app-{id}");
    // what ComfyUI says of the run as it goes: without it, only whether it is queued or done
    let following = app.comfy.follow(base, &client_id).await.ok();
    let prompt = app
        .comfy
        .submit(base, &filled.graph, &client_id, app.comfy_previews())
        .await
        .map_err(|why| error(StatusCode::BAD_GATEWAY, why))?;
    Ok((filled, following, prompt))
}

/// What telemetry is told of a run: its span, and its metrics' labels.
struct Traced {
    span: tracing::Span,
    app: String,
    workflow: String,
    started: Instant,
}

/// A run's time in ComfyUI's queue, then its time running, each a span of its own under the
/// run's; and when it began to run, as ComfyUI first said so.
struct Stages {
    queued: Option<tracing::Span>,
    running: Option<tracing::Span>,
    began: Arc<std::sync::OnceLock<Instant>>,
}

impl Stages {
    fn new() -> Self {
        Stages {
            queued: Some(tracing::info_span!("queued")),
            running: None,
            began: Arc::default(),
        }
    }

    /// The run is running: its wait in the queue ends.
    fn running(&mut self) {
        let _ = self.began.set(Instant::now());
        if self.queued.take().is_some() {
            self.running = Some(tracing::info_span!("running"));
        }
    }

    /// How long the run waited in ComfyUI's queue, once it ran.
    fn queue_wait(&self, started: Instant) -> Option<Duration> {
        Some(self.began.get()?.saturating_duration_since(started))
    }
}

/// A skill by its id, or by its name, case aside.
fn find_skill<'a>(skills: &'a [Skill], asked: &str) -> Option<&'a Skill> {
    let name = asked.to_lowercase();
    skills
        .iter()
        .find(|skill| skill.id == asked)
        .or_else(|| skills.iter().find(|s| s.name.trim().to_lowercase() == name))
}

/// A run ComfyUI was given: where, its job's id there, what its websocket says of it, and the
/// graph as it was filled in.
struct Queued {
    base: String,
    prompt: String,
    following: Option<comfy::Following>,
    graph: Map<String, Value>,
    /// how long it may take: Settings' "Time a workflow run may take", as for the chat's
    limit: Duration,
}

/// Follows a run until it ends, or is stopped, telling its events. (It is kept for [`KEPT`]
/// after.)
async fn follow(app: Arc<App>, id: String, run: Arc<Run>, queued: Queued, traced: Traced) {
    let Queued {
        base,
        prompt,
        mut following,
        graph,
        limit,
    } = queued;
    let previews = previews_from(&graph);
    let mut stages = Stages::new();
    let (tx, mut states) = tokio::sync::mpsc::unbounded_channel();
    let began = stages.began.clone();
    let waiting = app.comfy.wait(&base, &prompt, &graph, limit, move |state| {
        if !matches!(state, JobState::Queued { .. }) {
            let _ = began.set(Instant::now());
        }
        let _ = tx.send(state.clone());
    });
    tokio::pin!(waiting);
    let mut stop = run.stop.subscribe();
    let made = loop {
        if run.news.borrow().state == RunState::Running {
            stages.running();
        }
        tokio::select! {
            made = &mut waiting => break Some(made),
            Some(state) = states.recv() => run.news.send_modify(|news| match state {
                // (the websocket said it is running: a poll from before can't say otherwise)
                JobState::Queued { .. } if news.node.is_some() => {}
                JobState::Queued { ahead } => {
                    news.state = RunState::Queued;
                    news.ahead = Some(ahead);
                }
                _ => {
                    news.state = RunState::Running;
                    news.ahead = None;
                }
            }),
            Some((job, progress)) = next_progress(&mut following) => {
                if job != prompt {
                    continue;
                }
                run.news.send_modify(|news| match progress {
                    comfy::Progress::Preview(preview) => {
                        if preview.from == previews {
                            let url = format!("data:{};base64,{}", preview.mime, preview.data);
                            news.preview = Some(url.into());
                            news.previews += 1;
                        }
                    }
                    comfy::Progress::Node(node) => {
                        news.state = RunState::Running;
                        news.ahead = None;
                        news.node = Some(comfy::node_name(&graph, &node));
                        news.steps = None;
                    }
                    comfy::Progress::Steps { done, of } => {
                        news.state = RunState::Running;
                        news.steps = Some([done, of]);
                    }
                });
            }
            () = stopped(&mut stop) => {
                app.comfy.cancel(&base, &prompt).await;
                break None;
            }
        }
    };
    drop(following);
    trace_run(&traced, stages, made.as_ref());
    match made {
        None => run.news.send_modify(|news| news.state = RunState::Stopped),
        Some(Err(why)) => run.news.send_modify(|news| {
            news.state = RunState::Failed;
            news.error = Some(why);
        }),
        Some(Ok(made)) => {
            let mut listed = Vec::new();
            {
                let mut pictures = run.pictures.lock();
                for (n, picture) in made.into_iter().enumerate() {
                    let mime = mime_for(&picture.filename);
                    listed.push(json!({
                        "name": picture.filename, "mime": mime, "size": picture.bytes.len(),
                        "url": format!("/apps/runs/{id}/pictures/{n}"),
                    }));
                    pictures.push(Picture {
                        mime,
                        bytes: Bytes::from(picture.bytes),
                    });
                }
            }
            run.news.send_modify(|news| {
                news.state = RunState::Done;
                news.pictures = listed;
            });
        }
    }
    run.news.send_modify(|news| news.preview = None);
}

/// Tells telemetry how a run ended: `made`, as `follow` has it.
fn trace_run<T>(traced: &Traced, stages: Stages, made: Option<&Result<T, String>>) {
    let outcome = match made {
        None => "stopped",
        Some(Err(_)) => "failed",
        Some(Ok(_)) => "done",
    };
    let span = &traced.span;
    span.record("nektar.outcome", outcome);
    if outcome == "failed" {
        crate::telemetry::fail(span, "the run failed");
    }
    let queue_wait = stages.queue_wait(traced.started);
    drop(stages);
    let (app, workflow) = (&traced.app, &traced.workflow);
    metrics::picture_run(app, workflow, outcome, queue_wait, traced.started.elapsed());
}

/// Once the run is to stop.
async fn stopped(stop: &mut watch::Receiver<bool>) {
    if stop.wait_for(|stop| *stop).await.is_err() {
        std::future::pending::<()>().await;
    }
}

/// `GET /apps/runs/{run}/events`: where the run is now, then each change, until it ends.
async fn events(
    State(app): State<Arc<App>>,
    Extension(caller): Extension<CallerApp>,
    Path(id): Path<String>,
) -> Response {
    let Some(run) = app.app_runs.get(&id, &caller) else {
        return error(StatusCode::NOT_FOUND, "No such run.");
    };
    let follower = Follower {
        news: run.news.subscribe(),
        previews: 0,
        first: true,
        over: false,
    };
    let stream = futures_util::stream::unfold(follower, |mut follower| async move {
        if follower.over {
            return None;
        }
        if !follower.first && follower.news.changed().await.is_err() {
            return None;
        }
        follower.first = false;
        let news = follower.news.borrow_and_update().clone();
        let mut chunk = String::new();
        if news.previews != follower.previews {
            follower.previews = news.previews;
            if let Some(preview) = &news.preview {
                chunk += &sse(&json!({"preview": &**preview}));
            }
        }
        chunk += &sse(&news.event());
        follower.over = news.is_over();
        Some((Ok::<_, Infallible>(Bytes::from(chunk)), follower))
    });
    let mut response = Response::new(Body::from_stream(stream));
    let headers = response.headers_mut();
    headers.insert(
        header::CONTENT_TYPE,
        header::HeaderValue::from_static("text/event-stream"),
    );
    headers.insert(
        header::CACHE_CONTROL,
        header::HeaderValue::from_static("no-cache"),
    );
    response
}

/// A reader of a run's events: what it has been told.
struct Follower {
    news: watch::Receiver<News>,
    previews: u64,
    first: bool,
    over: bool,
}

fn sse(data: &Value) -> String {
    format!("data: {data}\n\n")
}

/// `GET /apps/runs/{run}/pictures/{n}`.
async fn picture(
    State(app): State<Arc<App>>,
    Extension(caller): Extension<CallerApp>,
    Path((id, n)): Path<(String, usize)>,
) -> Response {
    let Some(run) = app.app_runs.get(&id, &caller) else {
        return error(StatusCode::NOT_FOUND, "No such run.");
    };
    let pictures = run.pictures.lock();
    let Some(picture) = pictures.get(n) else {
        return error(StatusCode::NOT_FOUND, "No such picture.");
    };
    (
        [(header::CONTENT_TYPE, picture.mime)],
        picture.bytes.clone(),
    )
        .into_response()
}

/// `POST /apps/runs/{run}/stop`.
async fn stop(
    State(app): State<Arc<App>>,
    Extension(caller): Extension<CallerApp>,
    Path(id): Path<String>,
) -> Response {
    match app.app_runs.get(&id, &caller) {
        Some(run) => {
            run.stop.send_replace(true);
            StatusCode::NO_CONTENT.into_response()
        }
        None => error(StatusCode::NOT_FOUND, "No such run."),
    }
}
