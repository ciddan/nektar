//! The page's SQLite store and its content-addressed picture files.

use std::fs;
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use rusqlite::{Connection, OptionalExtension, Row, TransactionBehavior, params};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use sha2::{Digest, Sha256};

const SCHEMA_VERSION: i64 = 2;
/// How long a picture may wait for a message that names it: one attached and never sent goes
/// after this, when a server next opens the store.
const ABANDONED_AFTER: Duration = Duration::from_secs(24 * 60 * 60);
const SCHEMA: &str = "
    CREATE TABLE conversations (
        id TEXT PRIMARY KEY NOT NULL, title TEXT NOT NULL, created INTEGER NOT NULL,
        updated INTEGER NOT NULL, prompt_id TEXT
    );
    CREATE INDEX conversations_updated ON conversations(updated DESC, id);
    CREATE TABLE messages (
        conversation_id TEXT NOT NULL REFERENCES conversations(id) ON DELETE CASCADE,
        position INTEGER NOT NULL, role TEXT NOT NULL, content TEXT NOT NULL, body TEXT NOT NULL,
        PRIMARY KEY (conversation_id, position)
    );
    CREATE TABLE attachments (hash TEXT PRIMARY KEY NOT NULL, mime TEXT NOT NULL, bytes INTEGER NOT NULL);
    CREATE TABLE message_attachments (
        conversation_id TEXT NOT NULL, position INTEGER NOT NULL,
        hash TEXT NOT NULL REFERENCES attachments(hash),
        PRIMARY KEY (conversation_id, position, hash),
        FOREIGN KEY (conversation_id, position) REFERENCES messages(conversation_id, position) ON DELETE CASCADE
    );
    CREATE INDEX message_attachments_hash ON message_attachments(hash);
    CREATE TABLE attachment_deletions (hash TEXT PRIMARY KEY NOT NULL);
    CREATE TABLE prompts (id TEXT PRIMARY KEY NOT NULL, name TEXT NOT NULL, text TEXT NOT NULL, updated INTEGER NOT NULL);
    CREATE TABLE settings (key TEXT PRIMARY KEY NOT NULL, value TEXT NOT NULL);
";
/// From each version to the next: index 0 takes version 1 to 2.
const MIGRATIONS: [&str; 1] = [SKILLS];
/// Version 2: the skills a model may load when one fits.
const SKILLS: &str = "
    CREATE TABLE skills (
        id TEXT PRIMARY KEY NOT NULL, name TEXT NOT NULL, description TEXT NOT NULL,
        text TEXT NOT NULL, updated INTEGER NOT NULL
    );
";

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
}

#[derive(Deserialize, Serialize)]
pub struct Message {
    pub role: String,
    pub content: String,
    #[serde(flatten)]
    pub body: Map<String, Value>,
}

/// What a model may load when a request fits it: its name and when to use it, which the model
/// always sees, and its instructions, which it reads when it loads it.
#[derive(Deserialize, Serialize)]
pub struct Skill {
    #[serde(default)]
    pub id: String,
    pub name: String,
    pub description: String,
    pub text: String,
    pub updated: i64,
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
    })
}

