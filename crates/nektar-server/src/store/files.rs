//! Every file the chats hold, for the page's Files list, and deleting one from all of them.
//!
//! A file is what a message names: a picture the user attached (`images`, the scaled copy the
//! model is sent, with its original in `files` when one was kept), a document's original or a
//! file a reply's code wrote (`files`), a picture ComfyUI made (in a reply's `files`, which an
//! image step's `pictures` names) and one made in the background (also in its note's
//! `images`), and a file downloaded for a reply's code (in its `files`, with the `url` it
//! came from). Deleting a file takes its hash out of every message, branch and fork that names
//! it and leaves a note of what was there (`deleted`), so the page can show where it was; then
//! the bytes and the preview go, unless a draft, a queued message or a skill still has them.

use std::collections::{HashMap, HashSet};

use rusqlite::params;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};

use super::attachments::valid_hash;
use super::writing::Reads;
use super::{Error, Result, Store};
use crate::turns::steps::{Step, steps_of};

/// Where a file came from.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, ts_rs::TS)]
#[serde(rename_all = "lowercase")]
pub enum FileOrigin {
    /// the user attached it
    Uploaded,
    /// a reply's code wrote it
    Code,
    /// ComfyUI made it
    Comfyui,
    /// the server downloaded it from the web for a reply's code
    Downloaded,
}

/// A chat a file is in, and the first message there that has it.
#[derive(Clone, Debug, PartialEq, Serialize, ts_rs::TS)]
pub struct FileChat {
    pub id: String,
    pub title: String,
    pub message: String,
}

/// A file as the Files list shows it.
#[derive(Clone, Debug, PartialEq, Serialize, ts_rs::TS)]
pub struct KeptFile {
    /// the file shown: for a picture the user attached, its scaled copy
    pub hash: String,
    /// the other files that go with it: a picture's original
    pub also: Vec<String>,
    /// its name, when a message gives one
    pub name: Option<String>,
    pub mime: String,
    /// in bytes: of the original, when there is one
    #[ts(type = "number")]
    pub size: u64,
    /// shown as a picture
    pub picture: bool,
    /// a picture's width and height in pixels, as its file says, for the page to place it before
    /// it loads: none for a file Nektar can't read the size of
    pub width: Option<u32>,
    pub height: Option<u32>,
    pub origin: FileOrigin,
    /// where it was downloaded from, for a file downloaded
    #[serde(skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub url: Option<String>,
    /// ComfyUI made it in the background, after the reply that asked for it
    pub background: bool,
    /// when the first message with it was saved, in milliseconds
    #[ts(type = "number")]
    pub created: i64,
    /// the chats it is in, the first first
    pub chats: Vec<FileChat>,
}

/// Which files the Files list shows, by where they came from: what the user attached, what
/// Nektar made (the code's files and ComfyUI's pictures), and what a reply's code downloaded.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize, Serialize, ts_rs::TS)]
#[serde(rename_all = "lowercase")]
pub enum FileFilter {
    #[default]
    All,
    Uploaded,
    Generated,
    Downloaded,
}

impl FileFilter {
    fn takes(self, origin: FileOrigin) -> bool {
        match self {
            Self::All => true,
            Self::Uploaded => origin == FileOrigin::Uploaded,
            Self::Generated => matches!(origin, FileOrigin::Code | FileOrigin::Comfyui),
            Self::Downloaded => origin == FileOrigin::Downloaded,
        }
    }
}

/// A page of the Files list, as asked for: the files the search finds under the filter, newest
/// first, from after the file `after` names.
#[derive(Debug, Default, Deserialize)]
pub struct FileQuery {
    #[serde(default)]
    pub filter: FileFilter,
    /// found in a file's name or in the title of a chat it is in, whatever the case
    #[serde(default)]
    pub q: String,
    /// where the page starts: the `next` of the page before
    pub after: Option<String>,
    /// how many files at most: [`FILES_PAGE`] when not said, never more than [`FILES_PAGE_MOST`]
    pub limit: Option<usize>,
}

/// How many files a page has when the page doesn't say.
pub const FILES_PAGE: usize = 100;
/// The most files a page has.
pub const FILES_PAGE_MOST: usize = 500;

/// How many files the search finds under each filter.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, ts_rs::TS)]
pub struct FileCounts {
    pub all: u32,
    pub uploaded: u32,
    pub generated: u32,
    pub downloaded: u32,
}

impl FileCounts {
    fn add(&mut self, origin: FileOrigin) {
        self.all += 1;
        match origin {
            FileOrigin::Uploaded => self.uploaded += 1,
            FileOrigin::Code | FileOrigin::Comfyui => self.generated += 1,
            FileOrigin::Downloaded => self.downloaded += 1,
        }
    }
}

/// A page of the Files list.
#[derive(Clone, Debug, PartialEq, Serialize, ts_rs::TS)]
pub struct FilesPage {
    pub files: Vec<KeptFile>,
    /// where the next page starts, to ask for as `after`: none after the last page
    pub next: Option<String>,
    /// how many files the search finds under each filter, on every page
    pub counts: FileCounts,
    /// the bytes of all the files the search finds under the filter, on every page
    #[ts(type = "number")]
    pub size: u64,
}

/// A file's place in the list, as a page's `next` names it: its time, then its hash, which a file
/// deleted or added since doesn't move.
fn cursor(file: &KeptFile) -> String {
    format!("{}:{}", file.created, file.hash)
}

