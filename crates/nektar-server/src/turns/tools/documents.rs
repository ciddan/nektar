//! The documents' tools: searching the documents the user keeps (store/documents.rs), and
//! reading one, whole or a part of it. A document read gives the code its files, in
//! `/work/in/documents/<type>/<topic>/`, and a workflow's picture slot takes one of its pictures
//! by that path. Tools that come across a key a document is anchored on, such as a LoRA's name,
//! tell the model there is a document to read ([`anchored_notes`]).

use std::sync::Arc;

use serde::Deserialize;
use serde_json::{Value, json};

use super::args::{text, text_if_any, whole_number};
use super::outcome::{Failure, Outcome, failed};
use super::shared::Calling;
use super::{IMAGE_TOOL, Offered, RUN_TOOL};
use crate::App;
use crate::page_limits::DocumentLimits;
use crate::sandbox::DOCUMENTS_FOLDER;
use crate::store::{Anchored, Document, DocumentFile, DocumentSummary};
use crate::turns::request::cut;
use crate::turns::steps::{DocumentAction, DocumentStep, State, Step};

pub const FIND_TOOL: &str = "find_documents";
pub const READ_TOOL: &str = "read_document";

/// The documents an answer may search and read, and what it has done with them.
pub(super) struct Documents {
    /// the types there were when the answer began, by name
    pub(super) types: Vec<String>,
    pub(super) limits: DocumentLimits,
    /// the searches and reads so far
    pub(super) used: usize,
}

/// A document the answer read: what the code and the workflows are given of it.
#[derive(Clone, Debug)]
pub struct ReadDocument {
    pub document_type: String,
    pub topic: String,
    /// its files' names, and their hashes in the store
    pub files: Vec<(String, String)>,
}

/// Where code finds a document's files, as `/work/in/documents/character_bible/Jenny/`.
pub(super) fn folder_of(document_type: &str, topic: &str) -> String {
    format!("/work/in/{DOCUMENTS_FOLDER}/{document_type}/{topic}/")
}

/// What the tools add to the system message: that there are documents, and of which types.
pub(super) fn documents_system(types: &[String]) -> String {
    format!(
        "The user keeps documents for you to read: notes on the things they work with, each \
         filed under a type and a topic. The types are {}. When a request is about something \
         the documents may hold, such as a character, a project or a recipe by name, look it up \
         with {FIND_TOOL} and read it with {READ_TOOL} before you answer, and follow what it \
         says over what you think you know. Read only what the request needs.",
        types.join(", ")
    )
}

/// The tool that searches the documents.
pub(super) fn find_tool(types: &[String]) -> Value {
    json!({
        "type": "function",
        "function": {
            "name": FIND_TOOL,
            "description": "Search the user's documents by words of their topics, their other \
                            names and their text, or list a type's documents. Answers each \
                            document's type, topic, other names and top keys.",
            "parameters": {
                "type": "object",
                "properties": {
                    "query": {"type": "string", "description": "words to look for; none lists them"},
                    "document_type": {
                        "type": "string",
                        "enum": types,
                        "description": "only documents of this type",
                    },
                },
            },
        },
    })
}

/// The tool that reads a document, whole or a part of it. It says where the document's files
/// go for the tools the answer has.
pub(super) fn read_tool(types: &[String], offered: Offered, workflows: bool) -> Value {
    let mut description = "Read one of the user's documents, by its type and topic (or another \
                           name it goes by): its JSON, and the names and descriptions of the \
                           files it carries. Give path to read a part of a long one, as \
                           $.prompting or $.outfits[0], and start to read on where a read was \
                           cut."
        .to_owned();
    if offered.code {
        description.push_str(&format!(
            " Code you {RUN_TOOL} after it finds its files in \
             /work/in/{DOCUMENTS_FOLDER}/<type>/<topic>/."
        ));
    }
    if workflows {
        description.push_str(&format!(
            " A picture slot of {IMAGE_TOOL} takes one of its pictures by that path."
        ));
    }
    json!({
        "type": "function",
        "function": {
            "name": READ_TOOL,
            "description": description,
            "parameters": {
                "type": "object",
                "properties": {
                    "document_type": {"type": "string", "enum": types, "description": "its type"},
                    "topic": {"type": "string", "description": "its topic, or another name it goes by"},
                    "path": {"type": "string", "description": "a part of it, as $.prompting; none reads it whole"},
                    "start": {"type": "integer", "description": "where to start, in characters, as a cut read says; none starts at the beginning"},
                },
                "required": ["document_type", "topic"],
            },
        },
    })
}

