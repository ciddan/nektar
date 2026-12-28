//! Memories: what the model keeps between chats, each a line that makes sense on its own, with
//! details when there are any. The model is given the lines in every chat they apply in
//! (turns/memories.rs) and saves them itself (turns/tools/memories.rs); the user sees, edits and
//! removes them all in Settings.
//!
//! One applies everywhere, or in a project and those inside it. One removed waits in a list of
//! its own for as many days as the bin keeps chats, then goes for good.
//!
//! What the model did to them is in memory_changes.rs; the lines each chat was given, word for
//! word, in memory_snapshots.rs.

use rusqlite::{Connection, OptionalExtension, Row, TransactionBehavior, params};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use super::documents::match_query;
use super::projects::{ancestry, subtree};
use super::{Error, Result, Store, now_ms};

/// A memory, as the page lists it.
#[derive(Serialize, Clone, Debug, PartialEq, ts_rs::TS)]
pub struct Memory {
    /// its number, never used again: the model sees it as `m12`
    pub id: i64,
    /// the project it applies in, and those inside it; none: everywhere
    pub project_id: Option<String>,
    pub line: String,
    pub details: String,
    /// the chat it came from, while that is there and not in the bin, and the reply; none for
    /// one the user wrote
    pub conversation: Option<String>,
    pub message: Option<String>,
    pub created: i64,
    pub updated: i64,
    /// when it was removed; none while it is in use
    pub removed: Option<i64>,
}

impl Memory {
    /// What it says, and where it applies.
    pub fn text(&self) -> MemoryText {
        MemoryText {
            line: self.line.clone(),
            details: self.details.clone(),
            project_id: self.project_id.clone(),
        }
    }
}

/// What a memory says, and where it applies: as the user or the model writes it, and as a change
/// keeps it (memory_changes.rs).
#[derive(Deserialize, Serialize, Clone, Debug, PartialEq, ts_rs::TS)]
pub struct MemoryText {
    pub line: String,
    #[serde(default)]
    pub details: String,
    #[serde(default)]
    pub project_id: Option<String>,
}

impl MemoryText {
    /// The line as one line, and the details without the space around them.
    pub(super) fn tidy(mut self) -> Self {
        self.line = self.line.split_whitespace().collect::<Vec<_>>().join(" ");
        self.details = self.details.trim().to_owned();
        self
    }

    /// Refuses one without a line, or longer than Settings allow. What `was` there already may
    /// stay as long as it is: a limit lowered since cuts nothing.
    pub(super) fn check(&self, was: Option<&MemoryText>, limits: MemoryLimits) -> Result<()> {
        if self.line.is_empty() {
            return Err(Error::Invalid("A memory needs a line."));
        }
        if self.line.chars().count() > limits.line_chars
            && was.is_none_or(|was| was.line != self.line)
        {
            return Err(Error::Invalid(
                "The line is longer than Settings allow (Memories, \"A memory's line\").",
            ));
        }
        if self.details.chars().count() > limits.details_chars
            && was.is_none_or(|was| was.details != self.details)
        {
            return Err(Error::Invalid(
                "The details are longer than Settings allow (Memories, \"A memory's details\").",
            ));
        }
        Ok(())
    }
}

/// When a memory the model saves waits for the user.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MemoryApproval {
    /// in a chat that has read something from outside: a page could have asked for it
    Outside,
    Always,
    Never,
}

/// Settings' limits on memories, and when they ask (the Memories card).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MemoryLimits {
    /// chats are given memories, and may save them
    pub on: bool,
    /// also those a remote model answers in
    pub remote: bool,
    pub approval: MemoryApproval,
    /// about how many tokens the lines take in a chat
    pub tokens: u64,
    /// how long a memory's line is, in characters
    pub line_chars: usize,
    /// how long its details are
    pub details_chars: usize,
    /// how many the model may save, update or forget in one answer
    pub saves: usize,
    /// how many times it may read or search them in one answer
    pub reads: usize,
}

impl MemoryLimits {
    pub const TOKENS: u64 = 1000;
    pub const LEAST_TOKENS: u64 = 100;
    pub const MOST_TOKENS: u64 = 20_000;
    pub const LINE_CHARS: usize = 200;
    pub const LEAST_LINE_CHARS: usize = 80;
    pub const MOST_LINE_CHARS: usize = 1000;
    pub const DETAILS_CHARS: usize = 4000;
    pub const LEAST_DETAILS_CHARS: usize = 500;
    pub const MOST_DETAILS_CHARS: usize = 50_000;
    pub const SAVES: usize = 10;
    pub const MOST_SAVES: usize = 100;
    pub const READS: usize = 10;
    pub const MOST_READS: usize = 100;