fn place_of(cursor: &str) -> Result<(i64, &str)> {
    cursor
        .split_once(':')
        .and_then(|(created, hash)| Some((created.parse().ok()?, hash)))
        .filter(|(_, hash)| valid_hash(hash))
        .ok_or(Error::Invalid("Invalid page cursor."))
}

/// Its name, or the title of a chat it is in, has `needle` in it: in lower case, as `needle` is.
fn found(file: &KeptFile, needle: &str) -> bool {
    needle.is_empty()
        || file
            .name
            .iter()
            .chain(file.chats.iter().map(|chat| &chat.title))
            .any(|text| text.to_lowercase().contains(needle))
}

/// What a message said of a file deleted from it.
#[derive(Clone, Debug, PartialEq, Deserialize, Serialize)]
struct Deleted {
    #[serde(skip_serializing_if = "Option::is_none")]
    name: Option<String>,
    mime: String,
    picture: bool,
}

const PICTURE_TYPES: [&str; 6] = [
    "image/png",
    "image/jpeg",
    "image/webp",
    "image/gif",
    "image/avif",
    "image/svg+xml",
];

fn is_picture(mime: &str) -> bool {
    PICTURE_TYPES.contains(&mime)
}

fn array<'a>(body: &'a Map<String, Value>, key: &str) -> &'a [Value] {
    body.get(key)
        .and_then(Value::as_array)
        .map_or(&[], Vec::as_slice)
}

fn text<'a>(value: &'a Value, key: &str) -> Option<&'a str> {
    value.get(key).and_then(Value::as_str)
}

/// A message's own: a note says so, though the model reads it as the user's.
fn is_users(role: &str, body: &Map<String, Value>) -> bool {
    role == "user" && !body.contains_key("event")
}

/// The originals of the pictures a user attached, by the place of their scaled copy in
/// `images`: the page puts the attached pictures first, in the order of their originals in
/// `files` (attachments.svelte.ts, `take`).
fn originals(body: &Map<String, Value>) -> Vec<&Value> {
    array(body, "files")
        .iter()
        .filter(|file| text(file, "mime").is_some_and(is_picture))
        .collect()
}

/// A message with files, and its chat.
struct Saved {
    chat: String,
    title: String,
    message: String,
    created: i64,
    role: String,
    body: Map<String, Value>,
}

/// A file found in a message, before it is merged with the same file elsewhere.
struct Found {
    hash: String,
    also: Option<String>,
    name: Option<String>,
    mime: Option<String>,
    picture: bool,
    origin: FileOrigin,
    url: Option<String>,
    background: bool,
}

fn found_in(role: &str, body: &Map<String, Value>, names: &HashMap<String, String>) -> Vec<Found> {
    let hash_of = |value: &Value| {
        value
            .as_str()
            .filter(|hash| valid_hash(hash))
            .map(str::to_owned)
    };
    if body.contains_key("event") {
        return array(body, "images")
            .iter()
            .filter_map(hash_of)
            .map(|hash| Found {
                name: names.get(&hash).cloned(),
                hash,
                also: None,
                mime: None,
                picture: true,
                origin: FileOrigin::Comfyui,
                url: None,
                background: true,
            })
            .collect();
    }
    if is_users(role, body) {
        let originals = originals(body);
        let paired: HashSet<&str> = originals
            .iter()
            .take(array(body, "images").len())
            .filter_map(|file| text(file, "hash"))
            .collect();
        let pictures = array(body, "images")
            .iter()
            .enumerate()
            .filter_map(|(at, hash)| {
                let original = originals.get(at);
                Some(Found {
                    hash: hash_of(hash)?,
                    also: original
                        .and_then(|file| text(file, "hash"))
                        .map(str::to_owned),
                    name: original
                        .and_then(|file| text(file, "name"))
                        .map(str::to_owned),
                    mime: original
                        .and_then(|file| text(file, "mime"))
                        .map(str::to_owned),
                    picture: true,
                    origin: FileOrigin::Uploaded,
                    url: None,
                    background: false,
                })
            });
        let others = array(body, "files").iter().filter_map(|file| {
            let hash = text(file, "hash")?;
            (!paired.contains(hash)).then(|| Found {
                hash: hash.to_owned(),
                also: None,
                name: text(file, "name").map(str::to_owned),
                mime: text(file, "mime").map(str::to_owned),
                picture: text(file, "mime").is_some_and(is_picture),
                origin: FileOrigin::Uploaded,
                url: None,
                background: false,
            })
        });
        return pictures.chain(others).collect();
    }
    let mut made: HashMap<String, bool> = HashMap::new();
    for step in steps_of(body) {
        if let Step::Image(step) = step {
            let background = step.background == Some(true);
            let pictures = step.pictures.into_iter().flatten();
            made.extend(pictures.map(|hash| (hash, background)));
        }
    }
    array(body, "files")
        .iter()
        .filter_map(|file| {
            let hash = text(file, "hash")?;
            let background = made.get(hash).copied();
            // a file downloaded names where it came from
            let url = text(file, "url").map(str::to_owned);
            Some(Found {
                hash: hash.to_owned(),
                also: None,
                name: text(file, "name").map(str::to_owned),
                mime: text(file, "mime").map(str::to_owned),
                picture: text(file, "mime").is_some_and(is_picture),
                origin: if background.is_some() {
                    FileOrigin::Comfyui
                } else if url.is_some() {
                    FileOrigin::Downloaded
                } else {
                    FileOrigin::Code
                },
                url,
                background: background.unwrap_or(false),
            })
        })
        .collect()
}

