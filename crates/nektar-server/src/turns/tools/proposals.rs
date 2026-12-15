//! The tool that proposes a change to one of the user's documents, or a new one: the change is
//! kept as a proposal, and made only when the user approves it (store/proposals.rs).
//!
//! The model may propose documents of a type once the skill that describes the type is loaded:
//! the skill says how such a document is written. A proposal is the whole document as it would
//! be, or changes to the one there is, and the files it would carry.

use std::sync::Arc;

use serde_json::{Map, Value, json};

use super::documents::{Segment, document_file, path_segments};
use super::image::{find_picture, scratch_file};
use super::{Call, UsedSkill};
use crate::App;
use crate::sandbox::mime_for;
use crate::store::{
    Document, DocumentFile, DocumentLimits, Message, NewProposal, Proposal, Role, changed_paths,
};
use crate::turns::reply::Reply;
use crate::turns::request::{Picture, SKILL_TOOL, picture_label};
use crate::turns::steps::{ProposalStep, State, Step};

pub const PROPOSE_TOOL: &str = "propose_document";

/// How many of a proposal's changed keys its step and answer list.
const LISTED_CHANGES: usize = 20;

/// A type of document a skill describes.
#[derive(Clone, Debug)]
pub(super) struct Described {
    pub(super) document_type: String,
    /// the skill's name
    pub(super) skill: String,
    /// only the user chooses the skill: the model can't load it
    pub(super) manual: bool,
}

/// The documents an answer may propose, and how many it has.
pub(super) struct Proposing {
    pub(super) described: Vec<Described>,
    pub(super) limits: DocumentLimits,
    pub(super) made: usize,
}

impl Proposing {
    /// The types the model may propose now: those whose skill is `loaded`, or is one it can load.
    pub(super) fn types(&self, loaded: &[UsedSkill]) -> Vec<String> {
        self.described
            .iter()
            .filter(|d| !d.manual || is_loaded(loaded, &d.skill))
            .map(|d| d.document_type.clone())
            .collect()
    }
}

/// What the system message says of who writes the documents: for each type a skill describes,
/// how the model proposes changes to it, or that only the user can choose its skill; that the
/// rest only the user changes. `chosen` is the skill the user chose for the message.
pub(super) fn writers_system(described: &[Described], chosen: Option<&str>) -> String {
    let key = |name: &str| name.trim().to_lowercase();
    let mut lines: Vec<String> = described
        .iter()
        .map(|d| {
            let Described {
                document_type,
                skill,
                manual,
            } = d;
            if !manual {
                format!(
                    "The {document_type} documents are written with the skill \"{skill}\": to \
                     add one or change one, load it, then propose it with {PROPOSE_TOOL}."
                )
            } else if chosen.is_some_and(|c| key(c) == key(skill)) {
                format!(
                    "The {document_type} documents are written with the skill \"{skill}\", \
                     which the user chose for this message: propose them with {PROPOSE_TOOL}."
                )
            } else {
                format!(
                    "The {document_type} documents are written with the skill \"{skill}\", \
                     which only the user chooses: you can't add or change one now. If they ask \
                     you to, tell them to choose \"{skill}\" for their message, in the message \
                     box's + menu."
                )
            }
        })
        .collect();
    lines.push(
        "Nothing you propose changes a document until the user approves it. Documents of any \
         other type only the user changes, on the Documents page."
            .to_owned(),
    );
    lines.join(" ")
}

fn is_loaded(loaded: &[UsedSkill], skill: &str) -> bool {
    let key = |name: &str| name.trim().to_lowercase();
    loaded.iter().any(|s| key(&s.name) == key(skill))
}