/// What a search of the documents asks for.
#[derive(Default, Deserialize)]
#[serde(default)]
struct FindArgs {
    #[serde(deserialize_with = "text")]
    query: String,
    #[serde(deserialize_with = "text_if_any")]
    document_type: Option<String>,
}

/// What a read of a document asks for.
#[derive(Default, Deserialize)]
#[serde(default)]
struct ReadArgs {
    #[serde(deserialize_with = "text")]
    document_type: String,
    #[serde(deserialize_with = "text")]
    topic: String,
    #[serde(deserialize_with = "text_if_any")]
    path: Option<String>,
    /// where to start, in characters
    #[serde(deserialize_with = "whole_number")]
    start: Option<u64>,
}

/// Why the answer can't search or read again, when it can't.
fn used_up(documents: &Documents) -> Option<String> {
    (documents.used >= documents.limits.reads).then(|| {
        format!(
            "At most {} searches and reads of documents an answer: answer now with what you read.",
            documents.limits.reads
        )
    })
}

/// Searches the documents, with a step in the reply for it. Answers what the model is given.
pub(super) async fn find_documents(at: Calling<'_>, documents: &mut Documents) -> Outcome {
    let (app, reply) = (at.app, at.reply);
    let FindArgs {
        query,
        document_type,
    } = at.args.read();
    let mut step = DocumentStep {
        action: DocumentAction::Find,
        query: Some(query.clone()).filter(|q| !q.is_empty()),
        document_type: document_type.clone(),
        topic: None,
        path: None,
        version: None,
        id: None,
        state: State::Ok,
        err: None,
        found: None,
        chars: None,
    };
    let answer = match used_up(documents) {
        Some(why) => Err(Failure::past_limit(why)),
        None => {
            documents.used += 1;
            let most = documents.limits.listed;
            let (asked_query, asked_type) = (query.clone(), document_type.clone());
            app.store
                .run(move |store| store.search_documents(&asked_query, asked_type.as_deref(), most))
                .await
                .map_err(|error| {
                    Failure::from(format!("The documents couldn't be searched: {error}"))
                })
                .map(|(found, total)| {
                    step.found = Some(total);
                    let most = documents.limits.read_chars;
                    let text = found_text(&query, document_type.as_deref(), &found, total, most);
                    cut(&text, most)
                })
        }
    };
    let answer = answer.map_or_else(|why| failed(&mut step, why), Outcome::from);
    reply.add_step(Step::Document(step.clone()));
    reply.save().await;
    answer
}

/// What a search found, as the model is told it.
fn found_text(
    query: &str,
    document_type: Option<&str>,
    found: &[DocumentSummary],
    total: usize,
    most_chars: usize,
) -> String {
    let of = document_type.map_or_else(|| "documents".to_owned(), |t| format!("{t} documents"));
    if found.is_empty() {
        return if query.is_empty() {
            format!("There are no {of}.")
        } else {
            format!(
                "No {of} match \"{query}\". Search with fewer or other words, or with none to \
                 list them."
            )
        };
    }
    let head = if query.is_empty() {
        format!("The {of}")
    } else {
        format!("The {of} that match \"{query}\"")
    };
    let more = if total > found.len() {
        format!(
            ", the first {} of {total}: more words find fewer",
            found.len()
        )
    } else {
        String::new()
    };
    // a line's share of what a search gives, at least its type and topic
    let line_chars = (most_chars / found.len()).max(LEAST_LINE_CHARS);
    let lines: Vec<String> = found.iter().map(|s| summary_line(s, line_chars)).collect();
    format!(
        "{head}{more}:\n{}\nRead one with {READ_TOOL}.",
        lines.join("\n")
    )
}

/// The fewest characters a search's line is cut to: a type and a topic at their longest.
const LEAST_LINE_CHARS: usize = 160;

