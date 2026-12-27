//! Puts a LoRA that was trained among ComfyUI's, with one of its samples as its preview, and tells
//! LoraManager what it is, so that the chat's model finds it.
//!
//! The LoRAs' folder is the one LoraManager names, which has to be on this machine. Nothing there
//! is written over.
//!
//! - `GET /trainings/comfyui`: where a LoRA can go
//! - `POST /trainings/{id}/comfyui {"run", "name", "as", "root", "folder", "preview": {"run",
//!   "name"}}`: saves a checkpoint as `as` in `folder` of `root`; `preview` is one of the
//!   training's samples, or null
//! - `POST /trainings/{id}/comfyui/preview {"run", "name", "preview"}`: gives one saved before
//!   another preview

use std::fs;
use std::io;
use std::path::{Component, Path, PathBuf};
use std::sync::Arc;

use axum::extract::{Path as UrlPath, Request, State};
use axum::http::StatusCode;
use axum::response::Response;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::files::{Named, TrainingFiles, mime, run_folder, whats_there};
use crate::App;
use crate::json::reply;
use crate::serve_settings::read_runpod;
use crate::store::{FileKind, Training, TrainingFile};
use crate::store_routes::{failure, json_body, parse, result};

/// What LoraManager calls the base models trained on, by their Hugging Face repository.
const BASE_MODELS: [(&str, &str); 1] = [("krea/Krea-2-Raw", "Krea 2")];
/// What the files of a LoRA end in, besides its preview's.
const LORA_ENDINGS: [&str; 2] = ["safetensors", "metadata.json"];
const PREVIEW_ENDINGS: [&str; 4] = ["jpg", "jpeg", "png", "webp"];
/// The longest name, which has endings added to it: file systems take 255 bytes.
const MAX_NAME: usize = 200;
const NO_COMFYUI: &str = "ComfyUI's address isn't set in Settings.";

/// Where a LoRA can be put.
#[derive(Default, Serialize, ts_rs::TS)]
pub(crate) struct LoraPlaces {
    /// the folders LoraManager has its LoRAs in, as full paths
    roots: Vec<String>,
    /// the folders in those that have LoRAs in them
    pub(crate) folders: Vec<String>,
    /// the one Settings has for trained LoRAs; "": none, right in the root
    pub(crate) folder: String,
    /// why none can be put there now
    problem: Option<String>,
}

/// A checkpoint to be put into ComfyUI.
pub(crate) struct Saving {
    pub run: u32,
    pub file: String,
    pub name: String,
    /// none: LoraManager's first
    pub root: Option<String>,
    pub folder: String,
    /// the folder has to be there already
    pub known_folder: bool,
    pub preview: Option<Named>,
}

/// One that was.
#[derive(Debug)]
pub(crate) struct Saved {
    /// what the user should know of how it went
    pub notice: Option<String>,
}

/// What the page is told once one was.
#[derive(Serialize, ts_rs::TS)]
pub(crate) struct ComfySaved {
    #[serde(flatten)]
    files: TrainingFiles,
    notice: Option<String>,
}

/// `GET /trainings/comfyui`.
pub async fn places(State(app): State<Arc<App>>) -> Response {
    reply(StatusCode::OK, json!(lora_places(&app).await))
}

pub(crate) async fn lora_places(app: &Arc<App>) -> LoraPlaces {
    let mut places = LoraPlaces {
        folder: default_folder(app),
        ..LoraPlaces::default()
    };
    let asked = async {
        let base = app.comfy_address().ok_or(NO_COMFYUI)?;
        places.roots = app.comfy.lora_roots(&base).await?;
        places.folders = app.comfy.lora_folders(&base).await?;
        places.folders.retain(|folder| !folder.is_empty());
        let roots = places.roots.clone();
        // one is enough
        let usable = move || {
            let mut tried = roots.iter().map(|root| usable(root));
            let none = || Err("LoraManager has no folder of LoRAs.".to_owned());
            let first = tried.next().unwrap_or_else(none);
            first.or_else(|why| tried.find(Result::is_ok).unwrap_or(Err(why)))
        };
        let usable = tokio::task::spawn_blocking(usable).await;
        usable.map_err(|error| error.to_string())?
    };
    let asked: Result<(), String> = asked.await;
    places.problem = asked.err();
    places
}