/// The tool, naming the types the model may propose.
pub(super) fn propose_tool(types: &[String]) -> Value {
    json!({
        "type": "function",
        "function": {
            "name": PROPOSE_TOOL,
            "description": format!(
                "Propose a change to one of the user's documents, or a new one, for the user to \
                 approve: nothing changes until they do, and they may edit it first or reject \
                 it. Load the skill that describes the type with {SKILL_TOOL} first, and write \
                 the document as it says. Give the whole document as document, or, to change \
                 one there is, changes to it: each sets the value at a path, as \
                 $.prompting.tags, or removes it. Files are taken from /work/scratch, from a \
                 document's files, or by a picture's label in the chat."
            ),
            "parameters": {
                "type": "object",
                "properties": {
                    "document_type": {"type": "string", "enum": types, "description": "its type"},
                    "topic": {"type": "string", "description": "its topic: what it is about, as a name"},
                    "document": {"type": "object", "description": "the whole document as it would be; leave out to give changes"},
                    "changes": {
                        "type": "array",
                        "description": "changes to the document there is, in order",
                        "items": {
                            "type": "object",
                            "properties": {
                                "path": {"type": "string", "description": "where, as $.prompting.tags or $.outfits[0]"},
                                "value": {"description": "the value to set there"},
                                "remove": {"type": "boolean", "description": "true to remove it"},
                            },
                            "required": ["path"],
                        },
                    },
                    "files": {
                        "type": "array",
                        "description": "files to add, replace or remove; the others stay",
                        "items": {
                            "type": "object",
                            "properties": {
                                "path": {"type": "string", "description": "the file, as /work/scratch/face.png, /work/in/documents/<type>/<topic>/<file>, or a picture's label"},
                                "name": {"type": "string", "description": "its name in the document; the file's own when left out"},
                                "description": {"type": "string", "description": "what it is, in a line"},
                                "remove": {"type": "boolean", "description": "true to remove the file named name"},
                            },
                        },
                    },
                    "why": {"type": "string", "description": "why, in a line, for the user"},
                },
                "required": ["document_type", "topic", "why"],
            },
        },
    })
}

/// What a proposal may take its files from.
pub(super) struct Sources<'a> {
    pub(super) loaded: &'a [UsedSkill],
    pub(super) pictures: &'a [Picture],
}

/// Proposes a document, with a step in the reply for it. Answers what the model is given.
pub(super) async fn propose_document(
    app: &Arc<App>,
    call: &Call,
    reply: &mut Reply,
    proposing: &mut Proposing,
    sources: &Sources<'_>,
) -> String {
    let args: Value = serde_json::from_str(if call.args.is_empty() {
        "{}"
    } else {
        &call.args
    })
    .unwrap_or(Value::Null);
    let text = |key: &str| args[key].as_str().unwrap_or_default().trim().to_owned();
    let mut step = ProposalStep {
        proposal: None,
        document_type: text("document_type"),
        topic: text("topic"),
        new: false,
        why: text("why"),
        changes: Vec::new(),
        more_changes: 0,
        files: Vec::new(),
        replaces: false,
        state: State::Ok,
        err: None,
    };
    let at = reply.field("steps").len();
    let answer = match propose(app, &args, reply, proposing, sources, &mut step, at).await {
        Ok(answer) => answer,
        Err(why) => {
            step.state = State::Err;
            step.err = Some(why.clone());
            format!("Error: {why}")
        }
    };
    reply.add_step(Step::Proposal(&step));
    reply.save().await;
    answer
}

