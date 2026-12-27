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
//! - `GET /trainings`: the latest, the newest first
//! - `POST /trainings {"trainings": [{"file", "name", "overrides"}], "overrides"}`: puts them in
//!   the queue, all or none. `file` is a zip in the store, by its hash; the outer `overrides` go
//!   for each, and its own win. A 400 says all that is wrong, as `problems`. With a pod rented,
//!   it takes them; without one they wait. They never rent one.
//! - `POST /trainings/{id}/stop`

mod config;
mod set;

use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use axum::extract::{Path as UrlPath, Request, State};
use axum::http::StatusCode;
use axum::response::Response;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};

pub use self::config::{TRAINING_FOLDER, for_pod};
use self::set::{MAX_ZIP, Set, Zip};
use crate::App;
use crate::json::reply;
use crate::random_hex;
use crate::store::{Error, NewTraining, Store, Training, TrainingState};
use crate::store_routes::{failure, json_body, parse, result};

/// The most trainings asked for at once.
const MAX_ASKED: usize = 20;
/// How many `GET /trainings` answers.
const LISTED: u32 = 50;

#[derive(Deserialize)]
pub struct Asked {
    trainings: Vec<AskedTraining>,
    #[serde(default)]
    overrides: Map<String, Value>,
}

#[derive(Deserialize)]
struct AskedTraining {
    /// the zip's hash in the store
    file: String,
    name: Option<String>,
    #[serde(default)]
    overrides: Map<String, Value>,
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
}

impl From<Training> for TrainingView {
    fn from(training: Training) -> Self {
        Self {
            stopping: training.stop && training.state.is_on_pod(),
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

/// Checks trainings and puts them in the queue: all of them, or none. Answers their names.
pub async fn add(app: &Arc<App>, asked: Asked) -> Result<Vec<String>, NotAdded> {
    let now = app.clock.now_ms();
    let adding = app.clone();
    let added = tokio::task::spawn_blocking(move || {
        add_to(&adding.store, &adding.config.data_dir, &asked, now)
    });
    let names = added.await.map_err(Error::from)??;
    app.pods.nudge();
    Ok(names)
}

fn add_to(
    store: &Store,
    data_dir: &Path,
    asked: &Asked,
    now: i64,
) -> Result<Vec<String>, NotAdded> {
    if asked.trainings.is_empty() || asked.trainings.len() > MAX_ASKED {
        let why = format!("Ask for 1 to {MAX_ASKED} trainings at a time.");
        return Err(NotAdded::Problems(vec![why]));
    }
    let mut checked = Vec::new();
    let mut problems = Vec::new();
    for (i, training) in asked.trainings.iter().enumerate() {
        match check(store, training, &asked.overrides) {
            Ok(new) => checked.push((new, training)),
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
    if !problems.is_empty() {
        return Err(NotAdded::Problems(problems));
    }
    let keep = || {
        for (new, training) in &checked {
            keep_set(store, data_dir, &new.id, &training.file)?;
        }
        let new: Vec<NewTraining> = checked.iter().map(|(new, _)| copy(new)).collect();
        store.add_trainings(&new, now)
    };
    keep().map_err(|error| {
        for (new, _) in &checked {
            let _ = fs::remove_dir_all(folder(data_dir, &new.id));
        }
        NotAdded::Store(error)
    })
}

fn copy(new: &NewTraining) -> NewTraining {
    NewTraining {
        id: new.id.clone(),
        name: new.name.clone(),
        config: new.config.clone(),
        model: new.model.clone(),
        ..*new
    }
}

/// Reads a training's zip and checks all of it.
fn check(
    store: &Store,
    asked: &AskedTraining,
    overrides: &Map<String, Value>,
) -> Result<NewTraining, Vec<String>> {
    let one = |why: String| vec![why];
    let (_, file) = store
        .open_attachment(&asked.file)
        .map_err(|error| one(error.to_string()))?;
    let zip = read_most(file).map_err(one)?;
    let zip = Zip::open(&zip).map_err(one)?;
    let text = zip.config().map_err(one)?;
    let name = asked.name.as_deref();
    let config = config::prepare(&text, name, &[overrides, &asked.overrides]);
    // the set's problems too, by what a caption mostly ends in when the config can't say
    let (ext, default) = match &config {
        Ok(config) => (config.caption_ext.as_str(), config.has_default_caption),
        Err(_) => ("txt", false),
    };
    match (zip.set(ext, default), config) {
        (Ok(set), Ok(config)) => Ok(NewTraining {
            id: random_hex(16),
            name: config.name,
            config: config.config,
            model: config.model,
            pictures: set.pictures,
            excluded: set.excluded,
            steps: config.steps,
        }),
        (set, config) => {
            let mut problems = config.err().unwrap_or_default();
            problems.extend(set.err().unwrap_or_default());
            Err(problems)
        }
    }
}

fn read_most(file: fs::File) -> Result<Vec<u8>, String> {
    let mut bytes = Vec::new();
    let read = file.take(MAX_ZIP + 1).read_to_end(&mut bytes);
    read.map_err(|error| format!("The zip can't be read: {error}"))?;
    if bytes.len() as u64 > MAX_ZIP {
        return Err("The zip holds more than Nektar takes.".to_owned());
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

/// Deletes the sets kept for trainings that are over, or never got into the queue. For when the
/// server starts, as one being added has its set before it is in the store.
pub fn clear_sets(store: &Store, data_dir: &Path) -> Result<(), Error> {
    let kept = match fs::read_dir(data_dir.join("trainings")) {
        Ok(kept) => kept,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(error) => return Err(error.into()),
    };
    let live = store.live_trainings()?;
    for folder in kept {
        let folder = folder?;
        if !live.iter().any(|id| folder.file_name() == id.as_str()) {
            fs::remove_dir_all(folder.path())?;
        }
    }
    Ok(())
}

/// The set kept for a training in the queue, whose config is `config`, to send.
pub fn kept_set(data_dir: &Path, id: &str, config: &Value) -> Result<Set, String> {
    let file = fs::File::open(folder(data_dir, id).join("set.zip"))
        .map_err(|error| format!("Its set is no longer there: {error}"))?;
    let zip = read_most(file)?;
    let (ext, default) = config::captions(config);
    let set = Zip::open(&zip)?.set(&ext, default);
    set.map_err(|problems| problems.join(" "))
}

/// `GET /trainings`.
pub async fn trainings(State(app): State<Arc<App>>) -> Response {
    let latest = app.store.run(|store| store.trainings(LISTED)).await;
    let view = |all: Vec<Training>| all.into_iter().map(TrainingView::from).collect();
    result(latest.map(|all| -> Vec<TrainingView> { view(all) }))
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
    match add(&app, asked).await {
        Ok(names) => reply(StatusCode::OK, json!({"names": names})),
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
    if let Err(error) = stopped {
        return failure(error);
    }
    app.pods.nudge();
    trainings(State(app)).await
}