/// A document as a search lists it: its type and topic, then what else it has, cut to
/// `most_chars`.
fn summary_line(summary: &DocumentSummary, most_chars: usize) -> String {
    let mut line = format!("- {} \"{}\"", summary.document_type, summary.topic);
    if !summary.aliases.is_empty() {
        line.push_str(&format!(" (also {})", summary.aliases.join(", ")));
    }
    let keys: Vec<&str> = summary
        .keys
        .iter()
        .map(String::as_str)
        .filter(|key| *key != "aliases" && *key != "anchors")
        .collect();
    if !keys.is_empty() {
        line.push_str(&format!(": {}", keys.join(", ")));
    }
    match summary.files {
        0 => {}
        1 => line.push_str("; 1 file"),
        n => line.push_str(&format!("; {n} files")),
    }
    match line.char_indices().nth(most_chars) {
        Some((end, _)) => format!("{}…", &line[..end]),
        None => line,
    }
}

/// Reads a document, with a step in the reply for it; a document read is added to
/// those the answer read, for the code and the workflows. Answers what the model is given.
pub(super) async fn read_document(at: Calling<'_>, documents: &mut Documents) -> Outcome {
    let (app, reply, offered, shared) = (at.app, at.reply, at.offered, at.shared);
    let asked: ReadArgs = at.args.read();
    let (document_type, topic) = (asked.document_type, asked.topic);
    let path = asked.path.filter(|path| path != "$");
    let start = asked.start.and_then(|n| usize::try_from(n).ok());
    let start = start.unwrap_or(0);
    let mut step = DocumentStep {
        action: DocumentAction::Read,
        query: None,
        document_type: Some(document_type.clone()),
        topic: Some(topic.clone()),
        path: path.clone(),
        version: None,
        id: None,
        state: State::Ok,
        err: None,
        found: None,
        chars: None,
    };
    let read = match used_up(documents) {
        Some(why) => Err(Failure::past_limit(why)),
        None => {
            documents.used += 1;
            let most = documents.limits.listed;
            let found = find_document(app, &document_type, &topic, most).await;
            found.map_err(Failure::from)
        }
    };
    let most = documents.limits.read_chars;
    let answer = read.and_then(|document| {
        let part = match &path {
            Some(path) => at_path(&document.document, path).map_err(|why| cut(&why, most))?,
            None => &document.document,
        };
        // a text as it is, to be read on through its cut: its JSON would escape its lines
        let text = match part {
            Value::String(text) if path.is_some() => text.clone(),
            _ => serde_json::to_string_pretty(part).unwrap_or_default(),
        };
        step.topic = Some(document.topic.clone());
        step.version = Some(document.version);
        step.id = Some(document.id.clone());
        step.chars = Some(text.chars().count());
        let files = files_text(&document, (offered, shared.workflows), most / 2);
        let shown = part_from(&text, start, most - files.chars().count())?;
        let given = ReadDocument {
            document_type: document.document_type.clone(),
            topic: document.topic.clone(),
            files: document
                .files
                .iter()
                .map(|f| (f.name.clone(), f.hash.clone()))
                .collect(),
        };
        if let Some(coding) = &mut shared.coding {
            coding.documents.push(given.clone());
        }
        shared.read.get_or_insert_default().push(given);
        let at = match &path {
            Some(path) => format!(", at {path}"),
            None => String::new(),
        };
        let from = if start > 0 {
            format!(", from character {start}")
        } else {
            String::new()
        };
        Ok(format!(
            "The {} \"{}\" (version {}){at}{from}:\n{shown}{files}",
            document.document_type, document.topic, document.version
        ))
    });
    let answer = answer.map_or_else(|why| failed(&mut step, why), Outcome::from);
    reply.add_step(Step::Document(step.clone()));
    reply.save().await;
    answer
}

