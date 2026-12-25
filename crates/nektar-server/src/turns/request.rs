//! What a conversation's shown branch becomes in a chat request, as the page made it before turns
//! moved to the server (`web/src/lib/request.ts`, `context.svelte.ts` and `chat.svelte.ts`).
//!
//! Each message is sent from the latest summary on, with the summary in the system prompt in
//! place of the ones before it. A reply that loaded skills follows the call that loaded them, so
//! later turns still follow them; after a summary, the skills loaded before it go in the system
//! prompt. Two questions or two answers in a row, as deleting the message between them leaves,
//! go as one.

use std::collections::{HashMap, HashSet};

use serde_json::{Map, Value, json};

use super::steps::MapPlace;
use super::tools::{
    Offered, earlier_proposals, earlier_views, found_then, proposal_exchange, step_pictures,
    view_exchange,
};
use crate::store::{Message, Role, Skill};
use crate::web::{MOST_PAGES, SearchEngines, markdown_link};

/// The tool the model loads a skill with.
pub const SKILL_TOOL: &str = "use_skill";
/// The tool the model reads a loaded skill's text file with.
pub const SKILL_FILE_TOOL: &str = "read_skill_file";
/// The tool the model runs a loaded skill's ComfyUI workflow with.
pub const IMAGE_TOOL: &str = "generate_image";
/// The tool the model searches the LoRAs a workflow may take with.
pub const LORAS_TOOL: &str = "find_loras";
/// The tool the model reads what ComfyUI's nodes are with: a search, or one node's inputs.
pub const NODES_TOOL: &str = "comfy_nodes";
/// How a skill's file reads to the model when it is a workflow that runs: then its slots.
pub const WORKFLOW_FOR_IMAGES: &str = "ComfyUI workflow for generate_image.";
/// Where the sandbox has the files of the skills loaded, each skill's in a folder of its name.
pub const SANDBOX_SKILLS: &str = "/work/in/skills";

/// Where the summary goes in the system prompt.
const SUMMARY_INTRO: &str =
    "The earlier part of this conversation is no longer shown to you. This is a summary of it:";

/// Where the skills loaded before a summary go in the system prompt.
const SKILLS_INTRO: &str =
    "These skills were loaded earlier in the conversation; keep following them where they apply:";

/// A skill as a reply loaded it: its name, instructions and files then.
#[derive(Clone, Debug, PartialEq)]
pub struct UsedSkill {
    pub name: String,
    pub text: String,
    pub files: Vec<UsedFile>,
}

/// A file a skill carried when it was loaded, as the model was told of it.
#[derive(Clone, Debug, PartialEq)]
pub struct UsedFile {
    pub name: String,
    pub hash: String,
    pub mime: String,
    pub size: u64,
    pub description: String,
    /// what Nektar recognized it as, when it was loaded: "ComfyUI workflow for generate_image…"
    pub what: String,
}

impl UsedSkill {
    /// A skill from the library, as it is now; `what` says what Nektar recognizes its files as,
    /// by hash.
    pub fn of(skill: &Skill, what: &HashMap<String, String>) -> Self {
        UsedSkill {
            name: skill.name.trim().to_owned(),
            text: skill.text.clone(),
            files: skill
                .files
                .iter()
                .map(|f| UsedFile {
                    name: f.name.clone(),
                    hash: f.hash.clone(),
                    mime: f.mime.clone(),
                    size: f.size.max(0) as u64,
                    description: f.description.clone(),
                    what: what.get(&f.hash).cloned().unwrap_or_default(),
                })
                .collect(),
        }
    }

    /// A skill as a reply recorded it (see [`used_skill`]).
    pub fn from_record(record: &Value) -> Option<Self> {
        let files = record
            .get("files")
            .and_then(Value::as_array)
            .map_or(&[][..], Vec::as_slice)
            .iter()
            .filter_map(|f| {
                let text = |key: &str| f.get(key).and_then(Value::as_str).map(str::to_owned);
                Some(UsedFile {
                    name: text("name")?,
                    hash: text("hash")?,
                    mime: text("mime").unwrap_or_default(),
                    size: f.get("size").and_then(Value::as_u64).unwrap_or(0),
                    description: text("description").unwrap_or_default(),
                    what: text("what").unwrap_or_default(),
                })
            })
            .collect();
        Some(UsedSkill {
            name: record.get("name")?.as_str()?.to_owned(),
            text: record.get("text")?.as_str()?.to_owned(),
            files,
        })
    }

    /// Whether the model has this skill as `other` is now: the same instructions and files.
    /// What Nektar recognized a file as isn't compared: without ComfyUI, it recognizes none.
    pub fn same_as(&self, other: &UsedSkill) -> bool {
        let file = |f: &UsedFile| (f.name.clone(), f.hash.clone(), f.description.clone());
        self.text.trim() == other.text.trim()
            && self.files.iter().map(file).eq(other.files.iter().map(file))
    }

    /// A file it carried, by name, case ignored.
    pub fn file(&self, name: &str) -> Option<&UsedFile> {
        let name = name.trim().to_lowercase();
        self.files.iter().find(|f| f.name.to_lowercase() == name)
    }
}

pub fn field_text<'a>(m: &'a Message, field: &str) -> &'a str {
    m.body.get(field).and_then(Value::as_str).unwrap_or("")
}

fn list<'a>(m: &'a Message, field: &str) -> &'a [Value] {
    m.body
        .get(field)
        .and_then(Value::as_array)
        .map_or(&[], Vec::as_slice)
}

/// Where what is sent begins: the latest message holding a summary, or the first. The first
/// message's own summary, as a fork's has, counts too: it is at 0 either way.
pub fn sent_from(messages: &[Message]) -> usize {
    (1..messages.len())
        .rev()
        .find(|&i| !field_text(&messages[i], "summary").is_empty())
        .unwrap_or(0)
}

/// The skills a reply loaded.
fn skills_of(m: &Message) -> Vec<UsedSkill> {
    list(m, "skills")
        .iter()
        .filter_map(UsedSkill::from_record)
        .collect()
}

/// The skills loaded in `messages`, each once, as last loaded, in the order first loaded.
pub fn skills_in(messages: &[Message]) -> Vec<UsedSkill> {
    let mut loaded: Vec<UsedSkill> = Vec::new();
    for skill in messages.iter().flat_map(skills_of) {
        load_skill(&mut loaded, skill);
    }
    loaded
}

/// Puts `skill` among those `loaded`, in place of an earlier version of it, by its name (case
/// and spaces aside): the model follows the one it was given last, and its files are those.
pub fn load_skill(loaded: &mut Vec<UsedSkill>, skill: UsedSkill) {
    let key = |name: &str| name.trim().to_lowercase();
    match loaded.iter_mut().find(|s| key(&s.name) == key(&skill.name)) {
        Some(earlier) => *earlier = skill,
        None => loaded.push(skill),
    }
}

/// A question with documents: their text first, each with its name, then what the user wrote.
pub fn message_text(m: &Message) -> String {
    let docs = list(m, "docs");
    if docs.is_empty() {
        return m.content.clone();
    }
    let docs: Vec<String> = docs
        .iter()
        .map(|d| {
            let name = d.get("name").and_then(Value::as_str).unwrap_or("");
            let pages = match d.get("pages").and_then(Value::as_u64) {
                Some(1) => " (1 page)".to_owned(),
                Some(n) if n > 0 => format!(" ({n} pages)"),
                _ => String::new(),
            };
            let text = d
                .get("text")
                .and_then(Value::as_str)
                .filter(|t| !t.is_empty())
                .unwrap_or("(no text: the pages are attached as images)");
            format!("Attached document \"{name}\"{pages}:\n\n{text}")
        })
        .collect();
    format!("{}\n\n---\n\n{}", docs.join("\n\n---\n\n"), m.content)
}

/// How the model names a picture in the conversation: from its hash, so the name never changes,
/// as a number would when older messages are summarized away.
pub fn picture_label(hash: &str) -> String {
    format!("picture {}", &hash[..hash.len().min(LABEL_LENGTH)])
}

/// Pictures' widths and heights in pixels, by hash: those the store could read.
pub type Sizes = HashMap<String, (u32, u32)>;

/// A picture's label, with its size when it is known: "picture 3f9a2c (1280×960)".
fn sized_label(hash: &str, sizes: &Sizes) -> String {
    match sizes.get(hash) {
        Some((width, height)) => format!("{} ({width}×{height})", picture_label(hash)),
        None => picture_label(hash),
    }
}

/// The hash's first characters a picture's label shows.
pub const LABEL_LENGTH: usize = 6;

/// A picture in the conversation the model may hand a workflow: the user's, or one it made.
#[derive(Debug, Clone, PartialEq)]
pub struct Picture {
    pub hash: String,
    /// the file's name, for a picture a workflow made
    pub name: Option<String>,
}

/// The pictures in a branch, in order: those the user attached, and those the replies made.
pub fn branch_pictures(branch: &[Message]) -> Vec<Picture> {
    let mut found: Vec<Picture> = Vec::new();
    for m in branch {
        let hashes: Vec<(String, Option<String>)> = if m.role == Role::User {
            list(m, "images")
                .iter()
                .filter_map(Value::as_str)
                .map(|hash| (hash.to_owned(), None))
                .collect()
        } else {
            made_pictures(m)
        };
        for (hash, name) in hashes {
            if !found.iter().any(|p| p.hash == hash) {
                found.push(Picture { hash, name });
            }
        }
    }
    found
}

/// Whether a workflow's picture slot can take a picture of this type: ComfyUI's Load Image
/// reads these. The pictures code writes are handed to a workflow only when it can.
pub fn loadable_picture(mime: &str) -> bool {
    matches!(mime, "image/png" | "image/jpeg" | "image/webp")
}

/// The pictures a reply made, with their names, in the order it made them: those its workflow
/// runs made, and those its code wrote or it downloaded that a workflow can take.
fn made_pictures(m: &Message) -> Vec<(String, Option<String>)> {
    let files = list(m, "files");
    let name_of = |hash: &str| {
        files
            .iter()
            .find(|f| f["hash"] == hash)
            .and_then(|f| f["name"].as_str())
            .map(str::to_owned)
    };
    // a name the reply's code wrote twice is its last picture
    let written = |name: &str| {
        files
            .iter()
            .find(|f| f["name"] == name && f["mime"].as_str().is_some_and(loadable_picture))
            .and_then(|f| f["hash"].as_str())
            .map(|hash| (hash.to_owned(), Some(name.to_owned())))
    };
    let strings = |s: &Value, key: &str| -> Vec<String> {
        s[key]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .map(str::to_owned)
            .collect()
    };
    list(m, "steps")
        .iter()
        .flat_map(|s| match s["kind"].as_str() {
            Some("image") => strings(s, "pictures")
                .into_iter()
                .map(|hash| {
                    let name = name_of(&hash);
                    (hash, name)
                })
                .collect(),
            Some("run") => strings(s, "files")
                .iter()
                .filter_map(|name| written(name))
                .collect(),
            // a picture downloaded, as the reply's files name it: none once the reply no longer
            // keeps it (its file deleted)
            Some("download") => {
                let mime = s["mime"].as_str().unwrap_or_default();
                match (s["hash"].as_str(), loadable_picture(mime)) {
                    (Some(hash), true) => name_of(hash)
                        .map(|name| (hash.to_owned(), Some(name)))
                        .into_iter()
                        .collect(),
                    _ => Vec::new(),
                }
            }
            _ => Vec::new(),
        })
        .collect()
}

/// What the sandbox has of the conversation's: its files and its repositories.
#[derive(Default)]
pub struct InPaths {
    /// each file's name in `/work/in`, by its hash
    pub files: HashMap<String, String>,
    /// the repositories in `/work/in/repos`, by name; none where there is no sandbox to ask,
    /// and the clones are told as they were
    pub repos: Option<HashSet<String>>,
    /// the languages the conversation has packages of (`node`, `deno`, `python`); none where
    /// there is no sandbox to ask, and the installs are told as they were
    pub packages: Option<HashSet<String>>,
}

impl InPaths {
    pub fn new() -> Self {
        Self::default()
    }
}

/// The names in `/work/in` of the files message `m` brought, each once.
fn in_names_of<'a>(m: &Message, in_paths: &'a InPaths) -> Vec<&'a str> {
    let mut names: Vec<&str> = Vec::new();
    for file in list(m, "files") {
        if let Some(name) = file["hash"]
            .as_str()
            .and_then(|hash| in_paths.files.get(hash))
            && !names.contains(&name.as_str())
        {
            names.push(name);
        }
    }
    names
}

