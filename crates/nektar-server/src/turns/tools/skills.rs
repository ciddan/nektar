//! The skills' tools: loading a skill's instructions, and reading a text file a loaded skill
//! carries.

use std::collections::HashMap;
use std::sync::Arc;

use serde::Deserialize;
use serde_json::{Value, json};

use super::args::text;
use super::family::{Family, Stopping, tools};
use super::outcome::{Outcome, failed};
use super::shared::{Calling, Given, Shared};
use crate::App;
use crate::comfy;
use crate::store::{Message, Skill, SkillFile};
use crate::turns::answer::Stopped;
use crate::turns::reply::Reply;
use crate::turns::request::{
    UsedFile, UsedSkill, WORKFLOW_FOR_IMAGES, changed_skill_exchange, changed_skill_text, cut,
    load_skill, skill_exchange, skill_text, used_skill,
};
use crate::turns::steps::{ReadStep, State, Step};

/// The tool the model loads a skill with.
pub const SKILL_TOOL: &str = "use_skill";
/// The tool the model reads a loaded skill's text file with.
pub const SKILL_FILE_TOOL: &str = "read_skill_file";

tools! {
    pub(super) enum Tool {
        Use = SKILL_TOOL,
        ReadFile = SKILL_FILE_TOOL,
    }
}

/// The skills an answer may load, and those only the user chooses.
pub(super) struct Skills {
    /// the skills the model may load
    offered: Vec<Skill>,
    /// the skills only the user chooses: not offered to the model, but known as loaded
    manual: Vec<Skill>,
    /// what the skills' files are to the model, by hash
    what: HashMap<String, String>,
    /// a skill carries files to read: one to load, or one loaded when the answer began
    files: bool,
}

impl Family for Skills {
    type Tool = Tool;

    async fn of(given: &Given<'_>, shared: &mut Shared) -> Option<Self> {
        let what = match &shared.comfy {
            Some(base) => {
                let files = given.skills.iter().chain(given.chosen);
                what_files_are(given.app, base, files.flat_map(|s| &s.files)).await
            }
            None => HashMap::new(),
        };
        // a skill only the user chooses isn't the model's to load
        let (manual, offered) = given.skills.iter().cloned().partition(|s| s.manual);
        Some(Skills {
            offered,
            manual,
            what,
            files: false,
        })
    }

    fn system(&self, _shared: &Shared) -> Option<String> {
        (!self.offered.is_empty()).then(|| skills_system(&self.offered))
    }

    fn keeps_steps(&self) -> bool {
        false
    }

    fn offers(&self, tool: Tool, _shared: &Shared) -> bool {
        match tool {
            Tool::Use => !self.offered.is_empty(),
            Tool::ReadFile => self.files,
        }
    }

    fn definition(&self, tool: Tool, _shared: &Shared) -> Value {
        match tool {
            Tool::Use => skill_tool(&self.offered),
            Tool::ReadFile => skill_file_tool(),
        }
    }

    /// Those every answer has besides its tools' are for these.
    fn rounds(&self, tool: Tool, _shared: &Shared) -> usize {
        match tool {
            Tool::Use | Tool::ReadFile => 0,
        }
    }

    fn stopping(tool: Tool) -> Stopping {
        match tool {
            Tool::Use | Tool::ReadFile => Stopping::Finishes,
        }
    }

    async fn call(&mut self, tool: Tool, at: Calling<'_>) -> Result<Outcome, Stopped> {
        Ok(match tool {
            Tool::Use => {
                let loaded = &mut at.shared.loaded;
                use_skill(at.args.read(), at.reply, loaded, &self.offered, &self.what).into()
            }
            Tool::ReadFile => {
                read_skill_file(at.app, at.args.read(), at.reply, &at.shared.loaded).await
            }
        })
    }

    fn steered(&mut self, _ended: &Message) {}
}

impl Skills {
    /// The skills the answer starts with, as the messages that give them to the model: the one
    /// the user `chosen`, and those loaded earlier that have changed since. The reply names
    /// them. `at` is the question's place in the branch, which the messages' ids are made of.
    /// After this, which tools the answer has is settled.
    pub(super) fn start_with(
        &mut self,
        chosen: Option<Skill>,
        reply: &mut Reply,
        at: usize,
        shared: &mut Shared,
    ) -> Vec<Value> {
        let mut messages = Vec::new();
        if let Some(chosen) =
            chosen.filter(|s| !s.name.trim().is_empty() && !s.text.trim().is_empty())
        {
            let used = UsedSkill::of(&chosen, &self.what);
            reply.set("skills", json!([used_skill(&used, true)]));
            messages.extend(skill_exchange(std::slice::from_ref(&used), &at.to_string()));
            // in place of the version an earlier answer loaded, whose files may have changed
            load_skill(&mut shared.loaded, used);
        }
        // a skill loaded earlier that has changed since: the model is given it again, as the
        // model's own use_skill would, rather than go on by the instructions and files it had
        let changed: Vec<UsedSkill> = shared
            .loaded
            .iter()
            .filter_map(|old| {
                let key = |name: &str| name.trim().to_lowercase();
                let now = self
                    .offered
                    .iter()
                    .chain(&self.manual)
                    .find(|s| key(&s.name) == key(&old.name))?;
                let now = UsedSkill::of(now, &self.what);
                (!old.same_as(&now)).then_some(now)
            })
            .collect();
        if !changed.is_empty() {
            let mut all = reply.field("skills");
            all.extend(changed.iter().map(|used| used_skill(used, false)));
            reply.set("skills", json!(all));
            messages.extend(changed_skill_exchange(&changed, &format!("{at}_changed")));
            for used in changed {
                load_skill(&mut shared.loaded, used);
            }
        }

        // a skill that carries files: one to load, or one loaded
        self.files = self.offered.iter().any(|s| !s.files.is_empty())
            || shared.loaded.iter().any(|s| !s.files.is_empty());
        // a workflow that runs: in a skill to load, or one loaded
        let runs = |what: &String| what.starts_with(WORKFLOW_FOR_IMAGES);
        let mut carried = shared.loaded.iter().flat_map(|s| &s.files);
        shared.workflows = shared.comfy.is_some()
            && (self.what.values().any(runs) || carried.any(|f| runs(&f.what)));
        messages
    }
}

