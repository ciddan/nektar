//! The picture tool: a loaded skill's ComfyUI workflow, filled in with what the model asks for
//! and run, its progress and previews shown in the reply as it goes. When ComfyUI shares the GPU
//! side by side with the chat model, it makes the pictures in the background, followed by a job
//! after the call has answered (see [`crate::turns::jobs`]).

use std::sync::Arc;
use std::time::{Duration, Instant};

use serde::Deserialize;
use serde_json::{Map, Value, json};
use sha2::Digest as _;

use super::RUN_TOOL;
use super::args::{object, text, yes};
use super::documents;
use super::family::no_tool;
use super::loras;
use super::outcome::{CanFail, Failure, Outcome, failed};
use super::shared::Calling;
use super::skills::{file_bytes, loaded_file};
use crate::comfy::{self, JobState, Workflow};
use crate::page_limits::{AppPictureLimits, ImageLimits};
use crate::turns::answer::{Stop, Stopped, stopped};
use crate::turns::jobs::{self, Job, Landed};
use crate::turns::reply::Reply;
use crate::turns::request::{
    LABEL_LENGTH, Picture, QUEUED, UsedFile, UsedSkill, count_pictures, picture_label,
};
use crate::turns::steps::{ImageStep, State, Step};
use crate::turns::{Phase, TurnSettings};
use crate::{App, preview, sandbox};

impl ImageLimits {
    /// How long one workflow run may take.
    pub(crate) fn time(self) -> Duration {
        Duration::from_secs(self.minutes * 60)
    }
}

/// What the model is told when it calls for pictures while it looks at those it made.
const NO_PICTURES_NOW: &str = "Don't make pictures now: tell the user how those you made came \
    out. They ask for others if they want them.";

/// What a call of the image tool gives.
#[derive(Default, Deserialize)]
#[serde(default)]
pub(super) struct ImageArgs {
    #[serde(deserialize_with = "text")]
    skill: String,
    #[serde(deserialize_with = "text")]
    file: String,
    /// a value for each slot to set, by its name
    #[serde(deserialize_with = "object")]
    pub(super) slots: Map<String, Value>,
    /// the reply waits for the pictures
    #[serde(deserialize_with = "yes")]
    wait: bool,
}

/// Runs the workflow a call names, with a step in the reply for it; the pictures are kept in the
/// store and named on the reply (`files`). Answers what the model is given and the pictures'
/// hashes; stops the job when the user stops the turn. When ComfyUI shares the GPU side by side
/// and the model doesn't wait, ComfyUI makes them in the background, followed by a job, and the
/// call answers at once.
pub(super) async fn generate_image(
    at: &mut Calling<'_>,
    asked: &ImageArgs,
    images: &mut ImageRuns,
) -> Result<(Outcome, Vec<String>), Stopped> {
    let (app, call, reply, stop) = (at.app, at.call, &mut *at.reply, &mut at.stop);
    let shared = &mut *at.shared;
    let (loaded, in_chat) = (&shared.loaded, &mut shared.in_chat);
    let Some(base) = &shared.comfy else {
        return Ok((no_tool(&call.name), Vec::new()));
    };
    let ImageArgs {
        skill,
        file,
        slots: values,
        wait,
    } = asked;
    let mut step = ImageStep::asked(skill, file, values.clone());
    let at = reply.add_step(Step::Image(step.clone()));

    if images.looking {
        return Ok(not_made(reply, at, step, NO_PICTURES_NOW));
    }
    if let Some(why) = images.used_up() {
        return Ok(not_made(reply, at, step, Failure::past_limit(why)));
    }
    let background = images.background && !wait;
    if background && let Some(why) = images.full(app.jobs.making_in(&reply.conversation)) {
        return Ok(not_made(reply, at, step, why));
    }
    let givable = Givable {
        conversation: &reply.conversation,
        pictures: in_chat,
    };
    let filled = match fill_workflow(app, base, loaded, (skill, file), values, &givable).await {
        Ok(filled) => filled,
        Err(why) => return Ok(not_made(reply, at, step, why)),
    };
    images.runs += 1;
    if let Ok((used, carried)) = loaded_file(loaded, skill, file) {
        step.skill = used.name.clone();
        step.file = carried.name.clone();
    }
    step.slots = filled.set.clone();
    step.state = State::Queued;
    step.started = Some(crate::store::now_ms());
    if background {
        step.background = Some(true);
    } else if images.background {
        // it could have been made in the background: the model waited for it
        step.waited = Some(true);
    }
    reply.set_step(at, Step::Image(step.clone()));
    reply.save().await;
    if !background {
        reply.phase(Phase::Generating);
    }
    // what ComfyUI says of the job as it runs: the node, and the sampler's steps
    let following = match app.comfy.follow(base, &reply.message.id).await {
        Ok(following) => Some(following),
        Err(why) => {
            tracing::warn!("following the picture's progress: {why}");
            None
        }
    };
    let id = match app
        .comfy
        .submit(base, &filled.graph, &reply.message.id, app.comfy_previews())
        .await
    {
        Ok(id) => id,
        Err(why) => return Ok(not_made(reply, at, step, why)),
    };

    let comfy = Queued {
        base: base.to_owned(),
        id,
        following,
        filled,
        limit: images.limits.time(),
    };
    if background {
        let settings = images.settings.clone();
        let job = Job::new(
            &reply.conversation,
            &reply.message.id,
            at,
            step.clone(),
            settings,
        );
        app.jobs.add(job.clone());
        reply.set_step(at, Step::Image(step.clone()));
        tokio::spawn(run_job(app.clone(), job, comfy, step));
        return Ok((QUEUED.to_owned().into(), Vec::new()));
    }
    make_in_reply(app, reply, comfy, (at, step), stop, in_chat).await
}