/// The document of a type a topic or another name of it names; or why there is none, with
/// the topics there are (at most `most` of them).
async fn find_document(
    app: &Arc<App>,
    document_type: &str,
    topic: &str,
    most: usize,
) -> Result<Document, String> {
    if document_type.is_empty() || topic.is_empty() {
        return Err("Give the document's type and its topic.".to_owned());
    }
    let (asked_type, asked_topic) = (document_type.to_owned(), topic.to_owned());
    let found = app
        .store
        .run(move |store| {
            let found = store.document_named(&asked_type, &asked_topic)?;
            let others = match found {
                Some(_) => Vec::new(),
                None => store.search_documents("", Some(&asked_type), most)?.0,
            };
            Ok((found, others))
        })
        .await
        .map_err(|error| format!("The document couldn't be read: {error}"))?;
    match found {
        (Some(document), _) => Ok(document),
        (None, others) if others.is_empty() => Err(format!(
            "There are no {document_type} documents. Search the documents with {FIND_TOOL}."
        )),
        (None, others) => {
            let topics: Vec<String> = others.iter().map(|d| format!("\"{}\"", d.topic)).collect();
            Err(format!(
                "There is no {document_type} \"{topic}\". Its topics are {}{}; or search with \
                 {FIND_TOOL}.",
                topics.join(", "),
                if others.len() >= most {
                    ", and more"
                } else {
                    ""
                }
            ))
        }
    }
}

/// The part of a read's `text` from character `start` on, cut to `most` characters, with
/// where to read on when it is cut. Why there is none, for a start past its end.
fn part_from(text: &str, start: usize, most: usize) -> Result<String, String> {
    let total = text.chars().count();
    if start > 0 && start >= total {
        return Err(format!(
            "It has {total} characters: start is one of them, counted from 0."
        ));
    }
    let rest = match text.char_indices().nth(start) {
        Some((at, _)) => &text[at..],
        None => "",
    };
    Ok(match rest.char_indices().nth(most) {
        None => rest.to_owned(),
        Some((end, _)) => {
            let left = total - start - most;
            format!(
                "{}\n[cut: {left} more characters. Read on with start {}, or a part with path.]",
                &rest[..end],
                start + most
            )
        }
    })
}

/// What a read says of a document's files: each one's name, type, size and description, and
/// where the answer's tools find them; cut to `most` characters. Empty for none.
fn files_text(document: &Document, (offered, workflows): (Offered, bool), most: usize) -> String {
    if document.files.is_empty() {
        return String::new();
    }
    let lines: Vec<String> = document
        .files
        .iter()
        .map(|f| {
            let description = f.description.trim();
            let about = if description.is_empty() {
                String::new()
            } else {
                format!(": {description}")
            };
            format!("- {} ({}, {}){about}", f.name, f.mime, size(f.size))
        })
        .collect();
    let mut text = format!("\n\nIts files:\n{}", lines.join("\n"));
    let folder = folder_of(&document.document_type, &document.topic);
    if offered.code {
        text.push_str(&format!("\nCode you {RUN_TOOL} finds them in {folder}."));
    }
    if workflows {
        let example = document
            .files
            .iter()
            .find(|f| f.mime.starts_with("image/"))
            .map_or_else(|| document.files[0].name.clone(), |f| f.name.clone());
        text.push_str(&format!(
            "\nA picture slot of {IMAGE_TOOL} takes one of its pictures by its path, as \
             {folder}{example}."
        ));
    }
    match text.char_indices().nth(most) {
        Some((end, _)) => format!("{}\n[the rest of its files cut]", &text[..end]),
        None => text,
    }
}

/// A file's size as it's said: "512 bytes", "40 KB", "1.2 MB".
fn size(bytes: i64) -> String {
    const KB: i64 = 1 << 10;
    const MB: i64 = 1 << 20;
    if bytes < KB {
        format!("{bytes} bytes")
    } else if bytes < MB {
        format!("{} KB", bytes / KB)
    } else {
        #[allow(clippy::cast_precision_loss)]
        let mb = bytes as f64 / MB as f64;
        format!("{mb:.1} MB")
    }
}

/// The part of a document a path names: `$`, then keys (`.look`, `["two words"]`) and places
/// in lists (`[0]`). The `$` may be left out. Why there is none, for a path that names nothing.
pub(super) fn at_path<'a>(document: &'a Value, path: &str) -> Result<&'a Value, String> {
    let mut at = document;
    let mut walked = String::from("$");
    for step in path_segments(path)? {
        at = match &step {
            Segment::Key(key) => at
                .get(key.as_str())
                .ok_or_else(|| no_key(at, &walked, key))?,
            Segment::Place(n) => at.get(*n).ok_or_else(|| match at.as_array() {
                Some(items) => format!("{walked} has {} items, counted from 0.", items.len()),
                None => format!("{walked} isn't a list."),
            })?,
        };
        walked.push_str(&step.said());
    }
    Ok(at)
}