fn default_folder(app: &App) -> String {
    let settings = app.config.config_file.as_deref().map(read_runpod);
    let settings = settings.and_then(Result::ok).unwrap_or_default();
    settings.lora_folder.unwrap_or_default()
}

/// Whether this process can put files in `root`; if not, why not.
fn usable(root: &str) -> Result<(), String> {
    if !Path::new(root).is_dir() {
        return Err(format!(
            "ComfyUI has its LoRAs in {root}, which isn't on the machine Nektar runs on. Save the \
             LoRA, and add it there yourself."
        ));
    }
    tempfile::tempfile_in(root)
        .map(drop)
        .map_err(|error| format!("Nektar can't write to ComfyUI's LoRAs in {root}: {error}"))
}

#[derive(Deserialize)]
struct SavingBody {
    run: u32,
    name: String,
    #[serde(rename = "as")]
    named: String,
    root: Option<String>,
    #[serde(default)]
    folder: String,
    preview: Option<Named>,
}

/// `POST /trainings/{id}/comfyui`.
pub async fn save_one(
    State(app): State<Arc<App>>,
    UrlPath(id): UrlPath<String>,
    request: Request,
) -> Response {
    let body: SavingBody = match json_body(request).await {
        Ok(bytes) => match parse(&bytes) {
            Ok(body) => body,
            Err(error) => return failure(error),
        },
        Err(response) => return response,
    };
    let saving = Saving {
        run: body.run,
        file: body.name,
        name: body.named,
        root: body.root,
        folder: body.folder,
        known_folder: false,
        preview: body.preview,
    };
    // on its own: it goes on when the page is closed meanwhile
    let saving = tokio::spawn({
        let (app, id) = (app.clone(), id.clone());
        async move { save(&app, &id, saving).await }
    });
    match saving.await.map_err(|error| error.to_string()).flatten() {
        Ok(Saved { notice }) => {
            let files = app.store.run(move |store| whats_there(store, &id)).await;
            result(files.map(|files| ComfySaved { files, notice }))
        }
        Err(why) => reply(StatusCode::CONFLICT, json!({"error": why})),
    }
}

#[derive(Deserialize)]
struct PreviewBody {
    run: u32,
    name: String,
    preview: Named,
}

/// `POST /trainings/{id}/comfyui/preview`.
pub async fn change_preview(
    State(app): State<Arc<App>>,
    UrlPath(id): UrlPath<String>,
    request: Request,
) -> Response {
    let body: PreviewBody = match json_body(request).await {
        Ok(bytes) => match parse(&bytes) {
            Ok(body) => body,
            Err(error) => return failure(error),
        },
        Err(response) => return response,
    };
    let changed = async {
        let (_, files) = read(&app, &id).await?;
        let lora = lora(&files, body.run, &body.name)?;
        let path = lora.comfy.as_deref().ok_or("It isn't in ComfyUI.")?;
        let base = app.comfy_address().ok_or(NO_COMFYUI)?;
        let sample = sample(&files, &body.preview)?;
        let from = run_folder(&app.config.data_dir, &id, sample.run).join(&sample.name);
        let picture = tokio::fs::read(from).await.map_err(|e| e.to_string())?;
        let named = (sample.name.as_str(), mime(&sample.name));
        app.comfy
            .replace_lora_preview(&base, path, named, picture)
            .await
    };
    let changed: Result<(), String> = changed.await;
    match changed {
        Ok(()) => reply(StatusCode::OK, json!({})),
        Err(why) => reply(StatusCode::CONFLICT, json!({"error": why})),
    }
}

/// A training, with its files that are here.
pub(crate) async fn read(
    app: &Arc<App>,
    id: &str,
) -> Result<(Training, Vec<TrainingFile>), String> {
    let id = id.to_owned();
    let read = app.store.run(move |store| {
        let all = store.all_trainings()?;
        let training = all.into_iter().find(|training| training.id == id);
        Ok((training, store.training_files(&id)?))
    });
    let (training, files) = read.await.map_err(|error| error.to_string())?;
    Ok((training.ok_or("There is no such training.")?, files))
}

fn lora<'a>(files: &'a [TrainingFile], run: u32, name: &str) -> Result<&'a TrainingFile, String> {
    let is =
        |file: &&TrainingFile| file.kind == FileKind::Lora && file.run == run && file.name == name;
    let found = files.iter().find(is);
    found.ok_or_else(|| "There is no such LoRA.".to_owned())
}

