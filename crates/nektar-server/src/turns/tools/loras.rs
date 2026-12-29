//! The LoRA tool: the LoRAs a loaded skill's workflow may take besides those it names, searched
//! with LoraManager (in ComfyUI) by name, subject or style. Without LoraManager, by the names of
//! the LoRA files ComfyUI has.

use std::sync::Arc;

use serde::Deserialize;
use serde_json::{Value, json};

use super::args::{text, yes};
use super::documents::{self, ReadDocument};
use super::family::no_tool;
use super::outcome::{Failure, Outcome};
use super::shared::{Calling, Shared};
use super::skills::{file_bytes, loaded_file};
use crate::App;
use crate::comfy::{self, LoraInfo, NO_BASE_MODEL, Others, Workflow};
use crate::turns::request::{UsedSkill, cut};

/// Most LoRAs one search answers with, each with what it is.
const MOST_FOUND: usize = 20;
/// Most LoRAs one listing of names answers with.
const MOST_NAMES: usize = 200;

/// Most of a LoRA's notes the model is given, in characters.
const NOTES_TEXT: usize = 400;

/// LoraManager's node that adds the trigger words of the LoRAs that are on to the prompt, as the
/// workflow runs.
const TRIGGER_WORD_NODE: &str = "TriggerWord Toggle (LoraManager)";

/// The tool the model searches the LoRAs a workflow may take with.
pub const LORAS_TOOL: &str = "find_loras";

/// The tool that searches the LoRAs a loaded skill's workflow may take. It comes with
/// `generate_image`, whether or not a workflow has a slot of LoRAs: the list of tools stays the
/// same, and the call says when one hasn't.
pub fn loras_tool() -> Value {
    json!({
        "type": "function",
        "function": {
            "name": LORAS_TOOL,
            "description": "Search the LoRAs a workflow's slot of LoRAs takes: besides the \
                            workflow's own, any that ComfyUI has for the workflow's base model. \
                            Answers each one's name to give the slot, its base model, trigger \
                            words, tags and the user's notes. Search by a few words of its name, \
                            subject or style, as \"watercolor\" or \"jenny\": fewer words find \
                            more, and none lists them all. A search answers at most 20; with \
                            names_only it answers only their names, up to 200, to see what \
                            there is before searching for a few.",
            "parameters": {
                "type": "object",
                "properties": {
                    "skill": {"type": "string", "description": "the skill's name"},
                    "file": {"type": "string", "description": "the workflow file's name"},
                    "query": {"type": "string", "description": "a few words to search by"},
                    "names_only": {
                        "type": "boolean",
                        "description": "true: only the LoRAs' names, up to 200",
                    },
                },
                "required": ["skill", "file"],
            },
        },
    })
}

/// What a search of the LoRAs asks for.
#[derive(Default, Deserialize)]
#[serde(default)]
struct LorasArgs {
    #[serde(deserialize_with = "text")]
    skill: String,
    #[serde(deserialize_with = "text")]
    file: String,
    #[serde(deserialize_with = "text")]
    query: String,
    #[serde(deserialize_with = "yes")]
    names_only: bool,
}

/// Searches the LoRAs a loaded skill's workflow may take, as a call asks. Answers what the model
/// is given, with a note for each of the user's `documents` anchored on a LoRA it lists.
pub(super) async fn find_loras(at: Calling<'_>) -> Outcome {
    let (app, call, shared) = (at.app, at.call, at.shared);
    let Shared {
        loaded,
        comfy: Some(base),
        read,
        ..
    } = shared
    else {
        return no_tool(&call.name);
    };
    let asked: LorasArgs = at.args.read();
    let answer = match search(app, base, loaded, &asked).await {
        Ok(answer) => answer,
        Err(why) => return Failure::from(why).into(),
    };
    let names = listed(&answer);
    with_lora_notes(app, answer.into(), &names, read.as_deref()).await
}

/// A tool's answer that came across LoRAs, with a note for each document anchored on one the
/// answer hasn't read.
pub(super) async fn with_lora_notes(
    app: &Arc<App>,
    answer: Outcome,
    names: &[String],
    read: Option<&[ReadDocument]>,
) -> Outcome {
    let Some(read) = read else {
        return answer;
    };
    let notes = lora_notes(app, names, read).await;
    notes
        .into_iter()
        .fold(answer, |answer, note| answer.and(&format!("\n\n{note}")))
}

