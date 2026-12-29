//! `training_samples`: the sample pictures of a training, of one that still goes on too, put in the
//! reply for the user and in the sandbox for its code, and shown to a model that reads pictures.
//!
//! They are what Nektar has fetched (`runpod/fetch.rs`), which it does while the training runs: the
//! pod isn't asked.

use std::collections::BTreeSet;
use std::fmt::Write as _;
use std::sync::Arc;

use serde::{Deserialize, Deserializer};
use serde_json::{Value, json};

use super::{find, training_line};
use crate::App;
use crate::comfy::Made;
use crate::store::{FileKind, Training, TrainingFile, TrainingState};
use crate::training::files::{TrainingFiles, prompt_number, run_folder, whats_there};
use crate::turns::reply::Reply;
use crate::turns::request::Picture;
use crate::turns::steps::{SamplesGot, Step, TrainingAction, TrainingStep};
use crate::turns::tools::args::{self, text_if_any, whole_number};
use crate::turns::tools::code::{self};
use crate::turns::tools::family::no_tool;
use crate::turns::tools::image::keep_pictures;
use crate::turns::tools::outcome::{Outcome, failed};
use crate::turns::tools::shared::Calling;
use crate::turns::tools::view;

pub const SAMPLES_TOOL: &str = "training_samples";

/// What the model is told of the samples, in the message that shows them.
pub(in crate::turns::tools) const SAMPLES_SHOWN: &str = "This message is from Nektar, not from the user: the sample pictures your training_samples \
     call got, for you to see how the LoRA comes along. The user sees them in your reply.";

pub(super) fn tool() -> Value {
    json!({
        "type": "function",
        "function": {
            "name": SAMPLES_TOOL,
            "description": "Get the sample pictures a LoRA training made, of one that is still \
                trained too: to see how it comes along, or to compare its checkpoints. They are \
                shown to the user in your reply, are in /work/in for code, and you see them in the \
                next message if you can see pictures. When the user asks for them, or for how a \
                training looks.",
            "parameters": {
                "type": "object",
                "properties": {
                    "name": {"type": "string", "description": "the training's name; left out, the one that is trained now"},
                    "steps": {"type": "array", "items": {"type": "integer"}, "description": "the steps whose samples to get, as [250, 500]; 0 for those from before the training; left out, the latest"},
                    "prompt": {"type": "integer", "description": "the number of one sample prompt, from 1, to get only its pictures; left out, all"},
                },
            },
        },
    })
}

/// What a call that gets the samples gives.
#[derive(Default, Deserialize)]
#[serde(default)]
struct SamplesArgs {
    #[serde(deserialize_with = "text_if_any")]
    name: Option<String>,
    /// those of the latest step when left out
    #[serde(deserialize_with = "steps")]
    steps: Option<BTreeSet<u64>>,
    /// the number of a prompt, from 1
    #[serde(deserialize_with = "whole_number")]
    prompt: Option<u64>,
}

/// The steps, as a list or as one number; empty for anything else.
fn steps<'de, D: Deserializer<'de>>(from: D) -> Result<Option<BTreeSet<u64>>, D::Error> {
    args::with(from, |given| match given {
        Value::Null => None,
        // as small models now and then write it
        Value::Number(one) => Some(one.as_u64().into_iter().collect()),
        Value::Array(all) => Some(all.iter().filter_map(Value::as_u64).collect()),
        _ => Some(BTreeSet::new()),
    })
}

