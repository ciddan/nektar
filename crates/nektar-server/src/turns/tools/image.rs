//! The picture tool: a loaded skill's ComfyUI workflow, filled in with what the model asks for
//! and run, its progress and previews shown in the reply as it goes.

use std::sync::Arc;
use std::time::{Duration, Instant};

use serde_json::{Value, json};
use tokio::sync::watch;

use super::Call;
use super::skills::{file_bytes, loaded_file};
use crate::App;
use crate::comfy::{self, JobState, Workflow};
use crate::sandbox;
use crate::turns::Phase;
use crate::turns::answer::{Stopped, stopped};
use crate::turns::reply::Reply;
use crate::turns::request::{LABEL_LENGTH, Picture, UsedSkill, count_pictures, picture_label};
use crate::turns::steps::{ImageStep, State, Step};

/// Most workflow runs the model may ask for in one answer, and how long one may take.
pub(super) const IMAGE_CALLS: usize = 4;
const IMAGE_LIMIT: Duration = Duration::from_secs(10 * 60);

/// Runs the workflow a call names, with a step in the reply for it; the pictures are kept in the
/// store and named on the reply (`files`). Answers what the model is given and the pictures'
/// hashes; stops the job when the user stops the turn.
pub(super) async fn generate_image(
    app: &Arc<App>,
    call: &Call,
    reply: &mut Reply,
    loaded: &[UsedSkill],
    base: &str,
    stop: &mut watch::Receiver<bool>,
    images: &mut ImageRuns,
) -> Result<(String, Vec<String>), Stopped> {
    let args: Value = serde_json::from_str(if call.args.is_empty() {
        "{}"
    } else {
        &call.args
    })
    .unwrap_or(Value::Null);
    let skill = args["skill"].as_str().unwrap_or("").trim().to_owned();
    let file = args["file"].as_str().unwrap_or("").trim().to_owned();
    let values = args["slots"].as_object().cloned().unwrap_or_default();
    let mut step = ImageStep {
        skill: skill.clone(),
        file: file.clone(),
        slots: values.clone(),
        state: State::Run,
        ahead: None,
        node: None,
        progress: None,
        started: None,
        seconds: None,
        pictures: None,
        err: None,
    };
    let at = reply.add_step(Step::Image(&step));

    if images.runs >= IMAGE_CALLS {
        let why = format!(
            "At most {IMAGE_CALLS} workflow runs an answer: answer now with what you made."
        );
        return Ok(failed(reply, at, step, why));
    }
    let filled =
        match fill_workflow(app, base, loaded, &skill, &file, &values, &images.in_chat).await {
            Ok(filled) => filled,
            Err(why) => return Ok(failed(reply, at, step, why)),
        };
    images.runs += 1;
    if let Ok((used, carried)) = loaded_file(loaded, &skill, &file) {
        step.skill = used.name.clone();
        step.file = carried.name.clone();
    }
    step.slots = filled.set.clone();
    step.state = State::Queued;
    step.started = Some(crate::store::now_ms());
    reply.set_step(at, Step::Image(&step));
    reply.save().await;
    reply.phase(Phase::Generating);
    let started = Instant::now();
    // what ComfyUI says of the job as it runs: the node, and the sampler's steps
    let mut following = match app.comfy.follow(base, &reply.message.id).await {
        Ok(following) => Some(following),
        Err(why) => {
            eprintln!("nektar: following the picture's progress: {why}");
            None
        }
    };
    let id = match app
        .comfy
        .submit(base, &filled.graph, &reply.message.id)
        .await
    {
        Ok(id) => id,
        Err(why) => return Ok(failed(reply, at, step, why)),
    };

    let previews_from = previews_from(&filled.graph);

    // follow the job until it ends, and stop it if the user stops the turn
    let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
    let waiting = app.comfy.wait(base, &id, IMAGE_LIMIT, move |state| {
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
                reply.set_step(at, Step::Image(&step));
                reply.save().await;
            }
            Some((job, progress)) = next_progress(&mut following) => {
                if job != id {
                    continue;
                }
                if let comfy::Progress::Preview(preview) = progress {
                    if preview.from == previews_from {
                        let src = format!("data:{};base64,{}", preview.mime, preview.data);
                        reply.turn.show_preview(Some((at, &src)));
                    }
                    continue;
                }
                step.state = State::Running;
                step.ahead = None;
                match progress {
                    comfy::Progress::Node(node) => {
                        step.node = Some(comfy::node_name(&filled.graph, &node));
                        step.progress = None;
                    }
                    comfy::Progress::Steps { done, of } => step.progress = Some([done, of]),
                    comfy::Progress::Preview(_) => {}
                }
                reply.set_step(at, Step::Image(&step));
                // a node is news to a page that reloads; a step of one is soon old
                if step.progress.is_none() {
                    reply.save().await;
                } else {
                    reply.save_in_time().await;
                }
            }
            _ = stopped(stop) => {
                reply.turn.show_preview(None);
                app.comfy.cancel(base, &id).await;
                step.state = State::Stopped;
                step.no_longer_running();
                reply.set_step(at, Step::Image(&step));
                return Err(Stopped::ByUser);
            }
        }
    };
    drop(following);
    reply.turn.show_preview(None);
    step.no_longer_running();
    let made = match made {
        Ok(made) => made,
        Err(why) => return Ok(failed(reply, at, step, why)),
    };
    let seconds = started.elapsed().as_secs_f64();

    let (hashes, lines) = keep_pictures(app, reply, made).await;
    // a later run in this answer may be handed them
    images.in_chat.extend(hashes.iter().map(|hash| Picture {
        hash: hash.clone(),
        name: None,
    }));
    step.state = State::Ok;
    step.pictures = Some(hashes.clone());
    step.seconds = Some((seconds * 10.0).round() / 10.0);
    reply.set_step(at, Step::Image(&step));
    reply.save().await;

    let set: Vec<String> = filled
        .set
        .iter()
        .map(|(name, value)| format!("{name} = {value}"))
        .collect();
    let count = count_pictures(hashes.len());
    let answer = format!(
        "Made {count} with {} in {:.0} s, shown to the user in your reply:\n{}\nSlots set: {}.",
        step.file,
        seconds,
        lines.join("\n"),
        if set.is_empty() {
            "none".to_owned()
        } else {
            set.join(", ")
        }
    );
    Ok((answer, hashes))
}

