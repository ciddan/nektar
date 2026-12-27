//! `save_lora`: puts a checkpoint of a LoRA that was trained into ComfyUI (`training/comfy.rs`), as
//! the user does on its card, so that the chat can make pictures with it.

use std::sync::Arc;

use serde_json::{Value, json};

use super::{find, named};
use crate::App;
use crate::store::{FileKind, TrainingFile};
use crate::training::comfy::{Saving, lora_places, read, save};
use crate::training::files::{Named, prompt_number};
use crate::turns::steps::{LoraSaved, TrainingStep};

pub const SAVE_TOOL: &str = "save_lora";

pub(super) fn tool() -> Value {
    json!({
        "type": "function",
        "function": {
            "name": SAVE_TOOL,
            "description": "Save a checkpoint of a LoRA that Nektar trained into ComfyUI, with one \
                of its sample pictures as its preview: workflows can use it then. Only when the \
                user asks for it.",
            "parameters": {
                "type": "object",
                "properties": {
                    "name": {"type": "string", "description": "the training's name"},
                    "step": {"type": "integer", "description": "the checkpoint's step; may be left out when there is one checkpoint"},
                    "as": {"type": "string", "description": "the LoRA's name in ComfyUI; left out, the training's"},
                    "folder": {"type": "string", "description": "the folder among ComfyUI's LoRAs, which must exist, as krea 2/characters; left out, the one in Settings"},
                    "preview": {"type": "integer", "description": "the number of the sample prompt whose picture is the preview; left out, 1; 0 for none"},
                },
                "required": ["name"],
            },
        },
    })
}

pub(super) async fn save_lora(
    app: &Arc<App>,
    args: &Value,
    step: &mut TrainingStep,
) -> Result<String, String> {
    let name = step.name.clone();
    let name = name.ok_or("give the name of the training whose LoRA to save.")?;
    let all = app.store.run(|store| store.trainings(200)).await;
    let all = all.map_err(|error| error.to_string())?;
    let training = find(&all, &name)?;
    step.name = Some(training.name.clone());
    let (_, files) = read(app, &training.id).await?;
    let lora = checkpoint(&files, args["step"].as_u64())?;

    let folder = named(args, "folder").map(|folder| folder.trim_matches('/').to_owned());
    let known_folder = folder.is_some();
    let folder = match folder {
        Some(folder) => folder,
        None => lora_places(app).await.folder,
    };
    let preview = args["preview"].as_u64().unwrap_or(1);
    let saved = LoraSaved {
        step: lora.step,
        named: named(args, "as").unwrap_or_else(|| training.name.clone()),
        folder,
        preview: u32::try_from(preview).unwrap_or(u32::MAX),
    };
    let saving = Saving {
        run: lora.run,
        file: lora.name.clone(),
        name: saved.named.clone(),
        root: None,
        folder: saved.folder.clone(),
        known_folder,
        preview: sample(&files, lora, saved.preview)?,
    };
    step.lora = Some(saved.clone());
    let done = save(app, &training.id, saving).await;
    let done = match done {
        Err(why) if known_folder => {
            let folders = lora_places(app).await.folders.join(", ");
            return Err(format!("{why} The folders with LoRAs in them: {folders}."));
        }
        done => done?,
    };
    step.err.clone_from(&done.notice);
    let mut answer = saved_text(&saved);
    if let Some(notice) = done.notice {
        answer.push_str(&format!(" Tell the user: {notice}"));
    }
    Ok(answer)
}

/// What the model is told of a LoRA it saved: the same when the answer is sent again.
pub(super) fn saved_text(saved: &LoraSaved) -> String {
    let LoraSaved {
        step,
        named,
        folder,
        ..
    } = saved;
    let folder = if folder.is_empty() {
        "ComfyUI's LoRAs".to_owned()
    } else {
        format!("the folder {folder} of ComfyUI's LoRAs")
    };
    format!("The checkpoint of step {step} is in {folder} now, as {named}.")
}

fn checkpoint(files: &[TrainingFile], step: Option<u64>) -> Result<&TrainingFile, String> {
    let loras: Vec<&TrainingFile> = files.iter().filter(|f| f.kind == FileKind::Lora).collect();
    let found = match (step, loras.as_slice()) {
        (_, []) => return Err("Nektar has no checkpoint of it.".to_owned()),
        (None, [only]) => Some(*only),
        (None, _) => None,
        // the last run's, of two that got as far
        (Some(step), all) => all.iter().rfind(|f| u64::from(f.step) == step).copied(),
    };
    found.ok_or_else(|| {
        let steps: Vec<String> = loras.iter().map(|lora| lora.step.to_string()).collect();
        format!(
            "say which checkpoint, by its step: there are {}. The user chooses, if they haven't.",
            steps.join(", ")
        )
    })
}

/// The sample of a checkpoint made with the prompt numbered `number`, from 1. None is as good as
/// none asked for, where there are none.
fn sample(files: &[TrainingFile], of: &TrainingFile, number: u32) -> Result<Option<Named>, String> {
    let samples: Vec<&TrainingFile> = files
        .iter()
        .filter(|f| f.kind == FileKind::Sample && f.run == of.run && f.step == of.step)
        .collect();
    if number == 0 || samples.is_empty() {
        return Ok(None);
    }
    let found = samples
        .iter()
        .find(|f| prompt_number(&f.name) == Some(number - 1));
    let found = found.ok_or_else(|| {
        format!(
            "it has {} samples: preview is the number of one, or 0.",
            samples.len()
        )
    })?;
    Ok(Some(Named {
        run: found.run,
        name: found.name.clone(),
    }))
}