    pub fn from_settings(settings: &Map<String, Value>) -> Self {
        let number = |key: &str| settings.get(key).and_then(Value::as_u64);
        let size = |key: &str, default: usize, least: usize, most: usize| {
            number(key)
                .and_then(|n| usize::try_from(n).ok())
                .map_or(default, |n| n.clamp(least, most))
        };
        MemoryLimits {
            on: settings.get("memories") != Some(&Value::Bool(false)),
            remote: settings.get("memoriesRemote") == Some(&Value::Bool(true)),
            approval: match settings.get("memoryApproval").and_then(Value::as_str) {
                Some("always") => MemoryApproval::Always,
                Some("never") => MemoryApproval::Never,
                _ => MemoryApproval::Outside,
            },
            tokens: number("memoryTokens").map_or(Self::TOKENS, |n| {
                n.clamp(Self::LEAST_TOKENS, Self::MOST_TOKENS)
            }),
            line_chars: size(
                "memoryLineChars",
                Self::LINE_CHARS,
                Self::LEAST_LINE_CHARS,
                Self::MOST_LINE_CHARS,
            ),
            details_chars: size(
                "memoryDetailsChars",
                Self::DETAILS_CHARS,
                Self::LEAST_DETAILS_CHARS,
                Self::MOST_DETAILS_CHARS,
            ),
            saves: size("memorySaves", Self::SAVES, 1, Self::MOST_SAVES),
            reads: size("memoryReads", Self::READS, 1, Self::MOST_READS),
        }
    }
}

impl MemoryLimits {
    /// Limits that refuse nothing, for bringing back what was there.
    pub(super) fn unbounded() -> Self {
        MemoryLimits {
            line_chars: usize::MAX,
            details_chars: usize::MAX,
            ..Self::default()
        }
    }
}

impl Default for MemoryLimits {
    fn default() -> Self {
        Self::from_settings(&Map::new())
    }
}

/// The memories that apply in one place: a project, or everywhere.
#[derive(Clone, Debug, PartialEq)]
pub struct MemoryPlace {
    /// the project's id, and its path from the top ("Work / Loom"); none: everywhere
    pub project: Option<(String, String)>,
    /// by number
    pub memories: Vec<Memory>,
}

const NOT_FOUND: Error = Error::Missing("Memory not found.");

/// A memory's columns, of `memories AS m`. Its chat only while it is there, and not in the bin.
const COLUMNS: &str = "m.id, m.project_id, m.line, m.details,
     (SELECT c.id FROM conversations AS c WHERE c.id = m.conversation AND c.binned IS NULL),
     m.message, m.created, m.updated, m.removed";

fn memory_row(row: &Row<'_>) -> rusqlite::Result<Memory> {
    Ok(Memory {
        id: row.get(0)?,
        project_id: row.get(1)?,
        line: row.get(2)?,
        details: row.get(3)?,
        conversation: row.get(4)?,
        message: row.get(5)?,
        created: row.get(6)?,
        updated: row.get(7)?,
        removed: row.get(8)?,
    })
}

impl Store {
    /// The memories in use, by number, and those removed, the latest first.
    pub fn memories(&self) -> Result<(Vec<Memory>, Vec<Memory>)> {
        let db = self.connect()?;
        let read = |filter: &str| -> Result<Vec<Memory>> {
            Ok(db
                .prepare(&format!(
                    "SELECT {COLUMNS} FROM memories AS m WHERE {filter}"
                ))?
                .query_map([], memory_row)?
                .collect::<rusqlite::Result<_>>()?)
        };
        Ok((
            read("m.removed IS NULL ORDER BY m.id")?,
            read("m.removed IS NOT NULL ORDER BY m.removed DESC, m.id DESC")?,
        ))
    }

    /// Adds a memory the user wrote.
    pub fn add_memory(&self, text: MemoryText, limits: MemoryLimits) -> Result<Memory> {
        self.changing_memories(|tx| {
            let id = Self::insert_memory(tx, text.tidy(), None, limits)?;
            Self::memory_there(tx, id)
        })
    }