fn sample<'a>(files: &'a [TrainingFile], named: &Named) -> Result<&'a TrainingFile, String> {
    let is = |file: &&TrainingFile| {
        file.kind == FileKind::Sample && file.run == named.run && file.name == named.name
    };
    let found = files.iter().find(is);
    found.ok_or_else(|| "There is no such sample.".to_owned())
}

/// Puts a checkpoint into ComfyUI. An error means that nothing was put there.
pub(crate) async fn save(app: &Arc<App>, id: &str, saving: Saving) -> Result<Saved, String> {
    let base = app.comfy_address().ok_or(NO_COMFYUI)?;
    check_name(&saving.name)?;
    check_folder(&saving.folder)?;
    let (training, files) = read(app, id).await?;
    let found = lora(&files, saving.run, &saving.file)?;
    let from =
        |file: &TrainingFile| run_folder(&app.config.data_dir, id, file.run).join(&file.name);
    let preview = match &saving.preview {
        Some(named) => Some(from(sample(&files, named)?)),
        None => None,
    };
    let roots = app.comfy.lora_roots(&base).await?;
    let root = match &saving.root {
        Some(root) => roots.into_iter().find(|known| known == root),
        None => roots.into_iter().next(),
    };
    let placing = Placing {
        lora: from(found),
        preview,
        root: root.ok_or("LoraManager has no such folder of LoRAs.")?,
        folder: saving.folder.clone(),
        known_folder: saving.known_folder,
        name: saving.name.clone(),
    };
    let placed = tokio::task::spawn_blocking(move || place(&placing)).await;
    let path = placed.map_err(|error| error.to_string())??;

    // from here on it is there, whatever LoraManager says
    let (at, run, file) = (path.clone(), saving.run, saving.file.clone());
    let training_id = id.to_owned();
    let kept = app
        .store
        .run(move |store| store.training_file_in_comfy(&training_id, run, &file, &at));
    let mut notice = kept.await.err().map(|error| error.to_string());
    let config = {
        let id = id.to_owned();
        app.store.run(move |store| store.training_config(&id)).await
    };
    let config = config.unwrap_or_default();
    match tell(
        app,
        &base,
        &path,
        &saving.name,
        &training,
        &config,
        found.step,
    )
    .await
    {
        Ok(None) => {}
        Ok(Some(why)) => notice = Some(why),
        Err(why) => notice = Some(format!("The LoRA is in its folder, but {why}")),
    }
    app.comfy.forget(&base);
    Ok(Saved { notice })
}

/// Has LoraManager find a LoRA just put there, and tells it what it is. Answers what the user
/// should know of it.
async fn tell(
    app: &Arc<App>,
    base: &str,
    path: &str,
    name: &str,
    training: &Training,
    config: &Value,
    step: u32,
) -> Result<Option<String>, String> {
    app.comfy.scan_loras(base).await?;
    let named = app.comfy.loras_named(base, name).await?;
    if !named.iter().any(|at| at == path) {
        return Err("LoraManager doesn't list it.".to_owned());
    }
    let mut what = json!({
        "notes": format!(
            "Trained with Nektar: {}, step {step} of {}.",
            training.name, training.steps
        ),
    });
    let trigger = config["config"]["process"][0]["trigger_word"].as_str();
    if let Some(trigger) = trigger.map(str::trim).filter(|word| !word.is_empty()) {
        what["civitai"] = json!({"trainedWords": [trigger]});
    }
    let repo = config["config"]["process"][0]["model"]["name_or_path"].as_str();
    let known = BASE_MODELS.iter().find(|(of, _)| Some(*of) == repo);
    if let Some((_, base_model)) = known {
        what["base_model"] = json!(base_model);
    }
    app.comfy.describe_lora(base, path, what).await?;
    if known.is_none() {
        return Ok(Some(
            "Set its base model in LoraManager: Nektar doesn't know what LoraManager calls it, and \
             a chat finds LoRAs by it."
                .to_owned(),
        ));
    }
    let other = named.iter().find(|at| *at != path);
    Ok(other.map(|other| {
        format!(
            "Another LoRA has the same name, {other}: LoraManager's nodes can't tell them apart, so \
             rename one."
        )
    }))
}

struct Placing {
    lora: PathBuf,
    preview: Option<PathBuf>,
    root: String,
    folder: String,
    known_folder: bool,
    name: String,
}

