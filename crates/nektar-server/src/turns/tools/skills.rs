//! The skills' tools: loading a skill's instructions, and reading a text file a loaded skill
//! carries.

use std::collections::HashMap;
use std::sync::Arc;

use serde_json::{Value, json};

use super::Call;
use crate::App;
use crate::comfy;
use crate::store::{Skill, SkillFile};
use crate::turns::reply::Reply;
use crate::turns::request::{
    SKILL_TOOL, UsedFile, UsedSkill, WORKFLOW_FOR_IMAGES, changed_skill_text, cut, skill_text,
    used_skill,
};
use crate::turns::steps::{ReadStep, State, Step};

/// Most of a skill's text file the model is given, in characters.
const SKILL_FILE_TEXT: usize = 12_000;

/// Reads a text file of a loaded skill, as the skill carried it when it was loaded, with a step
/// in the reply for it. Answers what the model is given.
pub(super) async fn read_skill_file(
    app: &Arc<App>,
    call: &Call,
    reply: &mut Reply,
    loaded: &[UsedSkill],
) -> String {
    let args: Value = serde_json::from_str(if call.args.is_empty() {
        "{}"
    } else {
        &call.args
    })
    .unwrap_or(Value::Null);
    let skill_name = args["skill"].as_str().unwrap_or("").trim().to_owned();
    let file_name = args["file"].as_str().unwrap_or("").trim().to_owned();
    let read = read_skill_text(app, &skill_name, &file_name, loaded).await;
    let (step, answer) = match read {
        Ok((skill, file, text)) => {
            let answer = format!(
                "The file \"{file}\" of the skill \"{skill}\":\n\n{}",
                cut(&text, SKILL_FILE_TEXT)
            );
            let step = ReadStep {
                skill,
                file,
                state: State::Ok,
                err: None,
                chars: Some(text.chars().count()),
            };
            (step, answer)
        }
        Err(why) => {
            let answer = format!("Error: {why}");
            let step = ReadStep {
                skill: skill_name,
                file: file_name,
                state: State::Err,
                err: Some(why),
                chars: None,
            };
            (step, answer)
        }
    };
    reply.add_step(Step::Read(step.clone()));
    reply.save().await;
    answer
}

/// The text of a loaded skill's file: the skill's and the file's names as the skill has them,
/// and the text; or why it can't be read.
async fn read_skill_text(
    app: &Arc<App>,
    skill: &str,
    file: &str,
    loaded: &[UsedSkill],
) -> Result<(String, String, String), String> {
    let (used, carried) = loaded_file(loaded, skill, file)?;
    let bytes = file_bytes(app, carried).await?;
    let text = String::from_utf8(bytes)
        .ok()
        .filter(|text| !text.contains('\0'))
        .ok_or_else(|| {
            format!(
                "\"{}\" isn't a text file ({}): it can't be read as text.",
                carried.name, carried.mime
            )
        })?;
    Ok((used.name.clone(), carried.name.clone(), text))
}

/// A loaded skill and a file it carried then, by their names; or why there is none.
pub(super) fn loaded_file<'a>(
    loaded: &'a [UsedSkill],
    skill: &str,
    file: &str,
) -> Result<(&'a UsedSkill, &'a UsedFile), String> {
    let same = |other: &str| other.trim().to_lowercase() == skill.to_lowercase();
    let Some(used) = loaded.iter().find(|s| same(&s.name)) else {
        return Err(format!(
            "The skill \"{skill}\" isn't loaded: load it with {SKILL_TOOL} first."
        ));
    };
    let Some(carried) = used.file(file) else {
        let names: Vec<String> = used
            .files
            .iter()
            .map(|f| format!("\"{}\"", f.name))
            .collect();
        return Err(if names.is_empty() {
            format!("The skill \"{}\" carries no files.", used.name)
        } else {
            format!(
                "The skill \"{}\" carries no file named \"{file}\". Its files are {}.",
                used.name,
                names.join(", ")
            )
        });
    };
    Ok((used, carried))
}

/// A skill's file, as the store keeps it.
pub(super) async fn file_bytes(app: &Arc<App>, file: &UsedFile) -> Result<Vec<u8>, String> {
    let gone = || format!("The file \"{}\" is no longer kept.", file.name);
    let path = app.store.attachment_path(&file.hash).ok_or_else(gone)?;
    tokio::fs::read(&path).await.map_err(|_| gone())
}

/// What the skills' files are to the model, by hash, for those Nektar recognizes: a ComfyUI
/// workflow that runs, with its slots, or one that can't, and why.
pub(super) async fn what_files_are<'a>(
    app: &Arc<App>,
    base: &str,
    files: impl Iterator<Item = &'a SkillFile>,
) -> HashMap<String, String> {
    let json: Vec<&SkillFile> = files
        .filter(|f| f.mime == "application/json" || f.name.to_lowercase().ends_with(".json"))
        .collect();
    let mut what = HashMap::new();
    if json.is_empty() {
        return what;
    }
    let info = app.comfy.object_info(base).await;
    let info = info.as_deref().map_err(|_| "ComfyUI didn't answer");
    for file in json {
        let Some(path) = app.store.attachment_path(&file.hash) else {
            continue;
        };
        let Ok(bytes) = tokio::fs::read(&path).await else {
            continue;
        };
        let text = match comfy::recognize(&bytes, info) {
            None => continue,
            Some(Ok(slots)) => format!("{WORKFLOW_FOR_IMAGES} Slots: {slots}."),
            Some(Err(why)) => format!("A ComfyUI workflow that can't run: {why}"),
        };
        what.insert(file.hash.clone(), text);
    }
    what
}

/// Loads the skill a call names into the reply; answers what the model is given.
pub(super) fn use_skill(
    call: &Call,
    reply: &mut Reply,
    loaded: &mut Vec<UsedSkill>,
    skills: &[Skill],
    what: &HashMap<String, String>,
) -> String {
    let args: Value = serde_json::from_str(if call.args.is_empty() {
        "{}"
    } else {
        &call.args
    })
    .unwrap_or(Value::Null);
    let name = args["name"].as_str().unwrap_or("").trim().to_owned();
    let same = |other: &str| other.trim().to_lowercase() == name.to_lowercase();
    let earlier = loaded.iter().position(|s| same(&s.name));
    let skill = match (earlier, skills.iter().find(|s| same(&s.name))) {
        // loaded already, as it is now (or since deleted): what the model has stands
        (Some(k), Some(skill)) if loaded[k].same_as(&UsedSkill::of(skill, what)) => {
            return format!("The skill \"{name}\" is already loaded: follow its instructions.");
        }
        (Some(_), None) => {
            return format!("The skill \"{name}\" is already loaded: follow its instructions.");
        }
        (None, None) => {
            let names: Vec<String> = skills
                .iter()
                .map(|s| format!("\"{}\"", s.name.trim()))
                .collect();
            return format!(
                "There is no skill named \"{name}\". The skills are {}.",
                names.join(", ")
            );
        }
        (_, Some(skill)) => skill,
    };
    let used = UsedSkill::of(skill, what);
    let mut all = reply.field("skills");
    all.push(used_skill(&used, false));
    reply.set("skills", json!(all));
    let text = skill_text(&used);
    match earlier {
        // changed since it was loaded: these instructions replace the earlier ones
        Some(k) => {
            let changed = changed_skill_text(&used);
            loaded[k] = used;
            changed
        }
        None => {
            loaded.push(used);
            text
        }
    }
}