/// Follows a job ComfyUI has until its pictures are made, in the reply, and keeps them: what
/// the model is told of them, and their hashes.
async fn make_in_reply(
    app: &Arc<App>,
    reply: &mut Reply,
    mut comfy: Queued,
    (at, mut step): (usize, ImageStep),
    stop: &mut Stop,
    // the pictures in the conversation that a run may be handed
    in_chat: &mut Vec<Picture>,
) -> Result<(Outcome, Vec<String>), Stopped> {
    let started = Instant::now();
    let made = follow_comfy(
        app,
        &mut Sink::Reply(reply),
        &mut comfy,
        at,
        &mut step,
        stop,
    )
    .await?;
    let made = match made {
        Ok(made) => made,
        Err(why) => return Ok(not_made(reply, at, step, why)),
    };
    let seconds = started.elapsed().as_secs_f64();
    let kept = keep_pictures(app, made).await;
    let mut files = reply.field("files");
    files.extend(kept.files);
    reply.set("files", json!(files));
    // a later run in this answer may be handed them
    in_chat.extend(kept.hashes.iter().map(|hash| Picture {
        hash: hash.clone(),
        name: None,
    }));
    step.state = State::Ok;
    step.pictures = Some(kept.hashes.clone());
    step.seconds = Some((seconds * 10.0).round() / 10.0);
    reply.set_step(at, Step::Image(step.clone()));
    reply.save().await;

    let answer = format!(
        "Made {} with {} in {:.0} s, shown to the user in your reply:\n{}\nSlots set: {}.",
        count_pictures(kept.hashes.len()),
        step.file,
        seconds,
        kept.lines.join("\n"),
        slots_set(&comfy.filled),
    );
    Ok((answer.into(), kept.hashes))
}

/// The slots a run set, as the model is told them.
fn slots_set(filled: &comfy::Filled) -> String {
    let set: Vec<String> = filled
        .set
        .iter()
        .map(|(name, value)| format!("{name} = {value}"))
        .collect();
    if set.is_empty() {
        "none".to_owned()
    } else {
        set.join(", ")
    }
}

/// A job ComfyUI was given, and what follows it.
struct Queued {
    /// ComfyUI's address
    base: String,
    /// the job's id there
    id: String,
    /// what ComfyUI's websocket says of it as it runs, while that is open
    following: Option<comfy::Following>,
    /// the workflow as it was filled in
    filled: comfy::Filled,
    /// how long it may take
    limit: Duration,
}

/// Where a picture being made shows how it goes: on the reply being written, or, made in the
/// background, on its job.
enum Sink<'a> {
    Reply(&'a mut Reply),
    Job(&'a Arc<App>, &'a Job),
}

impl Sink<'_> {
    /// The step as it is now; saved at once with `now`, else in time.
    async fn step(&mut self, at: usize, step: &ImageStep, now: bool) {
        match self {
            Sink::Reply(reply) => {
                reply.set_step(at, Step::Image(step.clone()));
                if now {
                    reply.save().await;
                } else {
                    reply.save_in_time().await;
                }
            }
            Sink::Job(app, job) => job.set_step(app, step.clone(), None, now).await,
        }
    }

    fn preview(&self, preview: Option<(usize, &str)>) {
        match self {
            Sink::Reply(reply) => reply.turn.show_preview(preview),
            Sink::Job(_, job) => job.feed.show_preview(preview),
        }
    }
}