/// Takes the files `gone` names out of a message's body, and notes what was there. Answers
/// whether anything changed.
fn forget(role: &str, body: &mut Map<String, Value>, gone: &HashSet<String>) -> bool {
    let named = |value: &Value| value.as_str().is_some_and(|hash| gone.contains(hash));
    let users = is_users(role, body);
    let mut notes: Vec<Deleted> = Vec::new();

    // a user's picture and its original are one file: one note, named as the original was
    let originals: Vec<Value> = if users {
        originals(body).into_iter().cloned().collect()
    } else {
        Vec::new()
    };
    let mut noted: HashSet<String> = HashSet::new();
    for (at, hash) in array(body, "images").iter().enumerate() {
        if !named(hash) {
            continue;
        }
        let original = originals.get(at);
        if let Some(original) = original.and_then(|file| text(file, "hash")) {
            noted.insert(original.to_owned());
        }
        notes.push(Deleted {
            name: original
                .and_then(|file| text(file, "name"))
                .map(str::to_owned),
            mime: original
                .and_then(|file| text(file, "mime"))
                .unwrap_or("image/png")
                .to_owned(),
            picture: true,
        });
    }
    // a picture made in the background is in its note too, which says so there
    for file in array(body, "files") {
        let Some(hash) = text(file, "hash").filter(|hash| gone.contains(*hash)) else {
            continue;
        };
        if noted.contains(hash) {
            continue;
        }
        let mime = text(file, "mime").unwrap_or("application/octet-stream");
        notes.push(Deleted {
            name: text(file, "name").map(str::to_owned),
            mime: mime.to_owned(),
            picture: is_picture(mime),
        });
    }
    // a picture the model looked at goes from its step, which still says what was looked at: no
    // note, as the step's file was the reply's, or another message's, which notes it
    let unviewed = forget_viewed(body, gone);
    if notes.is_empty() {
        return unviewed;
    }

    let keep = |key: &str, body: &mut Map<String, Value>, by_hash: bool| {
        if let Some(Value::Array(list)) = body.get_mut(key) {
            list.retain(|value| {
                !named(if by_hash {
                    value.get("hash").unwrap_or(&Value::Null)
                } else {
                    value
                })
            });
            if list.is_empty() {
                body.remove(key);
            }
        }
    };
    keep("images", body, false);
    keep("files", body, true);
    if let Some(Value::Array(steps)) = body.get_mut("steps") {
        for step in steps {
            Step::change(step, |step| {
                // those a workflow made, and the samples of a training
                let pictures = match step {
                    Step::Image(step) => step.pictures.as_mut(),
                    Step::Training(step) => step.samples.as_mut().map(|got| &mut got.pictures),
                    _ => None,
                };
                pictures.is_some_and(|pictures| {
                    let before = pictures.len();
                    pictures.retain(|hash| !gone.contains(hash));
                    pictures.len() < before
                })
            });
        }
    }
    let list = body.entry("deleted").or_insert_with(|| json!([]));
    if let Value::Array(list) = list {
        list.extend(notes.into_iter().map(|note| json!(note)));
    }
    true
}

/// Takes the pictures `gone` names off the `view` steps of a message's body. Answers whether it
/// took any.
fn forget_viewed(body: &mut Map<String, Value>, gone: &HashSet<String>) -> bool {
    let Some(Value::Array(steps)) = body.get_mut("steps") else {
        return false;
    };
    let mut taken = false;
    for step in steps {
        taken |= Step::change(step, |step| match step {
            Step::View(step) => step.hash.take_if(|hash| gone.contains(hash)).is_some(),
            _ => false,
        });
    }
    taken
}

impl Store {
    /// A page of the Files list: the files the search finds under the filter, newest first, and
    /// how many there are under each filter. Only the page's pictures are opened, for their size.
    pub fn files_page(&self, query: &FileQuery) -> Result<FilesPage> {
        let after = query.after.as_deref().map(place_of).transpose()?;
        let limit = query.limit.unwrap_or(FILES_PAGE).clamp(1, FILES_PAGE_MOST);
        let needle = query.q.trim().to_lowercase();
        let mut counts = FileCounts::default();
        let mut size = 0;
        let mut files = Vec::new();
        for file in self.listed()? {
            if !found(&file, &needle) {
                continue;
            }
            counts.add(file.origin);
            if !query.filter.takes(file.origin) {
                continue;
            }
            size += file.size;
            let past = after.is_none_or(|place| (file.created, file.hash.as_str()) < place);
            // one more than the page, to know there is a next one
            if past && files.len() <= limit {
                files.push(file);
            }
        }
        let next = if files.len() > limit {
            files.truncate(limit);
            files.last().map(cursor)
        } else {
            None
        };
        for file in &mut files {
            self.size_picture(file);
        }
        Ok(FilesPage {
            files,
            next,
            counts,
            size,
        })
    }

    /// Every file, with the pictures' sizes: the whole list, as the tests read it.
    #[cfg(test)]
    pub fn files(&self) -> Result<Vec<KeptFile>> {
        let mut files = self.listed()?;
        for file in &mut files {
            self.size_picture(file);
        }
        Ok(files)
    }

    /// A picture's width and height, read from its file.
    fn size_picture(&self, file: &mut KeptFile) {
        if let Some((width, height)) = file
            .picture
            .then(|| self.picture_size(&file.hash))
            .flatten()
        {
            file.width = Some(width);
            file.height = Some(height);
        }
    }