/// Gets the samples a call names, with a step in the reply for it. Answers what the model is told.
/// The pictures are in the reply, in the sandbox, there for a workflow to be handed, and, as many
/// as Settings lets a model look at in one answer, shown to one that reads pictures.
pub(super) async fn training_samples(at: Calling<'_>) -> Outcome {
    let (app, call, reply, shared) = (at.app, at.call, at.reply, at.shared);
    let Some(coding) = &mut shared.coding else {
        return no_tool(&call.name);
    };
    let asked: SamplesArgs = at.args.read();
    let mut step = TrainingStep::new(TrainingAction::Samples, asked.name.clone());
    let answered = match get(app, &asked, reply, &mut step).await {
        Ok(got) => {
            let most = coding.sandboxed.limits.views;
            let mut answer = got.answer;
            if shared.sees {
                let mut viewed = Vec::new();
                let left = most.saturating_sub(shared.views);
                for (label, bytes) in got.pictures.into_iter().take(left) {
                    viewed.extend(view::shown(label, bytes).await);
                }
                shared.views += viewed.len();
                let seen = match viewed.len() {
                    0 => "You can't view more pictures in this answer.".to_owned(),
                    n if n == got.hashes.len() => "You see them in the next message.".to_owned(),
                    n => format!(
                        "You see the first {n} in the next message: at most {most} pictures can be \
                         viewed in one answer."
                    ),
                };
                let _ = write!(answer, "\n{seen}");
                shared.showing.samples.extend(viewed);
            } else {
                answer.push_str("\nYou can't see pictures: don't describe them.");
            }
            if let Some(given) = code::give_pictures(app, reply, coding, &got.hashes) {
                let _ = write!(answer, "\n{given}");
            }
            for hash in got.hashes {
                shared.add_picture(Picture { hash, name: None });
            }
            answer.into()
        }
        Err(why) => failed(&mut step, why),
    };
    reply.add_step(Step::Training(step.clone()));
    reply.save().await;
    answered
}

struct Got {
    answer: String,
    hashes: Vec<String>,
    /// each with what it is
    pictures: Vec<(String, Vec<u8>)>,
}

async fn get(
    app: &Arc<App>,
    asked: &SamplesArgs,
    reply: &mut Reply,
    step: &mut TrainingStep,
) -> Result<Got, String> {
    let all = app.store.run(|store| store.trainings(200)).await;
    let all = all.map_err(|error| error.to_string())?;
    let training = match &step.name {
        Some(name) => find(&all, name)?,
        None => all
            .iter()
            .find(|t| t.state == TrainingState::Training)
            .ok_or("nothing is trained now: give the training's name.")?,
    };
    step.name = Some(training.name.clone());
    let id = training.id.clone();
    let there = app.store.run(move |store| whats_there(store, &id)).await;
    let TrainingFiles { files, prompts } = there.map_err(|error| error.to_string())?;
    let chosen = choose(&files, asked, training)?;

    let folder = |file: &TrainingFile| run_folder(&app.config.data_dir, &training.id, file.run);
    let mut made = Vec::with_capacity(chosen.len());
    let mut labels = Vec::with_capacity(chosen.len());
    for file in &chosen {
        let path = folder(file).join(&file.name);
        let bytes = tokio::fs::read(&path).await;
        let bytes = bytes.map_err(|error| format!("{} can't be read: {error}", file.name))?;
        labels.push(label(file, &prompts));
        made.push(Made {
            filename: named_for(training, file),
            bytes,
        });
    }
    let pictures: Vec<Vec<u8>> = made.iter().map(|one| one.bytes.clone()).collect();
    let kept = keep_pictures(app, made).await;
    if kept.hashes.len() != labels.len() {
        return Err("the pictures couldn't be kept.".to_owned());
    }
    let mut in_reply = reply.field("files");
    for file in kept.files {
        // got twice in one reply, it is there already
        if !in_reply.iter().any(|f| f["hash"] == file["hash"]) {
            in_reply.push(file);
        }
    }
    reply.set("files", json!(in_reply));

    let steps: BTreeSet<u32> = chosen.iter().map(|file| file.step).collect();
    step.samples = Some(SamplesGot {
        steps: steps.into_iter().collect(),
        prompt: asked.prompt.and_then(|n| u32::try_from(n).ok()),
        pictures: kept.hashes.clone(),
    });
    let lines = kept.lines.iter().zip(&labels);
    let lines: Vec<String> = lines.map(|(line, is)| format!("{line}, {is}")).collect();
    let answer = format!(
        "{}\nIts samples are of steps {}. These are in your reply now, for the user to see:\n{}",
        training_line(training),
        steps_there(&files),
        lines.join("\n"),
    );
    Ok(Got {
        answer,
        hashes: kept.hashes,
        pictures: labels.into_iter().zip(pictures).collect(),
    })
}