/// Follows ComfyUI's job until it ends, keeping `step` up to date in `sink`, and stops it if the
/// user stops it. Answers the pictures made, or why there are none.
async fn follow_comfy(
    app: &Arc<App>,
    sink: &mut Sink<'_>,
    comfy: &mut Queued,
    at: usize,
    step: &mut ImageStep,
    stop: &mut Stop,
) -> Result<Result<Vec<comfy::Made>, String>, Stopped> {
    let Queued {
        base,
        id,
        following,
        filled,
        limit,
    } = comfy;
    let graph = &filled.graph;
    let previews_from = previews_from(graph);
    let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
    let waiting = app.comfy.wait(base, id, graph, *limit, move |state| {
        let _ = tx.send(state.clone());
    });
    tokio::pin!(waiting);
    let made = loop {
        tokio::select! {
            made = &mut waiting => break made,
            Some(state) = rx.recv() => {
                match state {
                    // (the websocket said it is running: a poll from before can't say otherwise)
                    JobState::Queued { .. } if step.node.is_some() => continue,
                    JobState::Queued { ahead } => {
                        step.state = State::Queued;
                        step.ahead = Some(ahead);
                    }
                    _ => {
                        step.state = State::Running;
                        step.ahead = None;
                    }
                }
                sink.step(at, step, true).await;
            }
            Some((job, progress)) = next_progress(following) => {
                if job != *id {
                    continue;
                }
                if let comfy::Progress::Preview(preview) = progress {
                    if preview.from == previews_from {
                        let src = format!("data:{};base64,{}", preview.mime, preview.data);
                        sink.preview(Some((at, &src)));
                    }
                    continue;
                }
                step.state = State::Running;
                step.ahead = None;
                match progress {
                    comfy::Progress::Node(node) => {
                        step.node = Some(comfy::node_name(graph, &node));
                        step.progress = None;
                    }
                    comfy::Progress::Steps { done, of } => step.progress = Some([done, of]),
                    comfy::Progress::Preview(_) => {}
                }
                // a node is news to a page that reloads; a step of one is soon old
                let now = step.progress.is_none();
                sink.step(at, step, now).await;
            }
            why = stopped(stop) => {
                sink.preview(None);
                app.comfy.cancel(base, id).await;
                step.state = State::Stopped;
                step.no_longer_running();
                sink.step(at, step, false).await;
                return Err(why);
            }
        }
    };
    *following = None;
    sink.preview(None);
    step.no_longer_running();
    Ok(made)
}

/// Pictures made, kept in the store: as the reply names them (`files`), their hashes, and a line
/// for each to tell the model.
pub(super) struct Kept {
    pub(super) files: Vec<Value>,
    pub(super) hashes: Vec<String>,
    pub(super) lines: Vec<String>,
}

pub(super) async fn keep_pictures(app: &Arc<App>, made: Vec<comfy::Made>) -> Kept {
    let mut kept = Kept {
        files: Vec::new(),
        hashes: Vec::new(),
        lines: Vec::new(),
    };
    for picture in made {
        let mime = sandbox::mime_for(&picture.filename);
        let size = picture.bytes.len();
        let dimensions = preview::size(std::io::Cursor::new(&picture.bytes));
        let bytes = picture.bytes;
        let stored = app
            .store
            .run(move |store| {
                let hash = store.upload(mime, &bytes)?;
                // made now, so that it is there when the reply shows it
                if let Err(error) = store.preview(&hash) {
                    tracing::warn!("no preview of {hash}: {error}");
                }
                Ok(hash)
            })
            .await;
        let hash = match stored {
            Ok(hash) => hash,
            Err(error) => {
                tracing::warn!(target: crate::telemetry::LOCAL,
                    "keeping {}: {error}",
                    picture.filename
                );
                continue;
            }
        };
        kept.files
            .push(json!({"name": picture.filename, "hash": hash, "mime": mime, "size": size}));
        kept.lines.push(match dimensions {
            Some((width, height)) => format!(
                "- {}: {} ({width}×{height})",
                picture_label(&hash),
                picture.filename
            ),
            None => format!("- {}: {}", picture_label(&hash), picture.filename),
        });
        kept.hashes.push(hash);
    }
    kept
}