/// The notes for the documents anchored on the LoRAs named, that the answer hasn't `read`.
async fn lora_notes(app: &Arc<App>, names: &[String], read: &[ReadDocument]) -> Vec<String> {
    if names.is_empty() {
        return Vec::new();
    }
    let anchors = match app.store.run(|store| store.anchored("lora:")).await {
        Ok(anchors) => anchors,
        Err(error) => {
            tracing::warn!("the documents' anchors couldn't be read: {error}");
            return Vec::new();
        }
    };
    let keys: Vec<(String, String)> = names
        .iter()
        .map(|name| (format!("lora:{name}"), format!("the LoRA {name}")))
        .collect();
    documents::anchored_notes(&anchors, &keys, read)
}

/// The names an answer of `find_loras` may list LoRAs by: each line `- <name>`, then the end
/// or ` (` and what the LoRA is. As a name can hold ` (` itself, each place it does gives one:
/// `- Jenny (Show) (Illustrious)` gives `Jenny` and `Jenny (Show)`, and an anchor names one.
fn listed(answer: &str) -> Vec<String> {
    let mut names = Vec::new();
    for rest in answer.lines().filter_map(|line| line.strip_prefix("- ")) {
        let ends = rest.match_indices(" (").map(|(at, _)| at);
        for name in ends.chain([rest.len()]).map(|end| rest[..end].trim()) {
            if !name.is_empty() && !names.iter().any(|n| n == name) {
                names.push(name.to_owned());
            }
        }
    }
    names
}

/// The LoRAs a workflow's slots take besides their own (`nominated`), as ComfyUI (`info`) and
/// LoraManager say: those of the base model its file's `description` names, or that its own are
/// for.
pub(super) async fn others(
    app: &Arc<App>,
    base: &str,
    info: &Value,
    description: &str,
    nominated: &[String],
) -> Others {
    let installed = comfy::installed_loras(info);
    let library = app.comfy.loras(base).await;
    let library = library
        .as_deref()
        .map(Vec::as_slice)
        .map_err(String::as_str);
    comfy::other_loras(installed.as_deref(), library, description, nominated)
}

/// The search's answer, or why there is none: each LoRA with what it is, or only their names
/// (`names_only`).
async fn search(
    app: &Arc<App>,
    base: &str,
    loaded: &[UsedSkill],
    asked: &LorasArgs,
) -> Result<String, String> {
    let (_, carried) = loaded_file(loaded, &asked.skill, &asked.file)?;
    let query = asked.query.as_str();
    let bytes = file_bytes(app, carried).await?;
    let workflow = Workflow::read(&bytes)?;
    let info = app.comfy.object_info(base).await?;
    let kinds = workflow.kinds(&info)?;
    let Some(nominated) = workflow.nominated_loras(&kinds) else {
        return Err(format!(
            "The workflow {} has no slot that takes LoRAs.",
            carried.name
        ));
    };
    let slots = workflow.lora_slots(&kinds).join(" and ");
    let trigger_words = if workflow.classes().contains(&TRIGGER_WORD_NODE) {
        "The workflow adds the trigger words of the LoRAs that are on to the prompt itself."
    } else {
        "Write the trigger words of a LoRA you switch on into the prompt."
    };
    let how = format!(
        "Give the slot {slots} a LoRA by its name, with a strength: {{\"name\": 0.8}}. \
         {trigger_words}"
    );
    match others(app, base, &info, &carried.description, &nominated).await {
        Others::OfBase { base_models, names } if asked.names_only => {
            Ok(names_of_base(query, &names, &base_models, &nominated, &how))
        }
        Others::OfBase { base_models, names } => {
            let found = app.comfy.find_loras(base, query, &base_models).await?;
            Ok(of_base(
                query,
                found,
                &base_models,
                &names,
                &nominated,
                &how,
            ))
        }
        Others::Unfiltered { names, why } => {
            let most = if asked.names_only {
                MOST_NAMES
            } else {
                MOST_FOUND
            };
            Ok(unfiltered(query, names, &why, &nominated, &how, most))
        }
        Others::NoBaseModel | Others::NotAsked => {
            let listed = if nominated.is_empty() {
                "it names none".to_owned()
            } else {
                nominated.join(", ")
            };
            Ok(format!(
                "The slot {slots} takes only the workflow's own LoRAs ({listed}): \
                 {NO_BASE_MODEL}."
            ))
        }
    }
}