    /// Changes a memory in use as the user edited it. What the model's earlier changes to it
    /// kept of its text goes: those can't be undone any more.
    pub fn edit_memory(&self, id: i64, text: MemoryText, limits: MemoryLimits) -> Result<Memory> {
        self.changing_memories(|tx| {
            let was = Self::memory_in_use(tx, id)?;
            let text = text.tidy();
            if was.text() != text {
                Self::write_memory(tx, &was, &text, limits)?;
                Self::forget_changed_text(tx, id)?;
            }
            Self::memory_there(tx, id)
        })
    }

    /// Removes a memory at time `now`: it waits in the list of those removed.
    pub fn remove_memory(&self, id: i64, now: i64) -> Result<()> {
        self.changing_memories(|tx| {
            Self::memory_in_use(tx, id)?;
            Self::mark_removed(tx, id, now)
        })
    }

    /// Takes a memory back into use from the list of those removed.
    pub fn restore_memory(&self, id: i64) -> Result<Memory> {
        self.changing_memories(|tx| {
            if Self::memory_there(tx, id)?.removed.is_some() {
                Self::mark_in_use(tx, id)?;
            }
            Self::memory_there(tx, id)
        })
    }

    /// Deletes a removed memory for good, and what its changes kept of it.
    pub fn delete_memory(&self, id: i64) -> Result<()> {
        let deleted = self.connect()?.execute(
            "DELETE FROM memories WHERE id = ?1 AND removed IS NOT NULL",
            [id],
        )?;
        if deleted == 0 { Err(NOT_FOUND) } else { Ok(()) }
    }

    /// Deletes for good the memories removed at or before `before`.
    pub fn purge_memories(&self, before: i64) -> Result<()> {
        self.connect()?.execute(
            "DELETE FROM memories WHERE removed IS NOT NULL AND removed <= ?1",
            [before],
        )?;
        Ok(())
    }

    /// The memories a chat may see, by the place they apply in: those of its project first, then
    /// of the projects above it, the nearest first, then those that apply everywhere.
    pub fn memories_for(&self, conversation: &str) -> Result<Vec<MemoryPlace>> {
        Self::memories_of_chat(&self.connect()?, conversation)
    }

    pub(super) fn memories_of_chat(
        db: &Connection,
        conversation: &str,
    ) -> Result<Vec<MemoryPlace>> {
        let project = Self::project_of_chat(db, conversation)?;
        Self::memories_under(db, project.as_deref())
    }

    /// Those a chat in `project` sees; with none, a chat in no project.
    pub fn memories_in(&self, project: Option<&str>) -> Result<Vec<MemoryPlace>> {
        Self::memories_under(&self.connect()?, project)
    }

    fn memories_under(db: &Connection, project: Option<&str>) -> Result<Vec<MemoryPlace>> {
        let chain = match project {
            Some(project) => ancestry(db, project)?,
            None => Vec::new(),
        };
        let mut names = Vec::with_capacity(chain.len());
        for id in &chain {
            names.push(
                db.query_row("SELECT name FROM projects WHERE id = ?1", [id], |row| {
                    row.get::<_, String>(0)
                })?,
            );
        }
        let mut stmt = db.prepare(&format!(
            "SELECT {COLUMNS} FROM memories AS m
             WHERE m.removed IS NULL AND m.project_id IS ?1 ORDER BY m.id"
        ))?;
        let mut of = |project: Option<&str>| -> Result<Vec<Memory>> {
            Ok(stmt
                .query_map([project], memory_row)?
                .collect::<rusqlite::Result<_>>()?)
        };
        let mut places = Vec::with_capacity(chain.len() + 1);
        for (at, id) in chain.iter().enumerate() {
            let path: Vec<&str> = names[at..].iter().rev().map(String::as_str).collect();
            places.push(MemoryPlace {
                project: Some((id.clone(), path.join(" / "))),
                memories: of(Some(id))?,
            });
        }
        places.push(MemoryPlace {
            project: None,
            memories: of(None)?,
        });
        Ok(places)
    }

    /// The project a chat is in; none for a chat that isn't there.
    pub(super) fn project_of_chat(db: &Connection, conversation: &str) -> Result<Option<String>> {
        let project: Option<Option<String>> = db
            .query_row(
                "SELECT project_id FROM conversations WHERE id = ?1",
                [conversation],
                |row| row.get(0),
            )
            .optional()?;
        Ok(project.flatten())
    }