/// A picture made in the background: ComfyUI followed until it is done, the reply's step kept
/// up to date, and then the note that says how it went waits for the runner (see
/// [`crate::turns::jobs`]).
async fn run_job(app: Arc<App>, job: Arc<Job>, mut comfy: Queued, mut step: ImageStep) {
    let mut stop = job.feed.stopping();
    let started = Instant::now();
    let file = step.file.clone();
    let mut sink = Sink::Job(&app, &job);
    let made = follow_comfy(&app, &mut sink, &mut comfy, job.at, &mut step, &mut stop).await;
    let landed = match made {
        Err(_) => Landed {
            note: format!("(Nektar: the user stopped the pictures you queued with {file}.)"),
            state: State::Stopped,
            pictures: Vec::new(),
        },
        Ok(Err(why)) => {
            step.fail(why.clone());
            Landed {
                note: format!(
                    "(Nektar: the pictures you queued with {file} couldn't be made: {why})"
                ),
                state: State::Err,
                pictures: Vec::new(),
            }
        }
        Ok(Ok(made)) => {
            let seconds = started.elapsed().as_secs_f64();
            let kept = keep_pictures(&app, made).await;
            step.state = State::Ok;
            step.pictures = Some(kept.hashes.clone());
            step.seconds = Some((seconds * 10.0).round() / 10.0);
            job.set_step(&app, step, Some(kept.files), true).await;
            let one = kept.hashes.len() == 1;
            let (made, are, it, how) = if one {
                ("picture".to_owned(), "is", "it", "it came")
            } else {
                (
                    count_pictures(kept.hashes.len()),
                    "are",
                    "them",
                    "they came",
                )
            };
            job.land(Landed {
                note: format!(
                    "(Nektar: the {made} you queued with {file} {are} done, shown to the user \
                     with your reply that asked for {it}:\n{}\nSlots set: {}.\nIf you can see \
                     {it} here, tell the user briefly how {how} out. Don't make others unless \
                     the user asks.)",
                    kept.lines.join("\n"),
                    slots_set(&comfy.filled),
                ),
                state: State::Ok,
                pictures: kept.hashes,
            });
            jobs::post_waiting(app.clone()).await;
            return;
        }
    };
    job.set_step(&app, step, None, true).await;
    job.land(landed);
    jobs::post_waiting(app.clone()).await;
}

/// Where the previews of a job of `graph` are taken from: KJNodes' Model Preview Override where
/// the workflow has it, which stops ComfyUI's own while it samples; else ComfyUI.
pub(crate) fn previews_from(graph: &serde_json::Map<String, Value>) -> comfy::PreviewFrom {
    if graph
        .values()
        .any(|node| node["class_type"] == comfy::KJ_PREVIEW_NODE)
    {
        comfy::PreviewFrom::Kj
    } else {
        comfy::PreviewFrom::Comfy
    }
}

/// What ComfyUI's websocket says next, if it is open; never, once it has closed.
pub(crate) async fn next_progress(
    following: &mut Option<comfy::Following>,
) -> Option<(String, comfy::Progress)> {
    if let Some(open) = following {
        if let Some(event) = open.next().await {
            return Some(event);
        }
        *following = None;
    }
    std::future::pending().await
}

/// Marks the reply's step `at` failed, and answers what the model is told.
fn not_made(
    reply: &mut Reply,
    at: usize,
    mut step: ImageStep,
    why: impl Into<Failure>,
) -> (Outcome, Vec<String>) {
    let answer = failed(&mut step, why);
    reply.set_step(at, Step::Image(step.clone()));
    (answer, Vec::new())
}

/// The LoRAs a call of the image tool switches on, by name: a slot's `{"jenny_v2": 0.8}` or
/// `<lora:jenny_v2:0.8>`.
pub(super) fn loras_switched_on(slots: &Map<String, Value>) -> Vec<String> {
    let mut names: Vec<String> = Vec::new();
    for loras in slots.values().filter_map(comfy::wanted_loras) {
        for (name, strength) in loras {
            if strength.is_number() && !names.contains(&name) {
                names.push(name);
            }
        }
    }
    names
}

/// The pictures a workflow's picture slot may be given: besides these, a document's picture by
/// its path (documents.rs).
struct Givable<'a> {
    /// the conversation, whose scratch folder's pictures it may be given by their paths
    conversation: &'a str,
    /// the chat's pictures, by their labels or file names
    pictures: &'a [Picture],
}

