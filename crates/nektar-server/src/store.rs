//! The page's SQLite store and its content-addressed picture files.

use std::fs;
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use rusqlite::{Connection, OptionalExtension, Row, TransactionBehavior, params};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use sha2::{Digest, Sha256};

use crate::preview;

/// The migrations, in migrations/, each taking the store from one version to the next: the
/// first makes version 1 of an empty database. SQLite's `user_version` holds the version a store
/// is at, and opening it runs the ones it hasn't had, in one transaction. A migration, once
/// released, is never changed: a new one follows it.
const MIGRATIONS: [&str; 6] = [
    include_str!("../migrations/001_initial.sql"),
    include_str!("../migrations/002_skills.sql"),
    include_str!("../migrations/003_tree.sql"),
    include_str!("../migrations/004_drafts.sql"),
    include_str!("../migrations/005_skill_files.sql"),
    include_str!("../migrations/006_unread.sql"),
];
const SCHEMA_VERSION: i64 = MIGRATIONS.len() as i64;
/// The key of the new chat's draft: it has no conversation until its first message is sent.
pub const NEW_CHAT: &str = "new";
/// A draft not saved for this long is dropped when the store opens.
const DRAFTS_KEPT: Duration = Duration::from_secs(30 * 24 * 60 * 60);
/// How long a picture may wait for a message that names it: one attached and never sent goes
/// after this, when a server next opens the store.
const ABANDONED_AFTER: Duration = Duration::from_secs(24 * 60 * 60);

#[derive(Debug)]
pub enum Error {
    Invalid(&'static str),
    Missing(&'static str),
    Internal(Box<dyn std::error::Error + Send + Sync>),
}

macro_rules! internal_error {
    ($($kind:ty),+) => {
        $(impl From<$kind> for Error {
            fn from(error: $kind) -> Self {
                Self::Internal(Box::new(error))
            }
        })+
    };
}
internal_error!(
    rusqlite::Error,
    serde_json::Error,
    io::Error,
    tokio::task::JoinError
);

impl std::fmt::Display for Error {
    fn fmt(&self, out: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Invalid(message) | Self::Missing(message) => out.write_str(message),
            Self::Internal(error) => error.fmt(out),
        }
    }
}

type Result<T> = std::result::Result<T, Error>;

#[derive(Clone)]
pub struct Store {
    database: PathBuf,
    attachments: PathBuf,
    /// smaller copies of the pictures in `attachments`, by the same hash, made when first asked for
    previews: PathBuf,
}

#[derive(Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Conversation {
    #[serde(default)]
    pub id: String,
    pub title: String,
    pub created: i64,
    pub updated: i64,
    pub prompt_id: Option<String>,
    /// the last message of the branch shown
    #[serde(default)]
    pub leaf: Option<String>,
    /// whether it has a draft; set by the store, not saved
    #[serde(default)]
    pub draft: bool,
    /// something happened in it while no page showed it (see [`Store::add_event`]); set by the
    /// store, not saved with the rest
    #[serde(default)]
    pub unread: bool,
}

/// A message in a conversation's tree: `parent` is the message it follows, None for a first one.
#[derive(Deserialize, Serialize, Clone)]
pub struct Message {
    #[serde(default)]
    pub id: String,
    #[serde(default)]
    pub parent: Option<String>,
    /// when it was first saved, in milliseconds: siblings are in this order
    #[serde(default)]
    pub created: i64,
    pub role: String,
    pub content: String,
    #[serde(flatten)]
    pub body: Map<String, Value>,
}

/// What a model may load when a request fits it: its name and when to use it, which the model
/// always sees, and its instructions, which it reads when it loads it.
#[derive(Deserialize, Serialize, Clone)]
pub struct Skill {
    #[serde(default)]
    pub id: String,
    pub name: String,
    pub description: String,
    pub text: String,
    pub updated: i64,
    /// what it carries, in the order they were added
    #[serde(default)]
    pub files: Vec<SkillFile>,
}

/// A file a skill carries: a file of any kind, with the user's description of it. No type is
/// kept: a tool that uses the file checks it then.
#[derive(Deserialize, Serialize, Clone, PartialEq, Debug)]
pub struct SkillFile {
    pub name: String,
    pub hash: String,
    pub mime: String,
    /// its bytes, as the store has them: what the page sends is ignored
    #[serde(default)]
    pub size: i64,
    #[serde(default)]
    pub description: String,
}

/// Most files a skill carries.
pub const SKILL_FILES: usize = 10;
/// Most a skill's file may weigh, and all of them together.
pub const SKILL_FILE_BYTES: i64 = 16 << 20;
pub const SKILL_BYTES: i64 = 32 << 20;
/// Longest description of a skill's file, in characters.
pub const SKILL_FILE_DESCRIPTION: usize = 4000;

/// Whether a skill's file may have this name: one path segment, as it is saved and as the
/// sandbox writes it, at most 100 characters.
pub fn valid_file_name(name: &str) -> bool {
    !name.is_empty()
        && name.chars().count() <= 100
        && name.trim() == name
        && !name.starts_with('.')
        && !name
            .chars()
            .any(|c| c == '/' || c == '\\' || c.is_control())
}

/// The message being written in a conversation, or in the new chat (`NEW_CHAT`), not sent yet.
#[derive(Deserialize, Serialize, Default, PartialEq, Debug)]
#[serde(default)]
pub struct Draft {
    pub text: String,
    /// the skill chosen for the message
    pub skill: Option<String>,
    pub images: Vec<DraftImage>,
    pub docs: Vec<DraftDoc>,
    /// when it was saved, in milliseconds; set by the store
    pub updated: i64,
}

#[derive(Deserialize, Serialize, PartialEq, Debug)]
pub struct DraftImage {
    pub name: String,
    pub hash: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub original: Option<Original>,
}

/// The file the user attached, its bytes unchanged, kept beside what the model is sent (the
/// scaled picture, the document's text) when Settings' "Advanced tool calling" is on.
#[derive(Deserialize, Serialize, Clone, PartialEq, Debug)]
pub struct Original {
    pub hash: String,
    pub mime: String,
    pub size: u64,
}

/// A document read and ready to send: its text, and its scanned pages as pictures.
#[derive(Deserialize, Serialize, Default, PartialEq, Debug)]
#[serde(default)]
pub struct DraftDoc {
    pub name: String,
    pub text: String,
    pub pages: u32,
    pub images: Vec<String>,
    pub note: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub original: Option<Original>,
}

impl Draft {
    fn is_empty(&self) -> bool {
        self.text.trim().is_empty() && self.images.is_empty() && self.docs.is_empty()
    }

    /// Every attachment it names: pictures, documents' scanned pages, and originals.
    fn attachments(&self) -> impl Iterator<Item = &str> {
        let images = self.images.iter().flat_map(|image| {
            std::iter::once(image.hash.as_str())
                .chain(image.original.as_ref().map(|o| o.hash.as_str()))
        });
        let docs = self.docs.iter().flat_map(|doc| {
            doc.images
                .iter()
                .map(String::as_str)
                .chain(doc.original.as_ref().map(|o| o.hash.as_str()))
        });
        images.chain(docs)
    }
}

/// What Settings changed of the web search providers (web.rs): those turned off, DuckDuckGo or
/// SearXNG's engines as `searxng/<name>`, and SearXNG's engines turned on that it has off itself.
#[derive(Deserialize, Serialize, Default, Clone, PartialEq, Debug)]
#[serde(default)]
pub struct SearchChoices {
    pub off: Vec<String>,
    pub on: Vec<String>,
}

#[derive(Deserialize, Serialize)]
pub struct Prompt {
    #[serde(default)]
    pub id: String,
    pub name: String,
    pub text: String,
    pub updated: i64,
}

fn conversation(row: &Row<'_>) -> rusqlite::Result<Conversation> {
    Ok(Conversation {
        id: row.get(0)?,
        title: row.get(1)?,
        created: row.get(2)?,
        updated: row.get(3)?,
        prompt_id: row.get(4)?,
        leaf: row.get(5)?,
        draft: row.get(6)?,
        unread: row.get(7)?,
    })
}

pub fn valid_hash(hash: &str) -> bool {
    hash.len() == 64
        && hash
            .bytes()
            .all(|c| c.is_ascii_digit() || (b'a'..=b'f').contains(&c))
}

/// A message id the page made: a UUID, or `m<position>` from before conversations were trees.
fn valid_message_id(id: &str) -> bool {
    (1..=64).contains(&id.len())
        && id
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || c == b'-' || c == b'_')
}

/// The attachments a message names: its pictures (`images`, hashes) and the originals of what was
/// attached (`files`, each `{name, hash, mime, size}`).
fn attachments_of(body: &Map<String, Value>) -> Result<Vec<&str>> {
    let images = match body.get("images") {
        None => &[][..],
        Some(Value::Array(images)) => images,
        _ => return Err(Error::Invalid("Expected an array of attachment hashes.")),
    };
    let files = match body.get("files") {
        None => &[][..],
        Some(Value::Array(files)) => files,
        _ => return Err(Error::Invalid("Expected an array of files.")),
    };
    let file_hashes = files.iter().map(|file| file.get("hash"));
    images
        .iter()
        .map(Some)
        .chain(file_hashes)
        .map(|hash| {
            hash.and_then(Value::as_str)
                .filter(|hash| valid_hash(hash))
                .ok_or(Error::Invalid("Invalid attachment hash."))
        })
        .collect()
}

/// The files of the skills a reply loaded (`skills`, each with `files` of `{hash}`), as they were
/// then: kept with the reply, so a later turn reads what the model was told of. Hashes that
/// aren't valid are left out, as a skill's file can be gone from an imported chat.
fn skill_files_of(body: &Map<String, Value>) -> Vec<&str> {
    body.get("skills")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|skill| skill.get("files")?.as_array())
        .flatten()
        .filter_map(|file| file.get("hash")?.as_str())
        .filter(|hash| valid_hash(hash))
        .collect()
}

pub fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as i64
}

/// The branch from the first message to `leaf`, taken out of `messages`. Without a leaf that is
/// one of them: the branch to the newest message.
pub fn branch(messages: &mut Vec<Message>, leaf: Option<&str>) -> Vec<Message> {
    let newest = messages
        .iter()
        .max_by_key(|m| m.created)
        .map(|m| m.id.clone());
    let mut next = leaf
        .filter(|leaf| messages.iter().any(|m| m.id == *leaf))
        .map(str::to_owned)
        .or(newest);
    let mut path = Vec::new();
    while let Some(id) = next {
        let Some(at) = messages.iter().position(|m| m.id == id) else {
            break;
        };
        let message = messages.swap_remove(at);
        next = message.parent.clone();
        path.push(message);
    }
    path.reverse();
    path
}

/// Which part of the shown branch a fork copies.
#[derive(Deserialize, PartialEq, Eq, Clone, Copy)]
#[serde(rename_all = "lowercase")]
pub enum ForkMode {
    /// from the first message to the chosen one
    To,
    /// from the chosen message to the branch's last
    From,
}

#[derive(Deserialize)]
pub struct Fork {
    /// the new conversation's id, which the page makes
    pub into: String,
    pub title: String,
    /// the message the fork is made at
    pub message: String,
    /// the shown branch's last message, as the page has it
    #[serde(default)]
    pub leaf: Option<String>,
    pub mode: ForkMode,
    /// for "from": what the messages before it said, to start the new conversation with
    #[serde(default)]
    pub summary: Option<String>,
}