    /// The memories a chat may see that a search finds, the best first: by any word of the line
    /// or the details, or the start of one; all the words first, any of them when none has all.
    /// Without words, every one it may see, the latest changed first.
    pub fn search_memories(&self, conversation: &str, query: &str) -> Result<Vec<Memory>> {
        let db = self.connect()?;
        let mut seen: Vec<Memory> = Self::memories_of_chat(&db, conversation)?
            .into_iter()
            .flat_map(|place| place.memories)
            .collect();
        let (Some(all), Some(any)) = (match_query(query, true), match_query(query, false)) else {
            seen.sort_by_key(|memory| std::cmp::Reverse((memory.updated, memory.id)));
            return Ok(seen);
        };
        let mut stmt = db.prepare(
            "SELECT rowid FROM memories_text WHERE memories_text MATCH ?1 ORDER BY rank",
        )?;
        for query in [all, any] {
            let ids: Vec<i64> = stmt
                .query_map([query], |row| row.get(0))?
                .collect::<rusqlite::Result<_>>()?;
            let found: Vec<Memory> = ids
                .iter()
                .filter_map(|id| seen.iter().find(|memory| memory.id == *id).cloned())
                .collect();
            if !found.is_empty() {
                return Ok(found);
            }
        }
        Ok(Vec::new())
    }

    /// Whether the conversation is given memories, as it's kept: it is, unless turned off.
    pub fn remembers(&self, id: &str) -> Result<bool> {
        let kept: Option<Option<bool>> = self
            .connect()?
            .query_row(
                "SELECT memories FROM conversations WHERE id = ?1",
                [id],
                |row| row.get(0),
            )
            .optional()?;
        Ok(kept.flatten().unwrap_or(true))
    }

    /// Removes, at time `now`, the memories of a project and of those inside it, before they are
    /// deleted: restored, each applies everywhere. Changes to them that wait are dropped.
    pub(super) fn remove_project_memories(tx: &Connection, id: &str, now: i64) -> Result<()> {
        for (project, _) in subtree(tx, id)? {
            Self::drop_waiting_in_project(tx, &project)?;
            tx.execute(
                "DELETE FROM memories_text WHERE rowid IN
                     (SELECT id FROM memories WHERE project_id = ?1)",
                [&project],
            )?;
            tx.execute(
                "UPDATE memories SET removed = COALESCE(removed, ?2), project_id = NULL
                 WHERE project_id = ?1",
                params![project, now],
            )?;
        }
        Self::drop_memory_snapshots(tx)
    }

    /// Makes a change of the user's to the memories: every chat is given them anew.
    pub(super) fn changing_memories<T>(
        &self,
        change: impl FnOnce(&Connection) -> Result<T>,
    ) -> Result<T> {
        let mut db = self.connect()?;
        let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let changed = change(&tx)?;
        Self::drop_memory_snapshots(&tx)?;
        tx.commit()?;
        Ok(changed)
    }

    pub(super) fn memory_there(db: &Connection, id: i64) -> Result<Memory> {
        db.query_row(
            &format!("SELECT {COLUMNS} FROM memories AS m WHERE m.id = ?1"),
            [id],
            memory_row,
        )
        .optional()?
        .ok_or(NOT_FOUND)
    }

    pub(super) fn memory_in_use(db: &Connection, id: i64) -> Result<Memory> {
        let memory = Self::memory_there(db, id)?;
        match memory.removed {
            None => Ok(memory),
            Some(_) => Err(Error::Missing("That memory was removed.")),
        }
    }

    /// Adds a memory, `from` a chat and its reply when the model saved it. Answers its number.
    pub(super) fn insert_memory(
        tx: &Connection,
        text: MemoryText,
        from: Option<(&str, &str)>,
        limits: MemoryLimits,
    ) -> Result<i64> {
        text.check(None, limits)?;
        Self::check_project(tx, &text)?;
        let now = now_ms();
        tx.execute(
            "INSERT INTO memories (project_id, line, details, conversation, message, created, updated)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?6)",
            params![
                text.project_id,
                text.line,
                text.details,
                from.map(|(conversation, _)| conversation),
                from.map(|(_, message)| message),
                now
            ],
        )?;
        let id = tx.last_insert_rowid();
        Self::index_memory(tx, id)?;
        Ok(id)
    }

