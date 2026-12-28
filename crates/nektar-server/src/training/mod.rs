//! Training LoRAs: what is asked for, checked and put in the queue. The pod it is trained on is
//! rented, given the trainings and followed in `runpod/`.
//!
//! A training starts as a zip: the pictures with their captions, and AI Toolkit's config
//! ([`set`], [`config`]). All that can be wrong with it is looked for here, before a GPU costs
//! anything. The zip is kept in the data folder as `trainings/<id>/set.zip` until the training is
//! over, so that it still has its set when the chat it came from is gone.
//!
//! The routes, for the page only:
//!
//! - `GET /trainings`: the latest, the newest first; `?ask=`: those one call in a chat asked for
//! - `GET /trainings/paces`: how long trainings have taken on each GPU
//! - `POST /trainings {"trainings": [{"file", "name", "overrides"}], "overrides"}`: puts them in
//!   the queue, all or none. `file` is a zip in the store, by its hash; the outer `overrides` go
//!   for each, and its own win. A 400 says all that is wrong, as `problems`. With a pod rented,
//!   it takes them; without one they wait. They never rent one.
//! - `POST /trainings/{id}/stop`
//! - `POST /trainings/asks/{id}/approve {"rent": {"gpus", "cap_usd"}}`: the user approves what a
//!   chat asked for, and renting a pod for it, as `POST /runpod/pods` has it. `{"cap_usd"}`: for
//!   the pod there is, with a higher cap when one is given.
//! - `POST /trainings/asks/{id}/reject`
//! - `GET /trainings/notes?after=`: the notes put in chats since then, for the pages to show, and
//!   the time to ask from next
//!
//! A chat asks with the model's `train_loras` (`turns/tools/training.rs`). What it asks for waits
//! for the user's approval, unless a pod is rented that they fit on ([`Room`]).

pub mod comfy;
mod config;
pub mod files;
mod parts;
mod set;

use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use axum::extract::{Path as UrlPath, Query, Request, State};
use axum::http::StatusCode;
use axum::response::Response;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};

pub use self::config::{TRAINING_FOLDER, for_pod};
pub use self::files::{clear_folders, run_folder};
pub use self::set::too_large;
use self::set::{Set, Zip};
use crate::App;
use crate::json::reply;
use crate::random_hex;
use crate::runpod::{Approval, More, Room, room_for};
use crate::serve_settings::RunPodLimits;
use crate::store::{Approve, Ask, Error, Files, NewTraining, Store, Training, TrainingState};
use crate::store_routes::{failure, json_body, parse, result};

/// How many `GET /trainings` answers.
const LISTED: u32 = 50;

#[derive(Deserialize)]
pub struct Asked {
    pub trainings: Vec<AskedTraining>,
    #[serde(default)]
    pub overrides: Map<String, Value>,
}

#[derive(Deserialize)]
pub struct AskedTraining {
    /// the zip's hash in the store
    pub file: String,
    pub name: Option<String>,
    #[serde(default)]
    pub overrides: Map<String, Value>,
    /// what training goes on from is to be fetched too
    #[serde(default)]
    pub keep_optimizer: bool,
}

/// A training put in the queue.
pub struct Added {
    /// as asked for, or with a number when another had it
    pub name: String,
    pub steps: u32,
    pub pictures: u32,
    pub excluded: u32,
}

/// A training, for the page.
#[derive(Serialize, ts_rs::TS)]
#[ts(rename = "Training")]
pub(crate) struct TrainingView {
    id: String,
    name: String,
    state: TrainingState,
    step: u32,
    steps: u32,
    pictures: u32,
    /// the pictures the set leaves out
    excluded: u32,
    /// what AI Toolkit says it is doing
    info: String,
    /// told to stop, and not stopped yet
    stopping: bool,
    created: i64,
    started: Option<i64>,
    ended: Option<i64>,
    /// why it failed or was stopped
    why: Option<String>,
    /// the call in a chat it was asked for with
    ask: Option<String>,
    /// the checkpoints that are here, and the sample pictures
    loras: u32,
    samples: u32,
    /// what they and the optimizer take, in bytes
    bytes: u64,
    /// the training is over, and some of what it made is still on its pod
    coming: bool,
    /// the pod went with some of it
    lost: bool,
}

impl From<Training> for TrainingView {
    fn from(training: Training) -> Self {
        Self {
            stopping: training.stop && training.state.is_on_pod(),
            coming: training.is_coming(),
            lost: training.files == Files::Lost,
            loras: training.loras,
            samples: training.samples,
            bytes: training.bytes,
            id: training.id,
            name: training.name,
            state: training.state,
            step: training.step,
            steps: training.steps,
            pictures: training.pictures,
            excluded: training.excluded,
            info: training.info,
            created: training.created,
            started: training.started,
            ended: training.ended,
            why: training.why,
            ask: training.ask,
        }
    }
}

/// Why trainings weren't put in the queue.
pub enum NotAdded {
    /// what is wrong with them, a sentence each
    Problems(Vec<String>),
    Store(Error),
}

impl From<Error> for NotAdded {
    fn from(error: Error) -> Self {
        Self::Store(error)
    }
}

