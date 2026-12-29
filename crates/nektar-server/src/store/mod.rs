//! The page's SQLite store and its content-addressed picture files. The store itself is here,
//! with its small tables (the saved prompts, the settings); opening and migrating it is in
//! schema.rs, and each of the rest has a file: conversations.rs (with their messages),
//! conversation_export.rs (a conversation as a Markdown or JSON file),
//! attachments.rs (the files, and when they go), files.rs (every chat's files, and deleting
//! one from all of them), drafts.rs, queue.rs (messages waiting to be sent), skills.rs, and
//! skill_export.rs and skill_import.rs (a skill as a zip file, and back), documents.rs (the
//! documents the user keeps for the model to read), document_export.rs (a type's documents
//! as a zip file, and back), memories.rs, memory_changes.rs and memory_snapshots.rs (what the
//! model keeps between chats, what it did to that, and what each chat was given), bin.rs (deleted chats, until they go for good), aliases.rs
//! (the shortcuts typed after / in the message box), apps.rs (other apps, their keys, and
//! the skills offered to them), rentals.rs (GPUs rented to train on, and their pods),
//! trainings.rs (what is trained on them, in turn) and disk.rs (what each chat keeps, for Settings'
//! "Disk use"). What each of them writes takes its turn in writing.rs.

mod aliases;
mod apps;
mod attachments;
mod bin;
mod builtin_skills;
mod conversation_export;
mod conversations;
mod disk;
mod document_export;
mod documents;
mod drafts;
mod files;
mod memories;
mod memory_changes;
mod memory_snapshots;
mod projects;
mod proposals;
mod queue;
mod rentals;
mod schema;
mod skill_export;
mod skill_import;
mod skills;
mod training_asks;
mod training_files;
mod training_paces;
mod trainings;
mod writing;

use std::io;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use parking_lot::Mutex;
use rusqlite::{Connection, OptionalExtension, params};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use crate::num::millis;
use crate::page_limits::MemoryLimits;

pub use self::apps::{ClientApp, KEY_PREFIX};
pub use self::attachments::plain_mime;
/// for the page's types (page_types.rs)
#[cfg(test)]
pub use self::bin::BinnedChat;
pub use self::conversation_export::{ExportFormat, iso_time};
pub use self::conversations::{Conversation, Message, Role, branch};
pub use self::disk::ChatStored;
pub use self::documents::{
    Anchored, Document, DocumentEdit, DocumentFile, DocumentSummary, MOST_ZIP_BYTES,
};
pub use self::drafts::Draft;
pub use self::files::FileQuery;
/// for the page's types (page_types.rs)
#[cfg(test)]
pub use self::files::{FileChat, FileCounts, FileFilter, FileOrigin, FilesPage, KeptFile};
pub use self::memories::{Memory, MemoryApproval, MemoryPlace, MemorySettings, MemoryText};
pub use self::memory_changes::{ChangeState, MemoryAction, MemoryChange, NewMemoryChange};
pub use self::proposals::{NewProposal, Proposal, ProposalState, changed_paths};
pub use self::queue::{Queued, Steered, Steering};
pub use self::rentals::{Approved, NewRental, POD_PREFIX, Pod, PodState, Rental};
pub use self::skills::{Skill, SkillFile};
pub use self::training_asks::{Approve, Ask, AskNews, NOT_APPROVED, TrainingNote};
pub use self::training_files::{FileKind, Files, TrainingFile};
pub use self::training_paces::TrainingPace;
pub use self::trainings::{NewTraining, STOPPED, Training, TrainingState, checkpoint_key};
use self::writing::{Db, Line};
/// for the page's types (page_types.rs)
#[cfg(test)]
pub use self::{
    document_export::DocumentsImport,
    documents::DocumentVersion,
    proposals::{ApprovedProposal, ProposalView},
};

#[derive(Debug)]
pub enum Error {
    Invalid(&'static str),
    Missing(&'static str),
    /// a change that clashes with one made since, and says where
    Conflict(String),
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
            Self::Conflict(message) => out.write_str(message),
            Self::Internal(error) => error.fmt(out),
        }
    }
}

impl std::error::Error for Error {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Internal(error) => Some(error.as_ref()),
            Self::Invalid(_) | Self::Missing(_) | Self::Conflict(_) => None,
        }
    }
}

type Result<T> = std::result::Result<T, Error>;

#[derive(Clone)]
pub struct Store {
    database: PathBuf,
    /// where this store's writers wait for their turn
    line: Line,
    /// a connection open as long as the store is: SQLite writes the whole log back, with the
    /// database locked, each time the last one closes, which would be after most writes
    _open: Option<Arc<Mutex<Db>>>,
    attachments: PathBuf,
    /// the files of the skills that come with Nektar, by hash (builtin_skills.rs)
    builtin_files: PathBuf,
    /// the skills that come with Nektar are listed
    builtin_skills: bool,
    /// smaller copies of the pictures in `attachments`, by the same hash, made when first asked for
    previews: PathBuf,
    /// the Files page's thumbnails of those pictures, by the same hash, made when first asked for
    thumbnails: PathBuf,
}

/// What Settings changed of the web search providers (web/mod.rs): those turned off, DuckDuckGo or
/// SearXNG's engines as `searxng/<name>`, SearXNG's engines turned on that it has off itself, and
/// those asked only by a search that names them.
#[derive(Deserialize, Serialize, Default, Clone, PartialEq, Debug)]
#[serde(default)]
pub struct SearchChoices {
    pub off: Vec<String>,
    pub on: Vec<String>,
    pub named: Vec<String>,
}