    /// Writes `text` over the memory `was`.
    pub(super) fn write_memory(
        tx: &Connection,
        was: &Memory,
        text: &MemoryText,
        limits: MemoryLimits,
    ) -> Result<()> {
        text.check(Some(&was.text()), limits)?;
        Self::check_project(tx, text)?;
        tx.execute(
            "UPDATE memories SET project_id = ?2, line = ?3, details = ?4, updated = ?5
             WHERE id = ?1",
            params![was.id, text.project_id, text.line, text.details, now_ms()],
        )?;
        Self::index_memory(tx, was.id)
    }

    fn check_project(db: &Connection, text: &MemoryText) -> Result<()> {
        match &text.project_id {
            Some(project) => ancestry(db, project).map(drop),
            None => Ok(()),
        }
    }

    pub(super) fn mark_removed(tx: &Connection, id: i64, now: i64) -> Result<()> {
        tx.execute(
            "UPDATE memories SET removed = ?2 WHERE id = ?1",
            params![id, now],
        )?;
        Self::index_memory(tx, id)
    }

    pub(super) fn mark_in_use(tx: &Connection, id: i64) -> Result<()> {
        tx.execute("UPDATE memories SET removed = NULL WHERE id = ?1", [id])?;
        Self::index_memory(tx, id)
    }

    /// Writes what a search reads of a memory: nothing of one removed.
    fn index_memory(tx: &Connection, id: i64) -> Result<()> {
        tx.execute("DELETE FROM memories_text WHERE rowid = ?1", [id])?;
        tx.execute(
            "INSERT INTO memories_text (rowid, line, details)
             SELECT id, line, details FROM memories WHERE id = ?1 AND removed IS NULL",
            [id],
        )?;
        Ok(())
    }
}

#[cfg(test)]
pub(super) mod tests {
    use serde_json::json;

    use super::super::conversations::tests::chat;
    use super::*;

    pub(crate) fn text(line: &str, project: Option<&str>) -> MemoryText {
        MemoryText {
            line: line.into(),
            details: String::new(),
            project_id: project.map(str::to_owned),
        }
    }

    fn lines(memories: &[Memory]) -> Vec<&str> {
        memories.iter().map(|m| m.line.as_str()).collect()
    }

    #[test]
    fn the_limits_are_settings_within_bounds() {
        let of = |settings: Value| MemoryLimits::from_settings(settings.as_object().unwrap());
        let default = MemoryLimits::default();
        assert!(default.on && !default.remote);
        assert_eq!(default.approval, MemoryApproval::Outside);
        assert_eq!(default.tokens, 1000);
        let set = of(json!({
            "memories": false, "memoriesRemote": true, "memoryApproval": "always",
            "memoryTokens": 5, "memoryLineChars": 9999, "memorySaves": 0, "memoryReads": "many",
        }));
        assert!(!set.on && set.remote);
        assert_eq!(set.approval, MemoryApproval::Always);
        assert_eq!(set.tokens, MemoryLimits::LEAST_TOKENS);
        assert_eq!(set.line_chars, MemoryLimits::MOST_LINE_CHARS);
        assert_eq!(set.saves, 1);
        assert_eq!(set.reads, MemoryLimits::READS);
    }

    #[test]
    fn a_memory_is_added_edited_removed_restored_and_deleted_for_good() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::open(dir.path()).unwrap();
        let limits = MemoryLimits::default();
        let first = store
            .add_memory(text("  Writes\n Swedish  at home ", None), limits)
            .unwrap();
        assert_eq!(first.line, "Writes Swedish at home");
        assert!(matches!(
            store.add_memory(text("  ", None), limits),
            Err(Error::Invalid(_))
        ));
        assert!(matches!(
            store.add_memory(text(&"x".repeat(201), None), limits),
            Err(Error::Invalid(_))
        ));
        assert!(matches!(
            store.add_memory(text("In a project gone", Some("gone")), limits),
            Err(Error::Missing(_))
        ));

        let edited = store
            .edit_memory(first.id, text("Writes Swedish", None), limits)
            .unwrap();
        assert_eq!(edited.line, "Writes Swedish");