/// A loaded skill's workflow filled in with the values a call gives; or why it can't be. A picture
/// slot takes one of the `givable`.
async fn fill_workflow(
    app: &Arc<App>,
    base: &str,
    loaded: &[UsedSkill],
    (skill, file): (&str, &str),
    values: &serde_json::Map<String, Value>,
    givable: &Givable<'_>,
) -> Result<comfy::Filled, String> {
    let (_, carried) = loaded_file(loaded, skill, file)?;
    let bytes = file_bytes(app, carried).await?;
    let workflow = Workflow::read(&bytes)?;
    let (mut info, mut kinds) = slot_kinds(app, base, &workflow, carried, values).await?;
    // a LoRA added in ComfyUI since its lists were kept isn't in them: they're asked again, once
    if !workflow.takes_loras(&kinds, values) {
        app.comfy.forget(base);
        (info, kinds) = slot_kinds(app, base, &workflow, carried, values).await?;
    }
    // each picture the model hands a slot, by its label, put in ComfyUI's input folder first
    let mut values = values.clone();
    let mut labels = Vec::new();
    // and each it doesn't, bypassed: a Load Image without a picture would fail the run
    let mut left = Vec::new();
    for slot in workflow.picture_slots(&kinds) {
        let given = values
            .get(slot)
            .filter(|v| !v.is_null() && v.as_str() != Some(""));
        let Some(given) = given else {
            values.remove(slot);
            left.push(slot);
            continue;
        };
        let scratch = scratch_picture(app, givable.conversation, given)
            .await
            .map_err(|why| format!("The slot {slot}: {why}"))?;
        let document = documents::document_picture(app, given)
            .await
            .map_err(|why| format!("The slot {slot}: {why}"))?;
        let (label, hash, mime, bytes) = if let Some(found) = scratch {
            found
        } else if let Some((label, hash, mime)) = document {
            let stored = hash.clone();
            let (_, bytes) = app
                .store
                .run(move |store| store.attachment(&stored))
                .await
                .map_err(|error| format!("The picture {label} couldn't be read: {error}"))?;
            (label, hash, mime, bytes)
        } else {
            let picture = find_picture(givable.pictures, given)
                .map_err(|why| format!("The slot {slot}: {why}"))?;
            let hash = picture.hash.clone();
            let (mime, bytes) = app
                .store
                .run(move |store| store.attachment(&hash))
                .await
                .map_err(|error| {
                    format!(
                        "The picture {} couldn't be read: {error}",
                        picture_label(&picture.hash)
                    )
                })?;
            (
                picture_label(&picture.hash),
                picture.hash.clone(),
                mime,
                bytes,
            )
        };
        let extension = match mime.as_str() {
            "image/png" => "png",
            "image/webp" => "webp",
            "image/gif" => "gif",
            "image/avif" => "avif",
            _ => "jpg",
        };
        let name = format!("{}.{extension}", &hash[..16.min(hash.len())]);
        let uploaded = app.comfy.upload(base, &name, &mime, bytes).await?;
        values.insert(slot.to_owned(), json!(uploaded));
        labels.push((slot.to_owned(), label));
    }
    let mut filled = workflow.fill(&kinds, &values)?;
    workflow.leave_out(&mut filled.graph, &left, &info)?;
    // the step and the model's answer name the picture as the model does, not as ComfyUI does
    for (slot, label) in labels {
        filled.set.insert(slot, json!(label));
    }
    Ok(filled)
}

/// A skill's workflow filled in with the values an app gives its slots (see [`crate::apps`]), as
/// [`fill_workflow`] fills one for the model. A picture slot takes a picture `caller` sent to
/// `/apps/pictures`, by its id (see [`crate::app_pictures`]); one left out is bypassed.
pub(crate) async fn fill_for_app(
    app: &Arc<App>,
    base: &str,
    carried: &UsedFile,
    values: &serde_json::Map<String, Value>,
    caller: &str,
) -> Result<comfy::Filled, String> {
    let bytes = file_bytes(app, carried).await?;
    let workflow = Workflow::read(&bytes)?;
    let (mut info, mut kinds) = slot_kinds(app, base, &workflow, carried, values).await?;
    if !workflow.takes_loras(&kinds, values) {
        app.comfy.forget(base);
        (info, kinds) = slot_kinds(app, base, &workflow, carried, values).await?;
    }
    // each picture the app gives a slot, by the id it was sent as, put in ComfyUI's input folder
    // first; each it doesn't, bypassed
    let mut values = values.clone();
    let mut ids = Vec::new();
    let mut left = Vec::new();
    let limits = AppPictureLimits::now(app).await;
    for slot in workflow.picture_slots(&kinds) {
        let given = values
            .get(slot)
            .filter(|v| !v.is_null() && v.as_str() != Some(""));
        let Some(given) = given else {
            values.remove(slot);
            left.push(slot);
            continue;
        };
        let Some(id) = given.as_str().map(|id| id.trim().to_owned()) else {
            return Err(format!(
                "The slot {slot} takes a picture by the id POST /apps/pictures answered for it."
            ));
        };
        let Some(picture) = app.app_pictures.take(caller, &id, limits.keep()).await else {
            return Err(format!(
                "The slot {slot}: Nektar has no picture {id}. Send it to /apps/pictures again: a \
                 picture is kept {} minutes after it was last sent or used.",
                limits.minutes
            ));
        };
        let extension = crate::app_pictures::extension(picture.mime);
        let name = format!("{}.{extension}", &id[..16.min(id.len())]);
        let uploaded = app
            .comfy
            .upload(base, &name, picture.mime, picture.bytes)
            .await?;
        values.insert(slot.to_owned(), json!(uploaded));
        ids.push((slot.to_owned(), id));
    }
    let mut filled = workflow.fill(&kinds, &values)?;
    workflow.leave_out(&mut filled.graph, &left, &info)?;
    // the values set name a picture as the app gave it, not as ComfyUI does
    for (slot, id) in ids {
        filled.set.insert(slot, json!(id));
    }
    Ok(filled)
}