#[derive(Deserialize, Serialize)]
pub struct Prompt {
    #[serde(default)]
    pub id: String,
    pub name: String,
    pub text: String,
    pub updated: i64,
    /// the model suggests what the user could send next, after each reply it finishes
    #[serde(default)]
    pub suggest: bool,
    /// what steers those suggestions; empty: Nektar's own
    #[serde(default, rename = "suggestPrompt")]
    pub suggest_prompt: String,
}

pub fn now_ms() -> i64 {
    millis(
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default(),
    )
}

impl Store {
    fn connect(&self) -> Result<Db> {
        let db = Connection::open(&self.database)?;
        db.busy_timeout(Duration::from_secs(5))?;
        db.pragma_update(None, "foreign_keys", true)?;
        Ok(Db::new(db, self.line.clone()))
    }

    pub async fn run<T: Send + 'static>(
        &self,
        work: impl FnOnce(&Self) -> Result<T> + Send + 'static,
    ) -> Result<T> {
        let store = self.clone();
        tokio::task::spawn_blocking(move || work(&store)).await?
    }

    pub fn prompts(&self) -> Result<Vec<Prompt>> {
        let db = self.connect()?;
        let mut stmt = db.prepare(
            "SELECT id, name, text, updated, suggest, suggest_prompt FROM prompts
             ORDER BY updated DESC, id",
        )?;
        Ok(stmt
            .query_map([], |row| {
                Ok(Prompt {
                    id: row.get(0)?,
                    name: row.get(1)?,
                    text: row.get(2)?,
                    updated: row.get(3)?,
                    suggest: row.get(4)?,
                    suggest_prompt: row.get(5)?,
                })
            })?
            .collect::<rusqlite::Result<_>>()?)
    }

    pub fn save_prompt(&self, prompt: Prompt) -> Result<()> {
        self.connect()?.execute(
            "INSERT INTO prompts (id, name, text, updated, suggest, suggest_prompt)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6)
             ON CONFLICT(id) DO UPDATE SET name = excluded.name, text = excluded.text,
                 updated = excluded.updated, suggest = excluded.suggest,
                 suggest_prompt = excluded.suggest_prompt",
            params![
                prompt.id,
                prompt.name,
                prompt.text,
                prompt.updated,
                prompt.suggest,
                prompt.suggest_prompt
            ],
        )?;
        Ok(())
    }

    pub fn delete_prompt(&self, id: &str) -> Result<()> {
        self.connect()?
            .execute("DELETE FROM prompts WHERE id = ?1", [id])?;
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

    /// Replaces the page's settings with `settings`, all of them.
    pub fn save_settings(&self, settings: Map<String, Value>) -> Result<()> {
        self.change_settings(|_| settings)
    }

    /// Sets the settings named in `changed`, each to its whole new value, and leaves the others
    /// as they are stored: what one page changed mustn't undo what another has since.
    pub fn merge_settings(&self, changed: Map<String, Value>) -> Result<()> {
        self.change_settings(|mut settings| {
            settings.extend(changed);
            settings
        })
    }

    /// Stores what `change` makes of the page's settings as they are stored now, with nothing
    /// written between the two.
    fn change_settings(
        &self,
        change: impl FnOnce(Map<String, Value>) -> Map<String, Value>,
    ) -> Result<()> {
        let mut db = self.connect()?;
        let tx = db.write()?;
        let stored: Option<String> = tx
            .query_row("SELECT value FROM settings WHERE key = 'page'", [], |row| {
                row.get(0)
            })
            .optional()?;
        let before: Map<String, Value> = stored
            .as_deref()
            .map(serde_json::from_str)
            .transpose()?
            .unwrap_or_default();
        let tokens = |settings: &Map<String, Value>| MemoryLimits::from_settings(settings).tokens;
        let tokens_before = tokens(&before);
        let settings = change(before);
        if tokens(&settings) != tokens_before {
            // how many of the memories a chat is given
            Self::drop_memory_snapshots(&tx)?;
        }
        tx.execute(
            "INSERT INTO settings (key, value) VALUES ('page', ?1)
             ON CONFLICT(key) DO UPDATE SET value = excluded.value",
            [serde_json::to_string(&settings)?],
        )?;
        tx.commit()?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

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
    fn the_search_providers_turned_off_are_kept() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::open(dir.path()).unwrap();
        assert_eq!(store.search_choices().unwrap(), SearchChoices::default());
        let choices = SearchChoices {
            off: vec!["duckduckgo".into(), "searxng/bing".into()],
            on: vec!["searxng/brave".into()],
            named: vec!["searxng/brave".into()],
        };
        store.save_search_choices(&choices).unwrap();
        let reopened = Store::open(dir.path()).unwrap();
        assert_eq!(reopened.search_choices().unwrap(), choices);
    }

    fn settings(value: Value) -> Map<String, Value> {
        value.as_object().cloned().unwrap()
    }

    #[test]
    fn settings_changed_one_at_a_time_leave_the_others_as_they_are_stored() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::open(dir.path()).unwrap();
        // nothing is stored yet: the changed ones are all there is
        store
            .merge_settings(settings(json!({"theme": "dark"})))
            .unwrap();
        assert_eq!(
            store.settings().unwrap(),
            settings(json!({"theme": "dark"}))
        );

        store
            .save_settings(settings(
                json!({"theme": "dark", "toolRounds": 8, "model": "gemma"}),
            ))
            .unwrap();
        // another page, which has the limit as it was, changes something else
        store
            .merge_settings(settings(json!({"theme": "light", "model": null})))
            .unwrap();
        assert_eq!(
            store.settings().unwrap(),
            settings(json!({"theme": "light", "toolRounds": 8, "model": null})),
        );
        // all of them are replaced where all of them are sent
        store
            .save_settings(settings(json!({"theme": "dark"})))
            .unwrap();
        assert_eq!(
            store.settings().unwrap(),
            settings(json!({"theme": "dark"}))
        );
    }
}
