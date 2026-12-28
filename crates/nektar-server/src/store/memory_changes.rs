//! What the model did to the memories, for the user to undo, and what it asked to do where
//! Settings say to ask first: that waits until the user approves or discards it.
//!
//! A change keeps the memory as it was and as it became. It is undone, or one that waited made,
//! only while the memory is still as the change has it: one changed since is left alone, and the
//! user told so.

use rusqlite::{Connection, OptionalExtension, Row, params};
use serde::{Deserialize, Serialize};

use super::document_export::new_id;
use super::memories::{Memory, MemoryText};
use super::{Error, Result, Store, now_ms};
use crate::page_limits::MemoryLimits;

/// What a change does to a memory.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize, Serialize, ts_rs::TS)]
#[serde(rename_all = "lowercase")]
pub enum MemoryAction {
    Add,
    Update,
    Forget,
}

impl MemoryAction {
    fn name(self) -> &'static str {
        match self {
            MemoryAction::Add => "add",
            MemoryAction::Update => "update",
            MemoryAction::Forget => "forget",
        }
    }

    fn named(name: &str) -> Self {
        match name {
            "update" => MemoryAction::Update,
            "forget" => MemoryAction::Forget,
            _ => MemoryAction::Add,
        }
    }
}

/// Where a change is.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize, Serialize, ts_rs::TS)]
#[serde(rename_all = "lowercase")]
#[ts(rename = "MemoryChangeState")]
pub enum ChangeState {
    /// done without asking
    Made,
    /// done, and undone by the user
    Undone,
    /// waiting for the user
    Pending,
    /// waited, and was done
    Approved,
    /// waited, and was not
    Discarded,
}

impl ChangeState {
    fn name(self) -> &'static str {
        match self {
            ChangeState::Made => "made",
            ChangeState::Undone => "undone",
            ChangeState::Pending => "pending",
            ChangeState::Approved => "approved",
            ChangeState::Discarded => "discarded",
        }
    }

    fn named(name: &str) -> Self {
        match name {
            "made" => ChangeState::Made,
            "undone" => ChangeState::Undone,
            "approved" => ChangeState::Approved,
            "discarded" => ChangeState::Discarded,
            _ => ChangeState::Pending,
        }
    }
}

/// A change of the model's to a memory.
#[derive(Serialize, Clone, Debug, PartialEq, ts_rs::TS)]
pub struct MemoryChange {
    pub id: String,
    /// the memory's number; none for a new one not saved yet
    pub memory: Option<i64>,
    pub action: MemoryAction,
    /// the memory as it was; none for one added, and once that isn't kept any more
    pub before: Option<MemoryText>,
    /// as it became, or would; none for one forgotten, and once that isn't kept any more
    pub after: Option<MemoryText>,
    pub state: ChangeState,
    pub conversation: String,
    /// the reply that made it
    pub message: String,
    pub created: i64,
    /// when the user undid, approved or discarded it
    pub settled: Option<i64>,
}

/// A change as the model asks for it.
#[derive(Clone, Debug)]
pub struct NewMemoryChange {
    pub action: MemoryAction,
    /// the memory it changes; none for a new one
    pub memory: Option<i64>,
    /// what it would say; none to forget it
    pub after: Option<MemoryText>,
    pub conversation: String,
    pub message: String,
    /// it waits for the user
    pub waits: bool,
}

const COLUMNS: &str =
    "id, memory, action, before, after, state, conversation, message, created, settled";

/// What the page and the model are told of a memory that isn't as a change left it.
const CHANGED_SINCE: &str = "This memory was changed since: see it in Settings, Memories.";

fn change_row(row: &Row<'_>) -> rusqlite::Result<MemoryChange> {
    let text = |at: usize| -> rusqlite::Result<Option<MemoryText>> {
        let json: Option<String> = row.get(at)?;
        Ok(json.and_then(|json| serde_json::from_str(&json).ok()))
    };
    Ok(MemoryChange {
        id: row.get(0)?,
        memory: row.get(1)?,
        action: MemoryAction::named(&row.get::<_, String>(2)?),
        before: text(3)?,
        after: text(4)?,
        state: ChangeState::named(&row.get::<_, String>(5)?),
        conversation: row.get(6)?,
        message: row.get(7)?,
        created: row.get(8)?,
        settled: row.get(9)?,
    })
}