/// The tool that loads a skill, naming the skills the model can choose from.
fn skill_tool(skills: &[Skill]) -> Value {
    let names: Vec<&str> = skills.iter().map(|s| s.name.trim()).collect();
    json!({
        "type": "function",
        "function": {
            "name": SKILL_TOOL,
            "description": "Load a skill's instructions, with the names of the files it carries. Call it before answering when one of the skills fits the request, then follow what it says yourself.",
            "parameters": {
                "type": "object",
                "properties": {"name": {"type": "string", "enum": names, "description": "the skill"}},
                "required": ["name"],
            },
        },
    })
}

/// The tool that reads a loaded skill's text file.
fn skill_file_tool() -> Value {
    json!({
        "type": "function",
        "function": {
            "name": SKILL_FILE_TOOL,
            "description": "Read a text file that a skill you have loaded carries, as the skill's \
                            list of files names it. Answers the file's text.",
            "parameters": {
                "type": "object",
                "properties": {
                    "skill": {"type": "string", "description": "the skill's name"},
                    "file": {"type": "string", "description": "the file's name"},
                },
                "required": ["skill", "file"],
            },
        },
    })
}

/// What the model is told of its skills: each one's name and when to use it.
fn skills_system(skills: &[Skill]) -> String {
    let lines: Vec<String> = skills
        .iter()
        .map(|s| {
            let description = s.description.trim();
            let description = if description.is_empty() {
                "no description"
            } else {
                description
            };
            match &s.document_type {
                Some(document_type) => format!(
                    "- {}: {description} (it describes the documents of type {document_type}: \
                     load it to write one)",
                    s.name.trim()
                ),
                None => format!("- {}: {description}", s.name.trim()),
            }
        })
        .collect();
    format!(
        "You have skills: instructions for particular kinds of tasks. When the request fits one of them, \
         call {SKILL_TOOL} with its name before you answer, and follow its instructions. Use a skill \
         only when it fits; for anything else, answer as usual.\n\n\
         A skill is instructions for you, not a service to send work to: {SKILL_TOOL} takes only \
         the skill's name, and answers with its instructions and the names of the files it \
         carries, which you can't know before. Then you do the work yourself, as they say. Load \
         each skill you mean to follow, one that another skill names too.\n\nSkills:\n{}",
        lines.join("\n")
    )
}

/// Most of a skill's text file the model is given, in characters.
const SKILL_FILE_TEXT: usize = 12_000;

/// What names a skill's file.
#[derive(Default, Deserialize)]
#[serde(default)]
struct FileArgs {
    #[serde(deserialize_with = "text")]
    skill: String,
    #[serde(deserialize_with = "text")]
    file: String,
}

/// Reads a text file of a loaded skill, as the skill carried it when it was loaded, with a step
/// in the reply for it. Answers what the model is given.
async fn read_skill_file(
    app: &Arc<App>,
    asked: FileArgs,
    reply: &mut Reply,
    loaded: &[UsedSkill],
) -> Outcome {
    let FileArgs {
        skill: skill_name,
        file: file_name,
    } = asked;
    let read = read_skill_text(app, &skill_name, &file_name, loaded).await;
    let mut step = ReadStep {
        skill: skill_name,
        file: file_name,
        state: State::Ok,
        err: None,
        chars: None,
    };
    let answer = match read {
        Ok((skill, file, text)) => {
            step.chars = Some(text.chars().count());
            (step.skill, step.file) = (skill, file);
            format!(
                "The file \"{}\" of the skill \"{}\":\n\n{}",
                step.file,
                step.skill,
                cut(&text, SKILL_FILE_TEXT)
            )
            .into()
        }
        Err(why) => failed(&mut step, why),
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
async fn what_files_are<'a>(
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

/// What names a skill.
#[derive(Default, Deserialize)]
#[serde(default)]
struct UseArgs {
    #[serde(deserialize_with = "text")]
    name: String,
}

/// Loads the skill a call names into the reply; answers what the model is given.
fn use_skill(
    asked: UseArgs,
    reply: &mut Reply,
    loaded: &mut Vec<UsedSkill>,
    skills: &[Skill],
    what: &HashMap<String, String>,
) -> String {
    let name = asked.name;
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