impl Store {
    pub fn open(dir: &Path) -> Result<Self> {
        let attachments = dir.join("attachments");
        let mut builder = fs::DirBuilder::new();
        builder.recursive(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::DirBuilderExt;
            builder.mode(0o700);
        }
        builder.create(&attachments)?;
        let previews = dir.join("previews");
        builder.create(&previews)?;
        let store = Self {
            database: dir.join("nektar.db"),
            attachments,
            previews,
        };
        let mut db = store.connect()?;
        store.back_up_before_migrating(&db)?;
        let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let version: i64 = tx.pragma_query_value(None, "user_version", |row| row.get(0))?;
        match version {
            0..SCHEMA_VERSION => {
                for migration in &MIGRATIONS[version as usize..] {
                    tx.execute_batch(migration)?;
                }
                tx.pragma_update(None, "user_version", SCHEMA_VERSION)?;
            }
            SCHEMA_VERSION => {}
            _ => return Err(io::Error::other(format!(
                "database schema version {version} is newer than supported version {SCHEMA_VERSION}"
            ))
            .into()),
        }
        tx.commit()?;
        // Do this outside the migration transaction. A second opener can encounter a reader
        // of the old journal mode, so let SQLite wait for it.
        db.pragma_update(None, "journal_mode", "WAL")?;
        // a reply being written when the server stopped won't be finished
        db.execute(
            "UPDATE messages SET body = json_set(body, '$.finish', 'incomplete')
             WHERE role = 'assistant' AND json_extract(body, '$.finish') = 'running'",
            [],
        )?;
        // nor a picture ComfyUI was making for one in the background
        if let Err(error) = Self::fail_background_pictures(&db) {
            eprintln!("nektar: could not mark pictures made at the last stop failed: {error}");
        }
        if let Err(error) = Self::drop_old_drafts(&db) {
            eprintln!("nektar: could not drop old drafts: {error}");
        }
        if let Err(error) = store.queue_abandoned_files(&mut db) {
            eprintln!("nektar: could not look for abandoned attachments: {error}");
        }
        store.remove_files(&mut db);
        Ok(store)
    }