        store.remove_memory(first.id, 10).unwrap();
        let (used, removed) = store.memories().unwrap();
        assert!(used.is_empty());
        assert_eq!(lines(&removed), ["Writes Swedish"]);
        assert!(
            store
                .edit_memory(first.id, text("x", None), limits)
                .is_err()
        );
        store.restore_memory(first.id).unwrap();
        // one in use can't be deleted for good
        assert!(store.delete_memory(first.id).is_err());
        store.remove_memory(first.id, 10).unwrap();
        store.purge_memories(9).unwrap();
        assert_eq!(store.memories().unwrap().1.len(), 1);
        store.purge_memories(10).unwrap();
        assert!(store.memories().unwrap().1.is_empty());
        // its number isn't used again
        let next = store.add_memory(text("Another", None), limits).unwrap();
        assert!(next.id > first.id);
    }

    #[test]
    fn a_limit_lowered_since_leaves_what_is_there() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::open(dir.path()).unwrap();
        let long = "x".repeat(180);
        let kept = store
            .add_memory(text(&long, None), MemoryLimits::default())
            .unwrap();
        let less = MemoryLimits {
            line_chars: 80,
            ..MemoryLimits::default()
        };
        let mut edit = text(&long, None);
        edit.details = "More".into();
        assert_eq!(
            store.edit_memory(kept.id, edit, less).unwrap().details,
            "More"
        );
        let other = text(&"y".repeat(81), None);
        assert!(store.edit_memory(kept.id, other, less).is_err());
    }

    #[test]
    fn a_chat_sees_its_projects_memories_and_the_parents_never_a_siblings() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::open(dir.path()).unwrap();
        let limits = MemoryLimits::default();
        store.save_project("work", "Work", None).unwrap();
        store.save_project("loom", "Loom", Some("work")).unwrap();
        store
            .save_project("nektar", "Nektar", Some("work"))
            .unwrap();
        for (line, project) in [
            ("Speaks Swedish", None),
            ("Work is remote", Some("work")),
            ("Loom uses OTLP", Some("loom")),
            ("Nektar is in Rust", Some("nektar")),
        ] {
            store.add_memory(text(line, project), limits).unwrap();
        }
        store.save_conversation(chat("a"), true).unwrap();
        let seen = |store: &Store| -> Vec<(Option<String>, Vec<String>)> {
            store
                .memories_for("a")
                .unwrap()
                .into_iter()
                .map(|place| {
                    let lines = place.memories.into_iter().map(|m| m.line).collect();
                    (place.project.map(|(_, path)| path), lines)
                })
                .collect()
        };
        assert_eq!(seen(&store), [(None, vec!["Speaks Swedish".to_owned()])]);
        store.move_conversation("a", Some("loom")).unwrap();
        assert_eq!(
            seen(&store),
            [
                (
                    Some("Work / Loom".into()),
                    vec!["Loom uses OTLP".to_owned()]
                ),
                (Some("Work".into()), vec!["Work is remote".to_owned()]),
                (None, vec!["Speaks Swedish".to_owned()]),
            ]
        );
        // a search finds only those too
        let found = |query: &str| -> Vec<String> {
            let found = store.search_memories("a", query).unwrap();
            found.into_iter().map(|m| m.line).collect()
        };
        assert_eq!(found("swed"), ["Speaks Swedish"]);
        assert_eq!(found("loom rust"), ["Loom uses OTLP"]);
        assert!(found("nektar").is_empty());
        assert_eq!(found("").len(), 3);
    }

    #[test]
    fn deleting_a_project_removes_its_memories_and_one_restored_applies_everywhere() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::open(dir.path()).unwrap();
        let limits = MemoryLimits::default();
        store.save_project("work", "Work", None).unwrap();
        store.save_project("loom", "Loom", Some("work")).unwrap();
        store.add_memory(text("Everywhere", None), limits).unwrap();
        let deep = store
            .add_memory(text("Loom uses OTLP", Some("loom")), limits)
            .unwrap();
        let earlier = store
            .add_memory(text("Removed before", Some("work")), limits)
            .unwrap();
        store.remove_memory(earlier.id, 3).unwrap();
        store.delete_project("work", 10, |_| false).unwrap();
        let (used, removed) = store.memories().unwrap();
        assert_eq!(lines(&used), ["Everywhere"]);
        assert_eq!(lines(&removed), ["Loom uses OTLP", "Removed before"]);
        assert_eq!(
            (removed[0].removed, removed[1].removed),
            (Some(10), Some(3))
        );
        assert!(store.search_memories("a", "otlp").unwrap().is_empty());
        let back = store.restore_memory(deep.id).unwrap();
        assert_eq!(back.project_id, None);
        assert_eq!(store.search_memories("a", "otlp").unwrap().len(), 1);
    }
}