/// What ComfyUI says each of a workflow's slots takes, and what its nodes take. A slot of LoRAs
/// given a value may take others than its own: which, LoraManager says.
pub(crate) async fn slot_kinds(
    app: &Arc<App>,
    base: &str,
    workflow: &Workflow,
    carried: &UsedFile,
    values: &serde_json::Map<String, Value>,
) -> Result<(Arc<Value>, Vec<comfy::Kind>), String> {
    let info = app.comfy.object_info(base).await?;
    let mut kinds = workflow.kinds(&info)?;
    let sets_loras = workflow
        .lora_slots(&kinds)
        .iter()
        .any(|slot| values.contains_key(*slot));
    if sets_loras && let Some(nominated) = workflow.nominated_loras(&kinds) {
        let others = loras::others(app, base, &info, &carried.description, &nominated).await;
        comfy::allow_loras(&mut kinds, &others);
    }
    Ok((info, kinds))
}

/// A picture in the chat's scratch folder that a slot's value names, as `/work/scratch/a.png`:
/// how it is shown, its hash, type and bytes. None when the value isn't such a path.
async fn scratch_picture(
    app: &Arc<App>,
    conversation: &str,
    given: &Value,
) -> Result<Option<(String, String, String, Vec<u8>)>, String> {
    let Some((shown, bytes)) = scratch_file(app, conversation, given, None).await? else {
        return Ok(None);
    };
    let mime = match image::guess_format(&bytes) {
        Ok(image::ImageFormat::Png) => "image/png",
        Ok(image::ImageFormat::Jpeg) => "image/jpeg",
        Ok(image::ImageFormat::WebP) => "image/webp",
        _ => {
            return Err(format!(
                "{shown} isn't a PNG, JPEG or WebP: save it as PNG with {RUN_TOOL} first."
            ));
        }
    };
    let hash = hex(&sha2::Sha256::digest(&bytes));
    Ok(Some((shown, hash, mime.to_owned(), bytes)))
}

/// A file in the chat's scratch folder that `given` names, as `/work/scratch/notes/a.png`: how it
/// is shown, and its bytes; an error when it is larger than `most` bytes. None when `given`
/// isn't such a path.
pub(super) async fn scratch_file(
    app: &Arc<App>,
    conversation: &str,
    given: &Value,
    most: Option<u64>,
) -> Result<Option<(String, Vec<u8>)>, String> {
    let Some(text) = given.as_str().map(str::trim) else {
        return Ok(None);
    };
    let Some(rest) = text
        .strip_prefix("/work/scratch/")
        .or_else(|| text.strip_prefix("scratch/"))
    else {
        return Ok(None);
    };
    let relative = std::path::Path::new(rest);
    let plain = !rest.is_empty()
        && relative
            .components()
            .all(|part| matches!(part, std::path::Component::Normal(_)));
    if !plain {
        return Err(format!(
            "{text} isn't a file's path in /work/scratch: give one such as /work/scratch/crop.png."
        ));
    }
    let Some(folder) = app.scratch.folder(conversation) else {
        return Err("this chat has no scratch folder.".to_owned());
    };
    let path = folder.join(relative);
    let shown = format!("/work/scratch/{rest}");
    let read = tokio::task::spawn_blocking(move || {
        // a file of the folder's own: the sandbox sends back no links, but the folder is on disk
        let real = path.canonicalize().ok()?;
        let within = folder.canonicalize().is_ok_and(|f| real.starts_with(f));
        if !within || !real.is_file() {
            return None;
        }
        let size = real.metadata().ok()?.len();
        if most.is_some_and(|most| size > most) {
            return Some(Err(size));
        }
        std::fs::read(real).ok().map(Ok)
    })
    .await
    .map_err(|error| error.to_string())?;
    match read {
        Some(Ok(bytes)) => Ok(Some((shown, bytes))),
        Some(Err(size)) => Err(format!(
            "{shown} is {} MB, more than the {} MB a file may be.",
            size.div_ceil(1 << 20),
            most.unwrap_or_default() >> 20
        )),
        None => Err(format!(
            "there is no {shown}: write it there with {RUN_TOOL} first, or check its name with a \
             run that lists /work/scratch."
        )),
    }
}