/// Checks trainings and puts them in the queue: all of them, or none. Those a chat asks for, by
/// `ask`, wait for the user's approval unless there is room for them, which is answered too.
pub async fn add(
    app: &Arc<App>,
    asked: Asked,
    ask: Option<Ask>,
) -> Result<(Vec<Added>, Room), NotAdded> {
    let checking = app.clone();
    let checked = tokio::task::spawn_blocking(move || {
        let limits = crate::runpod::settings(&checking.config).limits;
        let checked = check_all(&checking.store, &asked, &limits)?;
        Ok::<_, NotAdded>((checked, asked))
    });
    let (checked, asked) = checked.await.map_err(Error::from)??;
    let steps = checked.iter().map(|new| new.steps);
    let more = More {
        trainings: u32::try_from(checked.len()).unwrap_or(u32::MAX),
        steps: steps.fold(0, u32::saturating_add),
    };
    let room = room_for(app, more).await?;
    let state = match room {
        Room::Joins => TrainingState::Waiting,
        _ if ask.is_none() => TrainingState::Waiting,
        _ => TrainingState::Asked,
    };
    let (keeping, now) = (app.clone(), app.clock.now_ms());
    let added = tokio::task::spawn_blocking(move || {
        let files: Vec<&str> = asked.trainings.iter().map(|t| t.file.as_str()).collect();
        let (store, data_dir) = (&keeping.store, &keeping.config.data_dir);
        let keep = || {
            for (new, file) in checked.iter().zip(&files) {
                keep_set(store, data_dir, &new.id, file)?;
            }
            store.add_trainings(&checked, ask.as_ref(), state, now)
        };
        let names = keep().inspect_err(|_| {
            for new in &checked {
                let _ = fs::remove_dir_all(folder(data_dir, &new.id));
            }
        })?;
        let added = names.into_iter().zip(&checked).map(|(name, new)| Added {
            name,
            steps: new.steps,
            pictures: new.pictures,
            excluded: new.excluded,
        });
        Ok::<_, Error>(added.collect())
    });
    let added = added.await.map_err(Error::from)??;
    app.pods.nudge();
    Ok((added, room))
}

fn check_all(
    store: &Store,
    asked: &Asked,
    limits: &RunPodLimits,
) -> Result<Vec<NewTraining>, NotAdded> {
    let most = limits.trainings_asked;
    if asked.trainings.is_empty() || asked.trainings.len() > most as usize {
        let why = format!("Ask for 1 to {most} trainings at a time.");
        return Err(NotAdded::Problems(vec![why]));
    }
    let mut checked = Vec::new();
    let mut problems = Vec::new();
    for (i, training) in asked.trainings.iter().enumerate() {
        match check(store, training, &asked.overrides, limits) {
            Ok(new) => checked.push(new),
            Err(whys) => {
                // with more than one asked for, whose problem it is
                let whose = match (&training.name, asked.trainings.len()) {
                    (_, 1) => String::new(),
                    (Some(name), _) => format!("{name}: "),
                    (None, _) => format!("Training {}: ", i + 1),
                };
                problems.extend(whys.into_iter().map(|why| format!("{whose}{why}")));
            }
        }
    }
    if problems.is_empty() {
        Ok(checked)
    } else {
        Err(NotAdded::Problems(problems))
    }
}

/// Reads a training's zip and checks all of it.
fn check(
    store: &Store,
    asked: &AskedTraining,
    overrides: &Map<String, Value>,
    limits: &RunPodLimits,
) -> Result<NewTraining, Vec<String>> {
    let one = |why: String| vec![why];
    let (_, file) = store
        .open_attachment(&asked.file)
        .map_err(|error| one(error.to_string()))?;
    let zip = read_most(file, limits).map_err(one)?;
    let zip = Zip::open(&zip).map_err(one)?;
    let text = zip.config().map_err(one)?;
    let name = asked.name.as_deref();
    let config = config::prepare(&text, name, &[overrides, &asked.overrides]);
    // the set's problems too, by what a caption mostly ends in when the config can't say
    let (ext, default) = match &config {
        Ok(config) => (config.caption_ext.as_str(), config.has_default_caption),
        Err(_) => ("txt", false),
    };
    match (zip.set(ext, default, limits), config) {
        (Ok(set), Ok(config)) => Ok(NewTraining {
            id: random_hex(16),
            name: config.name,
            config: config.config,
            model: config.model,
            pictures: set.pictures,
            excluded: set.excluded,
            steps: config.steps,
            keep_optimizer: asked.keep_optimizer,
        }),
        (set, config) => {
            let mut problems = config.err().unwrap_or_default();
            problems.extend(set.err().unwrap_or_default());
            Err(problems)
        }
    }
}

fn read_most(file: fs::File, limits: &RunPodLimits) -> Result<Vec<u8>, String> {
    let mut bytes = Vec::new();
    let read = file.take(limits.set_bytes() + 1).read_to_end(&mut bytes);
    read.map_err(|error| format!("The zip can't be read: {error}"))?;
    if bytes.len() as u64 > limits.set_bytes() {
        return Err(too_large("The zip", limits.set_mb));
    }
    Ok(bytes)
}