/// Copies a LoRA with its preview into ComfyUI's folder, and answers its path as LoraManager
/// writes it.
fn place(placing: &Placing) -> Result<String, String> {
    let Placing { root, name, .. } = placing;
    usable(root)?;
    let folder = within(Path::new(root), &placing.folder)?;
    let shown = match placing.folder.as_str() {
        "" => root,
        folder => folder,
    };
    if placing.known_folder && !folder.is_dir() {
        return Err(format!("ComfyUI's LoRAs have no folder {shown}."));
    }
    let failed = |error: io::Error| format!("The LoRA couldn't be put in {shown}: {error}");
    fs::create_dir_all(&folder).map_err(failed)?;
    for ending in LORA_ENDINGS.iter().chain(&PREVIEW_ENDINGS) {
        let file = format!("{name}.{ending}");
        if folder.join(&file).symlink_metadata().is_ok() {
            return Err(format!("{shown} already has {file}: choose another name."));
        }
    }
    let lora = copied(&placing.lora, &folder).map_err(failed)?;
    // the preview first: LoraManager looks for it when it finds the LoRA
    let preview = match &placing.preview {
        Some(from) => {
            let ending = from.extension().and_then(|e| e.to_str()).unwrap_or("jpg");
            let to = folder.join(format!("{name}.{}", ending.to_lowercase()));
            let copy = copied(from, &folder).map_err(failed)?;
            copy.persist_noclobber(&to).map_err(|e| failed(e.error))?;
            Some(to)
        }
        None => None,
    };
    if let Err(error) = lora.persist_noclobber(folder.join(format!("{name}.safetensors"))) {
        if let Some(preview) = preview {
            let _ = fs::remove_file(preview);
        }
        return Err(failed(error.error));
    }
    let path = [root.trim_end_matches('/'), &placing.folder, name];
    let path: Vec<&str> = path.into_iter().filter(|part| !part.is_empty()).collect();
    Ok(format!("{}.safetensors", path.join("/")))
}

/// A copy of `from` in `folder`, under a name no one looks for, that goes away unless it is given
/// its own.
fn copied(from: &Path, folder: &Path) -> io::Result<tempfile::NamedTempFile> {
    use std::os::unix::fs::PermissionsExt;
    let mut copy = tempfile::Builder::new()
        .prefix(".nektar-")
        .suffix(".part")
        // ComfyUI may run as someone else; the umask has its say
        .permissions(fs::Permissions::from_mode(0o666))
        .tempfile_in(folder)?;
    io::copy(&mut fs::File::open(from)?, copy.as_file_mut())?;
    copy.as_file().sync_all()?;
    Ok(copy)
}

/// `folder` in `root`, with links followed: one that leads out of it isn't in it.
fn within(root: &Path, folder: &str) -> Result<PathBuf, String> {
    let root = root.canonicalize().map_err(|error| error.to_string())?;
    let path = root.join(folder);
    let there = path.ancestors().find(|at| at.exists()).unwrap_or(&root);
    match there.canonicalize() {
        Ok(real) if real.starts_with(&root) => Ok(path),
        Ok(_) => Err(format!("{folder} leads out of ComfyUI's LoRAs.")),
        Err(error) => Err(format!("{folder} can't be used: {error}")),
    }
}

/// Whether a file or a folder may have this name, anywhere.
fn is_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= MAX_NAME
        && !name.starts_with('.')
        && !name.ends_with('.')
        && name.trim() == name
        && !name
            .chars()
            .any(|c| c.is_control() || r#"/\:*?"<>|"#.contains(c))
}

fn check_name(name: &str) -> Result<(), String> {
    if is_name(name) {
        return Ok(());
    }
    Err(format!(
        "{name:?} can't be a LoRA's name: it is a file's name, without / \\ : * ? \" < > | and not \
         starting or ending with a dot or a space."
    ))
}

/// Whether `folder` can be one in ComfyUI's LoRAs, "" being their top one; if not, why not.
pub(crate) fn check_folder(folder: &str) -> Result<(), String> {
    let plain = Path::new(folder)
        .components()
        .all(|part| matches!(part, Component::Normal(_)));
    if folder.is_empty() || (plain && folder.split('/').all(is_name)) {
        return Ok(());
    }
    Err(format!(
        "{folder:?} can't be a folder of LoRAs: give it as krea 2/characters, from ComfyUI's LoRAs \
         folder."
    ))
}