/// Bytes as lowercase hexadecimal.
fn hex(bytes: &[u8]) -> String {
    use std::fmt::Write as _;
    bytes.iter().fold(String::new(), |mut text, byte| {
        let _ = write!(text, "{byte:02x}");
        text
    })
}

/// The picture in the conversation a slot's value names: by its label ("picture 3f9a2c", or
/// its start), or the file name of a picture a workflow made or code wrote.
pub(super) fn find_picture<'a>(
    pictures: &'a [Picture],
    given: &Value,
) -> Result<&'a Picture, String> {
    let labels = || {
        pictures
            .iter()
            .map(|p| picture_label(&p.hash))
            .collect::<Vec<_>>()
            .join(", ")
    };
    if pictures.is_empty() {
        return Err("this chat has no pictures to give it: the user can attach one.".to_owned());
    }
    let Some(text) = given.as_str().map(str::trim).filter(|t| !t.is_empty()) else {
        return Err(format!("it takes a picture's label, one of {}.", labels()));
    };
    let lower = text.to_lowercase();
    let key = lower
        .strip_prefix("picture")
        .unwrap_or(&lower)
        .trim()
        .trim_start_matches('#');
    let by_label: Vec<&Picture> = if key.len() >= 4 && key.chars().all(|c| c.is_ascii_hexdigit()) {
        pictures
            .iter()
            .filter(|p| p.hash.starts_with(key))
            .collect()
    } else {
        Vec::new()
    };
    // by name, the last picture of that name: code may write a file of the same name again
    let found = if by_label.is_empty() {
        pictures
            .iter()
            .rev()
            .find(|p| {
                p.name
                    .as_deref()
                    .is_some_and(|name| name.eq_ignore_ascii_case(text))
            })
            .into_iter()
            .collect()
    } else {
        by_label
    };
    match found.as_slice() {
        [picture] => Ok(picture),
        [] => Err(format!(
            "there's no {text} in this chat. Its pictures are {}.",
            labels()
        )),
        _ => Err(format!(
            "{text} could be more than one picture: give its whole label, {} characters.",
            LABEL_LENGTH
        )),
    }
}

/// An answer's workflow runs: how many it has made, and how it makes them.
pub(super) struct ImageRuns {
    pub(super) runs: usize,
    /// Settings' limits on making pictures
    pub(super) limits: ImageLimits,
    /// ComfyUI makes pictures in the background, unless the model waits for them: it shares the
    /// GPU side by side with the chat model
    pub(super) background: bool,
    /// what the reply is written with, for Nektar's look at pictures made in the background
    pub(super) settings: TurnSettings,
    /// Nektar's look at pictures made in the background: no more are made in it
    pub(super) looking: bool,
}

impl ImageRuns {
    /// Why no more pictures may be made in the background now, when the chat has `making` already
    /// and that is as many as it may.
    fn full(&self, making: usize) -> Option<String> {
        let most = self.limits.at_once;
        let (are, them) = if most == 1 {
            ("picture is", "it")
        } else {
            ("pictures are", "them")
        };
        (making >= most)
            .then(|| format!("{most} {are} being made already: wait for {them}, or set wait."))
    }

    /// Why the answer may run no more workflows, when it may not.
    fn used_up(&self) -> Option<String> {
        let most = self.limits.runs;
        let runs = if most == 1 { "run" } else { "runs" };
        (self.runs >= most).then(|| {
            format!("At most {most} workflow {runs} an answer: answer now with what you made.")
        })
    }
}

/// What the model is told of the pictures it is shown after a tool's answer.
const PICTURES_SHOWN: &str = "This message is from Nektar, not from the user: the pictures \
                              your generate_image call made, for you to see how they came out. \
                              The user sees them in your reply.";

/// The pictures a round made, for a model that reads pictures to look at, as the message after
/// the round's results has them: saying they are the model's own, not the user's.
pub(super) fn pictures_parts(hashes: &[String]) -> Vec<Value> {
    let mut content = vec![json!({"type": "text", "text": PICTURES_SHOWN})];
    content.extend(hashes.iter().map(|hash| {
        json!({"type": "image_url", "image_url": {"url": format!("/store/attachments/{hash}")}})
    }));
    content
}

#[cfg(test)]
mod tests {
    use serde_json::{Map, Value, json};