/// The samples a call asks for, in the order of their steps and prompts. Of a training that was
/// begun again, those of the last time it got to a step.
fn choose<'a>(
    files: &'a [TrainingFile],
    asked: &SamplesArgs,
    training: &Training,
) -> Result<Vec<&'a TrainingFile>, String> {
    let samples: Vec<&TrainingFile> = files
        .iter()
        .filter(|f| f.kind == FileKind::Sample)
        .collect();
    let Some(latest) = samples.iter().max_by_key(|f| (f.run, f.step)) else {
        return Err(format!(
            "Nektar has no sample pictures of it. {}",
            training_line(training)
        ));
    };
    let steps = match &asked.steps {
        None => [u64::from(latest.step)].into(),
        Some(steps) => steps.clone(),
    };
    if steps.is_empty() {
        return Err("steps is a list of whole numbers, as [250, 500].".to_owned());
    }
    let prompt = asked.prompt;
    let mut chosen = Vec::new();
    for step in steps {
        let of_step = samples.iter().filter(|f| u64::from(f.step) == step);
        let run = of_step.clone().map(|f| f.run).max().ok_or_else(|| {
            format!(
                "it has no samples of step {step}, but of steps {}.",
                steps_there(files)
            )
        })?;
        let mut of_step: Vec<&TrainingFile> = of_step.filter(|f| f.run == run).copied().collect();
        of_step.sort_by_key(|f| prompt_number(&f.name));
        let there = of_step.len();
        if let Some(prompt) = prompt {
            of_step.retain(|f| prompt_number(&f.name).map(|n| u64::from(n) + 1) == Some(prompt));
            if of_step.is_empty() {
                return Err(format!(
                    "step {step} has {there} samples: prompt is the number of one."
                ));
            }
        }
        chosen.extend(of_step);
    }
    Ok(chosen)
}

/// The steps there are samples of, as the model is told them.
fn steps_there(files: &[TrainingFile]) -> String {
    let steps: BTreeSet<u32> = files
        .iter()
        .filter(|f| f.kind == FileKind::Sample)
        .map(|f| f.step)
        .collect();
    let steps: Vec<String> = steps
        .iter()
        .map(|step| match step {
            0 => "0 (before the training)".to_owned(),
            step => step.to_string(),
        })
        .collect();
    steps.join(", ")
}

/// `step 250, prompt 2: "mira at sea"`
fn label(file: &TrainingFile, prompts: &[String]) -> String {
    let Some(number) = prompt_number(&file.name) else {
        return format!("step {}", file.step);
    };
    let prompt = prompts
        .get(number as usize)
        .filter(|prompt| !prompt.is_empty());
    let prompt = prompt.map_or(String::new(), |prompt| format!(": {prompt:?}"));
    format!("step {}, prompt {}{prompt}", file.step, number + 1)
}

/// What a sample is called in the reply: `mira-step-250-prompt-2.jpg`.
fn named_for(training: &Training, file: &TrainingFile) -> String {
    let ending = file
        .name
        .rsplit_once('.')
        .map_or("jpg", |(_, ending)| ending);
    let run = match file.run {
        0 | 1 => String::new(),
        run => format!("-try-{run}"),
    };
    let prompt = prompt_number(&file.name).map_or(String::new(), |n| format!("-prompt-{}", n + 1));
    format!("{}{run}-step-{}{prompt}.{ending}", training.name, file.step)
}

/// A call an earlier answer made: its arguments, and what is told of it now.
pub(super) fn earlier(name: Option<&str>, got: Option<&SamplesGot>) -> (Value, String) {
    let mut args = json!({"name": name});
    let Some(got) = got else {
        return (args, String::new());
    };
    args["steps"] = json!(got.steps);
    if let Some(prompt) = got.prompt {
        args["prompt"] = json!(prompt);
    }
    let note = format!(
        "{} of its sample pictures were put in that reply. There may be newer ones since.",
        got.pictures.len()
    );
    (args, note)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_sample_says_what_it_is_of() {
        let file = TrainingFile {
            run: 1,
            name: "1798000250001__000000250_1.jpg".to_owned(),
            kind: FileKind::Sample,
            step: 250,
            size: 9,
            comfy: None,
        };
        let prompts = ["mira".to_owned(), "mira at sea".to_owned()];
        assert_eq!(
            label(&file, &prompts),
            "step 250, prompt 2: \"mira at sea\""
        );
        assert_eq!(label(&file, &[]), "step 250, prompt 2");
        let odd = TrainingFile {
            name: "picture.jpg".to_owned(),
            ..file
        };
        assert_eq!(label(&odd, &prompts), "step 250");
    }
}