/// Why `at`, at `walked`, has no `key`.
pub(super) fn no_key(at: &Value, walked: &str, key: &str) -> String {
    let keys = at
        .as_object()
        .map(|fields| fields.keys().cloned().collect::<Vec<_>>().join(", "));
    match keys {
        Some(keys) if !keys.is_empty() => {
            format!("{walked} has no key \"{key}\". Its keys are {keys}.")
        }
        _ => format!("{walked} has no key \"{key}\": it isn't an object with keys."),
    }
}

/// A path in a document, as `$.prompting`, `$.outfits[0]` or `$["two words"]`, step by step.
pub(super) fn path_segments(path: &str) -> Result<Vec<Segment>, String> {
    let wrong = || {
        format!(
            "\"{path}\" isn't a path in a document: give one such as $.prompting, \
             $.outfits[0] or $[\"two words\"]."
        )
    };
    let mut rest = path.trim().strip_prefix('$').unwrap_or(path.trim());
    let mut segments = Vec::new();
    while !rest.is_empty() {
        let (step, after) = if let Some(key) = rest.strip_prefix('.') {
            let end = key.find(['.', '[']).unwrap_or(key.len());
            (Segment::Key(key[..end].to_owned()), &key[end..])
        } else if let Some(inner) = rest.strip_prefix('[') {
            let end = inner.find(']').ok_or_else(wrong)?;
            let inside = inner[..end].trim();
            let segment = if let Ok(n) = inside.parse::<usize>() {
                Segment::Place(n)
            } else {
                let unquoted = inside
                    .strip_prefix('"')
                    .and_then(|s| s.strip_suffix('"'))
                    .or_else(|| inside.strip_prefix('\'').and_then(|s| s.strip_suffix('\'')))
                    .ok_or_else(wrong)?;
                Segment::Key(unquoted.to_owned())
            };
            (segment, &inner[end + 1..])
        } else if segments.is_empty() {
            // a first key without its dot: `prompting.tags`
            let end = rest.find(['.', '[']).unwrap_or(rest.len());
            (Segment::Key(rest[..end].to_owned()), &rest[end..])
        } else {
            return Err(wrong());
        };
        if matches!(&step, Segment::Key(key) if key.is_empty()) {
            return Err(wrong());
        }
        segments.push(step);
        rest = after;
    }
    Ok(segments)
}

pub(super) enum Segment {
    Key(String),
    Place(usize),
}

impl Segment {
    /// The step as a path says it: `.key` or `[0]`.
    pub(super) fn said(&self) -> String {
        match self {
            Segment::Key(key) => format!(".{key}"),
            Segment::Place(n) => format!("[{n}]"),
        }
    }
}

/// The notes a tool's answer gets for the documents anchored on keys it came across: for each
/// `(key, what)`, where `what` says what the key is to the model ("the LoRA x"), the documents
/// whose anchors hold the key, case aside, and that the answer hasn't `read`.
pub(super) fn anchored_notes(
    anchors: &[Anchored],
    keys: &[(String, String)],
    read: &[ReadDocument],
) -> Vec<String> {
    let mut notes = Vec::new();
    for (key, what) in keys {
        let documents: Vec<String> = anchors
            .iter()
            .filter(|a| a.anchor.eq_ignore_ascii_case(key))
            .filter(|a| {
                !read.iter().any(|r| {
                    r.document_type == a.document_type && r.topic.eq_ignore_ascii_case(&a.topic)
                })
            })
            .map(|a| format!("{} \"{}\"", a.document_type, a.topic))
            .collect();
        if documents.is_empty() {
            continue;
        }
        let note = format!(
            "The user keeps a document on {what}: {}. Read it with {READ_TOOL} before you \
             prompt for it, and follow it.",
            documents.join(", ")
        );
        if !notes.contains(&note) {
            notes.push(note);
        }
    }
    notes
}