async fn propose(
    app: &Arc<App>,
    args: &Value,
    reply: &Reply,
    proposing: &mut Proposing,
    sources: &Sources<'_>,
    step: &mut ProposalStep,
    at: usize,
) -> Result<String, String> {
    let document_type = step.document_type.clone();
    let types = proposing.types(sources.loaded);
    let described = proposing
        .described
        .iter()
        .find(|d| d.document_type == document_type)
        .filter(|_| types.contains(&document_type));
    let Some(described) = described else {
        return Err(format!(
            "no skill describes documents of type \"{document_type}\": the types you can \
             propose are {}.",
            types.join(", ")
        ));
    };
    if !is_loaded(sources.loaded, &described.skill) {
        return Err(format!(
            "load the skill \"{}\" with {SKILL_TOOL} first: it says how a {document_type} is \
             written.",
            described.skill
        ));
    }
    if proposing.made >= proposing.limits.proposals {
        return Err(format!(
            "at most {} proposals an answer: answer now, and say what's left to propose.",
            proposing.limits.proposals
        ));
    }
    if step.topic.is_empty() {
        return Err("give the document's topic: what it is about, as a name.".to_owned());
    }
    let (asked_type, asked_topic) = (document_type.clone(), step.topic.clone());
    let current = app
        .store
        .run(move |store| store.document_named(&asked_type, &asked_topic))
        .await
        .map_err(|error| format!("the documents couldn't be read: {error}"))?;
    if let Some(current) = &current {
        step.topic.clone_from(&current.topic);
    }
    step.new = current.is_none();
    let document = proposed_document(args, current.as_ref())?;
    let files = proposed_files(
        app,
        args,
        reply,
        current.as_ref(),
        proposing.limits,
        sources,
    )
    .await?;

    let before = current
        .as_ref()
        .map_or(Value::Object(Map::new()), |c| c.document.clone());
    let changes = changed_paths(&before, &document);
    let before_files = current.as_ref().map_or(&[][..], |c| &c.files[..]);
    step.files = changed_files(before_files, &files);
    if !step.new && changes.is_empty() && step.files.is_empty() {
        return Err(format!(
            "that is the {document_type} \"{}\" as it is: propose a change to it.",
            step.topic
        ));
    }
    step.changes = changes.iter().take(LISTED_CHANGES).cloned().collect();
    step.more_changes = changes.len().saturating_sub(LISTED_CHANGES);

    let new = NewProposal {
        document_type: document_type.clone(),
        topic: step.topic.clone(),
        base_version: current.as_ref().map(|c| c.version),
        document,
        files,
        why: step.why.clone(),
        conversation: reply.conversation.clone(),
        message: reply.message.id.clone(),
        step: at,
    };
    let limits = proposing.limits;
    let proposed = app
        .store
        .run(move |store| store.propose(new, limits))
        .await
        .map_err(|error| format!("it can't be proposed: {error}"))?;
    proposing.made += 1;
    step.proposal = Some(proposed.proposal.id.clone());

    step.replaces = !proposed.superseded.is_empty();
    Ok(proposed_text(&Said {
        new: step.new,
        document_type: &step.document_type,
        topic: &step.topic,
        changes: &step.changes,
        more_changes: step.more_changes,
        files: &step.files,
        replaces: step.replaces,
    }))
}

/// What a proposal's answer says of it.
struct Said<'a> {
    new: bool,
    document_type: &'a str,
    topic: &'a str,
    changes: &'a [String],
    more_changes: usize,
    files: &'a [String],
    replaces: bool,
}

/// What the model is told of a proposal it made: the same when an earlier answer's is sent again.
fn proposed_text(said: &Said<'_>) -> String {
    let Said {
        new,
        document_type,
        topic,
        changes,
        more_changes,
        files,
        replaces,
    } = said;
    let mut what = if *new {
        format!("a new {document_type} \"{topic}\"")
    } else {
        format!("a change to the {document_type} \"{topic}\"")
    };
    if !new && !changes.is_empty() {
        what.push_str(&format!(": {}", changes.join(", ")));
        if *more_changes > 0 {
            what.push_str(&format!(" and {more_changes} more"));
        }
    }
    if !files.is_empty() {
        what.push_str(&format!("; files: {}", files.join(", ")));
    }
    let replaces = if *replaces {
        " It takes the place of your earlier proposal of it in this chat."
    } else {
        ""
    };
    format!(
        "Proposed {what}. It waits for the user's approval: the document stays as it was until \
         they approve it, and they may edit it first or reject it, so don't say it changed. Tell \
         them what you proposed and why.{replaces}"
    )
}

/// The proposals an earlier answer made, each a call and its result as the model was told it;
/// `key` names the calls. The calls give what the proposal was of, not the document.
pub fn proposal_exchange(steps: &[Value], key: &str) -> Vec<Value> {
    earlier_proposals(steps)
        .into_iter()
        .enumerate()
        .flat_map(|(i, (args, note))| {
            let id = format!("call_propose_{key}_{i}");
            let call = json!({
                "id": id, "type": "function",
                "function": {"name": PROPOSE_TOOL, "arguments": args.to_string()},
            });
            [
                json!({"role": "assistant", "content": "", "tool_calls": [call]}),
                json!({"role": "tool", "tool_call_id": id, "name": PROPOSE_TOOL, "content": note}),
            ]
        })
        .collect()
}