/// One message as the request sends it. Its pictures go by their address in the store, which
/// the chat route makes into data, and only to a model that reads them (`pictures`); the text
/// names them, with their sizes (`sizes`), for the model to hand one to a workflow. A question's files are named as the
/// sandbox has them (`in_paths`): here, where they came, and not in the run tool, whose
/// description goes at the top of the prompt, where a change makes the model read it all again.
/// An answer's reasoning goes with it only when `reasoning`: see [`api_messages`].
pub fn api_message(
    m: &Message,
    pictures: bool,
    in_paths: &InPaths,
    sizes: &Sizes,
    reasoning: bool,
) -> Value {
    let images: Vec<&str> = list(m, "images").iter().filter_map(Value::as_str).collect();
    let mut text = message_text(m);
    let mut add = |line: String| {
        text = if text.is_empty() {
            line
        } else {
            format!("{text}\n\n{line}")
        };
    };
    if m.role == Role::User && !images.is_empty() {
        let labels: Vec<String> = images.iter().map(|hash| sized_label(hash, sizes)).collect();
        add(format!("(Attached: {}.)", labels.join(", ")));
    }
    // what the Files page deleted from it (store/files.rs): it was there, and is no more
    let deleted = list(m, "deleted").len();
    if m.role == Role::User && deleted > 0 {
        add(match deleted {
            1 => "(A file attached here has since been deleted.)".to_owned(),
            n => format!("({n} files attached here have since been deleted.)"),
        });
    }
    let names = in_names_of(m, in_paths);
    if m.role == Role::User && !names.is_empty() {
        add(format!("(In /work/in: {}.)", names.join(", ")));
    }
    let content = if pictures && !images.is_empty() {
        let mut parts = Vec::new();
        if !text.is_empty() {
            parts.push(json!({"type": "text", "text": text}));
        }
        for hash in images {
            parts.push(json!({
                "type": "image_url",
                "image_url": {"url": format!("/store/attachments/{hash}")},
            }));
        }
        Value::Array(parts)
    } else {
        Value::String(text)
    };
    let mut out = json!({"role": m.role, "content": content});
    let thought = field_text(m, "reasoning");
    if reasoning && m.role == Role::Assistant && !thought.trim().is_empty() {
        out["reasoning_content"] = json!(thought);
    }
    out
}

/// What loading a skill gives the model: its instructions, then the files it carries.
pub fn skill_text(skill: &UsedSkill) -> String {
    format!(
        "Skill \"{}\". Follow these instructions:\n\n{}{}",
        skill.name,
        skill.text.trim(),
        files_text(skill)
    )
}

/// The files a skill carries, each with the user's description of it, after its instructions:
/// nothing when it has none. The files themselves aren't sent.
fn files_text(skill: &UsedSkill) -> String {
    if skill.files.is_empty() {
        return String::new();
    }
    let mut text = format!(
        "\n\nThis skill carries these files. Read a text file with {SKILL_FILE_TOOL}; with the \
         run tool, they are in {SANDBOX_SKILLS}/{}/.",
        crate::sandbox::safe_name(&skill.name)
    );
    for file in &skill.files {
        text.push_str(&format!(
            "\n- {} ({}, {})",
            file.name,
            file.mime,
            size_text(file.size)
        ));
        let notes: Vec<&str> = [file.what.trim(), file.description.trim()]
            .into_iter()
            .filter(|note| !note.is_empty())
            .collect();
        if !notes.is_empty() {
            text.push_str(":\n  ");
            text.push_str(&notes.join("\n").replace('\n', "\n  "));
        }
    }
    text
}

/// The call that loads `skills`, and the instructions it answered with: as the model asked for
/// them, or as if it had, for a skill the user chose. `key` names the calls.
pub fn skill_exchange(skills: &[UsedSkill], key: &str) -> Vec<Value> {
    if skills.is_empty() {
        return Vec::new();
    }
    let ids: Vec<String> = (0..skills.len())
        .map(|i| format!("call_skill_{key}_{i}"))
        .collect();
    let calls: Vec<Value> = skills
        .iter()
        .zip(&ids)
        .map(|(s, id)| {
            json!({
                "id": id,
                "type": "function",
                "function": {"name": SKILL_TOOL, "arguments": json!({"name": s.name}).to_string()},
            })
        })
        .collect();
    let mut exchange = vec![json!({"role": "assistant", "content": "", "tool_calls": calls})];
    exchange.extend(skills.iter().zip(&ids).map(|(s, id)| {
        json!({"role": "tool", "tool_call_id": id, "name": SKILL_TOOL, "content": skill_text(s)})
    }));
    exchange
}

/// What the model is told of a skill loaded again that changed since it was loaded.
pub fn changed_skill_text(skill: &UsedSkill) -> String {
    format!(
        "The skill \"{}\" has changed since it was loaded earlier in this conversation. Follow \
         these instructions in place of the earlier ones.\n\n{}",
        skill.name,
        skill_text(skill)
    )
}

/// [`skill_exchange`] for skills that changed since the conversation loaded them: as if the
/// model had loaded them again, told they changed.
pub fn changed_skill_exchange(skills: &[UsedSkill], key: &str) -> Vec<Value> {
    let mut exchange = skill_exchange(skills, key);
    for (answer, skill) in exchange.iter_mut().skip(1).zip(skills) {
        answer["content"] = json!(changed_skill_text(skill));
    }
    exchange
}

/// Whether a request sends message `m`: a question, or a reply that says something, or that did
/// something it is told of again (its tool calls, the skills it loaded). Not a reply stopped
/// while it only reasoned: the model never saw a turn that is all reasoning, and answers it by
/// thinking out loud.
pub fn sent_again(m: &Message) -> bool {
    m.role == Role::User
        || !m.content.trim().is_empty()
        || !skills_of(m).is_empty()
        || !runs_text(m).is_empty()
}

/// Messages as a request sends them; `first`: the position of `messages[0]` in its branch.
///
/// A reply stopped before it wrote its answer is sent as its tool calls alone, with no empty
/// answer after them.
///
/// The model's reasoning goes back only for an answer after the last question, one that is being
/// continued: the model reads earlier answers as they were said, not thought. So every model
/// sees the same, whatever its chat template keeps, old reasoning doesn't fill the context or
/// steer the model to the same conclusions again, and what Nektar counts is what is sent. Within
/// a turn, each round's reasoning goes back with its tool calls (see `run.rs`).
pub fn api_messages(
    messages: &[Message],
    first: usize,
    pictures: bool,
    in_paths: &InPaths,
    sizes: &Sizes,
) -> Vec<Value> {
    let mut out = Vec::new();
    let last_question = messages.iter().rposition(|m| m.role == Role::User);
    for (k, m) in messages.iter().enumerate() {
        let before = out.len();
        let skills = skills_of(m);
        if m.role == Role::Assistant && !skills.is_empty() {
            out.extend(skill_exchange(&skills, &(first + k).to_string()));
        }
        // and the code it ran and the pictures it made, so the model knows what it did; the
        // last tool answer says where later code finds the files they gave, not the answer,
        // whose words the model would copy
        if m.role == Role::Assistant {
            // the repositories, packages and files downloaded first, as code that reads them
            // runs after
            // the searches and pages first, as what they found leads to the rest
            let mut exchange = web_exchange(m, &(first + k).to_string());
            exchange.extend(map_exchange(m, &(first + k).to_string()));
            exchange.extend(clone_exchange(m, &(first + k).to_string(), in_paths));
            exchange.extend(install_exchange(m, &(first + k).to_string(), in_paths));
            exchange.extend(download_exchange(m, &(first + k).to_string(), in_paths));
            exchange.extend(run_exchange(m, &(first + k).to_string()));
            exchange.extend(view_exchange(list(m, "steps"), &(first + k).to_string()));
            exchange.extend(image_exchange(m, &(first + k).to_string(), sizes));
            exchange.extend(proposal_exchange(
                list(m, "steps"),
                &(first + k).to_string(),
            ));
            let names = in_names_of(m, in_paths);
            if let Some(last) = exchange.iter_mut().rfind(|e| e["role"] == "tool")
                && !names.is_empty()
            {
                let content = last["content"].as_str().unwrap_or_default();
                last["content"] = json!(format!(
                    "{content}\n\nLater code finds them in /work/in: {}.",
                    names.join(", ")
                ));
            }
            out.extend(exchange);
        }
        let after_question = last_question.is_none_or(|q| k > q);
        let sent = api_message(m, pictures, in_paths, sizes, after_question);
        let unsaid = m.role == Role::Assistant
            && m.content.trim().is_empty()
            && sent.get("reasoning_content").is_none();
        if !(unsaid && out.len() > before) {
            out.push(sent);
        }
    }
    join_neighbours(out)
}

/// A question or an answer, not a tool call or its result.
fn plain(m: &Value) -> bool {
    matches!(m["role"].as_str(), Some("user" | "assistant"))
        && m.get("tool_calls")
            .and_then(Value::as_array)
            .is_none_or(Vec::is_empty)
}

pub fn parts(content: &Value) -> Vec<Value> {
    match content {
        Value::String(text) if text.is_empty() => Vec::new(),
        Value::String(text) => vec![json!({"type": "text", "text": text})],
        Value::Array(parts) => parts.clone(),
        _ => Vec::new(),
    }
}

/// Two questions or two answers in a row joined into one: chat templates expect a question,
/// then its answer.
pub fn join_neighbours(messages: Vec<Value>) -> Vec<Value> {
    let mut joined: Vec<Value> = Vec::new();
    for m in messages {
        if let Some(before) = joined.last_mut()
            && before["role"] == m["role"]
            && plain(before)
            && plain(&m)
        {
            before["content"] = match (&before["content"], &m["content"]) {
                (Value::String(a), Value::String(b)) => {
                    let texts: Vec<&str> = [a.as_str(), b.as_str()]
                        .into_iter()
                        .filter(|t| !t.is_empty())
                        .collect();
                    Value::String(texts.join("\n\n"))
                }
                (a, b) => Value::Array([parts(a), parts(b)].concat()),
            };
            continue;
        }
        joined.push(m);
    }
    joined
}

/// The system prompt goes first. Qwen's chat templates take one system message, at the start,
/// so it is merged into one that is already there (the tools') rather than added beside it.
pub fn with_system_prompt(mut messages: Vec<Value>, system: &str) -> Vec<Value> {
    let system = system.trim();
    if system.is_empty() {
        return messages;
    }
    match messages.first_mut() {
        Some(first) if first["role"] == "system" => {
            let rest = first["content"].as_str().unwrap_or("");
            first["content"] = json!(format!("{system}\n\n{rest}"));
        }
        _ => messages.insert(0, json!({"role": "system", "content": system})),
    }
    messages
}

/// The system prompt a request is sent with: the conversation's own, and the summary of what
/// came before message `from` of `branch`, with the skills loaded there.
pub fn system_text(prompt: &str, branch: &[Message], from: usize) -> String {
    let [prompt, summary, carried] = system_pieces(prompt, branch, from);
    [prompt, summary, carried]
        .into_iter()
        .filter(|part| !part.is_empty())
        .collect::<Vec<_>>()
        .join("\n\n")
}

/// The pieces of [`system_text`]: the conversation's prompt, the summary, and the skills loaded
/// before it; empty where there is none.
fn system_pieces(prompt: &str, branch: &[Message], from: usize) -> [String; 3] {
    let prompt = prompt.trim().to_owned();
    let summary = branch.get(from).map_or("", |m| field_text(m, "summary"));
    if summary.is_empty() {
        return [prompt, String::new(), String::new()];
    }
    let earlier = skills_in(&branch[..from]);
    let carried = if earlier.is_empty() {
        String::new()
    } else {
        let skills: Vec<String> = earlier
            .iter()
            .map(|s| format!("## {}\n\n{}{}", s.name, s.text.trim(), files_text(s)))
            .collect();
        format!("{SKILLS_INTRO}\n\n{}", skills.join("\n\n"))
    };
    [prompt, format!("{SUMMARY_INTRO}\n\n{summary}"), carried]
}

/// What a turn's system message holds besides the conversation's prompt, for the Monitor's
/// breakdown of the context (see [`crate::prompt_parts`]): the summary, the skills carried past
/// it, and the tools' instructions.
pub fn system_split(branch: &[Message], from: usize, instructions: &str) -> Value {
    let [_, summary, carried] = system_pieces("", branch, from);
    json!({"summary": summary, "skills": carried, "instructions": instructions})
}

/// The skills a model can choose from: those with a name and instructions.
pub fn usable(skills: Vec<Skill>) -> Vec<Skill> {
    skills
        .into_iter()
        .filter(|s| !s.name.trim().is_empty() && !s.text.trim().is_empty())
        .collect()
}