    /// The pictures being made in the background when the server stopped, marked failed: no one
    /// follows them any more.
    fn fail_background_pictures(db: &Connection) -> Result<()> {
        let mut stmt = db.prepare(
            "SELECT conversation_id, id, body FROM messages
             WHERE role = 'assistant' AND body LIKE '%\"background\":true%'",
        )?;
        let rows: Vec<(String, String, String)> = stmt
            .query_map([], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)))?
            .collect::<rusqlite::Result<_>>()?;
        for (conversation, id, body) in rows {
            let mut body: Map<String, Value> = serde_json::from_str(&body)?;
            let Some(steps) = body.get_mut("steps").and_then(Value::as_array_mut) else {
                continue;
            };
            let mut changed = false;
            for step in steps.iter_mut().filter(|s| s["background"] == true) {
                if matches!(step["state"].as_str(), Some("run" | "queued" | "running")) {
                    step["state"] = "err".into();
                    step["err"] = "The server restarted while ComfyUI made this picture.".into();
                    if let Some(step) = step.as_object_mut() {
                        for field in ["ahead", "node", "progress"] {
                            step.remove(field);
                        }
                    }
                    changed = true;
                }
            }
            if changed {
                db.execute(
                    "UPDATE messages SET body = ?1 WHERE conversation_id = ?2 AND id = ?3",
                    params![serde_json::to_string(&body)?, conversation, id],
                )?;
            }
        }
        Ok(())
    }

    /// Before a store that has data is migrated, a copy of it as it was, beside it: `nektar.db.v2`
    /// before version 2 becomes 3. Made once; a later start leaves it. A copy another server
    /// made meanwhile will do. Without a copy, the store isn't migrated.
    fn back_up_before_migrating(&self, db: &Connection) -> Result<()> {
        let version: i64 = db.pragma_query_value(None, "user_version", |row| row.get(0))?;
        if version == 0 || version >= SCHEMA_VERSION {
            return Ok(());
        }
        let backup = self.database.with_extension(format!("db.v{version}"));
        if backup.exists() {
            return Ok(());
        }
        let path = backup
            .to_str()
            .ok_or_else(|| io::Error::other("the data folder's path isn't UTF-8"))?;
        match db.execute("VACUUM INTO ?1", [path]) {
            Err(_) if backup.exists() => Ok(()),
            result => Ok(result.map(drop)?),
        }
    }

    fn connect(&self) -> Result<Connection> {
        let db = Connection::open(&self.database)?;
        db.busy_timeout(Duration::from_secs(5))?;
        db.pragma_update(None, "foreign_keys", true)?;
        Ok(db)
    }

    pub async fn run<T: Send + 'static>(
        &self,
        work: impl FnOnce(&Self) -> Result<T> + Send + 'static,
    ) -> Result<T> {
        let store = self.clone();
        tokio::task::spawn_blocking(move || work(&store)).await?
    }

    pub fn conversations(&self, query: Option<&str>) -> Result<Vec<Conversation>> {
        let db = self.connect()?;
        let mut stmt = db.prepare(
            "SELECT id, title, created, updated, prompt_id, leaf_id,
                 EXISTS(SELECT 1 FROM drafts AS d WHERE d.conversation_id = c.id), unread
             FROM conversations AS c
             WHERE ?1 IS NULL OR c.title LIKE ?1 ESCAPE '!'
                OR EXISTS (SELECT 1 FROM messages AS m WHERE m.conversation_id = c.id
                           AND m.content LIKE ?1 ESCAPE '!')
             ORDER BY updated DESC, id",
        )?;
        let pattern = query.filter(|q| !q.is_empty()).map(|q| {
            format!(
                "%{}%",
                q.replace('!', "!!").replace('%', "!%").replace('_', "!_")
            )
        });
        Ok(stmt
            .query_map([pattern], conversation)?
            .collect::<rusqlite::Result<_>>()?)
    }

    pub fn conversation(&self, id: &str) -> Result<(Conversation, Vec<Message>)> {
        let mut db = self.connect()?;
        let tx = db.transaction()?;
        let conversation = tx
            .query_row(
                "SELECT id, title, created, updated, prompt_id, leaf_id,
                 EXISTS(SELECT 1 FROM drafts AS d WHERE d.conversation_id = conversations.id),
                 unread
                 FROM conversations WHERE id = ?1",
                [id],
                conversation,
            )
            .optional()?
            .ok_or(Error::Missing("Conversation not found."))?;
        let messages = Self::messages(&tx, id)?;
        Ok((conversation, messages))
    }

    /// A conversation's messages, every branch's, oldest first.
    fn messages(db: &Connection, id: &str) -> Result<Vec<Message>> {
        let mut stmt = db.prepare(
            "SELECT id, parent_id, created, role, content, body FROM messages
             WHERE conversation_id = ?1 ORDER BY created, id",
        )?;
        stmt.query_map([id], |row| {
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
            let (id, parent, created, role, content, body) = row?;
            Ok(Message {
                id,
                parent,
                created,
                role,
                content,
                body: serde_json::from_str(&body)?,
            })
        })
        .collect()
    }

    /// Saves a conversation's title, prompt and times, and with `set_leaf` its shown branch: a
    /// rename leaves the branch as it is.
    pub fn save_conversation(&self, entry: Conversation, set_leaf: bool) -> Result<()> {
        self.connect()?.execute(
            "INSERT INTO conversations (id, title, created, updated, prompt_id, leaf_id)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6)
             ON CONFLICT(id) DO UPDATE SET title = excluded.title,
                 updated = MAX(conversations.updated, excluded.updated), prompt_id = excluded.prompt_id,
                 leaf_id = CASE WHEN ?7 THEN excluded.leaf_id ELSE conversations.leaf_id END",
            params![
                entry.id,
                entry.title,
                entry.created,
                entry.updated,
                entry.prompt_id,
                entry.leaf,
                set_leaf
            ],
        )?;
        Ok(())
    }

    /// Starts a turn: the conversation made if it's new, else given `entry`'s prompt; the
    /// question saved, and the reply after it, empty, as the shown branch's end. Answers the
    /// branch to the question, which the request is made of.
    pub fn start_turn(
        &self,
        entry: Conversation,
        question: Message,
        reply: Message,
    ) -> Result<Vec<Message>> {
        {
            let db = self.connect()?;
            for id in [&question.id, &reply.id] {
                if Self::has_message(&db, &entry.id, id)? {
                    return Err(Error::Invalid("That message is already saved."));
                }
            }
            db.execute(
                "INSERT INTO conversations (id, title, created, updated, prompt_id)
                 VALUES (?1, ?2, ?3, ?4, ?5)
                 ON CONFLICT(id) DO UPDATE SET prompt_id = excluded.prompt_id",
                params![
                    entry.id,
                    entry.title,
                    entry.created,
                    entry.updated,
                    entry.prompt_id
                ],
            )?;
        }
        let question_id = question.id.clone();
        let reply_id = reply.id.clone();
        self.save_message(&entry.id, question)?;
        self.save_message(&entry.id, reply)?;
        self.connect()?.execute(
            "UPDATE conversations SET leaf_id = ?1 WHERE id = ?2",
            params![reply_id, entry.id],
        )?;
        let (_, mut messages) = self.conversation(&entry.id)?;
        Ok(branch(&mut messages, Some(&question_id)))
    }

    /// Keeps the conversation's prompt as the page has it when a turn starts in it.
    fn set_prompt(&self, entry: &Conversation) -> Result<()> {
        let count = self.connect()?.execute(
            "UPDATE conversations SET prompt_id = ?1 WHERE id = ?2",
            params![entry.prompt_id, entry.id],
        )?;
        if count == 0 {
            return Err(Error::Missing("Conversation not found."));
        }
        Ok(())
    }

    /// Makes `leaf` the end of the conversation's shown branch; answers the branch to `to`.
    fn lead_to(&self, id: &str, leaf: &str, to: &str) -> Result<Vec<Message>> {
        self.connect()?.execute(
            "UPDATE conversations SET leaf_id = ?1 WHERE id = ?2",
            params![leaf, id],
        )?;
        let (_, mut messages) = self.conversation(id)?;
        Ok(branch(&mut messages, Some(to)))
    }

    /// A reply to be written again, beside the question's others: saved, empty, as the shown
    /// branch's end. Answers the branch to the question.
    pub fn start_again(&self, entry: &Conversation, reply: Message) -> Result<Vec<Message>> {
        self.set_prompt(entry)?;
        let (_, messages) = self.conversation(&entry.id)?;
        if messages.iter().any(|m| m.id == reply.id) {
            return Err(Error::Invalid("That message is already saved."));
        }
        let Some(question) = reply.parent.clone() else {
            return Err(Error::Invalid("A reply answers a question."));
        };
        if !messages
            .iter()
            .any(|m| m.id == question && m.role == "user")
        {
            return Err(Error::Invalid("A reply answers a question."));
        }
        let reply_id = reply.id.clone();
        self.save_message(&entry.id, reply)?;
        self.lead_to(&entry.id, &reply_id, &question)
    }

    /// The reply ending the shown branch, cut off, to go on: its text without the space at its
    /// end, no longer finished, saved so. Answers the branch to it, and it.
    pub fn start_continue(
        &self,
        entry: &Conversation,
        reply: &str,
    ) -> Result<(Vec<Message>, Message)> {
        self.set_prompt(entry)?;
        let (conversation, messages) = self.conversation(&entry.id)?;
        if conversation.leaf.as_deref() != Some(reply) {
            return Err(Error::Invalid("Only the last reply can go on."));
        }
        let Some(mut message) = messages
            .into_iter()
            .find(|m| m.id == reply && m.role == "assistant")
        else {
            return Err(Error::Invalid("Only a reply can go on."));
        };
        message.content.truncate(message.content.trim_end().len());
        message.body.remove("error");
        message.body.insert("finish".into(), "running".into());
        self.save_reply(&entry.id, &message)?;
        let branch = self.lead_to(&entry.id, reply, reply)?;
        Ok((branch, message))
    }

    /// Saves a reply as it is written: its text and the rest, keeping whether the reader left its
    /// Reasoning block open meanwhile.
    /// The files it names (`files`: those code wrote in the sandbox) are kept with it.
    pub fn save_reply(&self, id: &str, reply: &Message) -> Result<()> {
        self.save_reply_merged(id, reply, |_| {})
    }

    /// [`Store::save_reply`], with what `merge` puts in the reply as the transaction begins: what
    /// another writer changes meanwhile, which a reply being written would undo (see
    /// `turns::jobs`).
    pub fn save_reply_merged(
        &self,
        id: &str,
        reply: &Message,
        merge: impl FnOnce(&mut Message),
    ) -> Result<()> {
        let mut db = self.connect()?;
        let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let mut reply = reply.clone();
        merge(&mut reply);
        Self::write_reply(&tx, id, &reply)?;
        tx.commit()?;
        Ok(())
    }

    /// Changes a saved reply with `change`, read and saved again in one transaction, so a turn
    /// saving it meanwhile isn't undone; nothing when it isn't there, or `change` answers false.
    /// Answers the reply as saved.
    pub fn update_reply(
        &self,
        id: &str,
        message: &str,
        change: impl FnOnce(&mut Message) -> bool,
    ) -> Result<Option<Message>> {
        let mut db = self.connect()?;
        let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let row = tx
            .query_row(
                "SELECT parent_id, created, role, content, body FROM messages
                 WHERE conversation_id = ?1 AND id = ?2 AND role = 'assistant'",
                params![id, message],
                |row| {
                    Ok((
                        row.get(0)?,
                        row.get(1)?,
                        row.get(2)?,
                        row.get(3)?,
                        row.get::<_, String>(4)?,
                    ))
                },
            )
            .optional()?;
        let Some((parent, created, role, content, body)) = row else {
            return Ok(None);
        };
        let mut reply = Message {
            id: message.to_owned(),
            parent,
            created,
            role,
            content,
            body: serde_json::from_str(&body)?,
        };
        if !change(&mut reply) {
            return Ok(None);
        }
        Self::write_reply(&tx, id, &reply)?;
        tx.commit()?;
        Ok(Some(reply))
    }

    /// Saves a note of something that happened in conversation `id` while no one asked
    /// (`event`, a user message the model reads), and the reply that answers it, if one does,
    /// empty. The shown branch moves to them only if it ended where the note goes, so a page
    /// showing another branch keeps it. The conversation is marked unread. Answers the branch
    /// to the note.
    pub fn add_event(
        &self,
        id: &str,
        event: Message,
        reply: Option<Message>,
    ) -> Result<Vec<Message>> {
        let (conversation, _) = self.conversation(id)?;
        let event_id = event.id.clone();
        let follows_leaf = event.parent.is_some() && conversation.leaf == event.parent;
        let last = reply.as_ref().map_or(event_id.clone(), |r| r.id.clone());
        self.save_message(id, event)?;
        if let Some(reply) = reply {
            self.save_message(id, reply)?;
        }
        self.connect()?.execute(
            "UPDATE conversations SET unread = 1,
                 leaf_id = CASE WHEN ?1 THEN ?2 ELSE leaf_id END
             WHERE id = ?3",
            params![follows_leaf, last, id],
        )?;
        let (_, mut messages) = self.conversation(id)?;
        Ok(branch(&mut messages, Some(&event_id)))
    }

    /// Marks conversation `id` read, or unread.
    pub fn set_unread(&self, id: &str, unread: bool) -> Result<()> {
        self.connect()?.execute(
            "UPDATE conversations SET unread = ?1 WHERE id = ?2",
            params![unread, id],
        )?;
        Ok(())
    }

    /// The end of the branch `from` was written on: from it down, the oldest of each message's
    /// replies, as later ones are edits and answers written again, beside it.
    pub fn branch_end_from(&self, id: &str, from: &str) -> Result<Option<String>> {
        let (_, messages) = self.conversation(id)?;
        if !messages.iter().any(|m| m.id == from) {
            return Ok(None);
        }
        let mut end = from.to_owned();
        // (oldest first, as the store reads them)
        while let Some(next) = messages
            .iter()
            .find(|m| m.parent.as_deref() == Some(end.as_str()))
        {
            end = next.id.clone();
        }
        Ok(Some(end))
    }

    /// Saves a reply's text and the rest in `tx`, keeping whether the reader left its Reasoning
    /// block open, and the files it names.
    fn write_reply(tx: &rusqlite::Transaction<'_>, id: &str, reply: &Message) -> Result<()> {
        let mut body = reply.body.clone();
        body.remove("thinkOpen");
        let mut files = attachments_of(&body)?;
        files.extend(skill_files_of(&body));
        files.sort_unstable();
        files.dedup();
        let count = tx.execute(
            "UPDATE messages SET content = ?1,
                 body = CASE WHEN json_type(body, '$.thinkOpen') IS NULL THEN ?2
                        ELSE json_set(?2, '$.thinkOpen', body -> '$.thinkOpen') END
             WHERE conversation_id = ?3 AND id = ?4",
            params![reply.content, serde_json::to_string(&body)?, id, reply.id],
        )?;
        if count == 0 {
            return Err(Error::Missing("Message not found."));
        }
        let mut old_files = Self::message_attachments(tx, id, Some(&reply.id))?;
        old_files.sort_unstable();
        if old_files != files {
            tx.execute(
                "DELETE FROM message_attachments WHERE conversation_id = ?1 AND message_id = ?2",
                params![id, reply.id],
            )?;
            for hash in &files {
                if Self::has_attachment(tx, hash)? {
                    tx.execute(
                        "INSERT OR IGNORE INTO message_attachments (conversation_id, message_id, hash)
                         VALUES (?1, ?2, ?3)",
                        params![id, reply.id, hash],
                    )?;
                }
            }
            Self::queue_unused_files(tx, &old_files)?;
        }
        Self::touch(tx, id, now_ms())?;
        Ok(())
    }

    /// Keeps a summary, of the messages before it, on message `message`.
    pub fn save_summary(&self, id: &str, message: &str, summary: &str) -> Result<()> {
        let db = self.connect()?;
        let count = db.execute(
            "UPDATE messages SET body = json_set(body, '$.summary', ?1)
             WHERE conversation_id = ?2 AND id = ?3",
            params![summary, id, message],
        )?;
        if count == 0 {
            return Err(Error::Missing("Message not found."));
        }
        Self::touch(&db, id, now_ms())?;
        Ok(())
    }

    /// Names a conversation `title`, unless it is no longer called `given`: a name the user gave
    /// meanwhile stays. Answers whether it was renamed.
    pub fn rename_unless_renamed(&self, id: &str, given: &str, title: &str) -> Result<bool> {
        let count = self.connect()?.execute(
            "UPDATE conversations SET title = ?1 WHERE id = ?2 AND title = ?3",
            params![title, id, given],
        )?;
        Ok(count > 0)
    }

    /// The number of messages in a conversation, on every branch.
    pub fn message_count(&self, id: &str) -> Result<i64> {
        Ok(self.connect()?.query_row(
            "SELECT COUNT(*) FROM messages WHERE conversation_id = ?1",
            params![id],
            |row| row.get(0),
        )?)
    }

    /// Saves a message, new or edited, under its parent. Nothing else in the tree changes. A
    /// message keeps the parent it was first saved with.
    pub fn save_message(&self, id: &str, message: Message) -> Result<()> {
        if !matches!(message.role.as_str(), "user" | "assistant") {
            return Err(Error::Invalid("Invalid message role."));
        }
        if !valid_message_id(&message.id) {
            return Err(Error::Invalid("Invalid message id."));
        }
        let images = attachments_of(&message.body)?;
        let mut db = self.connect()?;
        let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let now = now_ms();
        Self::touch(&tx, id, now)?;
        if let Some(parent) = &message.parent
            && (parent == &message.id || !Self::has_message(&tx, id, parent)?)
        {
            return Err(Error::Missing("The message's parent was not found."));
        }
        for hash in &images {
            if !Self::has_attachment(&tx, hash)? {
                return Err(Error::Missing("Attachment not found."));
            }
        }
        let parent: Option<Option<String>> = tx
            .query_row(
                "SELECT parent_id FROM messages WHERE conversation_id = ?1 AND id = ?2",
                params![id, message.id],
                |row| row.get(0),
            )
            .optional()?;
        if parent.is_some_and(|parent| parent != message.parent) {
            return Err(Error::Invalid(
                "A message keeps the parent it was saved with.",
            ));
        }

        let old_images = Self::message_attachments(&tx, id, Some(&message.id))?;
        let created = if message.created > 0 {
            message.created
        } else {
            now
        };
        tx.execute(
            "INSERT INTO messages (conversation_id, id, parent_id, created, role, content, body)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)
             ON CONFLICT(conversation_id, id) DO UPDATE SET
                 role = excluded.role, content = excluded.content, body = excluded.body",
            params![
                id,
                message.id,
                message.parent,
                created,
                message.role,
                message.content,
                serde_json::to_string(&message.body)?
            ],
        )?;
        tx.execute(
            "DELETE FROM message_attachments WHERE conversation_id = ?1 AND message_id = ?2",
            params![id, message.id],
        )?;
        for hash in images {
            tx.execute(
                "INSERT OR IGNORE INTO message_attachments (conversation_id, message_id, hash)
                 VALUES (?1, ?2, ?3)",
                params![id, message.id, hash],
            )?;
        }
        for hash in skill_files_of(&message.body) {
            if Self::has_attachment(&tx, hash)? {
                tx.execute(
                    "INSERT OR IGNORE INTO message_attachments (conversation_id, message_id, hash)
                     VALUES (?1, ?2, ?3)",
                    params![id, message.id, hash],
                )?;
            }
        }
        Self::queue_unused_files(&tx, &old_images)?;
        tx.commit()?;
        if !old_images.is_empty() {
            self.remove_files(&mut db);
        }
        Ok(())
    }

    /// Saves the reader's preference without rewriting the turn.
    pub fn save_reasoning_open(&self, id: &str, message: &str, open: bool) -> Result<()> {
        let count = self.connect()?.execute(
            "UPDATE messages SET body = json_set(body, '$.thinkOpen', json(?1))
             WHERE conversation_id = ?2 AND id = ?3 AND role = 'assistant'",
            params![if open { "true" } else { "false" }, id, message],
        )?;
        if count == 0 {
            return Err(Error::Missing("Message not found."));
        }
        Ok(())
    }

    /// Deletes one message. The messages that followed it follow its parent instead, and a
    /// summary on it, of the messages before it, goes to each of them that has none. When it was
    /// the shown branch's last message, the branch shown ends at its parent.
    pub fn delete_message(&self, id: &str, message: &str) -> Result<()> {
        let mut db = self.connect()?;
        let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let (parent, body): (Option<String>, String) = tx
            .query_row(
                "SELECT parent_id, body FROM messages WHERE conversation_id = ?1 AND id = ?2",
                params![id, message],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .optional()?
            .ok_or(Error::Missing("Message not found."))?;
        let body: Map<String, Value> = serde_json::from_str(&body)?;
        if let Some(summary) = body.get("summary").filter(|summary| summary.is_string()) {
            tx.execute(
                "UPDATE messages SET body = json_set(body, '$.summary', ?1)
                 WHERE conversation_id = ?2 AND parent_id = ?3
                     AND json_extract(body, '$.summary') IS NULL",
                params![summary.as_str(), id, message],
            )?;
        }
        tx.execute(
            "UPDATE messages SET parent_id = ?1 WHERE conversation_id = ?2 AND parent_id = ?3",
            params![parent, id, message],
        )?;
        tx.execute(
            "UPDATE conversations SET leaf_id = ?1 WHERE id = ?2 AND leaf_id = ?3",
            params![parent, id, message],
        )?;
        let old_images = Self::message_attachments(&tx, id, Some(message))?;
        tx.execute(
            "DELETE FROM messages WHERE conversation_id = ?1 AND id = ?2",
            params![id, message],
        )?;
        Self::touch(&tx, id, now_ms())?;
        Self::queue_unused_files(&tx, &old_images)?;
        tx.commit()?;
        if !old_images.is_empty() {
            self.remove_files(&mut db);
        }
        Ok(())
    }

    /// Copies part of a conversation's shown branch into a new conversation, `fork.into`, and
    /// answers it. "to": from the first message to `fork.message`; "from": from `fork.message`
    /// to the branch's last, with `fork.summary` of what came before it, or none. Pictures are
    /// shared, not copied.
    pub fn fork(&self, id: &str, fork: Fork) -> Result<(Conversation, Vec<Message>)> {
        if fork.into.is_empty() || fork.into == id {
            return Err(Error::Invalid("A fork needs a new conversation id."));
        }
        let mut db = self.connect()?;
        let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let source = tx
            .query_row(
                "SELECT id, title, created, updated, prompt_id, leaf_id,
                 EXISTS(SELECT 1 FROM drafts AS d WHERE d.conversation_id = conversations.id),
                 unread
                 FROM conversations WHERE id = ?1",
                [id],
                conversation,
            )
            .optional()?
            .ok_or(Error::Missing("Conversation not found."))?;
        if Self::has_conversation(&tx, &fork.into)? {
            return Err(Error::Invalid("That conversation already exists."));
        }
        let mut messages = Self::messages(&tx, id)?;
        let leaf = fork.leaf.or(source.leaf);
        let path = branch(&mut messages, leaf.as_deref());
        let at = path
            .iter()
            .position(|m| m.id == fork.message)
            .ok_or(Error::Missing("The message isn't on the shown branch."))?;
        let mut kept = match fork.mode {
            ForkMode::To => path.into_iter().take(at + 1).collect::<Vec<_>>(),
            ForkMode::From => path.into_iter().skip(at).collect(),
        };
        if fork.mode == ForkMode::From {
            let first = &mut kept[0];
            first.parent = None;
            match fork.summary.filter(|summary| !summary.trim().is_empty()) {
                Some(summary) => first.body.insert("summary".into(), summary.into()),
                None => first.body.remove("summary"),
            };
        }

        let now = now_ms();
        let copy = Conversation {
            id: fork.into,
            title: fork.title,
            created: now,
            updated: now,
            prompt_id: source.prompt_id,
            leaf: kept.last().map(|m| m.id.clone()),
            draft: false,
            unread: false,
        };
        tx.execute(
            "INSERT INTO conversations (id, title, created, updated, prompt_id, leaf_id)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            params![
                copy.id,
                copy.title,
                copy.created,
                copy.updated,
                copy.prompt_id,
                copy.leaf
            ],
        )?;
        for message in &kept {
            tx.execute(
                "INSERT INTO messages (conversation_id, id, parent_id, created, role, content, body)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
                params![
                    copy.id,
                    message.id,
                    message.parent,
                    message.created,
                    message.role,
                    message.content,
                    serde_json::to_string(&message.body)?
                ],
            )?;
            tx.execute(
                "INSERT INTO message_attachments (conversation_id, message_id, hash)
                 SELECT ?1, message_id, hash FROM message_attachments
                 WHERE conversation_id = ?2 AND message_id = ?3",
                params![copy.id, id, message.id],
            )?;
        }
        tx.commit()?;
        Ok((copy, kept))
    }

    pub fn delete_conversation(&self, id: &str) -> Result<()> {
        let mut db = self.connect()?;
        let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let old_images = Self::message_attachments(&tx, id, None)?;
        tx.execute("DELETE FROM conversations WHERE id = ?1", [id])?;
        // its draft's pictures are left for the sweep, as an unsent upload is
        tx.execute("DELETE FROM drafts WHERE conversation_id = ?1", [id])?;
        Self::queue_unused_files(&tx, &old_images)?;
        tx.commit()?;
        self.remove_files(&mut db);
        Ok(())
    }

    /// Marks a conversation changed, or answers that there is none.
    fn touch(db: &Connection, id: &str, now: i64) -> Result<()> {
        if db.execute(
            "UPDATE conversations SET updated = MAX(updated, ?1) WHERE id = ?2",
            params![now, id],
        )? == 0
        {
            return Err(Error::Missing("Conversation not found."));
        }
        Ok(())
    }

    fn has_conversation(db: &Connection, id: &str) -> Result<bool> {
        Ok(db.query_row(
            "SELECT EXISTS(SELECT 1 FROM conversations WHERE id = ?1)",
            [id],
            |row| row.get(0),
        )?)
    }

    fn has_message(db: &Connection, id: &str, message: &str) -> Result<bool> {
        Ok(db.query_row(
            "SELECT EXISTS(SELECT 1 FROM messages WHERE conversation_id = ?1 AND id = ?2)",
            params![id, message],
            |row| row.get(0),
        )?)
    }

    /// The pictures a conversation's messages name: one message's, or all of them.
    fn message_attachments(
        db: &Connection,
        id: &str,
        message: Option<&str>,
    ) -> Result<Vec<String>> {
        let mut stmt = db.prepare(
            "SELECT DISTINCT hash FROM message_attachments
             WHERE conversation_id = ?1 AND (?2 IS NULL OR message_id = ?2)",
        )?;
        Ok(stmt
            .query_map(params![id, message], |row| row.get(0))?
            .collect::<rusqlite::Result<_>>()?)
    }

    fn queue_unused_files(db: &Connection, candidates: &[String]) -> Result<()> {
        let mut delete = db.prepare(
            "DELETE FROM attachments WHERE hash = ?1
             AND NOT EXISTS (SELECT 1 FROM message_attachments WHERE hash = ?1)
             AND NOT EXISTS (SELECT 1 FROM draft_attachments WHERE hash = ?1)
             AND NOT EXISTS (SELECT 1 FROM skill_files WHERE hash = ?1)",
        )?;
        let mut enqueue =
            db.prepare("INSERT OR IGNORE INTO attachment_deletions (hash) VALUES (?1)")?;
        for hash in candidates {
            if delete.execute([hash])? != 0 {
                enqueue.execute([hash])?;
            }
        }
        Ok(())
    }

    /// Queues the pictures no message names that were uploaded more than a day ago.
    fn queue_abandoned_files(&self, db: &mut Connection) -> Result<()> {
        let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let unused: Vec<String> = tx
            .prepare(
                "SELECT hash FROM attachments AS a
                 WHERE NOT EXISTS (SELECT 1 FROM message_attachments AS m WHERE m.hash = a.hash)
                   AND NOT EXISTS (SELECT 1 FROM draft_attachments AS d WHERE d.hash = a.hash)
                   AND NOT EXISTS (SELECT 1 FROM skill_files AS s WHERE s.hash = a.hash)",
            )?
            .query_map([], |row| row.get(0))?
            .collect::<rusqlite::Result<_>>()?;
        let abandoned: Vec<String> = unused
            .into_iter()
            .filter(|hash| {
                let age = fs::metadata(self.attachments.join(hash))
                    .and_then(|file| file.modified())
                    .ok()
                    .and_then(|modified| modified.elapsed().ok());
                // a file that's gone is abandoned too
                age.is_none_or(|age| age > ABANDONED_AFTER)
            })
            .collect();
        Self::queue_unused_files(&tx, &abandoned)?;
        tx.commit()?;
        Ok(())
    }

    fn remove_files(&self, db: &mut Connection) {
        let mut remove = || -> Result<()> {
            // A second server may have uploaded the picture since the conversation was deleted.
            // Recheck under the same SQLite write lock as an upload.
            let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
            let unused = {
                let mut stmt = tx.prepare("SELECT hash FROM attachment_deletions")?;
                stmt.query_map([], |row| row.get::<_, String>(0))?
                    .collect::<rusqlite::Result<Vec<_>>>()?
            };
            for hash in unused {
                if valid_hash(&hash)
                    && !Self::has_attachment(&tx, &hash)?
                    && let Err(error) = fs::remove_file(self.attachments.join(&hash))
                    && error.kind() != io::ErrorKind::NotFound
                {
                    eprintln!("nektar: could not remove attachment {hash}: {error}");
                    continue;
                }
                // its preview, if it had one: made again if the picture comes back
                if valid_hash(&hash) && !Self::has_attachment(&tx, &hash)? {
                    let _ = fs::remove_file(self.previews.join(&hash));
                }
                tx.execute("DELETE FROM attachment_deletions WHERE hash = ?1", [&hash])?;
            }
            tx.commit()?;
            Ok(())
        };
        if let Err(error) = remove() {
            eprintln!("nektar: could not clean up attachment files: {error}");
        }
    }

    fn has_attachment(db: &Connection, hash: &str) -> Result<bool> {
        Ok(db.query_row(
            "SELECT EXISTS(SELECT 1 FROM attachments WHERE hash = ?1)",
            [hash],
            |row| row.get(0),
        )?)
    }

    pub fn upload(&self, mime: &str, bytes: &[u8]) -> Result<String> {
        let hash = hex::encode(Sha256::digest(bytes));
        let path = self.attachments.join(&hash);
        let mut db = self.connect()?;
        let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
        if path.is_file() {
            // uploaded again: it's wanted, so not abandoned
            fs::File::options()
                .write(true)
                .open(&path)?
                .set_modified(SystemTime::now())?;
        } else {
            let mut file = tempfile::NamedTempFile::new_in(&self.attachments)?;
            file.write_all(bytes)?;
            file.as_file().sync_all()?;
            file.persist(path).map_err(|error| error.error)?;
            #[cfg(unix)]
            fs::File::open(&self.attachments)?.sync_all()?;
        }
        tx.execute(
            "INSERT OR IGNORE INTO attachments (hash, mime, bytes) VALUES (?1, ?2, ?3)",
            params![hash, mime, bytes.len() as i64],
        )?;
        tx.commit()?;
        Ok(hash)
    }

    /// Where an attachment's bytes are kept, for one with a valid hash.
    pub fn attachment_path(&self, hash: &str) -> Option<PathBuf> {
        valid_hash(hash).then(|| self.attachments.join(hash))
    }

    pub fn attachment(&self, hash: &str) -> Result<(String, Vec<u8>)> {
        if !valid_hash(hash) {
            return Err(Error::Missing("Attachment not found."));
        }
        let db = self.connect()?;
        let mime = db
            .query_row(
                "SELECT mime FROM attachments WHERE hash = ?1",
                [hash],
                |row| row.get(0),
            )
            .optional()?
            .ok_or(Error::Missing("Attachment not found."))?;
        let bytes = fs::read(self.attachments.join(hash)).map_err(|error| {
            if error.kind() == io::ErrorKind::NotFound {
                Error::Missing("Attachment not found.")
            } else {
                error.into()
            }
        })?;
        Ok((mime, bytes))
    }

    /// A picture to show at a few hundred pixels: its preview, made once and kept, or the
    /// picture itself when it is small or of a type Nektar doesn't resize ([`preview::make`]).
    pub fn preview(&self, hash: &str) -> Result<(String, Vec<u8>)> {
        if valid_hash(hash)
            && let Ok(bytes) = fs::read(self.previews.join(hash))
        {
            return Ok((preview::mime_of(&bytes).to_owned(), bytes));
        }
        let (mime, bytes) = self.attachment(hash)?;
        match preview::make(&mime, &bytes) {
            Ok(Some((mime, smaller))) => {
                // written whole, then put in place: a second request never reads half a file
                let path = self.previews.join(hash);
                let partial = path.with_extension(format!("{}.part", std::process::id()));
                if let Err(error) =
                    fs::write(&partial, &smaller).and_then(|()| fs::rename(&partial, &path))
                {
                    eprintln!("nektar: could not keep the preview of {hash}: {error}");
                    let _ = fs::remove_file(&partial);
                }
                Ok((mime.to_owned(), smaller))
            }
            Ok(None) => Ok((mime, bytes)),
            // a picture Nektar can't read is shown as it is, for the browser to try
            Err(error) => {
                eprintln!("nektar: no preview of {hash}: {error}");
                Ok((mime, bytes))
            }
        }
    }

    pub fn prompts(&self) -> Result<Vec<Prompt>> {
        let db = self.connect()?;
        let mut stmt =
            db.prepare("SELECT id, name, text, updated FROM prompts ORDER BY updated DESC, id")?;
        Ok(stmt
            .query_map([], |row| {
                Ok(Prompt {
                    id: row.get(0)?,
                    name: row.get(1)?,
                    text: row.get(2)?,
                    updated: row.get(3)?,
                })
            })?
            .collect::<rusqlite::Result<_>>()?)
    }

    /// The draft of a conversation, or of the new chat.
    pub fn draft(&self, id: &str) -> Result<Draft> {
        let body: Option<String> = self
            .connect()?
            .query_row(
                "SELECT body FROM drafts WHERE conversation_id = ?1",
                [id],
                |row| row.get(0),
            )
            .optional()?;
        match body {
            Some(body) => Ok(serde_json::from_str(&body)?),
            None => Err(Error::Missing("No draft.")),
        }
    }

    /// Saves a draft in place of the one before; an empty one is deleted instead. A picture the
    /// draft no longer names is left for the sweep, as an unsent upload is.
    pub fn save_draft(&self, id: &str, mut draft: Draft) -> Result<()> {
        if !valid_message_id(id) {
            return Err(Error::Invalid("Invalid conversation id."));
        }
        if draft.is_empty() {
            return self.delete_draft(id);
        }
        if draft.attachments().any(|hash| !valid_hash(hash)) {
            return Err(Error::Invalid("Invalid attachment hash."));
        }
        let mut db = self.connect()?;
        let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
        for hash in draft.attachments() {
            if !Self::has_attachment(&tx, hash)? {
                return Err(Error::Missing("Attachment not found."));
            }
        }
        draft.updated = now_ms();
        tx.execute(
            "INSERT INTO drafts (conversation_id, body, updated) VALUES (?1, ?2, ?3)
             ON CONFLICT(conversation_id) DO UPDATE SET body = excluded.body, updated = excluded.updated",
            params![id, serde_json::to_string(&draft)?, draft.updated],
        )?;
        tx.execute(
            "DELETE FROM draft_attachments WHERE conversation_id = ?1",
            [id],
        )?;
        let mut name = tx.prepare(
            "INSERT OR IGNORE INTO draft_attachments (conversation_id, hash) VALUES (?1, ?2)",
        )?;
        for hash in draft.attachments() {
            name.execute(params![id, hash])?;
        }
        drop(name);
        tx.commit()?;
        Ok(())
    }

    pub fn delete_draft(&self, id: &str) -> Result<()> {
        self.connect()?
            .execute("DELETE FROM drafts WHERE conversation_id = ?1", [id])?;
        Ok(())
    }

    /// Drops the drafts not saved in DRAFTS_KEPT, and those of conversations that are gone.
    fn drop_old_drafts(db: &Connection) -> Result<()> {
        let before = now_ms() - DRAFTS_KEPT.as_millis() as i64;
        db.execute(
            "DELETE FROM drafts WHERE updated < ?1
                OR (conversation_id != ?2
                    AND NOT EXISTS (SELECT 1 FROM conversations WHERE id = conversation_id))",
            params![before, NEW_CHAT],
        )?;
        Ok(())
    }

    pub fn save_prompt(&self, prompt: Prompt) -> Result<()> {
        self.connect()?.execute(
            "INSERT INTO prompts (id, name, text, updated) VALUES (?1, ?2, ?3, ?4)
             ON CONFLICT(id) DO UPDATE SET name = excluded.name, text = excluded.text, updated = excluded.updated",
            params![prompt.id, prompt.name, prompt.text, prompt.updated],
        )?;
        Ok(())
    }

    pub fn delete_prompt(&self, id: &str) -> Result<()> {
        self.connect()?
            .execute("DELETE FROM prompts WHERE id = ?1", [id])?;
        Ok(())
    }

    pub fn skills(&self) -> Result<Vec<Skill>> {
        let db = self.connect()?;
        let mut stmt = db.prepare(
            "SELECT id, name, description, text, updated FROM skills ORDER BY updated DESC, id",
        )?;
        let mut skills: Vec<Skill> = stmt
            .query_map([], |row| {
                Ok(Skill {
                    id: row.get(0)?,
                    name: row.get(1)?,
                    description: row.get(2)?,
                    text: row.get(3)?,
                    updated: row.get(4)?,
                    files: Vec::new(),
                })
            })?
            .collect::<rusqlite::Result<_>>()?;
        let mut files = db.prepare(
            "SELECT f.skill_id, f.name, f.hash, f.mime, a.bytes, f.description
             FROM skill_files AS f JOIN attachments AS a ON a.hash = f.hash
             ORDER BY f.skill_id, f.position",
        )?;
        let rows = files.query_map([], |row| {
            Ok((
                row.get::<_, String>(0)?,
                SkillFile {
                    name: row.get(1)?,
                    hash: row.get(2)?,
                    mime: row.get(3)?,
                    size: row.get(4)?,
                    description: row.get(5)?,
                },
            ))
        })?;
        for row in rows {
            let (id, file) = row?;
            if let Some(skill) = skills.iter_mut().find(|s| s.id == id) {
                skill.files.push(file);
            }
        }
        Ok(skills)
    }

    /// Saves a skill with the files it carries now. A file it no longer carries goes, unless
    /// something else names it.
    pub fn save_skill(&self, mut skill: Skill) -> Result<()> {
        let mut db = self.connect()?;
        let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
        Self::check_skill_files(&tx, &mut skill.files)?;
        tx.execute(
            "INSERT INTO skills (id, name, description, text, updated) VALUES (?1, ?2, ?3, ?4, ?5)
             ON CONFLICT(id) DO UPDATE SET name = excluded.name, description = excluded.description,
                 text = excluded.text, updated = excluded.updated",
            params![
                skill.id,
                skill.name,
                skill.description,
                skill.text,
                skill.updated
            ],
        )?;
        let old_files = Self::skill_file_hashes(&tx, &skill.id)?;
        tx.execute("DELETE FROM skill_files WHERE skill_id = ?1", [&skill.id])?;
        let mut insert = tx.prepare(
            "INSERT INTO skill_files (skill_id, position, name, hash, mime, description)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
        )?;
        for (position, file) in skill.files.iter().enumerate() {
            insert.execute(params![
                skill.id,
                position as i64,
                file.name,
                file.hash,
                file.mime,
                file.description
            ])?;
        }
        drop(insert);
        Self::queue_unused_files(&tx, &old_files)?;
        tx.commit()?;
        self.remove_files(&mut db);
        Ok(())
    }

    /// Refuses files a skill can't carry; sets each one's size from what the store has.
    fn check_skill_files(db: &Connection, files: &mut [SkillFile]) -> Result<()> {
        if files.len() > SKILL_FILES {
            return Err(Error::Invalid("A skill carries at most 10 files."));
        }
        let mut names: Vec<String> = Vec::new();
        let mut total = 0;
        for file in files.iter_mut() {
            if !valid_file_name(&file.name) {
                return Err(Error::Invalid(
                    "A file's name can't be empty, start with a dot, hold a slash or a control \
                     character, or be longer than 100 characters.",
                ));
            }
            let lower = file.name.to_lowercase();
            if names.contains(&lower) {
                return Err(Error::Invalid(
                    "A skill can't carry two files of the same name.",
                ));
            }
            names.push(lower);
            if file.description.chars().count() > SKILL_FILE_DESCRIPTION {
                return Err(Error::Invalid(
                    "A file's description is at most 4000 characters.",
                ));
            }
            let size: Option<i64> = if valid_hash(&file.hash) {
                db.query_row(
                    "SELECT bytes FROM attachments WHERE hash = ?1",
                    [&file.hash],
                    |row| row.get(0),
                )
                .optional()?
            } else {
                None
            };
            let size = size.ok_or(Error::Invalid("A skill's file wasn't uploaded."))?;
            if size > SKILL_FILE_BYTES {
                return Err(Error::Invalid("A skill's file is at most 16 MB."));
            }
            total += size;
            file.size = size;
        }
        if total > SKILL_BYTES {
            return Err(Error::Invalid(
                "A skill's files are at most 32 MB together.",
            ));
        }
        Ok(())
    }

    fn skill_file_hashes(db: &Connection, id: &str) -> Result<Vec<String>> {
        let mut stmt = db.prepare("SELECT DISTINCT hash FROM skill_files WHERE skill_id = ?1")?;
        Ok(stmt
            .query_map([id], |row| row.get(0))?
            .collect::<rusqlite::Result<_>>()?)
    }

    pub fn delete_skill(&self, id: &str) -> Result<()> {
        let mut db = self.connect()?;
        let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let old_files = Self::skill_file_hashes(&tx, id)?;
        tx.execute("DELETE FROM skills WHERE id = ?1", [id])?;
        Self::queue_unused_files(&tx, &old_files)?;
        tx.commit()?;
        self.remove_files(&mut db);
        Ok(())
    }

    pub fn settings(&self) -> Result<Map<String, Value>> {
        let value: Option<String> = self
            .connect()?
            .query_row("SELECT value FROM settings WHERE key = 'page'", [], |row| {
                row.get(0)
            })
            .optional()?;
        Ok(value
            .as_deref()
            .map(serde_json::from_str)
            .transpose()?
            .unwrap_or_default())
    }

    /// What Settings changed of the web search providers.
    pub fn search_choices(&self) -> Result<SearchChoices> {
        let value: Option<String> = self
            .connect()?
            .query_row(
                "SELECT value FROM settings WHERE key = 'search'",
                [],
                |row| row.get(0),
            )
            .optional()?;
        Ok(value
            .as_deref()
            .map(serde_json::from_str)
            .transpose()?
            .unwrap_or_default())
    }

    pub fn save_search_choices(&self, choices: &SearchChoices) -> Result<()> {
        self.connect()?.execute(
            "INSERT INTO settings (key, value) VALUES ('search', ?1)
             ON CONFLICT(key) DO UPDATE SET value = excluded.value",
            [serde_json::to_string(choices)?],
        )?;
        Ok(())
    }

    /// Each model's sampling settings (see [`crate::sampling`]).
    pub fn sampling(&self) -> Result<crate::sampling::ByModel> {
        let value: Option<String> = self
            .connect()?
            .query_row(
                "SELECT value FROM settings WHERE key = 'sampling'",
                [],
                |row| row.get(0),
            )
            .optional()?;
        Ok(value
            .as_deref()
            .map(serde_json::from_str)
            .transpose()?
            .unwrap_or_default())
    }

    pub fn save_sampling(&self, by_model: &crate::sampling::ByModel) -> Result<()> {
        self.connect()?.execute(
            "INSERT INTO settings (key, value) VALUES ('sampling', ?1)
             ON CONFLICT(key) DO UPDATE SET value = excluded.value",
            [serde_json::to_string(by_model)?],
        )?;
        Ok(())
    }

    pub fn save_settings(&self, settings: Map<String, Value>) -> Result<()> {
        self.connect()?.execute(
            "INSERT INTO settings (key, value) VALUES ('page', ?1)
             ON CONFLICT(key) DO UPDATE SET value = excluded.value",
            [serde_json::to_string(&settings)?],
        )?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn chat(id: &str) -> Conversation {
        Conversation {
            id: id.into(),
            title: "Chat".into(),
            created: 1,
            updated: 1,
            prompt_id: None,
            leaf: None,
            draft: false,
            unread: false,
        }
    }

    fn message(id: &str, parent: Option<&str>, content: &str, images: &[&str]) -> Message {
        serde_json::from_value(json!({"id": id, "parent": parent, "role": "user",
                                      "content": content, "images": images}))
        .unwrap()
    }

    /// Saves messages each following the one before.
    fn save_line(store: &Store, id: &str, contents: &[&str]) {
        let mut parent = None;
        for (i, content) in contents.iter().enumerate() {
            let mid = format!("{id}-{i}");
            store
                .save_message(id, message(&mid, parent.as_deref(), content, &[]))
                .unwrap();
            parent = Some(mid);
        }
    }

    fn contents(messages: &[Message]) -> Vec<&str> {
        messages.iter().map(|m| m.content.as_str()).collect()
    }

    #[test]
    fn opens_a_versioned_store_and_refuses_a_newer_database() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::open(dir.path()).unwrap();
        let db = store.connect().unwrap();
        assert_eq!(
            db.pragma_query_value(None, "journal_mode", |r| r.get::<_, String>(0))
                .unwrap(),
            "wal"
        );
        assert_eq!(
            db.pragma_query_value(None, "user_version", |r| r.get::<_, i64>(0))
                .unwrap(),
            SCHEMA_VERSION
        );
        assert!(
            db.pragma_query_value(None, "foreign_keys", |r| r.get::<_, bool>(0))
                .unwrap()
        );
        db.pragma_update(None, "user_version", SCHEMA_VERSION + 1)
            .unwrap();
        assert!(
            Store::open(dir.path())
                .err()
                .unwrap()
                .to_string()
                .contains("newer than supported")
        );
        assert_eq!(
            db.pragma_query_value(None, "user_version", |r| r.get::<_, i64>(0))
                .unwrap(),
            SCHEMA_VERSION + 1
        );
    }

    #[test]
    fn a_version_1_store_gains_the_skills_table_and_keeps_its_prompts() {
        let dir = tempfile::tempdir().unwrap();
        {
            let db = Connection::open(dir.path().join("nektar.db")).unwrap();
            db.execute_batch(MIGRATIONS[0]).unwrap();
            db.execute(
                "INSERT INTO prompts (id, name, text, updated) VALUES ('p', 'Short', 'Be brief.', 1)",
                [],
            )
            .unwrap();
            db.pragma_update(None, "user_version", 1).unwrap();
        }
        let store = Store::open(dir.path()).unwrap();
        assert_eq!(store.prompts().unwrap()[0].text, "Be brief.");
        assert!(
            dir.path().join("nektar.db.v1").exists(),
            "a copy from before"
        );
        store
            .save_skill(Skill {
                id: "s".into(),
                name: "Technical writing".into(),
                description: "documentation".into(),
                text: "Write plainly.".into(),
                updated: 2,
                files: Vec::new(),
            })
            .unwrap();
        assert_eq!(store.skills().unwrap()[0].name, "Technical writing");
        let db = store.connect().unwrap();
        let version: i64 = db
            .pragma_query_value(None, "user_version", |r| r.get(0))
            .unwrap();
        assert_eq!(version, SCHEMA_VERSION);
        // opened again, it is as it was
        drop(Store::open(dir.path()).unwrap());
        assert_eq!(store.skills().unwrap().len(), 1);
    }

    #[test]
    fn a_reply_saved_as_it_grows_keeps_the_reader_s_choice_and_a_restart_ends_it() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::open(dir.path()).unwrap();
        let entry: Conversation = serde_json::from_value(
            json!({"id": "chat", "title": "Chat", "created": 1, "updated": 1, "promptId": null}),
        )
        .unwrap();
        let question = message("q", None, "Hi", &[]);
        let mut reply: Message = serde_json::from_value(json!({"id": "r", "parent": "q",
            "role": "assistant", "content": "", "finish": "running"}))
        .unwrap();
        let branch = store.start_turn(entry, question, reply.clone()).unwrap();
        assert_eq!(
            branch.iter().map(|m| m.id.as_str()).collect::<Vec<_>>(),
            ["q"]
        );
        assert_eq!(
            store.conversation("chat").unwrap().0.leaf.as_deref(),
            Some("r")
        );

        // the reader opens the Reasoning block while the reply is written
        store.save_reasoning_open("chat", "r", true).unwrap();
        reply.content = "Hel".into();
        store.save_reply("chat", &reply).unwrap();
        let saved = |store: &Store| {
            let (_, messages) = store.conversation("chat").unwrap();
            messages.into_iter().find(|m| m.id == "r").unwrap()
        };
        assert_eq!(saved(&store).content, "Hel");
        assert_eq!(saved(&store).body["thinkOpen"], json!(true));
        assert_eq!(saved(&store).body["finish"], json!("running"));

        // the server stopped meanwhile: the reply won't be finished
        drop(store);
        let store = Store::open(dir.path()).unwrap();
        assert_eq!(saved(&store).body["finish"], json!("incomplete"));
        assert_eq!(saved(&store).content, "Hel");
    }

    #[test]
    fn a_picture_made_in_the_background_at_a_restart_has_failed() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::open(dir.path()).unwrap();
        let entry: Conversation = serde_json::from_value(
            json!({"id": "chat", "title": "Chat", "created": 1, "updated": 1, "promptId": null}),
        )
        .unwrap();
        let question = message("q", None, "A fox", &[]);
        let reply: Message = serde_json::from_value(json!({"id": "r", "parent": "q",
            "role": "assistant", "content": "It's on its way.", "finish": "stop", "steps": [
                {"kind": "image", "state": "running", "background": true, "node": "KSampler",
                 "progress": [3, 8]},
                {"kind": "image", "state": "ok", "background": true},
                {"kind": "image", "state": "running"}]}))
        .unwrap();
        store.start_turn(entry, question, reply).unwrap();
        // the step's job changes it meanwhile, and the reply's text is as it was
        let changed = store
            .update_reply("chat", "r", |reply| {
                reply.body["steps"][0]["progress"] = json!([4, 8]);
                true
            })
            .unwrap()
            .unwrap();
        assert_eq!(changed.content, "It's on its way.");

        drop(store);
        let store = Store::open(dir.path()).unwrap();
        let (_, messages) = store.conversation("chat").unwrap();
        let steps = &messages.iter().find(|m| m.id == "r").unwrap().body["steps"];
        assert_eq!(
            steps[0],
            json!({"kind": "image", "state": "err", "background": true,
                   "err": "The server restarted while ComfyUI made this picture."})
        );
        // one done stays so, and one in a turn is the turn's
        assert_eq!(steps[1]["state"], "ok");
        assert_eq!(steps[2]["state"], "running");
    }

    #[test]
    fn a_version_2_store_becomes_a_tree_and_keeps_a_copy_of_itself() {
        let dir = tempfile::tempdir().unwrap();
        let hash = "a".repeat(64);
        {
            let db = Connection::open(dir.path().join("nektar.db")).unwrap();
            db.execute_batch(MIGRATIONS[0]).unwrap();
            db.execute_batch(MIGRATIONS[1]).unwrap();
            db.execute_batch(&format!(
                "INSERT INTO conversations VALUES ('chat', 'Chat', 1000, 1000, NULL);
                 INSERT INTO conversations VALUES ('empty', 'Empty', 1000, 1000, NULL);
                 INSERT INTO messages VALUES ('chat', 0, 'user', 'Look', '{{\"images\":[\"{hash}\"]}}');
                 INSERT INTO messages VALUES ('chat', 1, 'assistant', 'A bird', '{{}}');
                 INSERT INTO messages VALUES ('chat', 2, 'user', 'Which?', '{{\"summary\":\"Before\"}}');
                 INSERT INTO attachments VALUES ('{hash}', 'image/jpeg', 4);
                 INSERT INTO message_attachments VALUES ('chat', 0, '{hash}');"
            ))
            .unwrap();
            fs::create_dir_all(dir.path().join("attachments")).unwrap();
            fs::write(dir.path().join("attachments").join(&hash), b"bird").unwrap();
            db.pragma_update(None, "user_version", 2).unwrap();
        }

        let store = Store::open(dir.path()).unwrap();
        let (chat, messages) = store.conversation("chat").unwrap();
        assert_eq!(chat.leaf.as_deref(), Some("m2"));
        let tree: Vec<_> = messages
            .iter()
            .map(|m| (m.id.as_str(), m.parent.as_deref(), m.content.as_str()))
            .collect();
        assert_eq!(
            tree,
            [
                ("m0", None, "Look"),
                ("m1", Some("m0"), "A bird"),
                ("m2", Some("m1"), "Which?")
            ]
        );
        assert_eq!(messages[2].body["summary"], "Before");
        assert_eq!(store.conversation("empty").unwrap().0.leaf, None);
        // the picture is still named by its message
        let reopened = Store::open(dir.path()).unwrap();
        assert_eq!(reopened.attachment(&hash).unwrap().1, b"bird");

        // the copy is the database as it was, and a later start leaves it
        let copy = dir.path().join("nektar.db.v2");
        let old = Connection::open(&copy).unwrap();
        let version: i64 = old
            .pragma_query_value(None, "user_version", |r| r.get(0))
            .unwrap();
        assert_eq!(version, 2);
        let count: i64 = old
            .query_row("SELECT COUNT(*) FROM messages", [], |r| r.get(0))
            .unwrap();
        assert_eq!(count, 3);
        drop(old);
        assert!(copy.exists());
        let fresh = tempfile::tempdir().unwrap();
        Store::open(fresh.path()).unwrap();
        assert!(
            !fresh.path().join("nektar.db.v2").exists(),
            "a new store has nothing to copy"
        );
    }

    #[test]
    fn a_message_is_saved_and_edited_in_its_place_in_the_tree() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::open(dir.path()).unwrap();
        store.save_conversation(chat("chat"), true).unwrap();
        save_line(&store, "chat", &["question", "answer", "next"]);
        // another answer beside the first, and the first edited: nothing else changes
        store
            .save_message(
                "chat",
                message("again", Some("chat-0"), "answer again", &[]),
            )
            .unwrap();
        store
            .save_message(
                "chat",
                message("chat-1", Some("chat-0"), "answer, edited", &[]),
            )
            .unwrap();
        let (_, messages) = store.conversation("chat").unwrap();
        assert_eq!(
            contents(&messages),
            ["question", "answer, edited", "next", "answer again"]
        );

        let invalid = |message: Message| store.save_message("chat", message).err().unwrap();
        let moved = message("chat-2", Some("again"), "x", &[]);
        assert!(
            matches!(invalid(moved), Error::Invalid(_)),
            "keeps its parent"
        );
        assert!(matches!(
            invalid(message("orphan", Some("nowhere"), "x", &[])),
            Error::Missing(_)
        ));
        assert!(matches!(
            invalid(message("bad id!", None, "x", &[])),
            Error::Invalid(_)
        ));
        let missing: &str = &"1".repeat(64);
        assert!(matches!(
            invalid(message("chat-0", None, "x", &[missing])),
            Error::Missing(_)
        ));
    }

    #[test]
    fn deleting_a_message_keeps_the_ones_after_it_and_its_summary() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::open(dir.path()).unwrap();
        store.save_conversation(chat("chat"), true).unwrap();
        let hash = store.upload("image/jpeg", b"picture").unwrap();
        store
            .save_message("chat", message("q1", None, "first", &[]))
            .unwrap();
        let mut summarized = message("a1", Some("q1"), "answer", &[&hash]);
        summarized.body.insert("summary".into(), "Earlier".into());
        store.save_message("chat", summarized).unwrap();
        // two branches after it
        store
            .save_message("chat", message("q2", Some("a1"), "second", &[]))
            .unwrap();
        let mut own = message("q2b", Some("a1"), "second, again", &[]);
        own.body.insert("summary".into(), "Its own".into());
        store.save_message("chat", own).unwrap();
        let mut entry = chat("chat");
        entry.leaf = Some("q2".into());
        store.save_conversation(entry, true).unwrap();

        store.delete_message("chat", "a1").unwrap();
        let (chat_now, messages) = store.conversation("chat").unwrap();
        let tree: Vec<_> = messages
            .iter()
            .map(|m| {
                (
                    m.id.as_str(),
                    m.parent.as_deref(),
                    m.body.get("summary").and_then(Value::as_str),
                )
            })
            .collect();
        assert_eq!(
            tree,
            [
                ("q1", None, None),
                ("q2", Some("q1"), Some("Earlier")),
                ("q2b", Some("q1"), Some("Its own"))
            ]
        );
        assert_eq!(chat_now.leaf.as_deref(), Some("q2"));
        assert!(
            !store.attachments.join(&hash).exists(),
            "its picture went with it"
        );

        // the shown branch's last message: the branch ends at its parent
        store.delete_message("chat", "q2").unwrap();
        assert_eq!(
            store.conversation("chat").unwrap().0.leaf.as_deref(),
            Some("q1")
        );
        assert!(matches!(
            store.delete_message("chat", "q2"),
            Err(Error::Missing(_))
        ));
    }

    #[test]
    fn a_fork_copies_the_shown_branch_up_to_or_from_a_message() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::open(dir.path()).unwrap();
        let mut entry = chat("chat");
        entry.prompt_id = Some("plain".into());
        store.save_conversation(entry, true).unwrap();
        let hash = store.upload("image/jpeg", b"picture").unwrap();
        // each saved at its own time, as the page saves them: messages saved in the same
        // millisecond would come back in the order of their ids
        let mut first = message("q1", None, "look", &[&hash]);
        first.created = 1;
        store.save_message("chat", first).unwrap();
        for (created, (id, parent, content)) in (2..).zip([
            ("a1", "q1", "a bird"),
            ("q2", "a1", "which?"),
            ("a2", "q2", "a robin"),
            ("a2b", "q2", "a wren"),
        ]) {
            let mut m = message(id, Some(parent), content, &[]);
            m.created = created;
            store.save_message("chat", m).unwrap();
        }
        let fork = |into: &str, message: &str, mode, summary: Option<&str>| Fork {
            into: into.into(),
            title: "Chat (fork)".into(),
            message: message.into(),
            leaf: Some("a2".into()),
            mode,
            summary: summary.map(Into::into),
        };

        let (copy, messages) = store
            .fork("chat", fork("to", "q2", ForkMode::To, None))
            .unwrap();
        assert_eq!(contents(&messages), ["look", "a bird", "which?"]);
        assert_eq!(copy.leaf.as_deref(), Some("q2"));
        assert_eq!(copy.prompt_id.as_deref(), Some("plain"));
        assert_eq!(
            contents(&store.conversation("to").unwrap().1),
            ["look", "a bird", "which?"]
        );

        let (copy, messages) = store
            .fork(
                "chat",
                fork(
                    "from",
                    "a1",
                    ForkMode::From,
                    Some("They looked at a picture."),
                ),
            )
            .unwrap();
        assert_eq!(contents(&messages), ["a bird", "which?", "a robin"]);
        assert_eq!(messages[0].parent, None);
        assert_eq!(messages[0].body["summary"], "They looked at a picture.");
        assert_eq!(copy.leaf.as_deref(), Some("a2"));
        assert_eq!(store.conversation("from").unwrap().1[0].parent, None);

        // not on the shown branch, or into a conversation that exists
        assert!(matches!(
            store.fork("chat", fork("other", "a2b", ForkMode::To, None)),
            Err(Error::Missing(_))
        ));
        assert!(matches!(
            store.fork("chat", fork("to", "q1", ForkMode::To, None)),
            Err(Error::Invalid(_))
        ));

        // the picture is shared, and stays until its last conversation goes
        store.delete_conversation("chat").unwrap();
        assert_eq!(store.attachment(&hash).unwrap().1, b"picture");
        store.delete_conversation("to").unwrap();
        assert!(matches!(store.attachment(&hash), Err(Error::Missing(_))));
    }

    #[test]
    fn two_stores_keep_a_picture_until_its_last_reference_is_deleted() {
        let dir = tempfile::tempdir().unwrap();
        let first = Store::open(dir.path()).unwrap();
        let second = Store::open(dir.path()).unwrap();
        let hash = first.upload("image/jpeg", b"same picture").unwrap();
        assert_eq!(second.upload("image/jpeg", b"same picture").unwrap(), hash);
        assert_eq!(fs::read_dir(&first.attachments).unwrap().count(), 1);
        for (store, id) in [(&first, "first"), (&second, "second")] {
            store.save_conversation(chat(id), true).unwrap();
            store
                .save_message(id, message("see", None, "see", &[&hash]))
                .unwrap();
        }
        assert_eq!(second.conversations(None).unwrap().len(), 2);
        first.delete_conversation("first").unwrap();
        assert_eq!(second.attachment(&hash).unwrap().1, b"same picture");
        second.delete_conversation("second").unwrap();
        assert!(matches!(first.attachment(&hash), Err(Error::Missing(_))));
        assert!(!first.attachments.join(hash).exists());
    }

    #[test]
    fn a_picture_no_message_names_goes_after_a_day() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::open(dir.path()).unwrap();
        store.save_conversation(chat("chat"), true).unwrap();
        let sent = store.upload("image/jpeg", b"sent long ago").unwrap();
        store
            .save_message("chat", message("see", None, "see", &[&sent]))
            .unwrap();
        let abandoned = store.upload("image/jpeg", b"never sent").unwrap();
        let fresh = store.upload("image/jpeg", b"being written").unwrap();
        let long_ago = SystemTime::now() - ABANDONED_AFTER - Duration::from_secs(60);
        for hash in [&sent, &abandoned] {
            fs::File::options()
                .write(true)
                .open(store.attachments.join(hash))
                .unwrap()
                .set_modified(long_ago)
                .unwrap();
        }

        let reopened = Store::open(dir.path()).unwrap();
        assert!(matches!(
            reopened.attachment(&abandoned),
            Err(Error::Missing(_))
        ));
        assert!(!reopened.attachments.join(&abandoned).exists());
        assert_eq!(reopened.attachment(&sent).unwrap().1, b"sent long ago");
        assert_eq!(reopened.attachment(&fresh).unwrap().1, b"being written");
    }

    #[test]
    fn a_large_picture_s_preview_is_made_once_and_goes_with_it() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::open(dir.path()).unwrap();
        // a noisy PNG, as large as a photograph: ComfyUI's are megabytes
        let mut seed = 5u32;
        let noisy = image::RgbImage::from_fn(1600, 900, |_, _| {
            seed = seed.wrapping_mul(1_103_515_245).wrapping_add(12345);
            let [a, b, c, _] = seed.to_le_bytes();
            image::Rgb([a, b, c])
        });
        let mut png = io::Cursor::new(Vec::new());
        noisy.write_to(&mut png, image::ImageFormat::Png).unwrap();
        let hash = store.upload("image/png", png.get_ref()).unwrap();

        let (mime, preview) = store.preview(&hash).unwrap();
        assert_eq!(mime, "image/jpeg");
        assert!(preview.len() < png.get_ref().len() / 2);
        let kept = store.previews.join(&hash);
        assert_eq!(fs::read(&kept).unwrap(), preview);
        // the kept one is read, not made again
        fs::write(&kept, b"\xff\xd8 the kept preview").unwrap();
        assert_eq!(
            store.preview(&hash).unwrap().1,
            b"\xff\xd8 the kept preview"
        );
        // a small picture is its own, and nothing is kept for it
        let small = store.upload("image/jpeg", b"a small picture").unwrap();
        assert_eq!(
            store.preview(&small).unwrap(),
            ("image/jpeg".into(), b"a small picture".to_vec())
        );
        assert!(!store.previews.join(&small).exists());

        // no message names the picture, and a day has gone: its preview goes with it
        let long_ago = SystemTime::now() - ABANDONED_AFTER - Duration::from_secs(60);
        fs::File::options()
            .write(true)
            .open(store.attachments.join(&hash))
            .unwrap()
            .set_modified(long_ago)
            .unwrap();
        let reopened = Store::open(dir.path()).unwrap();
        assert!(!kept.exists());
        assert!(matches!(reopened.preview(&hash), Err(Error::Missing(_))));
    }

    fn draft_with(text: &str, picture: &str, scan: &str) -> Draft {
        Draft {
            text: text.into(),
            skill: Some("brief".into()),
            images: vec![DraftImage {
                name: "cat.jpg".into(),
                hash: picture.into(),
                original: None,
            }],
            docs: vec![DraftDoc {
                name: "notes.pdf".into(),
                text: "The notes.".into(),
                pages: 2,
                images: vec![scan.into()],
                note: String::new(),
                original: None,
            }],
            updated: 0,
        }
    }

    fn age(store: &Store, hash: &str, by: Duration) {
        fs::File::options()
            .write(true)
            .open(store.attachments.join(hash))
            .unwrap()
            .set_modified(SystemTime::now() - by)
            .unwrap();
    }

    #[test]
    fn a_draft_round_trips_and_an_empty_one_is_deleted() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::open(dir.path()).unwrap();
        let picture = store.upload("image/jpeg", b"a cat").unwrap();
        let scan = store.upload("image/jpeg", b"a scanned page").unwrap();
        assert!(matches!(store.draft(NEW_CHAT), Err(Error::Missing(_))));

        store
            .save_draft(NEW_CHAT, draft_with("Half a question", &picture, &scan))
            .unwrap();
        let saved = store.draft(NEW_CHAT).unwrap();
        assert!(saved.updated > 0);
        assert_eq!(
            saved,
            Draft {
                updated: saved.updated,
                ..draft_with("Half a question", &picture, &scan)
            }
        );

        store.save_draft(NEW_CHAT, Draft::default()).unwrap();
        assert!(matches!(store.draft(NEW_CHAT), Err(Error::Missing(_))));
        let blank = Draft {
            text: "  \n".into(),
            ..Draft::default()
        };
        store.save_draft(NEW_CHAT, blank).unwrap();
        assert!(matches!(store.draft(NEW_CHAT), Err(Error::Missing(_))));
    }

    #[test]
    fn a_draft_names_only_pictures_in_the_store() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::open(dir.path()).unwrap();
        let picture = store.upload("image/jpeg", b"a cat").unwrap();
        let unknown = "0".repeat(64);
        assert!(matches!(
            store.save_draft(NEW_CHAT, draft_with("x", &picture, &unknown)),
            Err(Error::Missing(_))
        ));
        assert!(matches!(
            store.save_draft(NEW_CHAT, draft_with("x", "../nektar.db", &picture)),
            Err(Error::Invalid(_))
        ));
        assert!(matches!(
            store.save_draft(
                "../x",
                Draft {
                    text: "x".into(),
                    ..Draft::default()
                }
            ),
            Err(Error::Invalid(_))
        ));
        assert!(matches!(store.draft(NEW_CHAT), Err(Error::Missing(_))));
    }

    #[test]
    fn a_draft_keeps_its_pictures_past_a_day_until_it_goes() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::open(dir.path()).unwrap();
        let picture = store.upload("image/jpeg", b"a cat").unwrap();
        let scan = store.upload("image/jpeg", b"a scanned page").unwrap();
        store
            .save_draft(NEW_CHAT, draft_with("Look", &picture, &scan))
            .unwrap();
        let long_ago = ABANDONED_AFTER + Duration::from_secs(60);
        age(&store, &picture, long_ago);
        age(&store, &scan, long_ago);

        let reopened = Store::open(dir.path()).unwrap();
        assert_eq!(reopened.attachment(&picture).unwrap().1, b"a cat");
        assert_eq!(reopened.attachment(&scan).unwrap().1, b"a scanned page");

        reopened.delete_draft(NEW_CHAT).unwrap();
        let reopened = Store::open(dir.path()).unwrap();
        assert!(matches!(
            reopened.attachment(&picture),
            Err(Error::Missing(_))
        ));
        assert!(matches!(reopened.attachment(&scan), Err(Error::Missing(_))));
    }

    fn skill_with(files: &[(&str, &str)]) -> Skill {
        Skill {
            id: "s".into(),
            name: "Portraits".into(),
            description: "pictures of people".into(),
            text: "Use the workflow.".into(),
            updated: 1,
            files: files
                .iter()
                .map(|(name, hash)| SkillFile {
                    name: (*name).into(),
                    hash: (*hash).into(),
                    mime: "application/json".into(),
                    size: 0,
                    description: format!("what {name} is"),
                })
                .collect(),
        }
    }

    #[test]
    fn a_skill_keeps_its_files_in_order_with_their_sizes_and_descriptions() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::open(dir.path()).unwrap();
        let workflow = store.upload("application/json", b"{\"3\": {}}").unwrap();
        let words = store
            .upload("text/plain", b"blurry, extra fingers")
            .unwrap();
        store
            .save_skill(skill_with(&[
                ("portrait.json", &workflow),
                ("negatives.txt", &words),
            ]))
            .unwrap();

        let files = &store.skills().unwrap()[0].files;
        let names: Vec<&str> = files.iter().map(|f| f.name.as_str()).collect();
        assert_eq!(names, ["portrait.json", "negatives.txt"]);
        assert_eq!(files[0].size, 9, "the store's size, not the page's 0");
        assert_eq!(files[1].description, "what negatives.txt is");
        assert_eq!(files[1].hash, words);
    }

    #[test]
    fn a_skill_refuses_files_it_cant_carry() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::open(dir.path()).unwrap();
        let hash = store.upload("text/plain", b"text").unwrap();
        let refused = |skill: Skill| matches!(store.save_skill(skill), Err(Error::Invalid(_)));

        for name in [
            "",
            ".hidden",
            "a/b",
            "a\\b",
            " padded",
            "tab\there",
            &"x".repeat(101),
        ] {
            assert!(refused(skill_with(&[(name, &hash)])), "{name:?}");
        }
        assert!(refused(skill_with(&[("a.txt", &hash), ("A.TXT", &hash)])));
        assert!(
            refused(skill_with(&[("a.txt", &"0".repeat(64))])),
            "not uploaded"
        );
        assert!(refused(skill_with(&[("a.txt", "../nektar.db")])));
        let eleven: Vec<String> = (0..11).map(|n| format!("{n}.txt")).collect();
        let many: Vec<(&str, &str)> = eleven.iter().map(|n| (n.as_str(), hash.as_str())).collect();
        assert!(refused(skill_with(&many)));
        let mut long = skill_with(&[("a.txt", &hash)]);
        long.files[0].description = "x".repeat(4001);
        assert!(refused(long));

        let big = store
            .upload("application/octet-stream", &vec![0; 16 << 20])
            .unwrap();
        assert!(store.save_skill(skill_with(&[("big.bin", &big)])).is_ok());
        let bigger = store
            .upload("application/octet-stream", &vec![1; (16 << 20) + 1])
            .unwrap();
        assert!(refused(skill_with(&[("bigger.bin", &bigger)])));
        let second = store
            .upload("application/octet-stream", &vec![2; 16 << 20])
            .unwrap();
        let third = store.upload("application/octet-stream", &[3; 1]).unwrap();
        assert!(refused(skill_with(&[
            ("1.bin", &big),
            ("2.bin", &second),
            ("3.bin", &third)
        ])));
        assert_eq!(
            store.skills().unwrap()[0].files[0].name,
            "big.bin",
            "as it was"
        );
    }

    #[test]
    fn a_skills_files_stay_past_a_day_and_go_when_it_no_longer_carries_them() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::open(dir.path()).unwrap();
        let workflow = store.upload("application/json", b"a workflow").unwrap();
        let words = store.upload("text/plain", b"some words").unwrap();
        let shared = store.upload("image/jpeg", b"a picture also sent").unwrap();
        store.save_conversation(chat("chat"), true).unwrap();
        store
            .save_message("chat", message("see", None, "see", &[&shared]))
            .unwrap();
        store
            .save_skill(skill_with(&[
                ("workflow.json", &workflow),
                ("words.txt", &words),
                ("style.jpg", &shared),
            ]))
            .unwrap();
        let long_ago = ABANDONED_AFTER + Duration::from_secs(60);
        for hash in [&workflow, &words, &shared] {
            age(&store, hash, long_ago);
        }
        let reopened = Store::open(dir.path()).unwrap();
        assert_eq!(reopened.attachment(&workflow).unwrap().1, b"a workflow");

        reopened
            .save_skill(skill_with(&[
                ("workflow.json", &workflow),
                ("style.jpg", &shared),
            ]))
            .unwrap();
        assert!(matches!(
            reopened.attachment(&words),
            Err(Error::Missing(_))
        ));
        assert!(!reopened.attachments.join(&words).exists());

        reopened.delete_skill("s").unwrap();
        assert!(matches!(
            reopened.attachment(&workflow),
            Err(Error::Missing(_))
        ));
        assert_eq!(
            reopened.attachment(&shared).unwrap().1,
            b"a picture also sent",
            "a message still names it"
        );
    }

    fn original(hash: &str, mime: &str) -> Option<Original> {
        Some(Original {
            hash: hash.into(),
            mime: mime.into(),
            size: 7,
        })
    }

    #[test]
    fn a_draft_keeps_the_originals_of_what_is_attached_until_it_goes() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::open(dir.path()).unwrap();
        let picture = store.upload("image/jpeg", b"a cat").unwrap();
        let scan = store.upload("image/jpeg", b"a scanned page").unwrap();
        let photo = store.upload("image/png", b"the cat, as taken").unwrap();
        let pdf = store
            .upload("application/pdf", b"%PDF-1.7 the notes")
            .unwrap();
        let mut draft = draft_with("Look", &picture, &scan);
        draft.images[0].original = original(&photo, "image/png");
        draft.docs[0].original = original(&pdf, "application/pdf");
        store.save_draft(NEW_CHAT, draft).unwrap();
        assert_eq!(
            store.draft(NEW_CHAT).unwrap().docs[0].original,
            original(&pdf, "application/pdf")
        );
        let long_ago = ABANDONED_AFTER + Duration::from_secs(60);
        for hash in [&picture, &scan, &photo, &pdf] {
            age(&store, hash, long_ago);
        }

        let reopened = Store::open(dir.path()).unwrap();
        assert_eq!(
            reopened.attachment(&photo).unwrap(),
            ("image/png".into(), b"the cat, as taken".to_vec())
        );
        assert_eq!(reopened.attachment(&pdf).unwrap().0, "application/pdf");

        reopened.delete_draft(NEW_CHAT).unwrap();
        let reopened = Store::open(dir.path()).unwrap();
        for hash in [&photo, &pdf] {
            assert!(matches!(reopened.attachment(hash), Err(Error::Missing(_))));
        }
    }

    #[test]
    fn a_message_keeps_the_originals_of_what_was_attached_until_it_goes() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::open(dir.path()).unwrap();
        store.save_conversation(chat("chat"), true).unwrap();
        let picture = store.upload("image/jpeg", b"a cat").unwrap();
        let photo = store.upload("image/png", b"the cat, as taken").unwrap();
        let with_files = |files: Value| {
            let mut question = message("q1", None, "Look", &[&picture]);
            question.body.insert("files".into(), files);
            question
        };

        let unknown = "0".repeat(64);
        assert!(matches!(
            store.save_message(
                "chat",
                with_files(json!([{"name": "x.png", "hash": unknown}]))
            ),
            Err(Error::Missing(_))
        ));
        assert!(matches!(
            store.save_message("chat", with_files(json!([{"name": "x.png"}]))),
            Err(Error::Invalid(_))
        ));
        assert!(matches!(
            store.save_message("chat", with_files(json!("cat.png"))),
            Err(Error::Invalid(_))
        ));

        let file = json!({"name": "cat.png", "hash": photo, "mime": "image/png", "size": 17});
        store
            .save_message("chat", with_files(json!([file])))
            .unwrap();
        let (_, messages) = store.conversation("chat").unwrap();
        assert_eq!(messages[0].body["files"], json!([file]));
        age(&store, &photo, ABANDONED_AFTER + Duration::from_secs(60));
        let reopened = Store::open(dir.path()).unwrap();
        assert!(reopened.attachment(&photo).is_ok(), "the message names it");

        reopened.delete_message("chat", "q1").unwrap();
        assert!(
            !reopened.attachments.join(&photo).exists(),
            "it went with the message"
        );
    }

    #[test]
    fn a_conversation_s_draft_shows_in_the_list_and_goes_with_it() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::open(dir.path()).unwrap();
        store.save_conversation(chat("a"), true).unwrap();
        store.save_conversation(chat("b"), true).unwrap();
        let text = |text: &str| Draft {
            text: text.into(),
            ..Draft::default()
        };
        store.save_draft("a", text("Next, ")).unwrap();
        let drafts = |store: &Store| -> Vec<(String, bool)> {
            let mut list: Vec<_> = store
                .conversations(None)
                .unwrap()
                .into_iter()
                .map(|c| (c.id, c.draft))
                .collect();
            list.sort();
            list
        };
        assert_eq!(drafts(&store), [("a".into(), true), ("b".into(), false)]);
        assert!(store.conversation("a").unwrap().0.draft);

        store.delete_conversation("a").unwrap();
        assert!(matches!(store.draft("a"), Err(Error::Missing(_))));
    }

    #[test]
    fn opening_drops_old_drafts_and_those_of_conversations_gone() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::open(dir.path()).unwrap();
        store.save_conversation(chat("kept"), true).unwrap();
        store.save_conversation(chat("old"), true).unwrap();
        for id in ["kept", "old", "gone", NEW_CHAT] {
            let unsent = Draft {
                text: "Unsent".into(),
                ..Draft::default()
            };
            store.save_draft(id, unsent).unwrap();
        }
        let long_ago = now_ms() - DRAFTS_KEPT.as_millis() as i64 - 60_000;
        store
            .connect()
            .unwrap()
            .execute(
                "UPDATE drafts SET updated = ?1 WHERE conversation_id = 'old'",
                [long_ago],
            )
            .unwrap();

        let reopened = Store::open(dir.path()).unwrap();
        assert_eq!(reopened.draft("kept").unwrap().text, "Unsent");
        assert_eq!(reopened.draft(NEW_CHAT).unwrap().text, "Unsent");
        assert!(matches!(reopened.draft("old"), Err(Error::Missing(_))));
        assert!(matches!(reopened.draft("gone"), Err(Error::Missing(_))));
    }

    #[test]
    fn the_search_providers_turned_off_are_kept() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::open(dir.path()).unwrap();
        assert_eq!(store.search_choices().unwrap(), SearchChoices::default());
        let choices = SearchChoices {
            off: vec!["duckduckgo".into(), "searxng/bing".into()],
            on: vec!["searxng/brave".into()],
        };
        store.save_search_choices(&choices).unwrap();
        let reopened = Store::open(dir.path()).unwrap();
        assert_eq!(reopened.search_choices().unwrap(), choices);
    }

    #[test]
    fn each_model_s_sampling_settings_are_kept() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::open(dir.path()).unwrap();
        assert!(store.sampling().unwrap().is_empty());
        let gemma = crate::sampling::Sampling {
            temperature: Some(1.0),
            top_k: Some(64),
            top_p: Some(0.95),
            ..Default::default()
        };
        let by_model = crate::sampling::ByModel::from([("gemma-4".to_owned(), gemma)]);
        store.save_sampling(&by_model).unwrap();
        let reopened = Store::open(dir.path()).unwrap();
        assert_eq!(reopened.sampling().unwrap(), by_model);
    }

    #[test]
    fn opening_the_store_finishes_a_committed_attachment_cleanup() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::open(dir.path()).unwrap();
        let removed = store.upload("image/jpeg", b"removed picture").unwrap();
        let uploaded_again = store.upload("image/jpeg", b"reused picture").unwrap();
        let mut db = store.connect().unwrap();
        let tx = db
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .unwrap();
        Store::queue_unused_files(&tx, &[removed.clone(), uploaded_again.clone()]).unwrap();
        tx.commit().unwrap();
        assert!(store.attachments.join(&removed).exists());
        store.upload("image/jpeg", b"reused picture").unwrap();

        let reopened = Store::open(dir.path()).unwrap();
        assert!(!reopened.attachments.join(removed).exists());
        assert_eq!(
            reopened.attachment(&uploaded_again).unwrap().1,
            b"reused picture"
        );
    }
}