/// The proposals of an answer's `steps`, as their calls and what the model was told.
pub fn earlier_proposals(steps: &[Value]) -> Vec<(Value, String)> {
    steps
        .iter()
        .filter(|s| s["kind"] == "proposal" && s["state"] == "ok")
        .map(|s| {
            let text = |key: &str| s[key].as_str().unwrap_or_default();
            let names = |key: &str| -> Vec<String> {
                s[key]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(Value::as_str)
                    .map(str::to_owned)
                    .collect()
            };
            let (changes, files) = (names("changes"), names("files"));
            let args = json!({
                "document_type": text("document_type"),
                "topic": text("topic"),
                "why": text("why"),
            });
            let note = proposed_text(&Said {
                new: s["new"] == true,
                document_type: text("document_type"),
                topic: text("topic"),
                changes: &changes,
                more_changes: s["more_changes"]
                    .as_u64()
                    .and_then(|n| usize::try_from(n).ok())
                    .unwrap_or_default(),
                files: &files,
                replaces: s["replaces"] == true,
            });
            (args, note)
        })
        .collect()
}

/// What each question is told of the proposals the user settled since the question before it:
/// for each of `messages` that is a question, the note it ends with, if any. Each proposal is
/// told once, by the first question after it was settled, so earlier questions read the same in
/// every request.
pub fn settled_notes(messages: &[Message], settled: &[Proposal]) -> Vec<Option<String>> {
    let mut previous: Option<i64> = None;
    let mut seen_replies: Vec<&str> = Vec::new();
    messages
        .iter()
        .map(|m| {
            if m.role == Role::Assistant {
                seen_replies.push(&m.id);
                return None;
            }
            let since = previous;
            previous = Some(m.created);
            let told: Vec<String> = settled
                .iter()
                .filter(|p| seen_replies.contains(&p.message.as_str()))
                .filter(|p| {
                    p.settled
                        .is_some_and(|t| t <= m.created && since.is_none_or(|s| t > s))
                })
                .map(settled_line)
                .collect();
            (!told.is_empty())
                .then(|| format!("(Nektar: since your last answer, {}.)", told.join("; ")))
        })
        .collect()
}

/// How a settled proposal is told.
fn settled_line(proposal: &Proposal) -> String {
    let of = format!("{} \"{}\"", proposal.document_type, proposal.topic);
    match (proposal.state.as_str(), proposal.version) {
        ("approved", Some(version)) if proposal.edited => format!(
            "the user edited your proposal of the {of} and approved it: it is version {version} \
             now, which may differ from what you proposed"
        ),
        ("approved", Some(version)) => {
            format!("the user approved your proposal of the {of}: it is version {version} now")
        }
        _ => format!("the user rejected your proposal of the {of}: it stays as it was"),
    }
}

/// The document as the proposal would have it: `document` whole, or `changes` made to the one
/// there is, or that one as it is, for a proposal of its files alone.
fn proposed_document(args: &Value, current: Option<&Document>) -> Result<Value, String> {
    let whole = args.get("document").filter(|d| !d.is_null());
    let changes = args
        .get("changes")
        .and_then(Value::as_array)
        .filter(|c| !c.is_empty());
    match (whole, changes, current) {
        (Some(_), Some(_), _) => {
            Err("give the document whole, or changes to it, not both.".to_owned())
        }
        (Some(document), None, _) if document.is_object() => Ok(document.clone()),
        (Some(_), None, _) => {
            Err("a document is a JSON object, as {\"key\": \"value\"}.".to_owned())
        }
        (None, Some(_), None) => {
            Err("there is no such document to change: propose it whole, with document.".to_owned())
        }
        (None, Some(changes), Some(current)) => {
            let mut document = current.document.clone();
            for change in changes {
                apply_change(&mut document, change)?;
            }
            Ok(document)
        }
        (None, None, Some(current)) if args.get("files").is_some() => Ok(current.document.clone()),
        (None, None, _) => Err("give the document, or changes to it.".to_owned()),
    }
}

