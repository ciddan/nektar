//! The memories a chat was given, word for word. They are in its system message, at the start of
//! every request, and a runner reads the whole chat again when that changes: so the text is made
//! once and kept, and what other chats save meanwhile waits until this one is summarized, when
//! it is read again anyway.
//!
//! One is kept by the message the chat's requests begin at (`sent_from`), so a branch goes back
//! to its own, and a new summary, which begins at another, is given them anew. What the user
//! changes drops them all: every chat has it from its next message, and none keeps what the user
//! removed.

use rusqlite::{OptionalExtension, params};

use super::memories::MemoryPlace;
use super::writing::{Reads, Writing};
use super::{Result, Store};

impl Store {
    /// The memories the chat's requests from `message` on are given: as they were, or as `write`
    /// has those it may see now, which is then kept.
    pub fn memory_snapshot(
        &self,
        conversation: &str,
        message: &str,
        write: impl FnOnce(&[MemoryPlace]) -> String,
    ) -> Result<String> {
        let mut db = self.connect()?;
        let tx = db.write()?;
        if let Some(text) = Self::snapshot_in(&tx, conversation, message)? {
            return Ok(text);
        }
        let text = write(&Self::memories_of_chat(&tx, conversation)?);
        tx.execute(
            "INSERT INTO memory_snapshots (conversation_id, message, text) VALUES (?1, ?2, ?3)",
            params![conversation, message, text],
        )?;
        tx.commit()?;
        Ok(text)
    }

    /// The same, without keeping one just made: for counting what a turn would be given.
    pub fn memories_given(
        &self,
        conversation: &str,
        message: Option<&str>,
        write: impl FnOnce(&[MemoryPlace]) -> String,
    ) -> Result<String> {
        let db = self.connect()?;
        let kept = match message {
            Some(message) => Self::snapshot_in(&db, conversation, message)?,
            None => None,
        };
        match kept {
            Some(text) => Ok(text),
            None => Ok(write(&Self::memories_of_chat(&db, conversation)?)),
        }
    }

    fn snapshot_in(db: &Reads, conversation: &str, message: &str) -> Result<Option<String>> {
        Ok(db
            .query_row(
                "SELECT text FROM memory_snapshots WHERE conversation_id = ?1 AND message = ?2",
                [conversation, message],
                |row| row.get(0),
            )
            .optional()?)
    }

    /// Every chat is given its memories anew from its next message.
    pub(super) fn drop_memory_snapshots(db: &Writing<'_>) -> Result<()> {
        db.execute("DELETE FROM memory_snapshots", [])?;
        Ok(())
    }

    /// One chat is: it was moved to another project.
    pub(super) fn drop_chat_memory_snapshots(db: &Writing<'_>, conversation: &str) -> Result<()> {
        db.execute(
            "DELETE FROM memory_snapshots WHERE conversation_id = ?1",
            [conversation],
        )?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::super::conversations::tests::chat;
    use super::super::memories::tests::text;
    use super::*;
    use crate::page_limits::MemoryLimits;

    /// The lines alone, in the order given.
    fn written(places: &[MemoryPlace]) -> String {
        let lines = places.iter().flat_map(|place| &place.memories);
        lines.map(|m| m.line.as_str()).collect::<Vec<_>>().join("|")
    }

    #[test]
    fn a_chat_keeps_what_it_was_given_until_the_user_changes_a_memory_or_moves_it() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::open(dir.path()).unwrap();
        let limits = MemoryLimits::default();
        store.save_project("p", "Garden", None).unwrap();
        store.save_conversation(chat("a"), true).unwrap();
        store.save_conversation(chat("b"), true).unwrap();
        let first = store.add_memory(text("One", None), limits).unwrap();
        let given = |id: &str, message: &str| {
            let one = store.memory_snapshot(id, message, written).unwrap();
            // counting says the same and keeps nothing
            let counted = store.memories_given(id, Some(message), written).unwrap();
            assert_eq!(one, counted);
            one
        };
        assert_eq!(given("a", "q1"), "One");

        // saved without the user: only a request that begins elsewhere has it
        let without_the_user = |memory, from| {
            let mut db = store.connect().unwrap();
            let tx = db.write().unwrap();
            Store::insert_memory(&tx, memory, from, limits).unwrap();
            tx.commit().unwrap();
        };
        without_the_user(text("Two", None), Some(("b", "r")));
        assert_eq!(given("a", "q1"), "One");
        assert_eq!(given("a", "q5"), "One|Two");
        assert_eq!(given("a", "q1"), "One");
        assert_eq!(given("b", "q"), "One|Two");

        store
            .edit_memory(first.id, text("Uno", None), limits)
            .unwrap();
        assert_eq!(given("a", "q1"), "Uno|Two");
        store.remove_memory(first.id, 1).unwrap();
        assert_eq!(given("a", "q1"), "Two");
        store.restore_memory(first.id).unwrap();
        assert_eq!(given("a", "q1"), "Uno|Two");
        assert_eq!(given("b", "q"), "Uno|Two");

        without_the_user(text("Roses", Some("p")), None);
        store.move_conversation("a", Some("p")).unwrap();
        assert_eq!(given("a", "q1"), "Roses|Uno|Two");
        // renaming the project does too, as its name is given
        store.save_project("p", "Allotment", None).unwrap();
        let db = store.connect().unwrap();
        let count = |table: &str| -> i64 {
            db.query_row(&format!("SELECT count(*) FROM {table}"), [], |r| r.get(0))
                .unwrap()
        };
        assert_eq!(count("memory_snapshots"), 0);
        // and they go with the chat
        given("a", "q1");
        store.delete_conversation("a").unwrap();
        assert_eq!(count("memory_snapshots"), 0);
    }
}