    /// Every file the chats' messages name, on every branch, newest first: by the time of the
    /// first message with it, then by hash. Not the files of chats in the bin. Without the
    /// pictures' sizes, which mean opening them.
    fn listed(&self) -> Result<Vec<KeptFile>> {
        let db = self.connect()?;
        let rows: Vec<Saved> = db
            .prepare(
                "SELECT m.conversation_id, c.title, m.id, m.created, m.role, m.body
                 FROM messages AS m JOIN conversations AS c ON c.id = m.conversation_id
                 WHERE c.binned IS NULL AND EXISTS (SELECT 1 FROM message_attachments AS a
                               WHERE a.conversation_id = m.conversation_id AND a.message_id = m.id)
                 ORDER BY m.created, c.created, m.conversation_id, m.id",
            )?
            .query_map([], |row| {
                Ok((
                    row.get(0)?,
                    row.get(1)?,
                    row.get(2)?,
                    row.get(3)?,
                    row.get(4)?,
                    row.get::<_, String>(5)?,
                ))
            })?
            .map(|row| {
                let (chat, title, message, created, role, body) = row?;
                Ok(Saved {
                    chat,
                    title,
                    message,
                    created,
                    role,
                    body: serde_json::from_str(&body)?,
                })
            })
            .collect::<Result<_>>()?;
        let kept = Self::kept_attachments(&db)?;

        // a picture made in the background has its name in the reply's files, not the note
        let names: HashMap<String, String> = rows
            .iter()
            .flat_map(|row| array(&row.body, "files"))
            .filter_map(|file| {
                Some((
                    text(file, "hash")?.to_owned(),
                    text(file, "name")?.to_owned(),
                ))
            })
            .collect();

        let mut files: Vec<KeptFile> = Vec::new();
        let mut at: HashMap<String, usize> = HashMap::new();
        for row in &rows {
            let here = || FileChat {
                id: row.chat.clone(),
                title: row.title.clone(),
                message: row.message.clone(),
            };
            for found in found_in(&row.role, &row.body, &names) {
                let Some((mime, bytes)) = kept.get(&found.hash) else {
                    continue;
                };
                if let Some(&index) = at.get(&found.hash) {
                    let file = &mut files[index];
                    if !file.chats.iter().any(|c| c.id == row.chat) {
                        file.chats.push(here());
                    }
                    continue;
                }
                let also: Vec<String> = found
                    .also
                    .filter(|also| *also != found.hash && kept.contains_key(also))
                    .into_iter()
                    .collect();
                let size = also
                    .first()
                    .and_then(|also| kept.get(also))
                    .map_or(*bytes, |(_, b)| *b);
                for hash in also.iter().chain([&found.hash]) {
                    at.insert(hash.clone(), files.len());
                }
                files.push(KeptFile {
                    hash: found.hash,
                    also,
                    name: found.name,
                    mime: found.mime.unwrap_or_else(|| mime.clone()),
                    size,
                    picture: found.picture,
                    width: None,
                    height: None,
                    origin: found.origin,
                    url: found.url,
                    background: found.background,
                    created: row.created,
                    chats: vec![here()],
                });
            }
        }
        files.sort_by(|a, b| (b.created, &b.hash).cmp(&(a.created, &a.hash)));
        Ok(files)
    }

    /// The attachments kept, by hash: their type and size.
    fn kept_attachments(db: &Reads) -> Result<HashMap<String, (String, u64)>> {
        Ok(db
            .prepare("SELECT hash, mime, bytes FROM attachments")?
            .query_map([], |row| {
                Ok((
                    row.get(0)?,
                    (row.get(1)?, row.get::<_, i64>(2)?.max(0) as u64),
                ))
            })?
            .collect::<rusqlite::Result<_>>()?)
    }

