//! What trainings made, once it is here (runpod/fetch.rs), for the page: the checkpoints with
//! their sample pictures, to look at, save and choose from. Nothing is deleted but what the user
//! says.
//!
//! - `GET /trainings/{id}/files`: a training's files, and the prompts its samples were made with
//! - `GET /trainings/{id}/files/{run}/{name}`: one of them; with `?save=true`, to save
//! - `POST /trainings/{id}/files/delete {"files": [{"run", "name"}]}`: deletes these

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use axum::Router;
use axum::extract::{Path as UrlPath, Query, Request, State};
use axum::middleware;
use axum::response::Response;
use axum::routing::get;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::{folder, listed};
use crate::App;
use crate::guards::require_page_link;
use crate::store::{Error, FileKind, Files, Store, TrainingFile};
use crate::store_routes::{failure, json_body, parse, result, save_file, stored_file};

/// What the browser fetches itself, which can't send the page's header.
pub fn linked(app: Arc<App>) -> Router<Arc<App>> {
    Router::new()
        .route("/trainings/{id}/files/{run}/{name}", get(file))
        .layer(middleware::from_fn_with_state(app, require_page_link))
}

/// Where the files of a training's run are kept.
pub fn run_folder(data_dir: &Path, id: &str, run: u32) -> PathBuf {
    folder(data_dir, id).join(format!("run-{run}"))
}

#[derive(Serialize, ts_rs::TS)]
pub(crate) struct TrainingFiles {
    pub files: Vec<TrainingFile>,
    /// what its samples were made with, in the order of their numbers
    pub prompts: Vec<String>,
}

/// `GET /trainings/{id}/files`.
pub async fn files(State(app): State<Arc<App>>, UrlPath(id): UrlPath<String>) -> Response {
    result(app.store.run(move |store| whats_there(store, &id)).await)
}

/// A training's files, and the prompts of its samples.
pub(crate) fn whats_there(store: &Store, id: &str) -> Result<TrainingFiles, Error> {
    let mut files = store.training_files(id)?;
    for file in &mut files {
        // it may have been moved or deleted there since
        file.comfy.take_if(|path| !Path::new(path).exists());
    }
    Ok(TrainingFiles {
        prompts: prompts(&store.training_config(id)?),
        files,
    })
}

/// Which of the training's prompts a sample is of, from 0: `<time>__<step>_<prompt>.jpg`.
pub(crate) fn prompt_number(name: &str) -> Option<u32> {
    let (stem, _) = name.rsplit_once('.')?;
    stem.rsplit_once('_')?.1.parse().ok()
}

/// The prompts of a training's samples, by its config.
pub(crate) fn prompts(config: &Value) -> Vec<String> {
    let sample = &config["config"]["process"][0]["sample"];
    let list = |key: &str| sample[key].as_array().filter(|list| !list.is_empty());
    let all = list("samples").or_else(|| list("prompts"));
    all.map_or(&[][..], Vec::as_slice)
        .iter()
        .map(|one| one["prompt"].as_str().or(one.as_str()))
        .map(|prompt| prompt.unwrap_or_default().to_owned())
        .collect()
}

#[derive(Deserialize)]
struct How {
    #[serde(default)]
    save: bool,
}

async fn file(
    State(app): State<Arc<App>>,
    UrlPath((id, run, name)): UrlPath<(String, u32, String)>,
    Query(How { save }): Query<How>,
) -> Response {
    let data_dir = app.config.data_dir.clone();
    let opened = app.store.run(move |store| {
        // only what the store has a row of, by the name it has there
        let files = store.training_files(&id)?;
        let found = files
            .into_iter()
            .find(|file| file.run == run && file.name == name);
        let found = found.ok_or(Error::Missing("There is no such file."))?;
        let path = run_folder(&data_dir, &id, run).join(&found.name);
        if found.kind == FileKind::Sample && !save {
            return Ok((found, None, fs::read(path)?));
        }
        Ok((found, Some(fs::File::open(path)?), Vec::new()))
    });
    match opened.await {
        Ok((found, Some(file), _)) => save_file(&found.name, mime(&found.name), file, found.size),
        Ok((found, None, bytes)) => stored_file(mime(&found.name).to_owned(), bytes),
        Err(error) => failure(error),
    }
}

pub(super) fn mime(name: &str) -> &'static str {
    match name.rsplit_once('.').map(|(_, ending)| ending) {
        Some("jpg" | "jpeg") => "image/jpeg",
        Some("png") => "image/png",
        Some("webp") => "image/webp",
        _ => "application/octet-stream",
    }
}

#[derive(Deserialize)]
struct Deleting {
    files: Vec<Named>,
}

/// One of a training's files.
#[derive(Deserialize)]
pub(crate) struct Named {
    pub run: u32,
    pub name: String,
}

/// `POST /trainings/{id}/files/delete`.
pub async fn delete(
    State(app): State<Arc<App>>,
    UrlPath(id): UrlPath<String>,
    request: Request,
) -> Response {
    let Deleting { files } = match json_body(request).await {
        Ok(bytes) => match parse(&bytes) {
            Ok(deleting) => deleting,
            Err(error) => return failure(error),
        },
        Err(response) => return response,
    };
    let (data_dir, now) = (app.config.data_dir.clone(), app.clock.now_ms());
    let deleted = app.store.run(move |store| {
        let there = store.training_files(&id)?;
        let known = |named: &Named| {
            let mut there = there.iter();
            there.any(|file| file.run == named.run && file.name == named.name)
        };
        if !files.iter().all(known) {
            return Err(Error::Missing("There is no such file."));
        }
        for Named { run, name } in files {
            let folder = run_folder(&data_dir, &id, run);
            gone(fs::remove_file(folder.join(&name)))?;
            store.training_file_deleted(&id, run, &name, now)?;
        }
        Ok(())
    });
    match deleted.await {
        Ok(()) => listed(&app, None).await,
        Err(error) => failure(error),
    }
}

/// What was deleted already is as good as deleted now.
fn gone(removed: std::io::Result<()>) -> std::io::Result<()> {
    match removed {
        Err(error) if error.kind() != std::io::ErrorKind::NotFound => Err(error),
        _ => Ok(()),
    }
}

/// Clears the data folder of what no training needs any more: the sets of those that are over, what
/// was half fetched of those with nothing more to come, and the folders of those that never got into
/// the queue. What was fetched stays. For when the server starts, as a training being added has its
/// folder before it is in the store.
pub fn clear_folders(store: &Store, data_dir: &Path, now: i64) -> Result<(), Error> {
    store.end_orphan_asks(now)?;
    let kept = match fs::read_dir(data_dir.join("trainings")) {
        Ok(kept) => kept,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(error) => return Err(error.into()),
    };
    let trainings = store.all_trainings()?;
    for kept in kept {
        let kept = kept?;
        let known = trainings.iter().find(|t| kept.file_name() == t.id.as_str());
        let Some(training) = known else {
            fs::remove_dir_all(kept.path())?;
            continue;
        };
        if training.ended.is_none() {
            continue;
        }
        gone(fs::remove_file(kept.path().join("set.zip")))?;
        for run in fs::read_dir(kept.path())? {
            let run = run?;
            if training.files != Files::Some && run.file_type()?.is_dir() {
                for file in fs::read_dir(run.path())? {
                    let file = file?;
                    if file.file_name().to_string_lossy().ends_with(".part") {
                        gone(fs::remove_file(file.path()))?;
                    }
                }
            }
            // only an empty one goes
            let _ = fs::remove_dir(run.path());
        }
        let _ = fs::remove_dir(kept.path());
    }
    Ok(())
}