/// Where a training's set is kept.
fn folder(data_dir: &Path, id: &str) -> PathBuf {
    data_dir.join("trainings").join(id)
}

fn keep_set(store: &Store, data_dir: &Path, id: &str, hash: &str) -> Result<(), Error> {
    let folder = folder(data_dir, id);
    fs::create_dir_all(&folder)?;
    let (_, mut file) = store.open_attachment(hash)?;
    let mut kept = fs::File::create(folder.join("set.zip"))?;
    std::io::copy(&mut file, &mut kept)?;
    kept.sync_all()?;
    Ok(())
}

/// The set kept for a training in the queue, whose config is `config`, to send.
pub fn kept_set(data_dir: &Path, id: &str, config: &Value) -> Result<Set, String> {
    let file = fs::File::open(folder(data_dir, id).join("set.zip"))
        .map_err(|error| format!("Its set is no longer there: {error}"))?;
    let limits = RunPodLimits::most();
    let zip = read_most(file, &limits)?;
    let (ext, default) = config::captions(config);
    let set = Zip::open(&zip)?.set(&ext, default, &limits);
    set.map_err(|problems| problems.join(" "))
}

#[derive(Deserialize)]
pub struct Which {
    ask: Option<String>,
}

/// `GET /trainings`.
pub async fn trainings(State(app): State<Arc<App>>, Query(which): Query<Which>) -> Response {
    listed(&app, which.ask).await
}

async fn listed(app: &Arc<App>, ask: Option<String>) -> Response {
    let found = app.store.run(move |store| match ask {
        Some(ask) => store.trainings_asked(&ask),
        None => store.trainings(LISTED),
    });
    let view = |all: Vec<Training>| all.into_iter().map(TrainingView::from).collect();
    result(found.await.map(|all| -> Vec<TrainingView> { view(all) }))
}

/// `GET /trainings/paces`.
pub async fn paces(State(app): State<Arc<App>>) -> Response {
    result(app.store.run(|store| store.training_paces()).await)
}

#[derive(Deserialize)]
struct Approving {
    /// a pod for them; none: the one there is
    rent: Option<Approval>,
    cap_usd: Option<u32>,
}

/// `POST /trainings/asks/{id}/approve`.
pub async fn approve(
    State(app): State<Arc<App>>,
    UrlPath(id): UrlPath<String>,
    request: Request,
) -> Response {
    let approving: Approving = match json_body(request).await {
        Ok(bytes) => match parse(&bytes) {
            Ok(approving) => approving,
            Err(error) => return failure(error),
        },
        Err(response) => return response,
    };
    let approve = match (approving.rent, approving.cap_usd) {
        (Some(approval), _) => approval.rental(&app).map(Approve::Rent),
        (None, cap) => cap
            .map_or(Ok(()), crate::runpod::check_cap)
            .map(|()| Approve::Join { cap_usd: cap }),
    };
    let approve = match approve {
        Ok(approve) => approve,
        Err(error) => return failure(error),
    };
    let now = app.clock.now_ms();
    let approved = app
        .store
        .run(move |store| store.approve_ask(&id, &approve, now))
        .await;
    settled(&app, approved).await
}

/// `POST /trainings/asks/{id}/reject`.
pub async fn reject(State(app): State<Arc<App>>, UrlPath(id): UrlPath<String>) -> Response {
    let now = app.clock.now_ms();
    let rejected = app.store.run(move |store| store.reject_ask(&id, now)).await;
    settled(&app, rejected).await
}

async fn settled(app: &Arc<App>, done: Result<(), Error>) -> Response {
    if let Err(error) = done {
        return failure(error);
    }
    app.pods.nudge();
    listed(app, None).await
}

#[derive(Deserialize)]
pub struct After {
    #[serde(default)]
    after: u64,
}

/// `GET /trainings/notes`.
pub async fn notes(State(app): State<Arc<App>>, Query(after): Query<After>) -> Response {
    reply(StatusCode::OK, app.arrived.after(after.after))
}

/// `POST /trainings`.
pub async fn ask(State(app): State<Arc<App>>, request: Request) -> Response {
    let asked = match json_body(request).await {
        Ok(bytes) => match parse(&bytes) {
            Ok(asked) => asked,
            Err(error) => return failure(error),
        },
        Err(response) => return response,
    };
    match add(&app, asked, None).await {
        Ok((added, _)) => {
            let names: Vec<String> = added.into_iter().map(|training| training.name).collect();
            reply(StatusCode::OK, json!({"names": names}))
        }
        Err(NotAdded::Problems(problems)) => reply(
            StatusCode::BAD_REQUEST,
            json!({"error": problems.join(" "), "problems": problems}),
        ),
        Err(NotAdded::Store(error)) => failure(error),
    }
}

/// `POST /trainings/{id}/stop`.
pub async fn stop(State(app): State<Arc<App>>, UrlPath(id): UrlPath<String>) -> Response {
    let now = app.clock.now_ms();
    let stopped = app
        .store
        .run(move |store| store.stop_training(&id, now))
        .await;
    settled(&app, stopped).await
}