/// One change, made to `document`: the value set at its path, or removed.
fn apply_change(document: &mut Value, change: &Value) -> Result<(), String> {
    let path = change["path"].as_str().unwrap_or_default();
    let remove = change["remove"] == true;
    let value = change.get("value");
    if !remove && value.is_none() {
        return Err(format!(
            "the change at \"{path}\" has no value: give value, or remove."
        ));
    }
    let segments = path_segments(path)?;
    let Some((last, groups)) = segments.split_last() else {
        return Err("a change's path names a part of the document, as $.prompting.".to_owned());
    };
    let mut at = document;
    let mut walked = String::from("$");
    for segment in groups {
        let next = match segment {
            Segment::Key(key) => {
                if !at.is_object() {
                    return Err(format!("{walked} isn't an object with keys."));
                }
                if at.get(key).is_none() {
                    if remove {
                        return Err(format!("{walked} has no key \"{key}\"."));
                    }
                    // a group that isn't there yet
                    at[key.as_str()] = Value::Object(Map::new());
                }
                &mut at[key.as_str()]
            }
            Segment::Place(n) => {
                let len = at.as_array().map(Vec::len);
                match len {
                    Some(len) if *n < len => &mut at[*n],
                    Some(len) => return Err(format!("{walked} has {len} items, counted from 0.")),
                    None => return Err(format!("{walked} isn't a list.")),
                }
            }
        };
        walked.push_str(&segment.said());
        at = next;
    }
    match (last, at) {
        (Segment::Key(key), Value::Object(map)) => {
            if remove {
                map.shift_remove(key)
                    .ok_or_else(|| format!("{walked} has no key \"{key}\" to remove."))?;
            } else {
                map.insert(key.clone(), value.cloned().unwrap_or(Value::Null));
            }
        }
        (Segment::Place(n), Value::Array(items)) => {
            if remove {
                if *n >= items.len() {
                    return Err(format!(
                        "{walked} has {} items, counted from 0.",
                        items.len()
                    ));
                }
                items.remove(*n);
            } else if *n < items.len() {
                items[*n] = value.cloned().unwrap_or(Value::Null);
            } else if *n == items.len() {
                items.push(value.cloned().unwrap_or(Value::Null));
            } else {
                return Err(format!(
                    "{walked} has {} items: set one of them, or [{}] to add one.",
                    items.len(),
                    items.len()
                ));
            }
        }
        (Segment::Key(_), _) => return Err(format!("{walked} isn't an object with keys.")),
        (Segment::Place(_), _) => return Err(format!("{walked} isn't a list.")),
    }
    Ok(())
}

/// The files the document would carry: those it has, with the proposal's added, replaced or
/// removed.
async fn proposed_files(
    app: &Arc<App>,
    args: &Value,
    reply: &Reply,
    current: Option<&Document>,
    limits: DocumentLimits,
    sources: &Sources<'_>,
) -> Result<Vec<DocumentFile>, String> {
    let mut files: Vec<DocumentFile> = current.map(|c| c.files.clone()).unwrap_or_default();
    let given = args.get("files").and_then(Value::as_array);
    for entry in given.into_iter().flatten() {
        let name = entry["name"].as_str().map(str::trim).unwrap_or_default();
        let description = entry["description"].as_str().map(str::trim);
        if entry["remove"] == true {
            let at = files.iter().position(|f| f.name.eq_ignore_ascii_case(name));
            let Some(at) = at else {
                return Err(format!("the document has no file \"{name}\" to remove."));
            };
            files.remove(at);
            continue;
        }
        let path = &entry["path"];
        let mut file = file_at(app, path, reply, limits, sources).await?;
        if !name.is_empty() {
            name.clone_into(&mut file.name);
        }
        let at = files
            .iter()
            .position(|f| f.name.eq_ignore_ascii_case(&file.name));
        if let Some(description) = description {
            description.clone_into(&mut file.description);
        } else if let Some(at) = at {
            // a file replaced keeps what it was said to be
            file.description.clone_from(&files[at].description);
        }
        match at {
            Some(at) => files[at] = file,
            None => files.push(file),
        }
    }
    Ok(files)
}