pub fn valid_hash(hash: &str) -> bool {
    hash.len() == 64
        && hash
            .bytes()
            .all(|c| c.is_ascii_digit() || (b'a'..=b'f').contains(&c))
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
        let store = Self {
            database: dir.join("nektar.db"),
            attachments,
        };
        let mut db = store.connect()?;
        let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let version: i64 = tx.pragma_query_value(None, "user_version", |row| row.get(0))?;
        match version {
            0 => {
                tx.execute_batch(SCHEMA)?;
                for migration in MIGRATIONS {
                    tx.execute_batch(migration)?;
                }
                tx.pragma_update(None, "user_version", SCHEMA_VERSION)?;
            }
            1..SCHEMA_VERSION => {
                for migration in &MIGRATIONS[(version - 1) as usize..] {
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
        if let Err(error) = store.queue_abandoned_files(&mut db) {
            eprintln!("nektar: could not look for abandoned attachments: {error}");
        }
        store.remove_files(&mut db);
        Ok(store)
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
            "SELECT id, title, created, updated, prompt_id FROM conversations AS c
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
                "SELECT id, title, created, updated, prompt_id FROM conversations WHERE id = ?1",
                [id],
                conversation,
            )
            .optional()?
            .ok_or(Error::Missing("Conversation not found."))?;
        let mut stmt = tx.prepare(
            "SELECT role, content, body FROM messages WHERE conversation_id = ?1 ORDER BY position",
        )?;
        let messages = stmt
            .query_map([id], |row| {
                Ok((row.get(0)?, row.get(1)?, row.get::<_, String>(2)?))
            })?
            .map(|row| {
                let (role, content, body) = row?;
                Ok(Message {
                    role,
                    content,
                    body: serde_json::from_str(&body)?,
                })
            })
            .collect::<Result<_>>()?;
        Ok((conversation, messages))
    }

    pub fn save_conversation(&self, entry: Conversation) -> Result<()> {
        self.connect()?.execute(
            "INSERT INTO conversations (id, title, created, updated, prompt_id) VALUES (?1, ?2, ?3, ?4, ?5)
             ON CONFLICT(id) DO UPDATE SET title = excluded.title,
                 updated = MAX(conversations.updated, excluded.updated), prompt_id = excluded.prompt_id",
            params![entry.id, entry.title, entry.created, entry.updated, entry.prompt_id],
        )?;
        Ok(())
    }

    /// Replaces a position and truncates its suffix. An append must follow the existing turns.
    pub fn save_message(&self, id: &str, position: i64, message: Message) -> Result<()> {
        if position < 0 || !matches!(message.role.as_str(), "user" | "assistant") {
            return Err(Error::Invalid("Invalid message role or position."));
        }
        let images = match message.body.get("images") {
            None => Vec::new(),
            Some(Value::Array(images)) => images
                .iter()
                .map(|image| {
                    image
                        .as_str()
                        .filter(|hash| valid_hash(hash))
                        .ok_or(Error::Invalid("Invalid attachment hash."))
                })
                .collect::<Result<Vec<_>>>()?,
            _ => return Err(Error::Invalid("Expected an array of attachment hashes.")),
        };
        let mut db = self.connect()?;
        let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let updated = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_millis() as i64;
        if tx.execute(
            "UPDATE conversations SET updated = MAX(updated, ?1) WHERE id = ?2",
            params![updated, id],
        )? == 0
        {
            return Err(Error::Missing("Conversation not found."));
        }
        if position > 0 && !tx.query_row(
            "SELECT EXISTS(SELECT 1 FROM messages WHERE conversation_id = ?1 AND position = ?2)",
            params![id, position - 1], |row| row.get::<_, bool>(0),
        )? {
            return Err(Error::Invalid("Message positions must be consecutive."));
        }
        for hash in &images {
            if !Self::has_attachment(&tx, hash)? {
                return Err(Error::Missing("Attachment not found."));
            }
        }

        let old_images = Self::message_attachments(&tx, id, position)?;
        tx.execute(
            "DELETE FROM messages WHERE conversation_id = ?1 AND position >= ?2",
            params![id, position],
        )?;
        tx.execute(
            "INSERT INTO messages (conversation_id, position, role, content, body) VALUES (?1, ?2, ?3, ?4, ?5)",
            params![id, position, message.role, message.content, serde_json::to_string(&message.body)?],
        )?;
        for hash in images {
            tx.execute(
                "INSERT OR IGNORE INTO message_attachments (conversation_id, position, hash) VALUES (?1, ?2, ?3)",
                params![id, position, hash],
            )?;
        }
        Self::queue_unused_files(&tx, &old_images)?;
        tx.commit()?;
        if !old_images.is_empty() {
            self.remove_files(&mut db);
        }
        Ok(())
    }

    /// Saves the reader's preference without rewriting the turn or deleting its suffix.
    pub fn save_reasoning_open(&self, id: &str, position: i64, open: bool) -> Result<()> {
        let count = self.connect()?.execute(
            "UPDATE messages SET body = json_set(body, '$.thinkOpen', json(?1))
             WHERE conversation_id = ?2 AND position = ?3 AND role = 'assistant'",
            params![if open { "true" } else { "false" }, id, position],
        )?;
        if count == 0 {
            return Err(Error::Missing("Message not found."));
        }
        Ok(())
    }

    pub fn delete_conversation(&self, id: &str) -> Result<()> {
        let mut db = self.connect()?;
        let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let old_images = Self::message_attachments(&tx, id, 0)?;
        tx.execute("DELETE FROM conversations WHERE id = ?1", [id])?;
        Self::queue_unused_files(&tx, &old_images)?;
        tx.commit()?;
        self.remove_files(&mut db);
        Ok(())
    }

    fn message_attachments(db: &Connection, id: &str, from: i64) -> Result<Vec<String>> {
        let mut stmt = db.prepare(
            "SELECT DISTINCT hash FROM message_attachments WHERE conversation_id = ?1 AND position >= ?2",
        )?;
        Ok(stmt
            .query_map(params![id, from], |row| row.get(0))?
            .collect::<rusqlite::Result<_>>()?)
    }

    fn queue_unused_files(db: &Connection, candidates: &[String]) -> Result<()> {
        let mut delete = db.prepare(
            "DELETE FROM attachments WHERE hash = ?1
             AND NOT EXISTS (SELECT 1 FROM message_attachments WHERE hash = ?1)",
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
                 WHERE NOT EXISTS (SELECT 1 FROM message_attachments AS m WHERE m.hash = a.hash)",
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
        Ok(stmt
            .query_map([], |row| {
                Ok(Skill {
                    id: row.get(0)?,
                    name: row.get(1)?,
                    description: row.get(2)?,
                    text: row.get(3)?,
                    updated: row.get(4)?,
                })
            })?
            .collect::<rusqlite::Result<_>>()?)
    }

    pub fn save_skill(&self, skill: Skill) -> Result<()> {
        self.connect()?.execute(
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
        Ok(())
    }

    pub fn delete_skill(&self, id: &str) -> Result<()> {
        self.connect()?
            .execute("DELETE FROM skills WHERE id = ?1", [id])?;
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
        }
    }

    fn message(content: &str, images: &[&str]) -> Message {
        serde_json::from_value(json!({"role": "user", "content": content, "images": images}))
            .unwrap()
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
            db.execute_batch(SCHEMA).unwrap();
            db.execute(
                "INSERT INTO prompts (id, name, text, updated) VALUES ('p', 'Short', 'Be brief.', 1)",
                [],
            )
            .unwrap();
            db.pragma_update(None, "user_version", 1).unwrap();
        }
        let store = Store::open(dir.path()).unwrap();
        assert_eq!(store.prompts().unwrap()[0].text, "Be brief.");
        store
            .save_skill(Skill {
                id: "s".into(),
                name: "Technical writing".into(),
                description: "documentation".into(),
                text: "Write plainly.".into(),
                updated: 2,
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
    fn replacing_a_position_drops_only_its_suffix() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::open(dir.path()).unwrap();
        store.save_conversation(chat("chat")).unwrap();
        let hash = store.upload("image/jpeg", b"picture one").unwrap();
        let images = [hash.as_str()];
        for (i, text) in ["keep", "replace", "drop"].into_iter().enumerate() {
            store
                .save_message(
                    "chat",
                    i as i64,
                    message(text, if i == 2 { &images } else { &[] }),
                )
                .unwrap();
        }
        let missing: &str = &"1".repeat(64);
        assert!(matches!(
            store.save_message("chat", 1, message("invalid", &[missing])),
            Err(Error::Missing(_))
        ));
        assert_eq!(store.conversation("chat").unwrap().1.len(), 3);
        store.save_message("chat", 1, message("new", &[])).unwrap();
        let (_, messages) = store.conversation("chat").unwrap();
        assert_eq!(
            messages
                .iter()
                .map(|m| m.content.as_str())
                .collect::<Vec<_>>(),
            ["keep", "new"]
        );
        assert!(!store.attachments.join(hash).exists());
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
            store.save_conversation(chat(id)).unwrap();
            store.save_message(id, 0, message("see", &[&hash])).unwrap();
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
        store.save_conversation(chat("chat")).unwrap();
        let sent = store.upload("image/jpeg", b"sent long ago").unwrap();
        store
            .save_message("chat", 0, message("see", &[&sent]))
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