/// Keeps the pictures a job made in the store, and names them on the reply (`files`). Answers
/// their hashes, and a line about each for the model.
async fn keep_pictures(
    app: &Arc<App>,
    reply: &mut Reply,
    made: Vec<comfy::Made>,
) -> (Vec<String>, Vec<String>) {
    let mut kept = reply.field("files");
    let mut hashes = Vec::new();
    let mut lines = Vec::new();
    for picture in made {
        let mime = sandbox::mime_for(&picture.filename);
        let size = picture.bytes.len();
        let dimensions = png_size(&picture.bytes);
        let bytes = picture.bytes;
        let stored = app.store.run(move |store| store.upload(mime, &bytes)).await;
        let hash = match stored {
            Ok(hash) => hash,
            Err(error) => {
                eprintln!(
                    "nektar: keeping {}, from ComfyUI: {error}",
                    picture.filename
                );
                continue;
            }
        };
        kept.push(json!({"name": picture.filename, "hash": hash, "mime": mime, "size": size}));
        lines.push(match dimensions {
            Some((width, height)) => format!(
                "- {}: {} ({width}×{height})",
                picture_label(&hash),
                picture.filename
            ),
            None => format!("- {}: {}", picture_label(&hash), picture.filename),
        });
        hashes.push(hash);
    }
    reply.set("files", json!(kept));
    (hashes, lines)
}

