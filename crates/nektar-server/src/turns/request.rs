//! What a conversation's shown branch becomes in a chat request, as the page made it before turns
//! moved to the server (`web/src/lib/request.ts`, `context.svelte.ts` and `chat.svelte.ts`).
//!
//! Each message is sent from the latest summary on, with the summary in the system prompt in
//! place of the ones before it. A reply that loaded skills follows the call that loaded them, so
//! later turns still follow them; after a summary, the skills loaded before it go in the system
//! prompt. What a reply did goes again round by round, as it was done (replay.rs). Two questions
//! or two answers in a row, as deleting the message between them leaves, go as one.

use std::collections::{HashMap, HashSet};

use serde_json::{Map, Value, json};

use super::replay::{calls_text, replayed};
use super::steps::{Step, steps_of};
use super::tools::{SKILL_FILE_TOOL, SKILL_TOOL};
use crate::fs_util::safe_name;
use crate::store::{Message, Role, Skill};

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

pub(super) fn list<'a>(m: &'a Message, field: &str) -> &'a [Value] {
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
pub(super) fn made_pictures(m: &Message) -> Vec<(String, Option<String>)> {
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
    let named = |pictures: Vec<String>| -> Vec<(String, Option<String>)> {
        let named = pictures.into_iter().map(|hash| {
            let name = name_of(&hash);
            (hash, name)
        });
        named.collect()
    };
    steps_of(&m.body)
        .into_iter()
        .flat_map(|step| match step {
            Step::Image(step) => named(step.pictures.unwrap_or_default()),
            Step::Training(step) => named(step.samples.map_or_else(Vec::new, |got| got.pictures)),
            Step::Run(step) => {
                let files = step.files.unwrap_or_default();
                files.iter().filter_map(|name| written(name)).collect()
            }
            // a picture downloaded, as the reply's files name it: none once the reply no longer
            // keeps it (its file deleted)
            Step::Download(step) => {
                let loadable = step.mime.as_deref().is_some_and(loadable_picture);
                let hash = step.hash.filter(|_| loadable);
                let kept = hash.and_then(|hash| name_of(&hash).map(|name| (hash, Some(name))));
                kept.into_iter().collect()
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
pub fn api_message(m: &Message, pictures: bool, in_paths: &InPaths, sizes: &Sizes) -> Value {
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
    json!({"role": m.role, "content": content})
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
        safe_name(&skill.name)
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
        || !calls_text(m).is_empty()
}

/// Messages as a request sends them; `first`: the position of `messages[0]` in its branch.
///
/// A reply stopped before it wrote its answer is sent as its tool calls alone, with no empty
/// answer after them.
///
/// The model's reasoning doesn't go back: it reads earlier answers as they were said, not thought.
/// So every model sees the same, whatever its chat template keeps, old reasoning doesn't fill the
/// context or steer the model to the same conclusions again, and what Nektar counts is what is
/// sent. Within a turn, each round's reasoning goes back with its tool calls (see `run.rs`, and
/// `going_on.rs` for a reply that goes on).
pub fn api_messages(
    messages: &[Message],
    first: usize,
    pictures: bool,
    in_paths: &InPaths,
    sizes: &Sizes,
) -> Vec<Value> {
    let mut out = Vec::new();
    for (k, m) in messages.iter().enumerate() {
        let before = out.len();
        let skills = skills_of(m);
        if m.role == Role::Assistant && !skills.is_empty() {
            out.extend(skill_exchange(&skills, &(first + k).to_string()));
        }
        // then what it did and said, round by round, so the model knows what it did and why; the
        // last tool answer says where later code finds the files they gave, not the answer, whose
        // words the model would copy
        let mut answer = None;
        if m.role == Role::Assistant {
            let mut replayed = replayed(m, &(first + k).to_string(), in_paths, sizes);
            tell_files(&mut replayed.work, m, in_paths);
            out.extend(replayed.work);
            answer = Some(replayed.answer);
        }
        let mut sent = api_message(m, pictures, in_paths, sizes);
        let unsaid = answer.as_ref().is_some_and(|a| a.trim().is_empty());
        if let Some(answer) = answer
            && sent["content"].is_string()
        {
            sent["content"] = json!(answer);
        }
        if !(unsaid && out.len() > before) {
            out.push(sent);
        }
    }
    join_neighbours(out)
}

/// Has the last result of reply `m`'s `work` say where later code finds the files the reply gave.
pub(super) fn tell_files(work: &mut [Value], m: &Message, in_paths: &InPaths) {
    let names = in_names_of(m, in_paths);
    if let Some(last) = work.last_mut()
        && !names.is_empty()
    {
        let content = last["content"].as_str().unwrap_or_default();
        last["content"] = json!(format!(
            "{content}\n\nLater code finds them in /work/in: {}.",
            names.join(", ")
        ));
    }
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

/// The system prompt a request is sent with: the conversation's own, the `memories` it is given
/// (memories.rs), and the summary of what came before message `from` of `branch`, with the skills
/// loaded there.
pub fn system_text(prompt: &str, memories: &str, branch: &[Message], from: usize) -> String {
    let [summary, carried] = summary_pieces(branch, from);
    [prompt.trim(), memories, &summary, &carried]
        .into_iter()
        .filter(|part| !part.is_empty())
        .collect::<Vec<_>>()
        .join("\n\n")
}

/// The last pieces of [`system_text`]: the summary, and the skills loaded before it; empty where
/// there is none.
fn summary_pieces(branch: &[Message], from: usize) -> [String; 2] {
    let summary = branch.get(from).map_or("", |m| field_text(m, "summary"));
    if summary.is_empty() {
        return [String::new(), String::new()];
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
    [format!("{SUMMARY_INTRO}\n\n{summary}"), carried]
}

/// What a turn's system message holds besides the conversation's prompt, for the Monitor's
/// breakdown of the context (see [`crate::prompt_parts`]): the memories, the summary, the skills carried past
/// it, and the tools' instructions.
pub fn system_split(memories: &str, branch: &[Message], from: usize, instructions: &str) -> Value {
    let [summary, carried] = summary_pieces(branch, from);
    json!({
        "memories": memories,
        "summary": summary,
        "skills": carried,
        "instructions": instructions,
    })
}

/// The skills a model can choose from: those with a name and instructions.
pub fn usable(skills: Vec<Skill>) -> Vec<Skill> {
    skills
        .into_iter()
        .filter(|s| !s.name.trim().is_empty() && !s.text.trim().is_empty())
        .collect()
}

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

/// What the model is told of a picture it asked for in the background, at once: the same
/// whatever became of it since, so the conversation's earlier messages read as they did, and the
/// runner's cache of them holds. A note after says how it went (see `turns::jobs`).
pub const QUEUED: &str = "Queued: ComfyUI is making the pictures, and this reply can't see or \
    show them. Finish it now without describing them, and don't pretend they're done. When they \
    are, Nektar adds them to the chat in a message of its own, and you reply to that.";

/// "1 picture", "3 pictures".
pub fn count_pictures(n: usize) -> String {
    format!("{n} picture{}", if n == 1 { "" } else { "s" })
}

/// A size as "820 bytes", "14 kB" or "2.3 MB".
pub fn size_text(bytes: u64) -> String {
    match bytes {
        0..1000 => format!("{bytes} bytes"),
        1000..1_000_000 => format!("{} kB", (bytes as f64 / 1000.0).round()),
        _ => format!("{:.1} MB", bytes as f64 / 1e6),
    }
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
    use crate::turns::tools::RUN_TOOL;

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
        assert!(system_text("", "", &fork, 0).ends_with("before"));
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
            system_text(" Be brief. ", "", &branch, 2),
            format!(
                "Be brief.\n\n{SUMMARY_INTRO}\n\nThey wrote haiku.\n\n{SKILLS_INTRO}\n\n## Haiku\n\nWrite in 5-7-5."
            )
        );
        assert_eq!(system_text(" Be brief. ", "", &branch, 0), "Be brief.");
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
        let carried = system_text("", "", &branch, 2);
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
    fn pictures_downloaded_are_a_branch_s_too_and_downloads_go_again() {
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
        assert_eq!(sent[3]["tool_calls"][0]["id"], "call_step_1_1");
        assert_eq!(
            sent[3]["tool_calls"][0]["function"]["arguments"],
            json!({"url": "https://example.com/map"}).to_string()
        );
        // after the run before them
        assert_eq!(
            told(&InPaths::new())[1..5],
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
            told(&in_paths)[1..3],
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
        assert!(calls_text(&branch[1]).contains("towns.csv"));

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
            told.iter().filter(|m| m["role"] == "tool").nth(1).unwrap()["content"],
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
        assert!(calls_text(&branch[1]).contains("picture bbbbbb"));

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
        assert_eq!(sent[3], json!({"role": "assistant", "content": "done"}));
    }

    #[test]
    fn an_answer_s_reasoning_doesn_t_go_back() {
        let branch = [
            message("user", "one", json!({})),
            message("assistant", "first", json!({"reasoning": "thought one"})),
            message("user", "two", json!({})),
        ];
        let sent = api_messages(&branch, 0, false, &InPaths::new(), &Sizes::new());
        assert_eq!(sent[1], json!({"role": "assistant", "content": "first"}));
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
}