/// The file a proposal's `path` names: in the chat's scratch folder, a document's, or a
/// picture in the chat by its label. One from the scratch folder is put in the store.
async fn file_at(
    app: &Arc<App>,
    path: &Value,
    reply: &Reply,
    limits: DocumentLimits,
    sources: &Sources<'_>,
) -> Result<DocumentFile, String> {
    let most = (limits.file_mb as u64) << 20;
    if let Some((shown, bytes)) = scratch_file(app, &reply.conversation, path, Some(most)).await? {
        let name = shown.rsplit('/').next().unwrap_or_default().to_owned();
        let mime = mime_for(&name);
        let size = i64::try_from(bytes.len()).unwrap_or(i64::MAX);
        let hash = app
            .store
            .run(move |store| store.upload(mime, &bytes))
            .await
            .map_err(|error| format!("{shown} couldn't be kept: {error}"))?;
        return Ok(DocumentFile {
            name,
            hash,
            mime: mime.to_owned(),
            size,
            description: String::new(),
        });
    }
    if let Some((_, file)) = document_file(app, path).await? {
        return Ok(file);
    }
    if path.as_str().is_none_or(|p| p.trim().is_empty()) {
        return Err("each file is given by its path, or a remove with its name.".to_owned());
    }
    let picture = find_picture(sources.pictures, path)?;
    let hash = picture.hash.clone();
    let (mime, bytes) = app
        .store
        .run(move |store| store.attachment(&hash))
        .await
        .map_err(|error| format!("the picture couldn't be read: {error}"))?;
    let extension = match mime.as_str() {
        "image/jpeg" => "jpg",
        "image/webp" => "webp",
        _ => "png",
    };
    let name = picture.name.clone().unwrap_or_else(|| {
        format!(
            "{}.{extension}",
            picture_label(&picture.hash).replace(' ', "-")
        )
    });
    Ok(DocumentFile {
        name,
        hash: picture.hash.clone(),
        mime,
        size: i64::try_from(bytes.len()).unwrap_or(i64::MAX),
        description: String::new(),
    })
}

/// The files `after` adds, replaces or removes against `before`, by name.
fn changed_files(before: &[DocumentFile], after: &[DocumentFile]) -> Vec<String> {
    let named = |files: &[DocumentFile], name: &str| {
        files
            .iter()
            .find(|f| f.name.eq_ignore_ascii_case(name))
            .map(|f| (f.hash.clone(), f.description.clone()))
    };
    let mut changed: Vec<String> = Vec::new();
    for file in after.iter().chain(before) {
        let seen = changed.iter().any(|c| c.eq_ignore_ascii_case(&file.name));
        if !seen && named(before, &file.name) != named(after, &file.name) {
            changed.push(file.name.clone());
        }
    }
    changed
}

#[cfg(test)]
mod tests {
    use super::*;

    fn change(document: &mut Value, change: Value) -> Result<(), String> {
        apply_change(document, &change)
    }

    #[test]
    fn changes_set_and_remove_values_at_their_paths() {
        let mut document =
            json!({"look": "red hair", "outfits": ["coat"], "prompting": {"tags": "1girl"}});
        change(
            &mut document,
            json!({"path": "$.prompting.tags", "value": "1girl, freckles"}),
        )
        .unwrap();
        change(
            &mut document,
            json!({"path": "$.outfits[1]", "value": "dress"}),
        )
        .unwrap();
        change(
            &mut document,
            json!({"path": "$.outfits[0]", "remove": true}),
        )
        .unwrap();
        change(&mut document, json!({"path": "$.new.deep", "value": 1})).unwrap();
        change(&mut document, json!({"path": "look", "remove": true})).unwrap();
        assert_eq!(
            document,
            json!({"outfits": ["dress"], "prompting": {"tags": "1girl, freckles"}, "new": {"deep": 1}})
        );

        let wrong = |c: Value| change(&mut document.clone(), c).unwrap_err();
        assert!(wrong(json!({"path": "$.outfits[5]", "value": 1})).contains("has 1 items"));
        assert!(wrong(json!({"path": "$.gone", "remove": true})).contains("no key \"gone\""));
        assert!(wrong(json!({"path": "$.outfits.x", "value": 1})).contains("isn't an object"));
        assert!(wrong(json!({"path": "$.prompting.tags"})).contains("has no value"));
        assert!(wrong(json!({"path": "$", "value": 1})).contains("names a part"));
    }