/// Where the previews of a job of `graph` are taken from: KJNodes' Model Preview Override where
/// the workflow has it, which stops ComfyUI's own while it samples; else ComfyUI.
fn previews_from(graph: &serde_json::Map<String, Value>) -> comfy::PreviewFrom {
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
async fn next_progress(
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
fn failed(reply: &mut Reply, at: usize, mut step: ImageStep, why: String) -> (String, Vec<String>) {
    let answer = format!("Error: {why}");
    step.state = State::Err;
    step.err = Some(why);
    reply.set_step(at, Step::Image(&step));
    (answer, Vec::new())
}

/// A loaded skill's workflow filled in with the values a call gives; or why it can't be.
async fn fill_workflow(
    app: &Arc<App>,
    base: &str,
    loaded: &[UsedSkill],
    skill: &str,
    file: &str,
    values: &serde_json::Map<String, Value>,
    pictures: &[Picture],
) -> Result<comfy::Filled, String> {
    let (_, carried) = loaded_file(loaded, skill, file)?;
    let bytes = file_bytes(app, carried).await?;
    let workflow = Workflow::read(&bytes)?;
    let info = app.comfy.object_info(base).await?;
    let kinds = workflow.kinds(&info)?;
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
        let picture =
            find_picture(pictures, given).map_err(|why| format!("The slot {slot}: {why}"))?;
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
        let extension = match mime.as_str() {
            "image/png" => "png",
            "image/webp" => "webp",
            "image/gif" => "gif",
            _ => "jpg",
        };
        let name = format!(
            "{}.{extension}",
            &picture.hash[..16.min(picture.hash.len())]
        );
        let uploaded = app.comfy.upload(base, &name, &mime, bytes).await?;
        values.insert(slot.to_owned(), json!(uploaded));
        labels.push((slot.to_owned(), picture_label(&picture.hash)));
    }
    let mut filled = workflow.fill(&kinds, &values)?;
    workflow.leave_out(&mut filled.graph, &left, &info)?;
    // the step and the model's answer name the picture as the model does, not as ComfyUI does
    for (slot, label) in labels {
        filled.set.insert(slot, json!(label));
    }
    Ok(filled)
}

/// The picture in the conversation a slot's value names: by its label ("picture 3f9a2c", or
/// its start), or a made picture's file name.
fn find_picture<'a>(pictures: &'a [Picture], given: &Value) -> Result<&'a Picture, String> {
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
    let found = if by_label.is_empty() {
        pictures
            .iter()
            .filter(|p| {
                p.name
                    .as_deref()
                    .is_some_and(|name| name.eq_ignore_ascii_case(text))
            })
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

/// A PNG's width and height, from its header.
fn png_size(bytes: &[u8]) -> Option<(u32, u32)> {
    let header = bytes.get(..24)?;
    if &header[..8] != b"\x89PNG\r\n\x1a\n" || &header[12..16] != b"IHDR" {
        return None;
    }
    let number = |at: usize| u32::from_be_bytes(header[at..at + 4].try_into().expect("four bytes"));
    Some((number(16), number(20)))
}

/// An answer's workflow runs: how many it has made, and the pictures in the conversation a run
/// may be handed, the user's and those made, as it goes on.
pub(super) struct ImageRuns {
    pub(super) runs: usize,
    pub(super) in_chat: Vec<Picture>,
}

/// What the model is told of the pictures it is shown after a tool's answer.
const PICTURES_SHOWN: &str = "This message is from Nektar, not from the user: the pictures \
                              your generate_image call made, for you to see how they came out. \
                              The user sees them in your reply.";

/// The pictures a round made, for a model that reads pictures to look at: in a message of the
/// user's, as a tool's answer can't carry them in every chat template, which says they are the
/// model's own, not the user's.
pub(super) fn pictures_message(hashes: &[String]) -> Value {
    let mut content = vec![json!({"type": "text", "text": PICTURES_SHOWN})];
    content.extend(hashes.iter().map(|hash| {
        json!({"type": "image_url", "image_url": {"url": format!("/store/attachments/{hash}")}})
    }));
    json!({"role": "user", "content": content})
}

#[cfg(test)]
mod tests {
    use serde_json::{Value, json};

    use super::{find_picture, previews_from};
    use crate::comfy::PreviewFrom;
    use crate::turns::request::Picture;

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
}