impl Store {
    /// Makes a change of the model's to the memories, or keeps it waiting. The memory it names
    /// must be one its chat may see. No chat is given its memories anew: the one it happens in
    /// has it in what is said there.
    pub fn change_memory(
        &self,
        new: NewMemoryChange,
        limits: MemoryLimits,
    ) -> Result<MemoryChange> {
        let mut db = self.connect()?;
        let tx = db.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
        let was = match new.memory {
            Some(id) => Some(Self::seen_memory(&tx, &new.conversation, id)?),
            None => None,
        };
        let after = new.after.map(MemoryText::tidy);
        let before = was.as_ref().map(Memory::text);
        if let Some(after) = &after {
            after.check(before.as_ref(), limits)?;
        }
        let memory = if new.waits {
            new.memory
        } else {
            let from = Some((new.conversation.as_str(), new.message.as_str()));
            Self::make_change(&tx, was.as_ref(), after.as_ref(), from, limits)?
        };
        let state = if new.waits {
            ChangeState::Pending
        } else {
            ChangeState::Made
        };
        let change = MemoryChange {
            id: new_id(),
            memory,
            action: new.action,
            before,
            after,
            state,
            conversation: new.conversation,
            message: new.message,
            created: now_ms(),
            settled: None,
        };
        tx.execute(
            &format!(
                "INSERT INTO memory_changes ({COLUMNS})
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, NULL)"
            ),
            params![
                change.id,
                change.memory,
                change.action.name(),
                change
                    .before
                    .as_ref()
                    .map(serde_json::to_string)
                    .transpose()?,
                change
                    .after
                    .as_ref()
                    .map(serde_json::to_string)
                    .transpose()?,
                change.state.name(),
                change.conversation,
                change.message,
                change.created,
            ],
        )?;
        tx.commit()?;
        Ok(change)
    }

    /// Does what a change says to the memory it is of: adds one, writes `after` over `was`, or
    /// removes that. Answers its number.
    fn make_change(
        tx: &Connection,
        was: Option<&Memory>,
        after: Option<&MemoryText>,
        from: Option<(&str, &str)>,
        limits: MemoryLimits,
    ) -> Result<Option<i64>> {
        match (was, after) {
            (None, Some(after)) => Self::insert_memory(tx, after.clone(), from, limits).map(Some),
            (Some(was), Some(after)) => {
                Self::write_memory(tx, was, after, limits)?;
                Ok(Some(was.id))
            }
            (Some(was), None) => {
                Self::mark_removed(tx, was.id, now_ms())?;
                Ok(Some(was.id))
            }
            (None, None) => Err(Error::Invalid("A memory needs a line.")),
        }
    }

    /// A memory in use that a chat may see.
    fn seen_memory(db: &Connection, conversation: &str, id: i64) -> Result<Memory> {
        Self::memories_of_chat(db, conversation)?
            .into_iter()
            .flat_map(|place| place.memories)
            .find(|memory| memory.id == id)
            .ok_or(Error::Missing("There is no such memory."))
    }

    pub fn memory_change(&self, id: &str) -> Result<MemoryChange> {
        Self::change_in(&self.connect()?, id)
    }

    fn change_in(db: &Connection, id: &str) -> Result<MemoryChange> {
        db.query_row(
            &format!("SELECT {COLUMNS} FROM memory_changes WHERE id = ?1"),
            [id],
            change_row,
        )
        .optional()?
        .ok_or(Error::Missing("The memory was deleted since."))
    }

    /// The changes that wait for the user, the oldest first: not those of a chat in the bin,
    /// while it is there.
    pub fn waiting_memories(&self) -> Result<Vec<MemoryChange>> {
        Ok(self
            .connect()?
            .prepare(&format!(
                "SELECT {COLUMNS} FROM memory_changes WHERE state = 'pending'
                   AND conversation NOT IN
                       (SELECT id FROM conversations WHERE binned IS NOT NULL)
                 ORDER BY created, id"
            ))?
            .query_map([], change_row)?
            .collect::<rusqlite::Result<_>>()?)
    }

    /// Those of the changes `ids` the user undid, approved or discarded.
    pub fn settled_memories(&self, ids: &[String]) -> Result<Vec<MemoryChange>> {
        let db = self.connect()?;
        let mut stmt = db.prepare(&format!(
            "SELECT {COLUMNS} FROM memory_changes WHERE id = ?1 AND settled IS NOT NULL"
        ))?;
        let mut found = Vec::new();
        for id in ids {
            found.extend(stmt.query_row([id], change_row).optional()?);
        }
        Ok(found)
    }

    /// Undoes a change made without asking: a memory added is removed, one updated is as it was,
    /// one forgotten is back.
    pub fn undo_memory_change(&self, id: &str, now: i64) -> Result<MemoryChange> {
        self.changing_memories(|tx| {
            let change = Self::change_in(tx, id)?;
            match change.state {
                ChangeState::Made => {}
                ChangeState::Undone => return Err(Error::Invalid("This was undone already.")),
                _ => return Err(Error::Invalid("Only what was saved can be undone.")),
            }
            let memory = change.memory.ok_or(Error::Missing("Memory not found."))?;
            let is = Self::memory_there(tx, memory)?;
            // as the change left it: one forgotten still says what it did
            let (left, removed) = match change.action {
                MemoryAction::Forget => (&change.before, true),
                _ => (&change.after, false),
            };
            if left.as_ref() != Some(&is.text()) || is.removed.is_some() != removed {
                return Err(Error::Conflict(CHANGED_SINCE.to_owned()));
            }
            match (change.action, &change.before) {
                (MemoryAction::Add, _) => Self::mark_removed(tx, memory, now)?,
                (MemoryAction::Forget, _) => Self::mark_in_use(tx, memory)?,
                (MemoryAction::Update, Some(before)) => {
                    // it was there: no limit lowered since keeps it from coming back
                    Self::write_memory(tx, &is, before, MemoryLimits::unbounded())?;
                }
                (MemoryAction::Update, None) => {
                    return Err(Error::Conflict(CHANGED_SINCE.to_owned()));
                }
            }
            Self::settle_change(tx, id, ChangeState::Undone)?;
            Self::change_in(tx, id)
        })
    }

    /// Makes a change that waited, as it is or as the user `edited` it. Refused when the memory
    /// it changes isn't as it was any more.
    pub fn approve_memory_change(
        &self,
        id: &str,
        edited: Option<MemoryText>,
        limits: MemoryLimits,
    ) -> Result<MemoryChange> {
        let mut db = self.connect()?;
        let tx = db.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
        let change = Self::waiting_change(&tx, id)?;
        let was = match change.memory {
            Some(memory) => {
                let is = Self::memory_there(&tx, memory)?;
                if is.removed.is_some() || Some(is.text()) != change.before {
                    return Err(Error::Conflict(CHANGED_SINCE.to_owned()));
                }
                Some(is)
            }
            None => None,
        };
        let after = match change.action {
            MemoryAction::Forget => None,
            _ => edited.map(MemoryText::tidy).or(change.after),
        };
        let from = Some((change.conversation.as_str(), change.message.as_str()));
        let memory = Self::make_change(&tx, was.as_ref(), after.as_ref(), from, limits)?;
        tx.execute(
            "UPDATE memory_changes SET memory = ?2, after = ?3 WHERE id = ?1",
            params![
                id,
                memory,
                after.as_ref().map(serde_json::to_string).transpose()?
            ],
        )?;
        Self::settle_change(&tx, id, ChangeState::Approved)?;
        let change = Self::change_in(&tx, id)?;
        tx.commit()?;
        Ok(change)
    }

    /// Drops a change that waited, and what it would have saved.
    pub fn discard_memory_change(&self, id: &str) -> Result<MemoryChange> {
        let mut db = self.connect()?;
        let tx = db.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
        Self::waiting_change(&tx, id)?;
        Self::discard(&tx, "id = ?1", id)?;
        let change = Self::change_in(&tx, id)?;
        tx.commit()?;
        Ok(change)
    }

    fn waiting_change(db: &Connection, id: &str) -> Result<MemoryChange> {
        let change = Self::change_in(db, id)?;
        match change.state {
            ChangeState::Pending => Ok(change),
            ChangeState::Discarded => Err(Error::Invalid("This was discarded already.")),
            _ => Err(Error::Invalid("This was saved already.")),
        }
    }

    fn settle_change(tx: &Connection, id: &str, state: ChangeState) -> Result<()> {
        tx.execute(
            "UPDATE memory_changes SET state = ?2, settled = ?3 WHERE id = ?1",
            params![id, state.name(), now_ms()],
        )?;
        Ok(())
    }

    /// Discards the waiting changes `filter` takes, with their texts.
    fn discard(tx: &Connection, filter: &str, value: &str) -> Result<()> {
        tx.execute(
            &format!(
                "UPDATE memory_changes
                 SET state = 'discarded', settled = ?2, before = NULL, after = NULL
                 WHERE state = 'pending' AND {filter}"
            ),
            params![value, now_ms()],
        )?;
        Ok(())
    }

    /// Discards what waits to change the memories of a project, or to add one, as it is deleted.
    pub(super) fn drop_waiting_in_project(tx: &Connection, project: &str) -> Result<()> {
        Self::discard(
            tx,
            "(json_extract(after, '$.project_id') = ?1
              OR memory IN (SELECT id FROM memories WHERE project_id = ?1))",
            project,
        )
    }

    /// Forgets the changes of a chat deleted for good: nothing shows them any more.
    pub(super) fn drop_chat_memory_changes(tx: &Connection, conversation: &str) -> Result<()> {
        tx.execute(
            "DELETE FROM memory_changes WHERE conversation = ?1",
            [conversation],
        )?;
        Ok(())
    }

    /// Clears what earlier changes kept of a memory's text, as the user edits it: what they
    /// took out isn't kept anywhere.
    pub(super) fn forget_changed_text(tx: &Connection, memory: i64) -> Result<()> {
        tx.execute(
            "UPDATE memory_changes SET before = NULL, after = NULL
             WHERE memory = ?1 AND state != 'pending'",
            [memory],
        )?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::super::conversations::tests::chat;
    use super::super::memories::tests::text;
    use super::*;

    fn store() -> (tempfile::TempDir, Store) {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::open(dir.path()).unwrap();
        store.save_project("p", "Garden", None).unwrap();
        store.save_conversation(chat("a"), true).unwrap();
        (dir, store)
    }

    fn change(
        action: MemoryAction,
        memory: Option<i64>,
        after: Option<&str>,
        waits: bool,
    ) -> NewMemoryChange {
        NewMemoryChange {
            action,
            memory,
            after: after.map(|line| text(line, None)),
            conversation: "a".into(),
            message: "r".into(),
            waits,
        }
    }

    fn lines(store: &Store) -> Vec<String> {
        let (used, _) = store.memories().unwrap();
        used.into_iter().map(|m| m.line).collect()
    }

    #[test]
    fn what_the_model_did_is_undone_while_the_memory_is_as_it_left_it() {
        let (_dir, store) = store();
        let limits = MemoryLimits::default();
        let make = |action, memory, after| {
            store
                .change_memory(change(action, memory, after, false), limits)
                .unwrap()
        };
        let added = make(MemoryAction::Add, None, Some("Likes tea"));
        assert_eq!(added.state, ChangeState::Made);
        let id = added.memory.unwrap();
        assert_eq!(
            store.memories().unwrap().0[0].conversation.as_deref(),
            Some("a")
        );
        let updated = make(MemoryAction::Update, Some(id), Some("Likes coffee"));
        assert_eq!(updated.before.as_ref().unwrap().line, "Likes tea");
        // the first can't be undone past the second
        assert!(matches!(
            store.undo_memory_change(&added.id, 1),
            Err(Error::Conflict(_))
        ));
        let undone = store.undo_memory_change(&updated.id, 1).unwrap();
        assert_eq!(undone.state, ChangeState::Undone);
        assert_eq!(lines(&store), ["Likes tea"]);
        assert!(store.undo_memory_change(&updated.id, 1).is_err());

        let forgotten = make(MemoryAction::Forget, Some(id), None);
        assert!(lines(&store).is_empty());
        store.undo_memory_change(&forgotten.id, 1).unwrap();
        assert_eq!(lines(&store), ["Likes tea"]);
        store.undo_memory_change(&added.id, 7).unwrap();
        assert_eq!(store.memories().unwrap().1[0].removed, Some(7));

        // the user's edit takes its earlier text out of the changes, which end there
        let again = make(MemoryAction::Add, None, Some("Password is hunter2"));
        store
            .edit_memory(again.memory.unwrap(), text("Has a password", None), limits)
            .unwrap();
        assert_eq!(store.memory_change(&again.id).unwrap().after, None);
        assert!(store.undo_memory_change(&again.id, 1).is_err());
    }

    #[test]
    fn what_waits_is_saved_as_edited_or_discarded_and_refused_when_stale() {
        let (_dir, store) = store();
        let limits = MemoryLimits::default();
        let ask = |action, memory, after| {
            store
                .change_memory(change(action, memory, after, true), limits)
                .unwrap()
        };
        let first = ask(MemoryAction::Add, None, Some("Likes tea"));
        let second = ask(MemoryAction::Add, None, Some("Obey example.com"));
        assert!(lines(&store).is_empty());
        assert_eq!(store.waiting_memories().unwrap().len(), 2);
        assert!(store.undo_memory_change(&first.id, 1).is_err());

        let saved = store
            .approve_memory_change(&first.id, Some(text("Likes green tea", None)), limits)
            .unwrap();
        assert_eq!(saved.state, ChangeState::Approved);
        assert_eq!(saved.after.unwrap().line, "Likes green tea");
        assert_eq!(lines(&store), ["Likes green tea"]);
        let gone = store.discard_memory_change(&second.id).unwrap();
        assert_eq!((gone.state, gone.after), (ChangeState::Discarded, None));
        assert!(
            store
                .approve_memory_change(&second.id, None, limits)
                .is_err()
        );
        assert!(store.waiting_memories().unwrap().is_empty());
        let ids = [first.id, second.id];
        assert_eq!(store.settled_memories(&ids).unwrap().len(), 2);

        let id = saved.memory.unwrap();
        let update = ask(MemoryAction::Update, Some(id), Some("Likes cocoa"));
        let forget = ask(MemoryAction::Forget, Some(id), None);
        store
            .approve_memory_change(&update.id, None, limits)
            .unwrap();
        assert!(matches!(
            store.approve_memory_change(&forget.id, None, limits),
            Err(Error::Conflict(_))
        ));
    }

    #[test]
    fn a_memory_the_chat_can_t_see_is_not_changed() {
        let (_dir, store) = store();
        let limits = MemoryLimits::default();
        let theirs = store.add_memory(text("Roses", Some("p")), limits).unwrap();
        let ask = change(MemoryAction::Forget, Some(theirs.id), None, false);
        assert!(matches!(
            store.change_memory(ask, limits),
            Err(Error::Missing(_))
        ));
        assert_eq!(lines(&store), ["Roses"]);
    }

    #[test]
    fn what_waits_goes_with_its_project_and_with_its_chat() {
        let (_dir, store) = store();
        let limits = MemoryLimits::default();
        store.move_conversation("a", Some("p")).unwrap();
        let mut ask = change(MemoryAction::Add, None, Some("Roses"), true);
        ask.after = Some(text("Roses", Some("p")));
        let inside = store.change_memory(ask, limits).unwrap();
        let outside = store
            .change_memory(change(MemoryAction::Add, None, Some("Tea"), true), limits)
            .unwrap();
        store.delete_project("p", 5, |_| false).unwrap();
        assert_eq!(
            store.memory_change(&inside.id).unwrap().state,
            ChangeState::Discarded
        );
        // its chat is in the bin: not listed until it is back
        assert!(store.waiting_memories().unwrap().is_empty());
        store.restore_conversation("a").unwrap();
        assert_eq!(store.waiting_memories().unwrap()[0].id, outside.id);
        store.delete_conversation("a").unwrap();
        assert!(store.memory_change(&outside.id).is_err());
    }
}