/// The picture of a document a slot's value names by its path, as
/// `/work/in/documents/character_bible/Jenny/turnaround.png`: its path, hash and type, as the
/// store keeps it. None for a value that isn't such a path; why it can't be given, for one that
/// is.
pub(super) async fn document_picture(
    app: &Arc<App>,
    given: &Value,
) -> Result<Option<(String, String, String)>, String> {
    let Some((shown, file)) = document_file(app, given).await? else {
        return Ok(None);
    };
    if !matches!(
        file.mime.as_str(),
        "image/png" | "image/jpeg" | "image/webp"
    ) {
        return Err(format!(
            "{} is a {}, not a PNG, JPEG or WebP picture.",
            file.name, file.mime
        ));
    }
    Ok(Some((shown, file.hash, file.mime)))
}

/// The file of a document `given` names by its path, as
/// `/work/in/documents/character_bible/Jenny/notes.md`: its path, and the file as the store
/// keeps it. None for a value that isn't such a path; why it can't be found, for one that is.
pub(super) async fn document_file(
    app: &Arc<App>,
    given: &Value,
) -> Result<Option<(String, DocumentFile)>, String> {
    let Some(text) = given.as_str().map(str::trim) else {
        return Ok(None);
    };
    let prefix = format!("/work/in/{DOCUMENTS_FOLDER}/");
    let Some(rest) = text
        .strip_prefix(&prefix)
        .or_else(|| text.strip_prefix(&prefix[1..]))
    else {
        return Ok(None);
    };
    let parts: Vec<&str> = rest.split('/').collect();
    let [document_type, topic, name] = parts[..] else {
        return Err(format!(
            "{text} isn't the path of a document's file: give one such as \
             {prefix}<type>/<topic>/<file>."
        ));
    };
    let (asked_type, asked_topic) = (document_type.to_owned(), topic.to_owned());
    let document = app
        .store
        .run(move |store| store.document_named(&asked_type, &asked_topic))
        .await
        .map_err(|error| format!("the document couldn't be read: {error}"))?
        .filter(|d| d.topic.eq_ignore_ascii_case(topic))
        .ok_or_else(|| format!("there is no {document_type} \"{topic}\"."))?;
    let Some(file) = document
        .files
        .iter()
        .find(|f| f.name.eq_ignore_ascii_case(name))
    else {
        let names: Vec<&str> = document.files.iter().map(|f| f.name.as_str()).collect();
        return Err(if names.is_empty() {
            format!("the {document_type} \"{topic}\" carries no files.")
        } else {
            format!(
                "the {document_type} \"{topic}\" carries no file named \"{name}\". Its files are {}.",
                names.join(", ")
            )
        });
    };
    let shown = format!(
        "{prefix}{}/{}/{}",
        document.document_type, document.topic, file.name
    );
    Ok(Some((shown, file.clone())))
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;
    use crate::store::DocumentFile;

    #[test]
    fn a_path_names_a_part_of_a_document() {
        let document = json!({
            "prompting": {"tags": "red hair", "do": ["smile"]},
            "outfits": [{"name": "flight suit"}, {"name": "dress"}],
            "two words": 2,
        });
        let at = |path: &str| at_path(&document, path);
        assert_eq!(at("$").unwrap(), &document);
        assert_eq!(at("$.prompting.tags").unwrap(), "red hair");
        assert_eq!(at("prompting.tags").unwrap(), "red hair", "without the $");
        assert_eq!(at("$.outfits[1].name").unwrap(), "dress");
        assert_eq!(at("$[\"two words\"]").unwrap(), 2);
        assert_eq!(at("$['prompting'].do[0]").unwrap(), "smile");

        let why = at("$.prompting.dont").unwrap_err();
        assert!(
            why.contains("$.prompting has no key \"dont\". Its keys are tags, do."),
            "{why}"
        );
        let why = at("$.outfits[5]").unwrap_err();
        assert!(why.contains("$.outfits has 2 items"), "{why}");
        assert!(at("$.prompting[0]").unwrap_err().contains("isn't a list"));
        for wrong in ["$.", "$[", "$[x]", "$..a"] {
            assert!(at(wrong).unwrap_err().contains("isn't a path"), "{wrong}");
        }
    }

    #[test]
    fn a_document_anchored_on_a_key_is_noted_until_it_is_read() {
        let anchors = vec![
            Anchored {
                anchor: "lora:Jenny_v2".into(),
                document_type: "character_bible".into(),
                topic: "Jenny".into(),
            },
            Anchored {
                anchor: "lora:jenny_v2".into(),
                document_type: "style".into(),
                topic: "Jenny's look".into(),
            },
        ];
        let keys = vec![
            ("lora:JENNY_V2".to_owned(), "the LoRA JENNY_V2".to_owned()),
            ("lora:other".to_owned(), "the LoRA other".to_owned()),
        ];
        assert_eq!(
            anchored_notes(&anchors, &keys, &[]),
            [
                "The user keeps a document on the LoRA JENNY_V2: character_bible \"Jenny\", style \
              \"Jenny's look\". Read it with read_document before you prompt for it, and follow \
              it."
            ]
        );
        let read = ReadDocument {
            document_type: "character_bible".into(),
            topic: "jenny".into(),
            files: Vec::new(),
        };
        let notes = anchored_notes(&anchors, &keys, &[read]);
        assert!(
            notes[0].contains(": style \"Jenny's look\". Read"),
            "{notes:?}"
        );
    }

    #[test]
    fn a_search_lists_each_document_with_its_names_and_keys() {
        let summary = DocumentSummary {
            id: "j".into(),
            document_type: "character_bible".into(),
            topic: "Jenny".into(),
            aliases: vec!["Jen".into()],
            version: 3,
            updated: 0,
            keys: vec![
                "aliases".into(),
                "anchors".into(),
                "look".into(),
                "prompting".into(),
            ],
            files: 2,
        };
        assert_eq!(
            found_text("pilot", None, std::slice::from_ref(&summary), 30, 12_000),
            "The documents that match \"pilot\", the first 1 of 30: more words find fewer:\n\
             - character_bible \"Jenny\" (also Jen): look, prompting; 2 files\n\
             Read one with read_document."
        );
        assert_eq!(
            found_text("", Some("recipe"), &[], 0, 12_000),
            "There are no recipe documents."
        );
        // a document with a great many keys: its line is cut to its share
        let glossary = DocumentSummary {
            keys: (0..5000).map(|n| format!("term_{n}")).collect(),
            ..summary
        };
        let many = vec![glossary; 20];
        let text = found_text("", None, &many, 20, 12_000);
        let line = text.lines().nth(1).unwrap();
        assert_eq!(line.chars().count(), 12_000 / 20 + 1);
        assert!(line.ends_with('…'));
    }

    #[test]
    fn a_long_text_is_read_a_part_at_a_time() {
        let text: String = "abcdefghij".repeat(3);
        assert_eq!(part_from(&text, 0, 100).unwrap(), text);
        assert_eq!(
            part_from(&text, 0, 12).unwrap(),
            "abcdefghijab\n[cut: 18 more characters. Read on with start 12, or a part with path.]"
        );
        assert_eq!(part_from(&text, 24, 12).unwrap(), "efghij");
        assert!(
            part_from(&text, 30, 12)
                .unwrap_err()
                .contains("30 characters")
        );
        // characters, not bytes
        assert_eq!(
            part_from("åäö", 1, 1).unwrap(),
            "ä\n[cut: 1 more characters. Read on with start 2, or a part with path.]"
        );
    }

    #[test]
    fn a_documents_files_are_listed_within_their_share() {
        let file = |n: usize| DocumentFile {
            name: format!("sheet_{n}.png"),
            hash: "a".repeat(64),
            mime: "image/png".into(),
            size: 2048,
            description: "x".repeat(4000),
        };
        let document = Document {
            id: "j".into(),
            document_type: "character_bible".into(),
            topic: "Jenny".into(),
            version: 1,
            document: json!({}),
            files: (0..200).map(file).collect(),
            created: 0,
            updated: 0,
        };
        let text = files_text(&document, (Offered::default(), true), 6000);
        assert!(
            text.chars().count() <= 6000 + 40,
            "{}",
            text.chars().count()
        );
        assert!(text.ends_with("[the rest of its files cut]"));
        assert!(
            files_text(
                &Document {
                    files: Vec::new(),
                    ..document
                },
                (Offered::default(), true),
                6000
            )
            .is_empty()
        );
    }
}