    /// Deletes files from every message that names them, in every chat in the list, and then
    /// their bytes and previews, unless something else still names them: a chat in the bin keeps
    /// its files until it goes for good. Refused, with nothing changed, when a reply is being
    /// written in one of those chats (`answering`).
    pub fn delete_files(&self, hashes: &[String], answering: impl Fn(&str) -> bool) -> Result<()> {
        if hashes.iter().any(|hash| !valid_hash(hash)) {
            return Err(Error::Invalid("Invalid attachment hash."));
        }
        let gone: HashSet<String> = hashes.iter().cloned().collect();
        let mut db = self.connect()?;
        let tx = db.write()?;
        let mut naming: Vec<(String, String)> = Vec::new();
        {
            let mut stmt = tx.prepare(
                "SELECT DISTINCT a.conversation_id, a.message_id
                 FROM message_attachments AS a JOIN conversations AS c ON c.id = a.conversation_id
                 WHERE a.hash = ?1 AND c.binned IS NULL",
            )?;
            for hash in &gone {
                for row in stmt.query_map([hash], |row| Ok((row.get(0)?, row.get(1)?)))? {
                    let row = row?;
                    if !naming.contains(&row) {
                        naming.push(row);
                    }
                }
            }
        }
        if naming.iter().any(|(chat, _)| answering(chat)) {
            return Err(Error::Invalid(
                "Nektar is answering in a chat with one of these files. Try again when it's done.",
            ));
        }
        for (chat, message) in &naming {
            let (role, body): (String, String) = tx.query_row(
                "SELECT role, body FROM messages WHERE conversation_id = ?1 AND id = ?2",
                params![chat, message],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )?;
            let mut body: Map<String, Value> = serde_json::from_str(&body)?;
            if forget(&role, &mut body, &gone) {
                tx.execute(
                    "UPDATE messages SET body = ?1 WHERE conversation_id = ?2 AND id = ?3",
                    params![serde_json::to_string(&body)?, chat, message],
                )?;
            }
            for hash in &gone {
                tx.execute(
                    "DELETE FROM message_attachments
                     WHERE conversation_id = ?1 AND message_id = ?2 AND hash = ?3",
                    params![chat, message, hash],
                )?;
            }
        }
        Self::queue_unused_files(&tx, hashes)?;
        tx.commit()?;
        self.remove_files(&mut db);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::super::conversations::tests::{chat, message};
    use super::*;
    use crate::store::Message;

    /// A message saved at `created`, with more of a body.
    fn with(mut m: Message, created: i64, body: Value) -> Message {
        m.created = created;
        if let Value::Object(fields) = body {
            m.body.extend(fields);
        }
        m
    }

    fn file(name: &str, hash: &str, mime: &str) -> Value {
        json!({"name": name, "hash": hash, "mime": mime, "size": 7})
    }

    /// A chat with a picture the user attached, with its original, a document, and a reply
    /// whose code wrote a file and whose ComfyUI step made a picture in the background, which
    /// its note shows too.
    fn feeder(store: &Store) -> [String; 6] {
        let scaled = store.upload("image/jpeg", b"feeder, scaled").unwrap();
        let photo = store.upload("image/jpeg", b"feeder, as taken").unwrap();
        let notes = store.upload("text/markdown", b"# notes").unwrap();
        let csv = store.upload("text/csv", b"a,b").unwrap();
        let poster = store.upload("image/png", b"poster").unwrap();
        let dusk = store.upload("image/png", b"dusk").unwrap();
        store.save_conversation(chat("feeder"), true).unwrap();
        let question = with(
            message("q", None, "a poster", &[&scaled]),
            1,
            json!({"files": [file("feeder.jpg", &photo, "image/jpeg"), file("notes.md", &notes, "text/markdown")]}),
        );
        store.save_message("feeder", question).unwrap();
        let mut reply = message("r", Some("q"), "here", &[]);
        reply.role = crate::store::Role::Assistant;
        let reply = with(
            reply,
            2,
            json!({
                "files": [file("palette.csv", &csv, "text/csv"), file("poster.png", &poster, "image/png"),
                          file("dusk.png", &dusk, "image/png")],
                "steps": [{"kind": "image", "pictures": [poster]},
                          {"kind": "image", "background": true, "pictures": [dusk]}],
            }),
        );
        store.save_message("feeder", reply).unwrap();
        let mut note = with(
            message("n", Some("r"), "", &[&dusk]),
            3,
            json!({"event": "picture", "about": "r", "step": 1, "state": "ok"}),
        );
        note.role = crate::store::Role::User;
        store.save_message("feeder", note).unwrap();
        [scaled, photo, notes, csv, poster, dusk]
    }

    #[test]
    fn the_list_has_each_file_once_with_where_it_came_from() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::open(dir.path()).unwrap();
        let [scaled, photo, notes, csv, poster, dusk] = feeder(&store);
        let files = store.files().unwrap();
        let summary: Vec<(&str, Option<&str>, FileOrigin, bool, bool)> = files
            .iter()
            .map(|f| {
                (
                    f.hash.as_str(),
                    f.name.as_deref(),
                    f.origin,
                    f.picture,
                    f.background,
                )
            })
            .collect();
        // newest first, then by hash; the background picture once, named as the reply has it
        let mut expected = [
            (
                2,
                dusk.as_str(),
                Some("dusk.png"),
                FileOrigin::Comfyui,
                true,
                true,
            ),
            (
                2,
                &poster,
                Some("poster.png"),
                FileOrigin::Comfyui,
                true,
                false,
            ),
            (2, &csv, Some("palette.csv"), FileOrigin::Code, false, false),
            (
                1,
                &notes,
                Some("notes.md"),
                FileOrigin::Uploaded,
                false,
                false,
            ),
            (
                1,
                &scaled,
                Some("feeder.jpg"),
                FileOrigin::Uploaded,
                true,
                false,
            ),
        ];
        expected.sort_by(|a, b| (b.0, b.1).cmp(&(a.0, a.1)));
        let expected: Vec<_> = expected
            .into_iter()
            .map(|(_, hash, name, origin, picture, background)| {
                (hash, name, origin, picture, background)
            })
            .collect();
        assert_eq!(summary, expected);
        let picture = files.iter().find(|f| f.hash == scaled).unwrap();
        assert_eq!(picture.also, [photo]);
        assert_eq!(picture.size, b"feeder, as taken".len() as u64);
        assert_eq!(picture.chats[0].message, "q");
    }