/// What LoraManager `found` (a page of them, and how many in all) of those the slot takes
/// (`names`, of `base_models`), as the model is told it, with `how` to use them.
fn of_base(
    query: &str,
    (found, total): (Vec<LoraInfo>, usize),
    base_models: &[String],
    names: &[String],
    own: &[String],
    how: &str,
) -> String {
    let page = found.len();
    let found: Vec<LoraInfo> = found
        .into_iter()
        .filter(|lora| lora.fits(base_models) && names.contains(&lora.name))
        .collect();
    let of = base_models.join(" or ");
    if found.is_empty() {
        return if query.is_empty() {
            format!("ComfyUI has no LoRA for {of}.")
        } else {
            format!(
                "No LoRA for {of} matches \"{query}\". Search with fewer or other words, or with \
                 none to list them all."
            )
        };
    }
    let more = found.len() > MOST_FOUND || total > page;
    let lines: Vec<String> = found
        .iter()
        .take(MOST_FOUND)
        .map(|lora| lora_line(lora, is_own(own, &lora.name)))
        .collect();
    let what = format!("The LoRAs for {of}");
    let more = more.then_some(MOST_FOUND);
    format!("{}\n{how}", found_list(query, &what, &lines, more))
}

/// Only the names of the LoRAs the slot takes (`names`, of `base_models`, and the workflow's
/// `own`) that match `query`, all of them without one, as the model is told them, with `how` to
/// use them.
fn names_of_base(
    query: &str,
    names: &[String],
    base_models: &[String],
    own: &[String],
    how: &str,
) -> String {
    let mut all: Vec<String> = own.to_vec();
    all.extend(names.iter().filter(|name| !is_own(own, name)).cloned());
    let mut found = comfy::search_names(query, &all);
    if query.is_empty() {
        found.sort_by_key(|name| name.to_lowercase());
    }
    let of = base_models.join(" or ");
    if found.is_empty() {
        return if query.is_empty() {
            format!("ComfyUI has no LoRA for {of}.")
        } else {
            format!(
                "No LoRA for {of} has a name like \"{query}\". List with fewer or other words, \
                 or with none to list them all."
            )
        };
    }
    let lines = name_lines(&found, own, MOST_NAMES);
    let what = format!("The names of the LoRAs for {of}");
    let more = (found.len() > MOST_NAMES).then_some(MOST_NAMES);
    format!(
        "{}\nSearch without names_only to learn what one is: its trigger words, tags and \
         notes.\n{how}",
        found_list(query, &what, &lines, more)
    )
}

/// A line for each of the first `most` names, marking the workflow's `own`.
fn name_lines(names: &[String], own: &[String], most: usize) -> Vec<String> {
    names
        .iter()
        .take(most)
        .map(|name| {
            let mark = if is_own(own, name) {
                " (the workflow's own)"
            } else {
                ""
            };
            format!("- {name}{mark}")
        })
        .collect()
}

/// The LoRA files ComfyUI has (`names`) that match `query`, at most `most` of them, when
/// LoraManager didn't answer (`why`), as the model is told them, with `how` to use them.
fn unfiltered(
    query: &str,
    names: Vec<String>,
    why: &str,
    own: &[String],
    how: &str,
    most: usize,
) -> String {
    let mut all: Vec<String> = own.to_vec();
    all.extend(names.into_iter().filter(|name| !is_own(own, name)));
    let found = comfy::search_names(query, &all);
    if found.is_empty() {
        return format!(
            "{why}, so this searched only the names of the LoRA files ComfyUI has, and none \
             matches \"{query}\". Search with fewer or other words, or with none to list them \
             all."
        );
    }
    let lines = name_lines(&found, own, most);
    format!(
        "{why}, so Nektar can't say which LoRAs fit the workflow's base model, nor what they \
         are: these are the names of LoRA files ComfyUI has, not filtered. Use one only if its \
         name or the skill says it fits.\n{}\n{how}",
        found_list(
            query,
            "LoRA files",
            &lines,
            (found.len() > most).then_some(most)
        )
    )
}