    #[test]
    fn a_proposal_is_the_document_whole_or_changes_to_the_one_there_is() {
        let current = Document {
            id: "j".into(),
            document_type: "character_bible".into(),
            topic: "Jenny".into(),
            version: 2,
            created: 0,
            updated: 0,
            document: json!({"look": "red hair"}),
            files: Vec::new(),
        };
        let whole = json!({"document": {"look": "auburn"}});
        assert_eq!(
            proposed_document(&whole, Some(&current)).unwrap(),
            json!({"look": "auburn"})
        );
        let changes = json!({"changes": [{"path": "$.age", "value": 27}]});
        assert_eq!(
            proposed_document(&changes, Some(&current)).unwrap(),
            json!({"look": "red hair", "age": 27})
        );
        assert!(
            proposed_document(&changes, None)
                .unwrap_err()
                .contains("propose it whole")
        );
        let both = json!({"document": {}, "changes": [{"path": "$.a", "value": 1}]});
        assert!(
            proposed_document(&both, Some(&current))
                .unwrap_err()
                .contains("not both")
        );
        assert!(
            proposed_document(&json!({"document": [1]}), None)
                .unwrap_err()
                .contains("object")
        );
        let files_only = json!({"files": [{"path": "/work/scratch/a.png"}]});
        assert_eq!(
            proposed_document(&files_only, Some(&current)).unwrap(),
            current.document
        );
    }

    #[test]
    fn the_types_a_manual_skill_describes_are_offered_once_the_user_chose_it() {
        let proposing = Proposing {
            described: vec![
                Described {
                    document_type: "recipe".into(),
                    skill: "Recipes".into(),
                    manual: false,
                },
                Described {
                    document_type: "character_bible".into(),
                    skill: "Character bibles".into(),
                    manual: true,
                },
            ],
            limits: DocumentLimits::default(),
            made: 0,
        };
        assert_eq!(proposing.types(&[]), ["recipe"]);
        let chosen = UsedSkill {
            name: "character bibles".into(),
            text: String::new(),
            files: Vec::new(),
        };
        assert_eq!(proposing.types(&[chosen]), ["recipe", "character_bible"]);
    }

    #[test]
    fn the_system_message_says_which_skill_writes_each_type() {
        let described = [
            Described {
                document_type: "recipe".into(),
                skill: "Recipes".into(),
                manual: false,
            },
            Described {
                document_type: "character_bible".into(),
                skill: "Character bibles".into(),
                manual: true,
            },
        ];
        let text = writers_system(&described, None);
        assert!(text.contains(
            "The recipe documents are written with the skill \"Recipes\": to add one or change \
             one, load it"
        ));
        assert!(text.contains("which only the user chooses: you can't add or change one now"));
        assert!(text.contains("choose \"Character bibles\" for their message"));
        let chosen = writers_system(&described, Some("character bibles"));
        assert!(chosen.contains("which the user chose for this message"));
        assert!(writers_system(&[], None).starts_with("Nothing you propose"));
    }

    #[test]
    fn the_files_a_proposal_changes_are_named() {
        let file = |name: &str, hash: &str| DocumentFile {
            name: name.into(),
            hash: hash.into(),
            mime: "image/png".into(),
            size: 1,
            description: String::new(),
        };
        let before = [
            file("face.png", "a"),
            file("old.png", "b"),
            file("same.png", "c"),
        ];
        let after = [
            file("Face.png", "d"),
            file("same.png", "c"),
            file("new.png", "e"),
        ];
        assert_eq!(
            changed_files(&before, &after),
            ["Face.png", "new.png", "old.png"]
        );
    }
}