    #[test]
    fn a_file_downloaded_is_listed_as_downloaded_with_where_it_came_from() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::open(dir.path()).unwrap();
        let map = store.upload("image/png", b"a map").unwrap();
        let csv = store.upload("text/csv", b"a,b").unwrap();
        store.save_conversation(chat("maps"), true).unwrap();
        store
            .save_message("maps", message("q", None, "a map", &[]))
            .unwrap();
        let mut reply = message("r", Some("q"), "here", &[]);
        reply.role = crate::store::Role::Assistant;
        let mut downloaded = file("kalmar.png", &map, "image/png");
        downloaded["url"] = json!("https://example.com/kalmar.png");
        let reply = with(
            reply,
            2,
            json!({"files": [downloaded, file("towns.csv", &csv, "text/csv")]}),
        );
        store.save_message("maps", reply).unwrap();
        let files = store.files().unwrap();
        let mut listed: Vec<(&str, FileOrigin, Option<&str>)> = files
            .iter()
            .map(|f| (f.name.as_deref().unwrap(), f.origin, f.url.as_deref()))
            .collect();
        listed.sort_by_key(|(name, ..)| std::cmp::Reverse(*name));
        assert_eq!(
            listed,
            [
                ("towns.csv", FileOrigin::Code, None),
                (
                    "kalmar.png",
                    FileOrigin::Downloaded,
                    Some("https://example.com/kalmar.png")
                ),
            ]
        );
    }

    #[test]
    fn an_attached_avif_is_a_picture_with_its_original() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::open(dir.path()).unwrap();
        let scaled = store.upload("image/jpeg", b"heron, scaled").unwrap();
        let original = store.upload("image/avif", b"heron, as taken").unwrap();
        store.save_conversation(chat("heron"), true).unwrap();
        let question = with(
            message("q", None, "a heron", &[&scaled]),
            1,
            json!({"files": [file("heron.avif", &original, "image/avif")]}),
        );
        store.save_message("heron", question).unwrap();
        let files = store.files().unwrap();
        let summary: Vec<_> = files
            .iter()
            .map(|f| {
                (
                    f.hash.as_str(),
                    f.name.as_deref(),
                    f.picture,
                    f.also.clone(),
                )
            })
            .collect();
        assert_eq!(
            summary,
            [(scaled.as_str(), Some("heron.avif"), true, vec![original])]
        );
    }

    #[test]
    fn a_picture_comes_with_its_width_and_height() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::open(dir.path()).unwrap();
        let mut png = std::io::Cursor::new(Vec::new());
        image::RgbImage::new(30, 20)
            .write_to(&mut png, image::ImageFormat::Png)
            .unwrap();
        let wide = store.upload("image/png", png.get_ref()).unwrap();
        let unreadable = store.upload("image/png", b"not a png").unwrap();
        store.save_conversation(chat("c"), true).unwrap();
        store
            .save_message("c", message("q", None, "two", &[&wide, &unreadable]))
            .unwrap();
        let mut sizes: Vec<(Option<u32>, Option<u32>)> = store
            .files()
            .unwrap()
            .iter()
            .map(|f| (f.width, f.height))
            .collect();
        sizes.sort();
        assert_eq!(sizes, [(None, None), (Some(30), Some(20))]);
    }

    #[test]
    fn a_fork_s_file_is_one_file_in_two_chats() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::open(dir.path()).unwrap();
        let [.., csv, _, _] = feeder(&store);
        store
            .fork(
                "feeder",
                serde_json::from_value(json!({
                    "into": "copy", "title": "Feeder (fork)", "message": "r", "mode": "to"
                }))
                .unwrap(),
            )
            .unwrap();
        let files = store.files().unwrap();
        let palette = files.iter().find(|f| f.hash == csv).unwrap();
        let chats: Vec<&str> = palette.chats.iter().map(|c| c.title.as_str()).collect();
        assert_eq!(chats, ["Chat", "Feeder (fork)"]);
        assert_eq!(files.len(), 5);
    }

    /// `count` chats with a question and a reply each, made a minute apart, the newest last:
    /// the question attaches two documents and the reply's code writes two files, so that each
    /// time has two files. A chat's title is "Garden" or "Heron" by turns. Answers the hashes
    /// newest first, as the list has them.
    fn many(store: &Store, count: usize) -> Vec<String> {
        let mut listed = Vec::new();
        for c in 0..count {
            let id = format!("c{c}");
            let mut conversation = chat(&id);
            conversation.title = if c % 2 == 0 { "Garden" } else { "Heron" }.into();
            store.save_conversation(conversation, true).unwrap();
            let created = 60_000 * (c as i64 + 1);
            let mut upload = |name: String, mime: &str, at: i64| {
                let hash = store.upload(mime, name.as_bytes()).unwrap();
                listed.push((at, hash.clone()));
                file(&name, &hash, mime)
            };
            let documents = json!([
                upload(format!("notes-{c}.md"), "text/markdown", created),
                upload(format!("list-{c}.txt"), "text/plain", created),
            ]);
            let question = with(
                message("q", None, "notes", &[]),
                created,
                json!({ "files": documents }),
            );
            store.save_message(&id, question).unwrap();
            // the reply's a millisecond after its question
            let written = json!([
                upload(format!("table-{c}.csv"), "text/csv", created + 1),
                upload(format!("chart-{c}.svg"), "image/svg+xml", created + 1),
            ]);
            let mut reply = message("r", Some("q"), "done", &[]);
            reply.role = crate::store::Role::Assistant;
            let reply = with(reply, created + 1, json!({ "files": written }));
            store.save_message(&id, reply).unwrap();
        }
        listed.sort_by(|a, b| b.cmp(a));
        listed.into_iter().map(|(_, hash)| hash).collect()
    }

    fn query(limit: usize, after: Option<String>) -> FileQuery {
        FileQuery {
            limit: Some(limit),
            after,
            ..FileQuery::default()
        }
    }

    #[test]
    fn the_pages_go_through_every_file_once_newest_first() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::open(dir.path()).unwrap();
        let listed = many(&store, 5);
        let mut seen = Vec::new();
        let mut after = None;
        let mut pages = 0;
        loop {
            let page = store.files_page(&query(3, after)).unwrap();
            assert_eq!(page.counts.all, 20);
            assert!(page.files.len() <= 3);
            seen.extend(page.files.into_iter().map(|f| f.hash));
            pages += 1;
            after = page.next;
            if after.is_none() {
                break;
            }
        }
        assert_eq!(pages, 7);
        assert_eq!(seen, listed);
        // a page that ends on the last file has no next one
        let whole = store.files_page(&query(20, None)).unwrap();
        assert_eq!((whole.files.len(), whole.next), (20, None));
        // and one not said is FILES_PAGE long
        assert_eq!(
            store.files_page(&FileQuery::default()).unwrap().files.len(),
            20
        );
    }

    #[test]
    fn a_file_deleted_or_added_between_pages_leaves_no_gap_and_none_twice() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::open(dir.path()).unwrap();
        let listed = many(&store, 4);
        let first = store.files_page(&query(5, None)).unwrap();
        let mut seen: Vec<String> = first.files.iter().map(|f| f.hash.clone()).collect();
        assert_eq!(seen, listed[..5]);

        // one shown and one not yet go, and a new chat brings newer files
        let gone = [listed[1].clone(), listed[6].clone()];
        store.delete_files(&gone, |_| false).unwrap();
        store.save_conversation(chat("new"), true).unwrap();
        let fresh = store.upload("text/plain", b"a fresh one").unwrap();
        let question = with(
            message("q", None, "more", &[]),
            10_000_000,
            json!({"files": [file("fresh.txt", &fresh, "text/plain")]}),
        );
        store.save_message("new", question).unwrap();

        let mut after = first.next;
        while let Some(cursor) = after {
            let page = store.files_page(&query(5, Some(cursor))).unwrap();
            seen.extend(page.files.into_iter().map(|f| f.hash));
            after = page.next;
        }
        let expected: Vec<&String> = listed.iter().filter(|hash| **hash != gone[1]).collect();
        assert_eq!(seen.iter().collect::<Vec<_>>(), expected);
        // the new file is first on a page read again from the top
        assert_eq!(
            store.files_page(&query(1, None)).unwrap().files[0].hash,
            fresh
        );
    }

    #[test]
    fn the_search_and_the_filter_are_the_whole_list_s_on_every_page() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::open(dir.path()).unwrap();
        many(&store, 6);
        // the chats' titles: three Herons
        let herons = FileQuery {
            q: " HERON ".into(),
            limit: Some(2),
            ..FileQuery::default()
        };
        let page = store.files_page(&herons).unwrap();
        let counts = FileCounts {
            all: 12,
            uploaded: 6,
            generated: 6,
            downloaded: 0,
        };
        assert_eq!(page.counts, counts);
        assert!(page.files.iter().all(|f| f.chats[0].title == "Heron"));
        // the files' names, under a filter: the size is of all it finds, not the page's
        let tables = FileQuery {
            q: "table-".into(),
            filter: FileFilter::Generated,
            limit: Some(4),
            ..FileQuery::default()
        };
        let page = store.files_page(&tables).unwrap();
        assert_eq!((page.counts.all, page.counts.generated), (6, 6));
        assert_eq!(page.files.len(), 4);
        assert!(
            page.files
                .iter()
                .all(|f| f.name.as_deref().unwrap().starts_with("table-"))
        );
        let sizes: u64 = (0..6).map(|c| format!("table-{c}.csv").len() as u64).sum();
        assert_eq!(page.size, sizes);
        let next = store
            .files_page(&FileQuery {
                after: page.next,
                ..tables
            })
            .unwrap();
        assert_eq!((next.files.len(), next.next), (2, None));
        // what the user attached
        let uploaded = FileQuery {
            filter: FileFilter::Uploaded,
            limit: Some(100),
            ..FileQuery::default()
        };
        let page = store.files_page(&uploaded).unwrap();
        assert_eq!(page.files.len(), 12);
        assert!(page.files.iter().all(|f| f.origin == FileOrigin::Uploaded));
        // a page is never longer than FILES_PAGE_MOST, nor shorter than one file
        let one = store.files_page(&query(0, None)).unwrap();
        assert_eq!(one.files.len(), 1);
    }

    #[test]
    fn a_cursor_that_names_no_place_is_refused() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::open(dir.path()).unwrap();
        for cursor in ["", "12", "x:abc", &format!("12:{}", "g".repeat(64))] {
            assert!(
                matches!(
                    store.files_page(&query(5, Some(cursor.into()))),
                    Err(Error::Invalid(_))
                ),
                "{cursor}"
            );
        }
        let fine = format!("12:{}", "a".repeat(64));
        assert!(store.files_page(&query(5, Some(fine))).is_ok());
    }

    #[test]
    fn a_deleted_file_leaves_every_chat_with_a_note_of_it() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::open(dir.path()).unwrap();
        let [scaled, photo, notes, csv, poster, dusk] = feeder(&store);
        store
            .fork(
                "feeder",
                serde_json::from_value(json!({
                    "into": "copy", "title": "Feeder (fork)", "message": "n", "mode": "to"
                }))
                .unwrap(),
            )
            .unwrap();
        store
            .delete_files(
                &[scaled.clone(), photo.clone(), dusk.clone(), csv.clone()],
                |_| false,
            )
            .unwrap();

        for id in ["feeder", "copy"] {
            let (_, messages) = store.conversation(id).unwrap();
            let body = |id: &str| &messages.iter().find(|m| m.id == id).unwrap().body;
            assert_eq!(body("q").get("images"), None);
            assert_eq!(
                body("q")["files"],
                json!([file("notes.md", &notes, "text/markdown")])
            );
            assert_eq!(
                body("q")["deleted"],
                json!([{"name": "feeder.jpg", "mime": "image/jpeg", "picture": true}])
            );
            assert_eq!(
                body("r")["files"],
                json!([file("poster.png", &poster, "image/png")])
            );
            assert_eq!(body("r")["steps"][1]["pictures"], json!([]));
            assert_eq!(
                body("r")["deleted"],
                json!([{"name": "palette.csv", "mime": "text/csv", "picture": false},
                       {"name": "dusk.png", "mime": "image/png", "picture": true}])
            );
            assert_eq!(
                body("n")["deleted"],
                json!([{"mime": "image/png", "picture": true}])
            );
        }
        for hash in [&scaled, &photo, &dusk, &csv] {
            assert!(matches!(store.attachment(hash), Err(Error::Missing(_))));
            assert!(!store.attachments.join(hash).exists());
        }
        assert!(store.attachment(&poster).is_ok());
        let left: Vec<String> = store.files().unwrap().into_iter().map(|f| f.hash).collect();
        assert_eq!(left, [poster, notes]);

        // the message can be saved again as the page has it
        let (_, messages) = store.conversation("feeder").unwrap();
        let question = messages.into_iter().find(|m| m.id == "q").unwrap();
        store.save_message("feeder", question).unwrap();
    }

    #[test]
    fn a_picture_the_model_looked_at_is_its_reply_s_until_deleted() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::open(dir.path()).unwrap();
        // a crop the code wrote, looked at, then wrote again: the reply's file is the second
        let first = store.upload("image/png", b"crop, first").unwrap();
        let second = store.upload("image/png", b"crop, second").unwrap();
        store.save_conversation(chat("crops"), true).unwrap();
        store
            .save_message("crops", message("q", None, "crop it", &[]))
            .unwrap();
        let mut reply = message("r", Some("q"), "cropped", &[]);
        reply.role = crate::store::Role::Assistant;
        let view = |hash: &str| json!({"kind": "view", "path": "/work/out/crop.png", "state": "ok", "hash": hash});
        let reply = with(
            reply,
            2,
            json!({"files": [file("crop.png", &second, "image/png")],
                   "steps": [view(&first), view(&second)]}),
        );
        store.save_message("crops", reply).unwrap();
        // the first is no file of the reply's, and isn't listed, but its step keeps it
        let listed: Vec<String> = store.files().unwrap().into_iter().map(|f| f.hash).collect();
        assert_eq!(listed, std::slice::from_ref(&second));

        store
            .delete_files(&[first.clone(), second.clone()], |_| false)
            .unwrap();
        let (_, messages) = store.conversation("crops").unwrap();
        let body = &messages.iter().find(|m| m.id == "r").unwrap().body;
        assert_eq!(
            body["steps"],
            json!([{"kind": "view", "path": "/work/out/crop.png", "state": "ok"},
                   {"kind": "view", "path": "/work/out/crop.png", "state": "ok"}])
        );
        // the note is the file's, once
        assert_eq!(
            body["deleted"],
            json!([{"name": "crop.png", "mime": "image/png", "picture": true}])
        );
        for hash in [&first, &second] {
            assert!(!store.attachments.join(hash).exists());
        }
    }

    #[test]
    fn a_training_s_sample_deleted_goes_from_the_step_that_got_it() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::open(dir.path()).unwrap();
        let gone = store.upload("image/png", b"sample one").unwrap();
        let kept = store.upload("image/png", b"sample two").unwrap();
        store.save_conversation(chat("lora"), true).unwrap();
        let mut reply = message("r", None, "two samples", &[]);
        reply.role = crate::store::Role::Assistant;
        let step = |pictures: &[&String]| {
            json!({"kind": "training", "action": "samples", "jobs": [], "overrides": {},
                   "samples": {"steps": [250], "pictures": pictures}, "state": "ok"})
        };
        let files = [&gone, &kept].map(|hash| file("sample.png", hash, "image/png"));
        let body = json!({"files": files, "steps": [step(&[&gone, &kept])]});
        store.save_message("lora", with(reply, 2, body)).unwrap();

        store
            .delete_files(std::slice::from_ref(&gone), |_| false)
            .unwrap();
        let (_, messages) = store.conversation("lora").unwrap();
        assert_eq!(messages[0].body["steps"], json!([step(&[&kept])]));
        assert_eq!(messages[0].body["files"].as_array().unwrap().len(), 1);
    }

    #[test]
    fn nothing_is_deleted_while_a_reply_is_written_in_a_chat_with_it() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::open(dir.path()).unwrap();
        let [.., csv, _, _] = feeder(&store);
        assert!(matches!(
            store.delete_files(std::slice::from_ref(&csv), |chat| chat == "feeder"),
            Err(Error::Invalid(_))
        ));
        assert!(store.attachment(&csv).is_ok());
        assert!(matches!(
            store.delete_files(&["nope".into()], |_| false),
            Err(Error::Invalid(_))
        ));
    }

    #[test]
    fn a_file_a_draft_keeps_stays_on_disk_but_leaves_the_chats() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::open(dir.path()).unwrap();
        let [.., csv, _, _] = feeder(&store);
        // a draft that names it keeps its bytes
        let db = store.connect().unwrap();
        db.execute(
            "INSERT INTO drafts (conversation_id, body, updated) VALUES ('feeder', '{}', 1)",
            [],
        )
        .unwrap();
        db.execute(
            "INSERT INTO draft_attachments (conversation_id, hash) VALUES ('feeder', ?1)",
            [&csv],
        )
        .unwrap();
        store
            .delete_files(std::slice::from_ref(&csv), |_| false)
            .unwrap();
        assert!(store.attachment(&csv).is_ok());
        assert!(store.files().unwrap().iter().all(|f| f.hash != csv));
    }
}