/// Whether a LoRA is one of the workflow's own.
fn is_own(own: &[String], name: &str) -> bool {
    own.iter().any(|n| n.eq_ignore_ascii_case(name))
}

/// The LoRAs found, `what` they are first; `more`, the most shown, when there are more than
/// these.
fn found_list(query: &str, what: &str, lines: &[String], more: Option<usize>) -> String {
    let head = if query.is_empty() {
        what.to_owned()
    } else {
        format!("{what} that match \"{query}\"")
    };
    let more = match more {
        Some(most) => format!(", the first {most}: more words find fewer"),
        None => String::new(),
    };
    format!("{head}{more}:\n{}", lines.join("\n"))
}

/// A LoRA as the model is told of it: the name to give the slot, then what it is.
fn lora_line(lora: &LoraInfo, own: bool) -> String {
    let mut about = Vec::new();
    if !lora.title.is_empty() && lora.title != lora.name {
        about.push(format!("\"{}\"", lora.title));
    }
    about.push(lora.base_model.clone());
    if !lora.folder.is_empty() {
        about.push(format!("in {}", lora.folder));
    }
    if own {
        about.push("the workflow's own".to_owned());
    }
    let mut line = format!("- {} ({})", lora.name, about.join(", "));
    if !lora.trigger_words.is_empty() {
        line.push_str(&format!(
            ". Trigger words: {}",
            lora.trigger_words.join(", ")
        ));
    }
    if !lora.tags.is_empty() {
        line.push_str(&format!(". Tags: {}", lora.tags.join(", ")));
    }
    if !lora.usage_tips.is_empty() {
        line.push_str(&format!(". Usage tips: {}", lora.usage_tips));
    }
    if !lora.notes.is_empty() {
        let notes = cut(&lora.notes, NOTES_TEXT).replace('\n', " ");
        line.push_str(&format!(". Notes: {}", notes.trim_end_matches('.')));
    }
    line.push('.');
    line
}

#[cfg(test)]
mod tests {
    use super::{MOST_NAMES, listed, names_of_base};

    #[test]
    fn the_loras_an_answer_lists_are_read_back_by_name() {
        let answer = "The LoRAs for Illustrious:\n\
                      - Jenny v2 (\"Jenny\", Illustrious, in characters). Trigger words: jen.\n\
                      - own_style (the workflow's own)\n\
                      - bare\n\
                      Give the slot loras a LoRA by its name.";
        let names = listed(answer);
        for name in ["Jenny v2", "own_style", "bare"] {
            assert!(names.iter().any(|n| n == name), "{name} in {names:?}");
        }
        // a name with " (" in it
        let names = listed("- Jenny (Show) (Illustrious, in characters)");
        assert!(names.iter().any(|n| n == "Jenny (Show)"), "{names:?}");
    }

    #[test]
    fn a_listing_of_names_is_sorted_and_cut_at_its_most() {
        let names: Vec<String> = (0..250).map(|i| format!("lora_{i:03}")).collect();
        let own = vec!["lora_249".to_owned()];
        let answer = names_of_base("", &names, &["Krea 2".to_owned()], &own, "How.");
        assert!(
            answer.starts_with(&format!(
                "The names of the LoRAs for Krea 2, the first {MOST_NAMES}: more words find \
                 fewer:\n- lora_000\n- lora_001\n"
            )),
            "{answer}"
        );
        assert_eq!(answer.matches("\n- ").count(), MOST_NAMES);
        assert!(answer.contains("- lora_199\n"), "{answer}");
        assert!(!answer.contains("lora_200"), "{answer}");
        assert!(answer.ends_with("How."), "{answer}");

        let none = names_of_base("watercolor", &names, &["Krea 2".to_owned()], &own, "How.");
        assert!(
            none.starts_with("No LoRA for Krea 2 has a name like \"watercolor\"."),
            "{none}"
        );
    }
}