    use super::{ImageLimits, find_picture, loras_switched_on, previews_from};
    use crate::comfy::PreviewFrom;
    use crate::turns::request::Picture;

    #[test]
    fn a_run_may_take_the_minutes_settings_give_it() {
        let time =
            |settings: Value| ImageLimits::from_settings(settings.as_object().unwrap()).time();
        assert_eq!(time(json!({})), std::time::Duration::from_secs(600));
        assert_eq!(
            time(json!({"imageMinutes": 45})),
            std::time::Duration::from_secs(2700)
        );
    }

    #[test]
    fn settings_set_the_workflow_runs_of_an_answer_within_bounds() {
        let runs = |settings: Value| ImageLimits::from_settings(settings.as_object().unwrap()).runs;
        assert_eq!(runs(json!({})), 4);
        assert_eq!(runs(json!({"imageRuns": 30})), 30);
        assert_eq!(runs(json!({"imageRuns": 0})), 1);
        assert_eq!(runs(json!({"imageRuns": 1_000_000})), 100);
        // not a whole number: the default
        assert_eq!(runs(json!({"imageRuns": "lots"})), 4);
        assert_eq!(runs(json!({"imageRuns": -3})), 4);
    }

    #[test]
    fn a_workflow_with_kjnodes_preview_node_has_its_previews_and_another_comfyui_s() {
        let graph = |nodes: Value| nodes.as_object().unwrap().clone();
        let kj = graph(json!({
            "3": {"class_type": "KSampler", "inputs": {}},
            "12": {"class_type": "ModelPreviewOverrideKJ", "inputs": {}},
        }));
        assert_eq!(previews_from(&kj), PreviewFrom::Kj);
        let plain = graph(json!({"3": {"class_type": "KSampler", "inputs": {}}}));
        assert_eq!(previews_from(&plain), PreviewFrom::Comfy);
    }

    #[test]
    fn a_picture_is_found_by_its_label_its_start_or_a_made_one_s_name() {
        let pictures = [
            Picture {
                hash: "3f9a2c0011".into(),
                name: None,
            },
            Picture {
                hash: "3f9b770022".into(),
                name: Some("nektar_00001_.png".into()),
            },
        ];
        let found = |given: Value| find_picture(&pictures, &given).map(|p| p.hash.clone());
        assert_eq!(found(json!("picture 3f9a2c")).unwrap(), "3f9a2c0011");
        assert_eq!(found(json!("Picture #3F9B77")).unwrap(), "3f9b770022");
        assert_eq!(found(json!("3f9a2c00")).unwrap(), "3f9a2c0011");
        assert_eq!(found(json!("nektar_00001_.png")).unwrap(), "3f9b770022");
        assert_eq!(
            found(json!("picture 3f9")).unwrap_err(),
            "there's no picture 3f9 in this chat. Its pictures are picture 3f9a2c, picture 3f9b77."
        );
        assert_eq!(
            found(json!("3f9a")).unwrap(),
            "3f9a2c0011",
            "four characters are enough when only one picture starts so"
        );
        let alike = [
            Picture {
                hash: "abcd1".into(),
                name: None,
            },
            Picture {
                hash: "abcd2".into(),
                name: None,
            },
        ];
        assert_eq!(
            find_picture(&alike, &json!("abcd")).unwrap_err(),
            "abcd could be more than one picture: give its whole label, 6 characters."
        );
        // code may write a file of the same name again, in a later answer: the name is the last
        let rewritten = [
            Picture {
                hash: "aaaa000011".into(),
                name: Some("cropped.png".into()),
            },
            Picture {
                hash: "bbbb000022".into(),
                name: Some("Cropped.PNG".into()),
            },
        ];
        assert_eq!(
            find_picture(&rewritten, &json!("cropped.png"))
                .unwrap()
                .hash,
            "bbbb000022"
        );
        assert_eq!(
            find_picture(&[], &json!("picture 3f9a2c")).unwrap_err(),
            "this chat has no pictures to give it: the user can attach one."
        );
        assert!(
            found(json!(3))
                .unwrap_err()
                .starts_with("it takes a picture's label")
        );
    }

    #[test]
    fn the_loras_a_call_switches_on_are_read_from_either_form() {
        let slots = json!({
            "loras": {"jenny_v2": 0.8, "grain": 0.5, "off": "no"},
            "more": "<lora:Film:0.4> and <lora:jenny_v2:1>",
            "prompt": "a woman on a bridge",
        });
        assert_eq!(
            loras_switched_on(slots.as_object().unwrap()),
            ["jenny_v2", "grain", "Film"]
        );
        assert!(loras_switched_on(&Map::new()).is_empty());
    }
}