/// The tool that loads a skill, naming the skills the model can choose from.
pub fn skill_tool(skills: &[Skill]) -> Value {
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

/// What the model is told of its skills: each one's name and when to use it.
pub fn skills_system(skills: &[Skill]) -> String {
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

/// The tool that runs code in the sandbox.
pub const RUN_TOOL: &str = "run";

pub fn run_tool(inventory: &str, limits: super::tools::CodeLimits) -> Value {
    let super::tools::CodeLimits {
        runs,
        output,
        memory,
        swap,
        files: max_files,
        scratch_mb,
        ..
    } = limits;
    let limit = crate::sandbox::spoken(limits.sandbox().time);
    let swap = if swap == 0 {
        String::new()
    } else {
        format!(" (and {swap} GB of swap, which is slow)")
    };
    let description = format!(
        "Run Python 3, JavaScript or TypeScript, or a bash script in a sandbox: a container \
         with no network, so nothing can be downloaded or installed from it. A run may take at \
         most {limit}; the sandbox may use {memory} GB of memory{swap}, all it holds together. You \
         get the exit code and what it prints, cut at {output} characters each; print what you \
         need to see. You may run code up to {runs} times in one answer.\n\n\
         Within this answer, your runs share one sandbox, as a notebook's cells do:\n\
         - Python keeps its variables and imports from run to run, and shows the value of the \
         last line when it is an expression (end it with ; to hide it). Matplotlib figures left \
         open are saved to /work/out as PNGs, and closed.\n\
         - bash keeps its working folder and exported variables, not its other variables or \
         functions.\n\
         - Files stay wherever they were written, and background processes keep running.\n\
         - node, bun and deno run each piece of code on its own, with the files the others left.\n\
         A run stopped at the time limit interrupts Python (KeyboardInterrupt) and keeps its \
         variables; Python that won't stop, or that runs out of memory, is restarted without \
         them, and the result says so. Pass fresh: true to start a run in a new sandbox, with \
         only the files in /work/scratch and /work/out. The next answer starts a new sandbox: \
         nothing but those files carries over to it.\n\n\
         Only /tmp (256 MB), /work/scratch and /work/out can be written; the rest, /work \
         included, is read-only.\n\n\
         node, bun and deno run the code as an ES module, with top-level await, from /work/run. \
         All three take TypeScript: Node only of erasable syntax (no enums or namespaces), bun \
         and Deno whole. Deno runs with every permission, and only what is cached: import \
         npm: and jsr: packages, not URLs.\n\n\
         /work/in holds the conversation's files, read-only: those the user attached, the \
         pictures made for it, the files downloaded with {DOWNLOAD_TOOL}, and the files code \
         wrote in earlier answers. The message each came with names it there, as \"(In \
         /work/in: photo.png.)\". The git repositories cloned with {CLONE_TOOL} are in \
         /work/in/repos.\n\n\
         The packages installed with {INSTALL_TOOL} are read-only in /work/node_modules (node \
         and bun find them from code anywhere in /work), /work/python-packages (on Python's \
         path, before the sandbox's own) and /work/deno (Deno's cache), as soon as they are \
         installed.\n\n\
         Two folders keep what you write, and they are for different things:\n\
         - /work/out is for the user: every file there is attached to your reply for them to \
         download, so write only the results they asked for there. This answer's later runs \
         find them there, and later answers in /work/in. At most {max_files} files, 50 MB in \
         all.\n\
         - /work/scratch is yours: intermediate files, crops and inputs for a workflow, the \
         steps of a batch, notes. The user isn't given them. They stay in /work/scratch for \
         this conversation's later answers too, until you remove them. {scratch_mb} MB, in the \
         sandbox's memory.\n\
         When in doubt, write to /work/scratch, and copy what the user should get to /work/out \
         at the end.\n\n\
         The sandbox has:\n{inventory}"
    );
    json!({
        "type": "function",
        "function": {
            "name": RUN_TOOL,
            "description": description,
            "parameters": {
                "type": "object",
                "properties": {
                    "language": {"type": "string", "enum": ["python", "bash", "node", "bun", "deno"], "description": "what runs the code: Python, bash, or JavaScript and TypeScript with Node, bun or Deno"},
                    "code": {"type": "string", "description": "the program to run, whole"},
                    "fresh": {"type": "boolean", "description": "true to run it in a new sandbox, without what this answer's earlier runs left but the files in /work/out; false when left out"},
                },
                "required": ["language", "code"],
            },
        },
    })
}

/// What the model is told of the run tool, and the tools beside it that bring it files.
pub fn run_system() -> String {
    format!(
        "You can run code in a sandbox with the {RUN_TOOL} tool: Python, JavaScript or \
         TypeScript (with Node, bun or Deno), or a bash script, with no network. Use it to read \
         the files the user attached (a picture's metadata, a spreadsheet, a PDF's tables), to \
         calculate exactly, to convert files, or to check code, rather than guessing. The user sees the code you run and what it prints, and gets the \
         files you write to /work/out; keep your own working files in /work/scratch. Don't use \
         it for what you can answer directly. The \
         sandbox has no network, so code can't fetch anything itself: to read a public git \
         repository's code, clone it with {CLONE_TOOL}; to use packages the sandbox lacks, \
         install them with {INSTALL_TOOL}; and to work with a file from the web, download it \
         with {DOWNLOAD_TOOL}, then read it in /work/in."
    )
}

pub const CLONE_TOOL: &str = "clone_repo";

/// The tool that clones a git repository for the code, at most `most_mb` large, from GitHub,
/// GitLab or the user's `own_hosts`.
pub fn clone_tool(most_mb: u64, own_hosts: &[String]) -> Value {
    let mut hosts: Vec<&str> = crate::repos::HOSTS.to_vec();
    hosts.extend(own_hosts.iter().map(String::as_str));
    let last = hosts.pop().unwrap_or_default();
    let description = format!(
        "Clone a public git repository for the code you run: the server fetches its last commit, \
         without history, submodules or LFS files, and your runs in this conversation, now and \
         in later answers, find it read-only in /work/in/repos/<name>. Copy it to /tmp to change \
         or build it. Only https URLs on {} and {last}, at most {most_mb} MB. Cloning the same \
         URL again fetches it afresh.",
        hosts.join(", ")
    );
    json!({
        "type": "function",
        "function": {
            "name": CLONE_TOOL,
            "description": description,
            "parameters": {
                "type": "object",
                "properties": {
                    "url": {"type": "string", "description": "the repository's https URL, as https://github.com/owner/repo"},
                    "ref": {"type": "string", "description": "a branch or tag to clone; its default branch when left out"},
                },
                "required": ["url"],
            },
        },
    })
}

pub const INSTALL_TOOL: &str = "install_packages";

/// The tool that installs packages for the code, each language's at most `most` bytes.
pub fn install_tool(most: u64) -> Value {
    let description = format!(
        "Install packages for the code you run: npm's for node and bun, JSR's and npm's for \
         deno, PyPI's for python. The server installs them outside the sandbox, from the public \
         registries alone, without running any package's install scripts, and Python's from \
         wheels alone; your runs in this conversation, now and in later answers, find them \
         read-only. Give manifest, the path of a project's package.json, deno.json, \
         pyproject.toml, uv.lock or requirements.txt in /work/in, /work/scratch or /work/out: \
         its lockfile and \
         workspace come with it, and a dependency that isn't on the registry by a version (git, \
         a URL, a path) is left out. Or, for a script, give packages and their language: node \
         takes name or name@range, deno jsr:@scope/name@range or npm:name@range, python \
         requirements such as pandas>=2. Installing a language's packages again replaces them. \
         At most {} of packages a language.",
        crate::fetch::limit_text(most)
    );
    json!({
        "type": "function",
        "function": {
            "name": INSTALL_TOOL,
            "description": description,
            "parameters": {
                "type": "object",
                "properties": {
                    "manifest": {"type": "string", "description": "the project's manifest, as /work/in/repos/<name>/package.json"},
                    "packages": {"type": "array", "items": {"type": "string"}, "description": "packages for a script, without a manifest"},
                    "language": {"type": "string", "enum": ["node", "deno", "python"], "description": "whose packages they are, with packages"},
                },
            },
        },
    })
}

pub const DOWNLOAD_TOOL: &str = "download_file";

/// The tool that downloads a file for the code, within `limits`. It says where addresses come
/// from, naming search and open when they're `offered`.
pub fn download_tool(limits: super::tools::DownloadLimits, offered: Offered) -> Value {
    let (pages, found) = if offered.web {
        (
            "not web pages to read: use open for those",
            "a search's results, the links open gives from a page, the user, or an address you are \
             sure of",
        )
    } else {
        (
            "not web pages to read",
            "the user, or an address you are sure of",
        )
    };
    let description = format!(
        "Download a file from a public http or https URL for the code you run: the server \
         fetches it, and your runs in this conversation, now and in later answers, find it \
         read-only in /work/in. The user can download it too. It's for data your code reads (a \
         CSV or GeoJSON file, a picture, a PDF, an archive), {pages}. Take the address from \
         {found}: don't guess a file's path on a site. At most {} a file and {} a download, {} \
         in one answer. Fetch what you need in one file, rather than many tiles or pages from \
         one site: many sites, such as OpenStreetMap's tile servers, don't allow that.",
        crate::fetch::limit_text(limits.bytes()),
        crate::sandbox::spoken(limits.duration()),
        match limits.count {
            1 => "1 download".to_owned(),
            n => format!("{n} downloads"),
        },
    );
    json!({
        "type": "function",
        "function": {
            "name": DOWNLOAD_TOOL,
            "description": description,
            "parameters": {
                "type": "object",
                "properties": {
                    "url": {"type": "string", "description": "the file's http or https URL"},
                    "name": {"type": "string", "description": "the file's name in /work/in, with its extension; by default the one the server gives, else the URL's"},
                },
                "required": ["url"],
            },
        },
    })
}

/// The files a reply downloaded (its `download` steps, those that ended), as the call was made
/// and a note of how it went, as the conversation's later turns send them again. One the
/// sandbox no longer has (`in_paths`), as when the Files page deleted it, is said to need
/// downloading again.
fn earlier_downloads(m: &Message, in_paths: &InPaths) -> Vec<(Value, String)> {
    // with no sandbox to ask, the downloads are told as they were
    let sandbox_known = in_paths.repos.is_some();
    let files = list(m, "files");
    list(m, "steps")
        .iter()
        .filter(|s| s["kind"] == "download" && s["state"] != "run")
        .map(|s| {
            let text = |key: &str| s[key].as_str().unwrap_or_default();
            let args = json!({"url": text("url")});
            // a file deleted is gone whether or not the sandbox is asked
            let kept = files.iter().any(|f| f["hash"] == text("hash"));
            let gone = !kept || sandbox_known && !in_paths.files.contains_key(text("hash"));
            let note = if !text("err").is_empty() {
                format!("Error: {}", text("err"))
            } else if s["state"] == "stopped" {
                STOPPED.to_owned()
            } else if gone {
                format!(
                    "Downloaded {} then, but it isn't in /work/in now: download it again to use \
                     it.",
                    text("name")
                )
            } else {
                let path = in_paths.files.get(text("hash")).map_or_else(
                    || text("path").to_owned(),
                    |name| format!("/work/in/{name}"),
                );
                format!(
                    "Downloaded {} ({}, {}) from {}: in {path}.",
                    text("name"),
                    text("mime"),
                    size_text(s["size"].as_u64().unwrap_or(0)),
                    text("finalUrl"),
                )
            };
            (args, note)
        })
        .collect()
}

/// The files a reply downloaded, each download a call and its result, as later turns send
/// them; `key` names the calls.
pub fn download_exchange(m: &Message, key: &str, in_paths: &InPaths) -> Vec<Value> {
    earlier_downloads(m, in_paths)
        .into_iter()
        .enumerate()
        .flat_map(|(i, (args, note))| {
            let id = format!("call_download_{key}_{i}");
            let call = json!({
                "id": id, "type": "function",
                "function": {"name": DOWNLOAD_TOOL, "arguments": args.to_string()},
            });
            [
                json!({"role": "assistant", "content": "", "tool_calls": [call]}),
                json!({"role": "tool", "tool_call_id": id, "name": DOWNLOAD_TOOL, "content": note}),
            ]
        })
        .collect()
}

/// The searches a reply made and the pages it opened (its `search` and `open` steps, those that
/// ended), each as its call (the tool's name and arguments) and a note of what it found, as the
/// conversation's later turns send them again: a search's results by title and address, a
/// page's title and links. So an address found in one answer can be used in the next. Not the
/// snippets or the page's text: the reply said what mattered of those.
fn earlier_web(m: &Message) -> Vec<(&'static str, Value, String)> {
    let sources = list(m, "sources");
    let source = |n: &Value| {
        let k = n
            .as_u64()
            .and_then(|n| usize::try_from(n).ok())?
            .checked_sub(1)?;
        let s = sources.get(k)?;
        Some((s["title"].as_str()?, s["url"].as_str()?))
    };
    list(m, "steps")
        .iter()
        .filter(|s| {
            matches!(s["kind"].as_str(), Some("search" | "open" | "imagesearch"))
                && s["state"] != "run"
        })
        .map(|s| {
            let text = |key: &str| s[key].as_str().unwrap_or_default();
            if s["kind"] == "imagesearch" {
                return (
                    "search",
                    searched(s, json!({"query": text("q"), "kind": "images"})),
                    earlier_image_search(s),
                );
            }
            let opened = s["kind"] == "open";
            let found: Vec<(&str, &str)> = s["results"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(source)
                .collect();
            // what open said of a file before it read text of any kind
            let unread = text("err")
                .strip_prefix("not a text page (")
                .and_then(|kind| kind.strip_suffix(')'));
            let note = if let Some(kind) = unread {
                format!(
                    "{} wasn't read then: open read web pages and plain text alone, and it was \
                     {kind}. open reads text of any kind now.",
                    text("url")
                )
            } else if !text("err").is_empty() {
                format!("Error: {}", text("err"))
            } else if s["state"] == "stopped" {
                STOPPED.to_owned()
            } else if !opened {
                let lines: Vec<String> = found
                    .iter()
                    .map(|(title, url)| format!("- {title}: {url}"))
                    .collect();
                if lines.is_empty() {
                    format!("No results for \"{}\" then.", text("q"))
                } else {
                    format!("Results for \"{}\" then:\n{}", text("q"), lines.join("\n"))
                }
            } else if !text("mime").is_empty() {
                let size = s["size"]
                    .as_u64()
                    .map_or_else(|| "size unknown".to_owned(), size_text);
                format!(
                    "{} was a file, not text to read: {}, {size}.",
                    text("url"),
                    text("mime")
                )
            } else {
                let (title, url) = found.first().copied().unwrap_or(("", text("url")));
                let mut note = if title.is_empty() || title == url {
                    format!("Read {url} then.")
                } else {
                    format!("Read \"{title}\", {url}, then.")
                };
                let links: Vec<String> = s["links"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(|link| {
                        Some(markdown_link(link["text"].as_str()?, link["url"].as_str()?))
                    })
                    .collect();
                if !links.is_empty() {
                    note.push_str(&format!(" Its links, files first:\n{}", links.join("\n")));
                }
                note
            };
            let (name, args) = if opened {
                ("open", json!({"url": text("url")}))
            } else {
                ("search", searched(s, json!({"query": text("q")})))
            };
            (name, args, note)
        })
        .collect()
}

/// An earlier search's `args` as they go again: with the engine it named, and the page and
/// number of pictures it asked for.
fn searched(step: &Value, mut args: Value) -> Value {
    if step["engine"].as_str().is_some_and(|name| !name.is_empty()) {
        args["engine"] = step["engine"].clone();
    }
    for key in ["page", "count"] {
        if step[key].is_u64() {
            args[key] = step[key].clone();
        }
    }
    args
}

/// What a later turn is told of an image search: the pictures it found, by their ids, which the
/// model may still look at.
fn earlier_image_search(step: &Value) -> String {
    let text = |key: &str| step[key].as_str().unwrap_or_default();
    if !text("err").is_empty() {
        return format!("Error: {}", text("err"));
    }
    if step["state"] == "stopped" {
        return STOPPED.to_owned();
    }
    let page = step["page"].as_u64().and_then(|n| usize::try_from(n).ok());
    found_then(text("q"), page.unwrap_or(1), &step_pictures(step))
}

/// The searches and pages of a reply, each a call and its result, as later turns send them;
/// `key` names the calls.
pub fn web_exchange(m: &Message, key: &str) -> Vec<Value> {
    earlier_web(m)
        .into_iter()
        .enumerate()
        .flat_map(|(i, (name, args, note))| {
            let id = format!("call_web_{key}_{i}");
            let call = json!({
                "id": id, "type": "function",
                "function": {"name": name, "arguments": args.to_string()},
            });
            [
                json!({"role": "assistant", "content": "", "tool_calls": [call]}),
                json!({"role": "tool", "tool_call_id": id, "name": name, "content": note}),
            ]
        })
        .collect()
}

/// The repositories a reply cloned (its `clone` steps, those that ended), as the call was made
/// and a note of how it went, as the conversation's later turns send them again. One the
/// sandbox no longer has (`in_paths`), as a fork or an import of the conversation has none,
/// is said to need cloning again.
fn earlier_clones(m: &Message, in_paths: &InPaths) -> Vec<(Value, String)> {
    list(m, "steps")
        .iter()
        .filter(|s| s["kind"] == "clone" && s["state"] != "run")
        .map(|s| {
            let text = |key: &str| s[key].as_str().unwrap_or_default();
            let mut args = json!({"url": text("url")});
            if !text("ref").is_empty() {
                args["ref"] = json!(text("ref"));
            }
            let path = text("path");
            let name = path.rsplit('/').next().unwrap_or_default();
            let gone = in_paths
                .repos
                .as_ref()
                .is_some_and(|repos| !repos.contains(name));
            let note = if !text("err").is_empty() {
                format!("Error: {}", text("err"))
            } else if s["state"] == "stopped" {
                STOPPED.to_owned()
            } else if gone {
                format!(
                    "Cloned {} then, but {path} isn't there now: clone it again to use it.",
                    text("repo")
                )
            } else if text("commit").is_empty() {
                format!("Cloned {}, but it is empty: in {path}.", text("repo"))
            } else {
                format!(
                    "Cloned {} at commit {}, {}: in {path}.",
                    text("repo"),
                    text("commit"),
                    size_text(s["size"].as_u64().unwrap_or(0)),
                )
            };
            (args, note)
        })
        .collect()
}

/// The repositories a reply cloned, each clone a call and its result, as later turns send
/// them; `key` names the calls.
pub fn clone_exchange(m: &Message, key: &str, in_paths: &InPaths) -> Vec<Value> {
    earlier_clones(m, in_paths)
        .into_iter()
        .enumerate()
        .flat_map(|(i, (args, note))| {
            let id = format!("call_clone_{key}_{i}");
            let call = json!({
                "id": id, "type": "function",
                "function": {"name": CLONE_TOOL, "arguments": args.to_string()},
            });
            [
                json!({"role": "assistant", "content": "", "tool_calls": [call]}),
                json!({"role": "tool", "tool_call_id": id, "name": CLONE_TOOL, "content": note}),
            ]
        })
        .collect()
}

/// The packages a reply installed (its `install` steps, those that ended), as the call was
/// made and a note of how it went, as the conversation's later turns send them again. A set
/// the conversation no longer has (`in_paths`), as an import of it has none, is said to need
/// installing again.
fn earlier_installs(m: &Message, in_paths: &InPaths) -> Vec<(Value, String)> {
    list(m, "steps")
        .iter()
        .filter(|s| s["kind"] == "install" && s["state"] != "run")
        .map(|s| {
            let text = |key: &str| s[key].as_str().unwrap_or_default();
            let args = if s["manifest"].is_string() {
                json!({"manifest": text("manifest")})
            } else {
                json!({"packages": s["packages"], "language": s["language"]})
            };
            let gone = in_paths
                .packages
                .as_ref()
                .is_some_and(|languages| !languages.contains(text("language")));
            let path = text("path");
            let what = if text("for").is_empty() {
                String::new()
            } else {
                format!(" for {}", text("for"))
            };
            let note = if !text("err").is_empty() {
                format!("Error: {}", text("err"))
            } else if s["state"] == "stopped" {
                STOPPED.to_owned()
            } else if gone {
                format!(
                    "Installed packages{what} then, but {path} isn't there now: install them \
                     again to use them."
                )
            } else {
                let asked: Vec<String> = s["installed"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(|p| Some(format!("{} {}", p[0].as_str()?, p[1].as_str()?)))
                    .collect();
                let asked = if asked.is_empty() {
                    String::new()
                } else {
                    format!(" ({})", asked.join(", "))
                };
                let count = s["count"].as_u64().unwrap_or(0);
                let packages = if count == 1 { "package" } else { "packages" };
                format!(
                    "Installed {count} {packages}{what} with {}{asked}, {}: in {path}.",
                    text("installer"),
                    size_text(s["size"].as_u64().unwrap_or(0)),
                )
            };
            (args, note)
        })
        .collect()
}

/// The packages a reply installed, each install a call and its result, as later turns send
/// them; `key` names the calls.
pub fn install_exchange(m: &Message, key: &str, in_paths: &InPaths) -> Vec<Value> {
    earlier_installs(m, in_paths)
        .into_iter()
        .enumerate()
        .flat_map(|(i, (args, note))| {
            let id = format!("call_install_{key}_{i}");
            let call = json!({
                "id": id, "type": "function",
                "function": {"name": INSTALL_TOOL, "arguments": args.to_string()},
            });
            [
                json!({"role": "assistant", "content": "", "tool_calls": [call]}),
                json!({"role": "tool", "tool_call_id": id, "name": INSTALL_TOOL, "content": note}),
            ]
        })
        .collect()
}

/// The most of an earlier run's code, and of its output and errors, sent again with the
/// conversation, in characters.
const EARLIER_CODE: usize = 4000;
const EARLIER_OUTPUT: usize = 1500;

/// `text`, cut to its first `most` characters, saying how much was left out.
pub fn cut(text: &str, most: usize) -> String {
    match text.char_indices().nth(most) {
        None => text.to_owned(),
        Some((end, _)) => {
            let left = text[end..].chars().count();
            format!("{}\n[cut: {left} more characters]", &text[..end])
        }
    }
}

/// What the model is told of a step the user stopped before it ended.
const STOPPED: &str = "The user stopped it.";

/// The code a reply ran (its `run` steps, those that ended): its language and code, and a note
/// of how it ended, as the conversation's later turns send it again.
fn earlier_runs(m: &Message) -> Vec<(Value, String)> {
    list(m, "steps")
        .iter()
        .filter(|s| s["kind"] == "run" && s["state"] != "run")
        .map(|s| {
            let text = |key: &str| s[key].as_str().unwrap_or_default();
            let args = json!({
                "language": text("language"),
                "code": cut(text("code"), EARLIER_CODE),
            });
            let mut note = vec![if !text("err").is_empty() {
                format!("It couldn't run: {}", text("err"))
            } else if s["state"] == "stopped" {
                STOPPED.to_owned()
            } else if s["timedOut"] == true {
                "Stopped: it ran out of time.".to_owned()
            } else {
                match s["exit"].as_i64() {
                    Some(code) => format!("Exit code {code}."),
                    None => "It ended without an exit code.".to_owned(),
                }
            }];
            for (key, title) in [("stdout", "Output"), ("stderr", "Errors")] {
                if !text(key).is_empty() {
                    note.push(format!("{title}:\n{}", cut(text(key), EARLIER_OUTPUT)));
                }
            }
            let files: Vec<&str> = s["files"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(Value::as_str)
                .collect();
            if !files.is_empty() {
                note.push(format!("It wrote: {}.", files.join(", ")));
            }
            (args, note.join("\n\n"))
        })
        .collect()
}

/// The code a reply ran, each run a call and its result, as later turns send them; `key` names
/// the calls.
pub fn run_exchange(m: &Message, key: &str) -> Vec<Value> {
    earlier_runs(m)
        .into_iter()
        .enumerate()
        .flat_map(|(i, (args, note))| {
            let id = format!("call_run_{key}_{i}");
            let call = json!({
                "id": id, "type": "function",
                "function": {"name": RUN_TOOL, "arguments": args.to_string()},
            });
            [
                json!({"role": "assistant", "content": "", "tool_calls": [call]}),
                json!({"role": "tool", "tool_call_id": id, "name": RUN_TOOL, "content": note}),
            ]
        })
        .collect()
}

/// What a reply's tool calls add to what is sent, for guessing its size; empty when they add
/// nothing.
pub fn runs_text(m: &Message) -> String {
    let web = earlier_web(m)
        .into_iter()
        .map(|(_, args, note)| (args, note));
    web.chain(earlier_maps(m))
        .chain(earlier_clones(m, &InPaths::new()))
        .chain(earlier_installs(m, &InPaths::new()))
        .chain(earlier_downloads(m, &InPaths::new()))
        .chain(earlier_runs(m))
        .chain(earlier_views(list(m, "steps")))
        .chain(earlier_images(m, &Sizes::new()))
        .chain(earlier_proposals(list(m, "steps")))
        .map(|(args, note)| args.to_string() + &note)
        .collect()
}

/// What the model is told of a picture it asked for in the background, at once: the same
/// whatever became of it since, so the conversation's earlier messages read as they did, and the
/// runner's cache of them holds. A note after says how it went (see `turns::jobs`).
pub const QUEUED: &str = "Queued: ComfyUI is making the pictures, and this reply can't see or \
    show them. Finish it now without describing them, and don't pretend they're done. When they \
    are, Nektar adds them to the chat in a message of its own, and you reply to that.";

/// A reply's workflow runs that made pictures, as the model called them and what it was told:
/// the slots as set, seed included, and each picture's label and size (when `sizes` has it), to
/// hand it to a workflow again. One made in the background, as it was queued.
fn earlier_images(m: &Message, sizes: &Sizes) -> Vec<(Value, String)> {
    let made = made_pictures(m);
    list(m, "steps")
        .iter()
        .filter(|s| s["kind"] == "image" && (s["state"] == "ok" || s["background"] == true))
        .map(|s| {
            let args = json!({"skill": s["skill"], "file": s["file"], "slots": s["slots"]});
            if s["background"] == true {
                return (args, QUEUED.to_owned());
            }
            let lines: Vec<String> = s["pictures"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(Value::as_str)
                .map(|hash| {
                    let name = made
                        .iter()
                        .find(|(h, _)| h == hash)
                        .and_then(|(_, name)| name.clone())
                        .unwrap_or_default();
                    match sizes.get(hash) {
                        Some((width, height)) => {
                            format!("- {}: {name} ({width}×{height})", picture_label(hash))
                        }
                        None => format!("- {}: {name}", picture_label(hash)),
                    }
                })
                .collect();
            let note = format!(
                "Made {} with {}, shown to the user in your reply:\n{}",
                count_pictures(lines.len()),
                s["file"].as_str().unwrap_or_default(),
                lines.join("\n")
            );
            (args, note)
        })
        .collect()
}

/// "1 picture", "3 pictures".
pub fn count_pictures(n: usize) -> String {
    format!("{n} picture{}", if n == 1 { "" } else { "s" })
}

/// A reply's earlier workflow runs, as calls and answers.
pub fn image_exchange(m: &Message, key: &str, sizes: &Sizes) -> Vec<Value> {
    earlier_images(m, sizes)
        .into_iter()
        .enumerate()
        .flat_map(|(i, (args, note))| {
            let id = format!("call_image_{key}_{i}");
            let call = json!({
                "id": id, "type": "function",
                "function": {"name": IMAGE_TOOL, "arguments": args.to_string()},
            });
            [
                json!({"role": "assistant", "content": "", "tool_calls": [call]}),
                json!({"role": "tool", "tool_call_id": id, "name": IMAGE_TOOL, "content": note}),
            ]
        })
        .collect()
}

/// The tool that reads a loaded skill's text file.
pub fn skill_file_tool() -> Value {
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

/// The tool that runs a loaded skill's ComfyUI workflow. Its shape never changes with the skills
/// loaded: a tool list that changed partway through a turn would have the model read its whole
/// prompt again. It changes with how ComfyUI shares the GPU: side by side, the pictures are made
/// in the background unless the model waits for them; handing the GPU over, a call always waits.
pub fn image_tool(background: bool, most: usize) -> Value {
    const WORKFLOW: &str = "Make pictures with ComfyUI, by running a workflow that a skill you \
                            have loaded carries: its list of files says which files are \
                            workflows, and what each slot takes. Give values only for the slots \
                            you mean to set: the others keep the workflow's own. A seed of -1 \
                            picks a random one. A slot that takes a picture takes one from this \
                            chat by its label, as \"picture 3f9a2c\": the user's, or one you \
                            made; a PNG, JPEG or WebP your code wrote to /work/scratch, by its \
                            path, as \"/work/scratch/crop.png\", which the user isn't given; or \
                            one it wrote to /work/out, by its file name.";
    let mut properties = json!({
        "skill": {"type": "string", "description": "the skill's name"},
        "file": {"type": "string", "description": "the workflow file's name"},
        "slots": {
            "type": "object",
            "description": "a value for each slot to set, by the slot's name",
        },
    });
    let runs = if most == 1 {
        "You may run a workflow once in one answer.".to_owned()
    } else {
        format!("You may run workflows up to {most} times in one answer.")
    };
    let description = if background {
        properties["wait"] = json!({
            "type": "boolean",
            "description": "true: this reply waits for the pictures, only to go on from them",
        });
        format!(
            "{WORKFLOW} {runs} ComfyUI makes them in the background while the chat goes on: the call \
             answers at once, and you finish this reply without them. Later, when they are \
             done, Nektar shows them to the user under this reply, and sends you a message of \
             its own with them, their labels and seed: you answer it as a new turn, and that's \
             when you see them and say how they came out. So you needn't wait to show them, and \
             don't describe them before then. Make several in the same round, as \
             parallel calls. Set wait only when this reply can't go on without them: to make \
             the next picture from one of them, or to hand one to another workflow."
        )
    } else {
        format!(
            "{WORKFLOW} {runs} The call waits for them: they are shown to the user in your \
             reply, and you are told their labels, seed and size."
        )
    };
    json!({
        "type": "function",
        "function": {
            "name": IMAGE_TOOL,
            "description": description,
            "parameters": {
                "type": "object",
                "properties": properties,
                "required": ["skill", "file"],
            },
        },
    })
}

/// The tool that searches the LoRAs a loaded skill's workflow may take. It comes with
/// [`image_tool`], whether or not a workflow has a slot of LoRAs: the list of tools stays the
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

/// The tool that answers what ComfyUI's nodes are, from ComfyUI itself (comfy/nodes.rs).
pub fn nodes_tool() -> Value {
    json!({
        "type": "function",
        "function": {
            "name": NODES_TOOL,
            "description": "Look up the nodes installed in the user's ComfyUI, as ComfyUI \
                            describes them. With search: the nodes whose name, category or \
                            package (a custom node's repository) have every word, a line each. \
                            With node, a class name: that node's inputs, each with its type, \
                            choices, range, step, default and tooltip, and its outputs. Use it \
                            to see what a node takes, whether a custom node is installed, or \
                            what an input of a workflow's node can be set to.",
            "parameters": {
                "type": "object",
                "properties": {
                    "search": {"type": "string", "description": "words of a node's name, category or package; none lists the categories"},
                    "node": {"type": "string", "description": "a node's class name, as \"KSampler\""},
                },
            },
        },
    })
}

/// A size as "820 bytes", "14 kB" or "2.3 MB".
pub fn size_text(bytes: u64) -> String {
    match bytes {
        0..1000 => format!("{bytes} bytes"),
        1000..1_000_000 => format!("{} kB", (bytes as f64 / 1000.0).round()),
        _ => format!("{:.1} MB", bytes as f64 / 1e6),
    }
}

/// Web search's two tools, whose calls the turn runs with the server's own web code. `open`
/// points to download_file for a file it doesn't read, when that's `offered`. `search` lists the
/// `engines` it may be asked to search with alone.
pub fn web_tools(
    offered: Offered,
    engines: &SearchEngines,
    // the most pictures a search may ask for
    most_pictures: usize,
) -> [Value; 2] {
    let files = if offered.code {
        format!(
            " Anything else (a PDF, a picture, an archive) it only tells what it is: fetch that \
             for code to read with {DOWNLOAD_TOOL}."
        )
    } else {
        " Anything else (a PDF, a picture, an archive) it only tells what it is.".to_owned()
    };
    let open = format!(
        "Read what is at an address: a web page's text, cut to a few thousand characters, with \
         its links written [words](address) and the files it links to listed after it; or a text \
         file (JSON, CSV, XML, code), cut to about 12,000 characters.{files} Use it on a link \
         from the results when the snippet is not enough, or on a link a page gave."
    );
    let mut search = "Search the web. Use it for recent facts, news, prices, versions, dates, or \
                      when you are not sure of something. Returns numbered results with title, \
                      link and snippet."
        .to_owned();
    let mut properties = json!({
        "query": {"type": "string", "description": "the search: a few words, in the language that fits best"},
    });
    if offered.images {
        search.push_str(
            " With kind images it finds pictures instead, and shows them to the user as a grid in \
             your reply: use it when the user wants to see something, or you need a picture to use.",
        );
        properties["kind"] = json!({
            "type": "string",
            "enum": ["web", "images"],
            "description": "images: pictures, shown to the user as a grid; web (the default): pages",
        });
        properties["count"] = json!({
            "type": "integer",
            "description": format!(
                "with kind images, how many pictures to find and show, 1 to {most_pictures}: the \
                 number the user asks for (2 for \"two pictures\", 1 for \"a picture\"). Leave it out \
                 when they don't say: {most_pictures} then."
            ),
        });
    }
    if let Some(engine) = engine_property(offered, engines) {
        properties["engine"] = engine;
    }
    properties["page"] = json!({
        "type": "integer",
        "description": format!(
            "which page of the results, 1 (the default) to {MOST_PAGES}: for more of a search you \
             made, the next one, with everything else the same"
        ),
    });
    [
        json!({
            "type": "function",
            "function": {
                "name": "search",
                "description": search,
                "parameters": {
                    "type": "object",
                    "properties": properties,
                    "required": ["query"],
                },
            },
        }),
        json!({
            "type": "function",
            "function": {
                "name": "open",
                "description": open,
                "parameters": {
                    "type": "object",
                    "properties": {"url": {"type": "string", "description": "the address to read"}},
                    "required": ["url"],
                },
            },
        }),
    ]
}

/// `search`'s `engine`: the engines it may name, those for pictures when it searches for them.
/// None when there are none.
fn engine_property(offered: Offered, engines: &SearchEngines) -> Option<Value> {
    let pictures: &[String] = if offered.images { &engines.images } else { &[] };
    let mut names: Vec<&String> = engines.web.iter().collect();
    names.extend(pictures.iter().filter(|name| !engines.web.contains(name)));
    if names.is_empty() {
        return None;
    }
    let mut description = "search with this engine alone: when the user asks for one, or a search \
                           of them all found nothing useful. Leave it out otherwise: they are all \
                           asked at once."
        .to_owned();
    for (what, listed) in [
        ("pages", &engines.web[..]),
        ("pictures (kind images)", pictures),
    ] {
        if !listed.is_empty() {
            description.push_str(&format!(" For {what}: {}.", listed.join(", ")));
        }
    }
    let only: Vec<&str> = (names.iter())
        .filter(|name| engines.named.contains(name))
        .map(|name| name.as_str())
        .collect();
    if !only.is_empty() {
        description.push_str(&format!(
            " Never asked with the others, so name one when the user asks for it, and only then: {}.",
            only.join(", ")
        ));
    }
    Some(json!({"type": "string", "enum": names, "description": description}))
}

pub const MAP_TOOL: &str = "show_map";

/// The tool that shows places on a map in the reply: offered with web search, as it looks the
/// places up on the web and the page fetches the map from it. Data drawn on a map is for code
/// to draw, when that's `offered`.
pub fn map_tool(offered: Offered) -> Value {
    let data = if offered.code {
        format!(
            " It's for where things are, not for data: a chart over a region is for code to draw \
             (run, with the data fetched by {DOWNLOAD_TOOL})."
        )
    } else {
        " It's for where things are, not for data.".to_owned()
    };
    let description = format!(
        "Show places on an interactive map in your reply, each with a card: its name, what it \
         is, a picture and a line from Wikipedia. The server looks the places up (OpenStreetMap) \
         and tells you what it found and where; a place it can't find isn't shown, so don't \
         guess one. Use it when the user asks where a place is, or to see places on a map, \
         rather than describing it or drawing a map. At most {} places on a map, {} maps in \
         one answer.{data}",
        super::tools::MOST_PLACES,
        super::tools::MAPS,
    );
    json!({
        "type": "function",
        "function": {
            "name": MAP_TOOL,
            "description": description,
            "parameters": {
                "type": "object",
                "properties": {
                    "places": {
                        "type": "array",
                        "description": "the places, each a name to look up, as specific as it takes (\"Kalmar slott, Kalmar\"), or an object with lat and lon for a point you were given; either may have a label",
                        "items": {
                            "anyOf": [
                                {"type": "string"},
                                {
                                    "type": "object",
                                    "properties": {
                                        "name": {"type": "string"},
                                        "lat": {"type": "number"},
                                        "lon": {"type": "number"},
                                        "label": {"type": "string", "description": "what the map calls it, in place of its name"},
                                    },
                                },
                            ],
                        },
                    },
                    "language": {"type": "string", "description": "the language of the user's question, as a code (en, sv, de): the cards are in it where Wikipedia has it"},
                    "zoom": {"type": "number", "description": "how close to show a single place, 1 (the world) to 18 (a street); by default, the whole of it"},
                },
                "required": ["places"],
            },
        },
    })
}

/// The maps a reply showed (its `map` steps, those that ended), as the call was made and a note
/// of what it showed, as the conversation's later turns send them again: what was found where,
/// and what wasn't.
fn earlier_maps(m: &Message) -> Vec<(Value, String)> {
    list(m, "steps")
        .iter()
        .filter(|s| s["kind"] == "map" && s["state"] != "run")
        .map(|s| {
            let asked: Vec<&str> = s["asked"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(Value::as_str)
                .collect();
            let missing: Vec<&str> = s["missing"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(Value::as_str)
                .collect();
            let places: Vec<String> = s["places"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|p| serde_json::from_value::<MapPlace>(p.clone()).ok())
                .map(|p| format!("- {}", super::tools::place_line(&p)))
                .collect();
            let note = if s["state"] == "stopped" {
                STOPPED.to_owned()
            } else if places.is_empty() {
                format!(
                    "Error: {}. No map was shown.",
                    s["err"].as_str().unwrap_or("not found")
                )
            } else {
                let mut note = format!("Showed a map then of:\n{}", places.join("\n"));
                if !missing.is_empty() {
                    note.push_str(&format!("\nNot found: {}.", missing.join(", ")));
                }
                note
            };
            (json!({"places": asked}), note)
        })
        .collect()
}

/// The maps of a reply, each a call and its result, as later turns send them; `key` names the
/// calls.
pub fn map_exchange(m: &Message, key: &str) -> Vec<Value> {
    earlier_maps(m)
        .into_iter()
        .enumerate()
        .flat_map(|(i, (args, note))| {
            let id = format!("call_map_{key}_{i}");
            let call = json!({
                "id": id, "type": "function",
                "function": {"name": MAP_TOOL, "arguments": args.to_string()},
            });
            [
                json!({"role": "assistant", "content": "", "tool_calls": [call]}),
                json!({"role": "tool", "tool_call_id": id, "name": MAP_TOOL, "content": note}),
            ]
        })
        .collect()
}

/// What the model is told of web search, with today's date, as "Thursday, December 10, 2026".
pub fn web_system(today: &str, images: bool) -> String {
    let pictures = if images {
        "When the user wants to see pictures of something, or you need a picture to use, call \
         search with kind images: the pictures are shown to the user as a grid in your reply, so \
         don't list their addresses. "
    } else {
        ""
    };
    format!(
        "Today is {today}. You have three tools: search (a web search), open (reads a page) and {MAP_TOOL} (shows places on a map in your reply). Your memory is old and can be wrong: for people, projects, companies, products, numbers, dates, news or any fact worth checking, call search before answering, with a query you choose. Do not search for greetings, questions about yourself, calculations, creative writing or general explanations. \
         Cite a source by its number in square brackets, for example [1], only if that number is among the results you received; with no results write no numbers. \
         When the user asks where a place is, or to see places on a map, call {MAP_TOOL}: don't draw a map, or make one with code, to show where something is. \
         {pictures}Always answer in the language of the user's last message, whatever language the search results are in."
    )
}

/// Today in this machine's time zone, as the page wrote it: "Thursday, December 10, 2026".
pub fn today() -> String {
    const DAYS: [&str; 7] = [
        "Sunday",
        "Monday",
        "Tuesday",
        "Wednesday",
        "Thursday",
        "Friday",
        "Saturday",
    ];
    const MONTHS: [&str; 12] = [
        "January",
        "February",
        "March",
        "April",
        "May",
        "June",
        "July",
        "August",
        "September",
        "October",
        "November",
        "December",
    ];
    let tm = local_time();
    let day = DAYS[tm.tm_wday.clamp(0, 6) as usize];
    let month = MONTHS[tm.tm_mon.clamp(0, 11) as usize];
    format!("{day}, {month} {}, {}", tm.tm_mday, tm.tm_year + 1900)
}

/// Now, in this machine's time zone.
pub fn local_time() -> libc::tm {
    // SAFETY: localtime_r writes the broken-down time into `tm`, which it is given.
    unsafe {
        let now = libc::time(std::ptr::null_mut());
        let mut tm: libc::tm = std::mem::zeroed();
        libc::localtime_r(&now, &mut tm);
        tm
    }
}

/// A skill as the reply records it.
pub fn used_skill(skill: &UsedSkill, chosen: bool) -> Value {
    let mut used = Map::new();
    used.insert("name".into(), json!(skill.name));
    used.insert("text".into(), json!(skill.text));
    if !skill.files.is_empty() {
        let files: Vec<Value> = skill
            .files
            .iter()
            .map(|f| {
                let mut file = json!({"name": f.name, "hash": f.hash, "mime": f.mime,
                                      "size": f.size, "description": f.description});
                if !f.what.is_empty() {
                    file["what"] = json!(f.what);
                }
                file
            })
            .collect();
        used.insert("files".into(), json!(files));
    }
    if chosen {
        used.insert("chosen".into(), json!(true));
    }
    Value::Object(used)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pictures_side_by_side_are_offered_in_the_background_and_handed_over_always_wait() {
        let side_by_side = image_tool(true, 4);
        let function = &side_by_side["function"];
        let description = function["description"].as_str().unwrap();
        assert!(
            description.contains("ComfyUI makes them in the background"),
            "{description}"
        );
        assert!(description.contains("Set wait only when"), "{description}");
        assert_eq!(
            function["parameters"]["properties"]["wait"]["type"],
            "boolean"
        );

        assert!(
            description.contains("You may run workflows up to 4 times in one answer."),
            "{description}"
        );

        let handed_over = image_tool(false, 4);
        let function = &handed_over["function"];
        let description = function["description"].as_str().unwrap();
        assert!(description.ends_with("The call waits for them: they are shown to the user in your reply, and you are told their labels, seed and size."), "{description}");
        assert!(!description.contains("background"), "{description}");
        assert_eq!(function["parameters"]["properties"]["wait"], Value::Null);
        // what both make pictures with is described the same
        let start =
            |tool: &Value| tool["function"]["description"].as_str().unwrap()[..200].to_owned();
        assert_eq!(start(&side_by_side), start(&handed_over));
    }

    fn message(role: &str, content: &str, body: Value) -> Message {
        Message {
            id: String::new(),
            parent: None,
            created: 0,
            role: serde_json::from_value(json!(role)).unwrap(),
            content: content.into(),
            body: body.as_object().cloned().unwrap_or_default(),
        }
    }

    #[test]
    fn a_reply_s_searches_and_pages_go_again_with_their_addresses() {
        let steps = json!([
            {"kind": "search", "q": "Kalmar population", "url": "", "state": "ok", "results": [1, 2]},
            {"kind": "open", "q": "", "url": "https://stats.example/kalmar", "state": "ok",
             "title": "Kalmar in numbers", "results": [1],
             "links": [
                {"text": "The table", "url": "https://stats.example/kalmar.csv", "file": true},
                {"text": "About", "url": "https://stats.example/about", "file": false},
             ]},
            {"kind": "open", "q": "", "url": "https://stats.example/all.zip", "state": "ok",
             "results": [], "mime": "application/zip", "size": 2_300_000},
            {"kind": "open", "q": "", "url": "https://stats.example/gone", "state": "err",
             "err": "the server answered 404 Not Found: there is no page at that address.",
             "results": []},
            {"kind": "search", "q": "nothing", "url": "", "state": "ok", "results": []},
            {"kind": "open", "q": "", "url": "https://stats.example/towns.csv", "state": "err",
             "err": "not a text page (text/csv)", "results": []},
            {"kind": "open", "q": "", "url": "https://x.example", "state": "run", "results": []},
        ]);
        let sources = json!([
            {"url": "https://stats.example/kalmar", "title": "Kalmar in numbers"},
            {"url": "https://wiki.example/Kalmar", "title": "Kalmar"},
        ]);
        let m = message(
            "assistant",
            "About 41,000.",
            json!({"steps": steps, "sources": sources}),
        );
        let exchange = web_exchange(&m, "1");
        let calls: Vec<String> = exchange
            .iter()
            .filter_map(|e| {
                let f = &e["tool_calls"][0]["function"];
                Some(format!(
                    "{} {}",
                    f["name"].as_str()?,
                    f["arguments"].as_str()?
                ))
            })
            .collect();
        assert_eq!(
            calls,
            [
                r#"search {"query":"Kalmar population"}"#,
                r#"open {"url":"https://stats.example/kalmar"}"#,
                r#"open {"url":"https://stats.example/all.zip"}"#,
                r#"open {"url":"https://stats.example/gone"}"#,
                r#"search {"query":"nothing"}"#,
                r#"open {"url":"https://stats.example/towns.csv"}"#,
            ]
        );
        let notes: Vec<&str> = exchange
            .iter()
            .filter(|e| e["role"] == "tool")
            .map(|e| e["content"].as_str().unwrap())
            .collect();
        assert_eq!(
            notes,
            [
                "Results for \"Kalmar population\" then:\n- Kalmar in numbers: \
                 https://stats.example/kalmar\n- Kalmar: https://wiki.example/Kalmar",
                "Read \"Kalmar in numbers\", https://stats.example/kalmar, then. Its links, files \
                 first:\n[The table](https://stats.example/kalmar.csv)\n\
                 [About](https://stats.example/about)",
                "https://stats.example/all.zip was a file, not text to read: application/zip, 2.3 \
                 MB.",
                "Error: the server answered 404 Not Found: there is no page at that address.",
                "No results for \"nothing\" then.",
                // as open said it before it read text of any kind
                "https://stats.example/towns.csv wasn't read then: open read web pages and plain \
                 text alone, and it was text/csv. open reads text of any kind now.",
            ]
        );
    }

    #[test]
    fn the_code_a_reply_ran_goes_again_before_it_cut_short() {
        let long = "x".repeat(2000);
        let steps = json!([
            {"kind": "run", "language": "python", "code": "print(6 * 7)", "state": "ok",
             "exit": 0, "stdout": "42\n", "stderr": "", "files": ["chart.png"]},
            {"kind": "run", "language": "bash", "code": "sleep 99", "state": "err",
             "exit": null, "timedOut": true, "stdout": "", "stderr": long},
            {"kind": "run", "language": "python", "code": "", "state": "err", "err": "There is no code to run."},
            {"kind": "run", "language": "python", "code": "1", "state": "run"},
        ]);
        let branch = [
            message("user", "Chart it", json!({})),
            message("assistant", "Done.", json!({"steps": steps})),
            message("user", "Thanks", json!({})),
        ];
        let sent = api_messages(&branch, 4, false, &InPaths::new(), &Sizes::new());
        let roles: Vec<&str> = sent.iter().map(|m| m["role"].as_str().unwrap()).collect();
        assert_eq!(
            roles,
            [
                "user",
                "assistant",
                "tool",
                "assistant",
                "tool",
                "assistant",
                "tool",
                "assistant",
                "user"
            ]
        );
        let call = &sent[1]["tool_calls"][0];
        assert_eq!(call["id"], "call_run_5_0");
        assert_eq!(call["function"]["name"], "run");
        assert_eq!(
            call["function"]["arguments"],
            json!({"language": "python", "code": "print(6 * 7)"}).to_string()
        );
        assert_eq!(sent[2]["tool_call_id"], "call_run_5_0");
        assert_eq!(
            sent[2]["content"],
            "Exit code 0.\n\nOutput:\n42\n\n\nIt wrote: chart.png."
        );
        let stopped = sent[4]["content"].as_str().unwrap();
        assert!(stopped.starts_with("Stopped: it ran out of time.\n\nErrors:\nxxx"));
        assert!(stopped.ends_with("[cut: 500 more characters]"), "{stopped}");
        assert_eq!(
            sent[6]["content"],
            "It couldn't run: There is no code to run."
        );
        assert_eq!(sent[7]["content"], "Done.");
        assert!(runs_text(&branch[1]).contains("print(6 * 7)"));
    }

    #[test]
    fn the_repositories_a_reply_cloned_go_again_before_its_runs() {
        let steps = json!([
            {"kind": "run", "language": "bash", "code": "ls in/repos/tools", "state": "ok",
             "exit": 0, "stdout": "README.md\n", "stderr": ""},
            {"kind": "clone", "url": "https://github.com/me/tools", "repo": "me/tools",
             "ref": "v1", "state": "ok", "path": "/work/in/repos/tools", "commit": "abc1234",
             "size": 4_200_000},
            {"kind": "clone", "url": "https://example.com/a/b", "repo": "https://example.com/a/b",
             "state": "err", "err": "example.com isn't a host repositories can be cloned from."},
            {"kind": "clone", "url": "https://github.com/me/late", "repo": "me/late",
             "state": "run"},
        ]);
        let branch = [
            message("user", "Read my tools", json!({})),
            message("assistant", "Done.", json!({"steps": steps})),
        ];
        let sent = api_messages(&branch, 0, false, &InPaths::new(), &Sizes::new());
        let call = &sent[1]["tool_calls"][0];
        assert_eq!(call["id"], "call_clone_1_0");
        assert_eq!(call["function"]["name"], CLONE_TOOL);
        assert_eq!(
            call["function"]["arguments"],
            json!({"url": "https://github.com/me/tools", "ref": "v1"}).to_string()
        );
        assert_eq!(
            sent[2]["content"],
            "Cloned me/tools at commit abc1234, 4.2 MB: in /work/in/repos/tools."
        );
        assert_eq!(
            sent[4]["content"],
            "Error: example.com isn't a host repositories can be cloned from."
        );
        assert_eq!(sent[5]["tool_calls"][0]["function"]["name"], RUN_TOOL);
        assert_eq!(sent.len(), 8);
        assert!(runs_text(&branch[1]).contains("me/tools"));
    }

    #[test]
    fn a_repository_the_sandbox_no_longer_has_is_to_be_cloned_again() {
        let steps = json!([
            {"kind": "clone", "url": "https://github.com/me/tools", "repo": "me/tools",
             "state": "ok", "path": "/work/in/repos/tools", "commit": "abc1234", "size": 4000},
            {"kind": "clone", "url": "https://github.com/me/empty", "repo": "me/empty",
             "state": "ok", "path": "/work/in/repos/empty", "size": 0},
            {"kind": "clone", "url": "https://github.com/me/slow", "repo": "me/slow",
             "state": "stopped"},
            {"kind": "run", "language": "bash", "code": "sleep 99", "state": "stopped"},
        ]);
        let branch = [
            message("user", "Read them", json!({})),
            message("assistant", "Done.", json!({"steps": steps})),
        ];
        let told = |in_paths: &InPaths| -> Vec<Value> {
            api_messages(&branch, 0, false, in_paths, &Sizes::new())
                .into_iter()
                .filter(|m| m["role"] == "tool")
                .map(|m| m["content"].clone())
                .collect()
        };
        // a fork or an import: the conversation has no repositories
        let none = InPaths {
            repos: Some(HashSet::new()),
            ..InPaths::new()
        };
        assert_eq!(
            told(&none),
            [
                "Cloned me/tools then, but /work/in/repos/tools isn't there now: clone it again \
                 to use it.",
                "Cloned me/empty then, but /work/in/repos/empty isn't there now: clone it again \
                 to use it.",
                "The user stopped it.",
                "The user stopped it.",
            ]
        );
        let both = InPaths {
            repos: Some(["tools".to_owned(), "empty".to_owned()].into()),
            ..InPaths::new()
        };
        assert_eq!(
            told(&both)[..2],
            [
                "Cloned me/tools at commit abc1234, 4 kB: in /work/in/repos/tools.",
                "Cloned me/empty, but it is empty: in /work/in/repos/empty."
            ]
        );
    }

    #[test]
    fn the_packages_a_reply_installed_go_again_and_say_when_they_are_gone() {
        let steps = json!([
            {"kind": "install", "manifest": "/work/in/repos/tools/package.json", "language": "node",
             "for": "tools", "installer": "pnpm", "state": "ok", "installed": [["left-pad", "1.1.0"]],
             "count": 3, "size": 42_000, "path": "/work/node_modules"},
            {"kind": "install", "packages": ["nope"], "language": "python", "state": "err",
             "err": "uv couldn't install the packages (exit code 1)."},
            {"kind": "install", "packages": ["jsr:@std/path@1"], "language": "deno", "state": "stopped"},
            {"kind": "install", "packages": ["numpy"], "language": "python", "state": "run"},
        ]);
        let branch = [
            message("user", "Set it up", json!({})),
            message("assistant", "Done.", json!({"steps": steps})),
        ];
        let sent = api_messages(&branch, 0, false, &InPaths::new(), &Sizes::new());
        let call = &sent[1]["tool_calls"][0];
        assert_eq!(call["id"], "call_install_1_0");
        assert_eq!(call["function"]["name"], INSTALL_TOOL);
        assert_eq!(
            call["function"]["arguments"],
            json!({"manifest": "/work/in/repos/tools/package.json"}).to_string()
        );
        assert_eq!(
            sent[2]["content"],
            "Installed 3 packages for tools with pnpm (left-pad 1.1.0), 42 kB: in /work/node_modules."
        );
        assert_eq!(
            sent[3]["tool_calls"][0]["function"]["arguments"],
            json!({"packages": ["nope"], "language": "python"}).to_string()
        );
        assert_eq!(
            sent[4]["content"],
            "Error: uv couldn't install the packages (exit code 1)."
        );
        assert_eq!(sent[6]["content"], STOPPED);
        assert_eq!(sent.len(), 8);
        assert!(runs_text(&branch[1]).contains("left-pad 1.1.0"));

        // an import: the conversation has no packages
        let none = InPaths {
            packages: Some(HashSet::new()),
            ..InPaths::new()
        };
        let sent = api_messages(&branch, 0, false, &none, &Sizes::new());
        assert_eq!(
            sent[2]["content"],
            "Installed packages for tools then, but /work/node_modules isn't there now: install \
             them again to use them."
        );
    }

    #[test]
    fn what_is_sent_begins_at_the_latest_summary() {
        let branch = [
            message("user", "a", json!({})),
            message("assistant", "b", json!({"summary": "first"})),
            message("user", "c", json!({})),
            message("assistant", "d", json!({"summary": "second"})),
            message("user", "e", json!({})),
        ];
        assert_eq!(sent_from(&branch), 3);
        assert_eq!(sent_from(&branch[..3]), 1);
        assert_eq!(sent_from(&branch[..1]), 0);
        // a fork's summary, on the first message
        let fork = [message("user", "a", json!({"summary": "before"}))];
        assert_eq!(sent_from(&fork), 0);
        assert!(system_text("", &fork, 0).ends_with("before"));
    }

    #[test]
    fn the_system_prompt_has_the_summary_and_the_skills_loaded_before_it() {
        let skill = json!([{"name": "Haiku", "text": "Write in 5-7-5.\n"}]);
        let branch = [
            message("user", "a", json!({})),
            message("assistant", "b", json!({"skills": skill})),
            message("user", "c", json!({"summary": "They wrote haiku."})),
        ];
        assert_eq!(
            system_text(" Be brief. ", &branch, 2),
            format!(
                "Be brief.\n\n{SUMMARY_INTRO}\n\nThey wrote haiku.\n\n{SKILLS_INTRO}\n\n## Haiku\n\nWrite in 5-7-5."
            )
        );
        assert_eq!(system_text(" Be brief. ", &branch, 0), "Be brief.");
    }

    #[test]
    fn a_skill_carried_past_a_summary_keeps_its_files_and_their_descriptions() {
        let skill = json!([{"name": "Portraits", "text": "Use the workflow.", "files": [
            {"name": "p.json", "hash": "h", "mime": "application/json", "size": 2048,
             "description": "The workflow.\nTags only."}]}]);
        let branch = [
            message("user", "a", json!({})),
            message("assistant", "b", json!({"skills": skill})),
            message("user", "c", json!({"summary": "They made portraits."})),
        ];
        let carried = system_text("", &branch, 2);
        assert!(
            carried.ends_with(
                "## Portraits\n\nUse the workflow.\n\nThis skill carries these files. Read a \
                 text file with read_skill_file; with the run tool, they are in \
                 /work/in/skills/Portraits/.\n- p.json (application/json, 2 kB):\n  The \
                 workflow.\n  Tags only."
            ),
            "{carried}"
        );
        // and a reply records them as it was given them
        let used = UsedSkill::from_record(&skill[0]).unwrap();
        assert_eq!(used_skill(&used, false), skill[0]);
    }

    #[test]
    fn pictures_code_wrote_are_a_branch_s_too_when_a_workflow_can_take_them() {
        let wrote = json!({
            "steps": [
                {"kind": "run", "state": "ok", "code": "crop", "files": ["cropped.png", "notes.txt"]},
                {"kind": "run", "state": "ok", "code": "again", "files": ["cropped.png", "logo.svg"]},
                {"kind": "image", "state": "ok", "skill": "Optics", "file": "o.json",
                 "slots": {"image": "cropped.png"}, "pictures": ["dddddddd33"]},
            ],
            // the second run's cropped.png in place of the first's
            "files": [{"name": "cropped.png", "hash": "bbbbbbbb11", "mime": "image/png"},
                      {"name": "notes.txt", "hash": "cccccccc22", "mime": "text/plain"},
                      {"name": "logo.svg", "hash": "eeeeeeee44", "mime": "image/svg+xml"},
                      {"name": "nektar_00001_.png", "hash": "dddddddd33", "mime": "image/png"}],
        });
        let branch = [
            message("user", "crop it", json!({"images": ["aaaaaaaa00"]})),
            message("assistant", "Here.", wrote),
        ];
        let named = |hash: &str, name: Option<&str>| Picture {
            hash: hash.into(),
            name: name.map(str::to_owned),
        };
        assert_eq!(
            branch_pictures(&branch),
            [
                named("aaaaaaaa00", None),
                named("bbbbbbbb11", Some("cropped.png")),
                named("dddddddd33", Some("nektar_00001_.png")),
            ],
            "text and SVG aren't pictures a workflow can load"
        );
    }

    #[test]
    fn pictures_downloaded_are_a_branch_s_too_and_downloads_go_again_before_runs() {
        let steps = json!([
            {"kind": "run", "language": "bash", "code": "ls in", "state": "ok", "exit": 0,
             "stdout": "map.png\n", "stderr": ""},
            {"kind": "download", "url": "https://example.com/map", "state": "ok",
             "finalUrl": "https://cdn.example.com/map.png", "name": "map.png",
             "mime": "image/png", "size": 2400, "hash": "ffffffff55", "path": "/work/in/map.png"},
            {"kind": "download", "url": "https://example.com/towns.csv", "state": "ok",
             "finalUrl": "https://example.com/towns.csv", "name": "towns.csv",
             "mime": "text/csv", "size": 25, "hash": "gggggggg66", "path": "/work/in/towns.csv"},
            {"kind": "download", "url": "http://localhost/", "state": "err",
             "err": "not a public address: localhost"},
            {"kind": "download", "url": "https://example.com/slow", "state": "stopped"},
            {"kind": "download", "url": "https://example.com/late", "state": "run"},
        ]);
        let files = json!([
            {"name": "map.png", "hash": "ffffffff55", "mime": "image/png", "size": 2400,
             "url": "https://cdn.example.com/map.png"},
            {"name": "towns.csv", "hash": "gggggggg66", "mime": "text/csv", "size": 25,
             "url": "https://example.com/towns.csv"},
        ]);
        let branch = [
            message("user", "Map it", json!({})),
            message(
                "assistant",
                "Done.",
                json!({"steps": steps, "files": files}),
            ),
        ];
        assert_eq!(
            branch_pictures(&branch),
            [Picture {
                hash: "ffffffff55".into(),
                name: Some("map.png".into())
            }],
            "a CSV isn't a picture"
        );
        let told = |in_paths: &InPaths| -> Vec<Value> {
            api_messages(&branch, 0, false, in_paths, &Sizes::new())
                .into_iter()
                .filter(|m| m["role"] == "tool")
                .map(|m| m["content"].clone())
                .collect()
        };
        let sent = api_messages(&branch, 0, false, &InPaths::new(), &Sizes::new());
        assert_eq!(sent[1]["tool_calls"][0]["id"], "call_download_1_0");
        assert_eq!(
            sent[1]["tool_calls"][0]["function"]["arguments"],
            json!({"url": "https://example.com/map"}).to_string()
        );
        // the downloads before the run that read them
        assert_eq!(
            told(&InPaths::new())[..4],
            [
                json!(
                    "Downloaded map.png (image/png, 2 kB) from https://cdn.example.com/map.png: in \
                   /work/in/map.png."
                ),
                json!(
                    "Downloaded towns.csv (text/csv, 25 bytes) from https://example.com/towns.csv: \
                   in /work/in/towns.csv."
                ),
                json!("Error: not a public address: localhost"),
                json!("The user stopped it."),
            ]
        );
        // the sandbox has the map, by another name, and not the towns, deleted since
        let in_paths = InPaths {
            files: [("ffffffff55".to_owned(), "map (2).png".to_owned())].into(),
            repos: Some(HashSet::new()),
            packages: Some(HashSet::new()),
        };
        assert_eq!(
            told(&in_paths)[..2],
            [
                json!(
                    "Downloaded map.png (image/png, 2 kB) from https://cdn.example.com/map.png: in \
                   /work/in/map (2).png."
                ),
                json!(
                    "Downloaded towns.csv then, but it isn't in /work/in now: download it again \
                   to use it."
                ),
            ]
        );
        assert!(runs_text(&branch[1]).contains("towns.csv"));

        // the map's file deleted (the Files page, or an import without it): the step still
        // names its hash, but it's no picture to hand a workflow, and it's gone, sandbox asked
        // or not
        let without = [
            branch[0].clone(),
            message(
                "assistant",
                "Done.",
                json!({"steps": steps, "files": [files[1].clone()]}),
            ),
        ];
        assert_eq!(branch_pictures(&without), []);
        let told = api_messages(&without, 0, false, &InPaths::new(), &Sizes::new());
        assert_eq!(
            told.iter().find(|m| m["role"] == "tool").unwrap()["content"],
            "Downloaded map.png then, but it isn't in /work/in now: download it again to use it."
        );
    }

    #[test]
    fn a_branch_s_pictures_are_the_user_s_and_those_its_replies_made() {
        let made = json!({
            "steps": [{"kind": "image", "state": "ok", "skill": "Portraits", "file": "p.json",
                       "slots": {"seed": 7}, "pictures": ["bbbbbbbb11", "cccccccc22"]}],
            "files": [{"hash": "bbbbbbbb11", "name": "nektar_00001_.png"},
                      {"hash": "cccccccc22", "name": "nektar_00002_.png"}],
        });
        let branch = [
            message("user", "a fox", json!({"images": ["aaaaaaaa00"]})),
            message("assistant", "Here.", made),
            // the same picture again is one picture
            message("user", "again", json!({"images": ["aaaaaaaa00"]})),
        ];
        assert_eq!(
            branch_pictures(&branch),
            [
                Picture {
                    hash: "aaaaaaaa00".into(),
                    name: None
                },
                Picture {
                    hash: "bbbbbbbb11".into(),
                    name: Some("nektar_00001_.png".into())
                },
                Picture {
                    hash: "cccccccc22".into(),
                    name: Some("nektar_00002_.png".into())
                },
            ]
        );

        // a later turn has the run replayed, with the pictures' labels and the slots as set
        let sent = api_messages(&branch, 0, false, &InPaths::new(), &Sizes::new());
        assert_eq!(sent[0]["content"], "a fox\n\n(Attached: picture aaaaaa.)");
        assert_eq!(
            sent[1]["tool_calls"][0]["function"],
            json!({"name": "generate_image", "arguments":
                   json!({"skill": "Portraits", "file": "p.json", "slots": {"seed": 7}}).to_string()})
        );
        assert_eq!(
            sent[2]["content"],
            "Made 2 pictures with p.json, shown to the user in your reply:\n\
             - picture bbbbbb: nektar_00001_.png\n- picture cccccc: nektar_00002_.png"
        );
        assert_eq!(sent[3], json!({"role": "assistant", "content": "Here."}));
        assert!(runs_text(&branch[1]).contains("picture bbbbbb"));

        // and with the sizes the store could read
        let sizes: Sizes = [
            ("aaaaaaaa00".to_owned(), (1280, 960)),
            ("bbbbbbbb11".to_owned(), (1664, 2096)),
        ]
        .into();
        let sent = api_messages(&branch, 0, false, &InPaths::new(), &sizes);
        assert_eq!(
            sent[0]["content"],
            "a fox\n\n(Attached: picture aaaaaa (1280×960).)"
        );
        assert_eq!(
            sent[2]["content"],
            "Made 2 pictures with p.json, shown to the user in your reply:\n\
             - picture bbbbbb: nektar_00001_.png (1664×2096)\n- picture cccccc: nektar_00002_.png"
        );
    }

    #[test]
    fn the_files_a_message_brought_are_named_where_the_sandbox_has_them() {
        let file = |name: &str, hash: &str| json!({"name": name, "hash": hash});
        let branch = [
            message(
                "user",
                "What's in these?",
                json!({"files": [file("notes.md", "n1"), file("photo.png", "p1")]}),
            ),
            message(
                "assistant",
                "Done.",
                json!({
                    "steps": [{"kind": "run", "language": "python", "code": "x", "state": "ok",
                               "exit": 0, "stdout": "", "files": ["chart.png"]}],
                    "files": [file("chart.png", "c1")],
                }),
            ),
            message(
                "user",
                "And this?",
                json!({"files": [file("notes.md", "n2")]}),
            ),
        ];
        let in_paths = InPaths {
            files: [
                ("n1", "notes.md"),
                ("p1", "photo.png"),
                ("c1", "chart.png"),
                ("n2", "notes (2).md"),
            ]
            .into_iter()
            .map(|(hash, name)| (hash.to_owned(), name.to_owned()))
            .collect(),
            repos: None,
            packages: None,
        };
        let sent = api_messages(&branch, 0, false, &in_paths, &Sizes::new());
        assert_eq!(
            sent[0]["content"],
            "What's in these?\n\n(In /work/in: notes.md, photo.png.)"
        );
        // an answer's, in what its tools gave, not in its words
        assert_eq!(sent[1]["tool_calls"][0]["function"]["name"], RUN_TOOL);
        assert!(
            sent[2]["content"]
                .as_str()
                .unwrap()
                .ends_with("\n\nLater code finds them in /work/in: chart.png."),
            "{}",
            sent[2]["content"]
        );
        assert_eq!(sent[3]["content"], "Done.");
        assert_eq!(
            sent[4]["content"],
            "And this?\n\n(In /work/in: notes (2).md.)"
        );
        // without the sandbox, nothing is said of it
        let plain = api_messages(&branch, 0, false, &InPaths::new(), &Sizes::new());
        assert_eq!(plain[0]["content"], "What's in these?");
    }

    #[test]
    fn a_question_whose_files_were_deleted_says_so() {
        let one = json!({"name": "dusk.png", "mime": "image/png", "picture": true});
        let say = |deleted: Value| {
            let m = message("user", "Look", json!({"deleted": deleted}));
            api_messages(&[m], 0, true, &InPaths::new(), &Sizes::new())[0]["content"].clone()
        };
        assert_eq!(
            say(json!([one])),
            "Look\n\n(A file attached here has since been deleted.)"
        );
        assert_eq!(
            say(json!([one, one])),
            "Look\n\n(2 files attached here have since been deleted.)"
        );
    }

    #[test]
    fn documents_go_before_the_text_and_pictures_only_to_a_model_that_reads_them() {
        let m = message(
            "user",
            "What is this?",
            json!({"docs": [{"name": "a.pdf", "pages": 2, "text": "Hello"}], "images": ["abc"]}),
        );
        // the pictures named, for the model to hand one to a workflow, even one it can't see
        let text = "Attached document \"a.pdf\" (2 pages):\n\nHello\n\n---\n\nWhat is \
                    this?\n\n(Attached: picture abc.)";
        assert_eq!(
            api_messages(
                std::slice::from_ref(&m),
                0,
                true,
                &InPaths::new(),
                &Sizes::new()
            ),
            [json!({"role": "user", "content": [
                {"type": "text", "text": text},
                {"type": "image_url", "image_url": {"url": "/store/attachments/abc"}},
            ]})]
        );
        assert_eq!(
            api_messages(&[m], 0, false, &InPaths::new(), &Sizes::new()),
            [json!({"role": "user", "content": text})]
        );
    }

    #[test]
    fn a_reply_that_loaded_a_skill_follows_the_call_and_neighbours_join() {
        let branch = [
            message("user", "one", json!({})),
            message("user", "two", json!({})),
            message(
                "assistant",
                "done",
                json!({"reasoning": "hm", "skills": [{"name": "S", "text": "do it"}]}),
            ),
        ];
        let sent = api_messages(&branch, 4, false, &InPaths::new(), &Sizes::new());
        assert_eq!(sent[0], json!({"role": "user", "content": "one\n\ntwo"}));
        assert_eq!(sent[1]["tool_calls"][0]["id"], "call_skill_6_0");
        assert_eq!(sent[2]["role"], "tool");
        assert_eq!(
            sent[2]["content"],
            "Skill \"S\". Follow these instructions:\n\ndo it"
        );
        assert_eq!(
            sent[3],
            json!({"role": "assistant", "content": "done", "reasoning_content": "hm"})
        );
    }

    #[test]
    fn an_answer_s_reasoning_goes_back_only_after_the_last_question() {
        let branch = [
            message("user", "one", json!({})),
            message("assistant", "first", json!({"reasoning": "thought one"})),
            message("user", "two", json!({})),
            message("assistant", "going on", json!({"reasoning": "thought two"})),
        ];
        let sent = api_messages(&branch, 0, false, &InPaths::new(), &Sizes::new());
        // an earlier answer as it was said
        assert_eq!(sent[1], json!({"role": "assistant", "content": "first"}));
        // the answer being continued, with its reasoning
        assert_eq!(sent[3]["reasoning_content"], "thought two");
        // a new question: no answer keeps its reasoning
        let asked = [&branch[..], &[message("user", "three", json!({}))]].concat();
        let sent = api_messages(&asked, 0, false, &InPaths::new(), &Sizes::new());
        assert!(
            sent.iter().all(|m| m.get("reasoning_content").is_none()),
            "{sent:?}"
        );
    }

    #[test]
    fn a_reply_stopped_before_it_said_anything_is_sent_as_what_it_did() {
        let run = json!({"kind": "run", "language": "python", "code": "print(1)", "state": "ok",
                         "exit": 0, "stdout": "1\n", "stderr": ""});
        let stopped = |body: Value| message("assistant", "", body);
        let ran = stopped(json!({"reasoning": "hm", "steps": [run], "finish": "aborted"}));
        let branch = [
            message("user", "one", json!({})),
            ran.clone(),
            message("user", "two", json!({})),
        ];
        assert!(branch.iter().all(sent_again));
        let sent = api_messages(&branch, 0, false, &InPaths::new(), &Sizes::new());
        let roles: Vec<&str> = sent.iter().map(|m| m["role"].as_str().unwrap()).collect();
        // the call and its result, with no empty answer after them
        assert_eq!(roles, ["user", "assistant", "tool", "user"]);
        assert_eq!(sent[1]["tool_calls"][0]["function"]["name"], "run");
        assert_eq!(sent[2]["content"], "Exit code 0.\n\nOutput:\n1\n");

        // going on, it has its reasoning, which nothing else says
        let sent = api_messages(&branch[..2], 0, false, &InPaths::new(), &Sizes::new());
        assert_eq!(sent[3]["reasoning_content"], "hm");

        // a skill it loaded, or a map it showed, counts as well
        let skill = json!({"skills": [{"name": "S", "text": "do it"}]});
        assert!(sent_again(&stopped(skill)));
        let map = json!({"steps": [{"kind": "map", "asked": ["Kalmar"], "places": [],
                                    "state": "stopped"}]});
        assert!(sent_again(&stopped(map)));
        // reasoning alone doesn't, nor a call that never ended
        assert!(!sent_again(&stopped(json!({"reasoning": "hm"}))));
        let cut = json!({"steps": [{"kind": "run", "code": "1", "state": "run"}]});
        assert!(!sent_again(&stopped(cut)));
    }

    #[test]
    fn joined_neighbours_with_pictures_keep_their_parts() {
        let joined = join_neighbours(vec![
            json!({"role": "user", "content": "look"}),
            json!({"role": "user", "content": [{"type": "image_url", "image_url": {"url": "x"}}]}),
        ]);
        assert_eq!(
            joined,
            [json!({"role": "user", "content": [
                {"type": "text", "text": "look"},
                {"type": "image_url", "image_url": {"url": "x"}},
            ]})]
        );
    }

    #[test]
    fn the_system_prompt_joins_one_already_there() {
        let messages = vec![
            json!({"role": "system", "content": "Tools."}),
            json!({"role": "user", "content": "hi"}),
        ];
        let sent = with_system_prompt(messages, "Be brief.");
        assert_eq!(sent[0]["content"], "Be brief.\n\nTools.");
        assert_eq!(sent.len(), 2);
    }

    #[test]
    fn search_takes_a_kind_only_when_pictures_can_be_searched_for() {
        let offered = |images| Offered {
            web: true,
            code: false,
            images,
        };
        let search = |o| web_tools(o, &SearchEngines::default(), 50)[0]["function"].clone();
        let with = search(offered(true));
        assert_eq!(
            with["parameters"]["properties"]["kind"]["enum"],
            json!(["web", "images"])
        );
        assert_eq!(with["parameters"]["required"], json!(["query"]));
        assert!(
            with["description"]
                .as_str()
                .unwrap()
                .contains("With kind images")
        );
        let without = search(offered(false));
        assert!(without["parameters"]["properties"]["kind"].is_null());
        assert!(without["parameters"]["properties"]["count"].is_null());
        let count = |most| {
            let search = &web_tools(offered(true), &SearchEngines::default(), most)[0];
            let count = &search["function"]["parameters"]["properties"]["count"];
            count["description"].as_str().unwrap().to_owned()
        };
        assert!(count(50).contains("1 to 50") && count(50).ends_with("50 then."));
        assert!(count(5).contains("1 to 5:") && count(5).ends_with("5 then."));
        assert!(!without["description"].as_str().unwrap().contains("images"));

        assert!(web_system("today", true).contains("call search with kind images"));
        assert!(!web_system("today", false).contains("kind images"));
    }

    #[test]
    fn search_lists_the_engines_it_may_ask_alone() {
        let engines = SearchEngines {
            web: vec!["bing".into(), "both".into()],
            images: vec!["bing images".into(), "both".into()],
            named: Vec::new(),
        };
        let engine = |images, engines: &SearchEngines| {
            let offered = Offered {
                web: true,
                code: false,
                images,
            };
            web_tools(offered, engines, 50)[0]["function"]["parameters"]["properties"]["engine"]
                .clone()
        };
        let all = engine(true, &engines);
        assert_eq!(all["enum"], json!(["bing", "both", "bing images"]));
        let description = all["description"].as_str().unwrap();
        assert!(
            description
                .ends_with("For pages: bing, both. For pictures (kind images): bing images, both."),
            "{description}"
        );
        let pages = engine(false, &engines);
        assert_eq!(pages["enum"], json!(["bing", "both"]));
        assert!(!pages["description"].as_str().unwrap().contains("pictures"));
        assert!(engine(true, &SearchEngines::default()).is_null());

        // those only a search naming them asks are listed, and said to be
        let engines = SearchEngines {
            named: vec!["bing".into(), "bing images".into()],
            ..engines
        };
        let said = |images| {
            let property = engine(images, &engines);
            assert!(property["enum"].to_string().contains("\"bing\""));
            property["description"].as_str().unwrap().to_owned()
        };
        assert!(said(true).ends_with("and only then: bing, bing images."));
        assert!(said(false).ends_with("and only then: bing."));
    }

    #[test]
    fn a_reply_s_searches_go_again_with_the_engine_page_and_count_they_named() {
        let steps = json!([
            {"kind": "search", "q": "rust", "engine": "brave", "url": "", "state": "ok", "results": []},
            {"kind": "imagesearch", "q": "crab", "engine": "bing images", "state": "ok", "pictures": []},
            {"kind": "search", "q": "all", "url": "", "state": "ok", "results": []},
            {"kind": "search", "q": "all", "page": 2, "url": "", "state": "ok", "results": []},
            {"kind": "imagesearch", "q": "crab", "page": 3, "count": 2, "state": "ok", "pictures": []},
        ]);
        let m = message("assistant", "Here.", json!({"steps": steps}));
        let asked: Vec<Value> = web_exchange(&m, "1")
            .iter()
            .filter_map(|sent| sent["tool_calls"][0]["function"]["arguments"].as_str())
            .map(|args| serde_json::from_str(args).unwrap())
            .collect();
        assert_eq!(
            asked,
            [
                json!({"query": "rust", "engine": "brave"}),
                json!({"query": "crab", "kind": "images", "engine": "bing images"}),
                json!({"query": "all"}),
                json!({"query": "all", "page": 2}),
                json!({"query": "crab", "kind": "images", "page": 3, "count": 2}),
            ]
        );
    }

    #[test]
    fn a_reply_s_image_searches_go_again_with_their_pictures_ids() {
        let picture = json!({"id": "a1b2c3d4", "title": "Kalmar slott",
                             "page": "https://example.com/kalmar", "image": "https://example.com/k.jpg",
                             "size": [1600, 1067], "thumb": format!("a1b2c3d4{}", "0".repeat(56))});
        let steps = json!([
            {"kind": "imagesearch", "q": "Kalmar slott", "state": "ok", "pictures": [picture]},
            {"kind": "imagesearch", "q": "nothing", "state": "err", "err": "no image search engine is turned on in Settings", "pictures": []},
            {"kind": "imagesearch", "q": "later", "state": "run", "pictures": []},
        ]);
        let m = message("assistant", "Here.", json!({"steps": steps}));
        let exchange = web_exchange(&m, "1");
        assert_eq!(exchange.len(), 4);
        let call = &exchange[0]["tool_calls"][0]["function"];
        assert_eq!(call["name"], "search");
        let args: Value = serde_json::from_str(call["arguments"].as_str().unwrap()).unwrap();
        assert_eq!(args, json!({"query": "Kalmar slott", "kind": "images"}));
        let note = exchange[1]["content"].as_str().unwrap();
        assert!(
            note.contains("1 picture, shown to the user as a grid then"),
            "{note}"
        );
        assert!(note.contains("a1b2c3d4: Kalmar slott (1600×1067), on https://example.com/kalmar"));
        assert_eq!(
            exchange[3]["content"],
            "Error: no image search engine is turned on in Settings"
        );
    }

    #[test]
    fn open_and_download_file_name_each_other_only_when_both_are_offered() {
        let offered = |web, code| Offered {
            web,
            code,
            images: false,
        };
        let open = |o| {
            web_tools(o, &SearchEngines::default(), 50)[1]["function"]["description"]
                .as_str()
                .unwrap()
                .to_owned()
        };
        assert!(open(offered(true, true)).contains("download_file"));
        assert!(!open(offered(true, false)).contains("download_file"));
        assert!(!open(offered(true, true)).contains("PDF's text"));
        let download = |o| {
            download_tool(super::super::tools::DownloadLimits::default(), o)["function"]
                ["description"]
                .as_str()
                .unwrap()
                .to_owned()
        };
        let with_web = download(offered(true, true));
        assert!(with_web.contains("use open for those") && with_web.contains("a search's results"));
        let without = download(offered(false, true));
        assert!(
            !without.contains("open") && !without.contains("search"),
            "{without}"
        );
    }
}
