//! The bin: a chat deleted from the list waits here, out of the list, its search, its project,
//! the Files page and the queue, until the user restores it, deletes it for good, empties the
//! bin, or the days Settings give pass. Until then it keeps everything: its messages, draft,
//! files, and the scratch folder, repositories and packages its code had (the caller forgets
//! those once it goes for good).

use rusqlite::{Connection, TransactionBehavior, params};
use serde::Serialize;
use serde_json::{Map, Value};

use super::{Error, Result, Store};

/// How many days a chat waits in the bin before it goes for good: Settings' `binDays`.
pub struct BinDays;

impl BinDays {
    pub const DEFAULT: u64 = 3;
    pub const LEAST: u64 = 1;
    pub const MOST: u64 = 30;
    pub const DAY_MS: i64 = 24 * 60 * 60 * 1000;

    pub fn from_settings(settings: &Map<String, Value>) -> u64 {
        settings
            .get("binDays")
            .and_then(Value::as_u64)
            .map_or(Self::DEFAULT, |days| days.clamp(Self::LEAST, Self::MOST))
    }

    /// The days, in milliseconds.
    pub fn millis(days: u64) -> i64 {
        i64::try_from(days)
            .unwrap_or(i64::MAX)
            .saturating_mul(Self::DAY_MS)
    }
}

/// A chat in the bin, as the page lists it.
#[derive(Serialize, Debug, PartialEq, ts_rs::TS)]
#[serde(rename_all = "camelCase")]
pub struct BinnedChat {
    pub id: String,
    pub title: String,
    pub created: i64,
    pub updated: i64,
    /// its system prompt, as the list has it
    pub prompt_id: Option<String>,
    /// when it went to the bin, in milliseconds
    pub binned: i64,
    /// the project it goes back to when restored: the one it was in, while that is still there
    pub project_id: Option<String>,
}

pub(super) const IN_BIN: Error = Error::Missing("That conversation is in the bin.");
/// A 409: a reply is being written in the chat.
pub(super) fn answering() -> Error {
    Error::Conflict("Nektar is answering in this conversation.".to_owned())
}

impl Store {
    /// Puts a chat in the bin, at time `now`, unless `busy` says a turn is running in it. Its
    /// queued messages are held: restored, they wait for the user to resume them. A chat already
    /// there keeps the time it was binned.
    ///
    /// `busy` is asked with the store's write lock held: a turn begins (`Turns::begin`) before it
    /// writes, and its first write waits for this lock and then refuses a binned chat
    /// ([`Store::refuse_binned`]), so a chat is never binned with a turn starting in it.
    pub fn bin_conversation(&self, id: &str, now: i64, busy: impl Fn(&str) -> bool) -> Result<()> {
        let mut db = self.connect()?;
        let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
        if !Self::has_conversation(&tx, id)? {
            return Err(Error::Missing("Conversation not found."));
        }
        if busy(id) {
            return Err(answering());
        }
        Self::bin_in(&tx, id, now)?;
        tx.commit()?;
        Ok(())
    }

    /// Puts a chat in the bin within `tx`, as [`Store::bin_conversation`] does. One already there
    /// keeps its time and the project it came from, and is in no project either way.
    pub(super) fn bin_in(tx: &Connection, id: &str, now: i64) -> Result<()> {
        tx.execute(
            "UPDATE conversations SET binned = COALESCE(binned, ?2),
                 binned_from = CASE WHEN binned IS NULL THEN project_id ELSE binned_from END,
                 project_id = NULL
             WHERE id = ?1",
            params![id, now],
        )?;
        tx.execute(
            "UPDATE queued SET held = 1, ahead = 0 WHERE conversation_id = ?1",
            [id],
        )?;
        Ok(())
    }

    /// Takes a chat out of the bin, back into the project it was in when that is still there,
    /// else into no project. A chat not in the bin stays as it is.
    pub fn restore_conversation(&self, id: &str) -> Result<()> {
        let mut db = self.connect()?;
        let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
        if !Self::has_conversation(&tx, id)? {
            return Err(Error::Missing("Conversation not found."));
        }
        tx.execute(
            "UPDATE conversations
             SET project_id = (SELECT p.id FROM projects AS p WHERE p.id = binned_from),
                 binned = NULL, binned_from = NULL
             WHERE id = ?1 AND binned IS NOT NULL",
            [id],
        )?;
        tx.commit()?;
        Ok(())
    }

    /// The chats in the bin, the latest binned first.
    pub fn bin(&self) -> Result<Vec<BinnedChat>> {
        let db = self.connect()?;
        let mut stmt = db.prepare(
            "SELECT c.id, c.title, c.created, c.updated, c.prompt_id, c.binned,
                 (SELECT p.id FROM projects AS p WHERE p.id = c.binned_from)
             FROM conversations AS c WHERE c.binned IS NOT NULL
             ORDER BY c.binned DESC, c.id",
        )?;
        Ok(stmt
            .query_map([], |row| {
                Ok(BinnedChat {
                    id: row.get(0)?,
                    title: row.get(1)?,
                    created: row.get(2)?,
                    updated: row.get(3)?,
                    prompt_id: row.get(4)?,
                    binned: row.get(5)?,
                    project_id: row.get(6)?,
                })
            })?
            .collect::<rusqlite::Result<_>>()?)
    }

    /// Deletes for good the chats binned at or before `before`, all at once, but those `busy`
    /// says are in use. Answers the chats deleted, whose scratch folders, repositories and
    /// packages the caller forgets.
    pub fn purge_bin(&self, before: i64, busy: impl Fn(&str) -> bool) -> Result<Vec<String>> {
        self.purge(None, before, busy)
    }

    /// Deletes for good those of the chats `ids` that are in the bin, as emptying it does: the
    /// chats the user saw there, not one binned since from elsewhere.
    pub fn empty_bin(&self, ids: &[String], busy: impl Fn(&str) -> bool) -> Result<Vec<String>> {
        self.purge(Some(ids), i64::MAX, busy)
    }

    fn purge(
        &self,
        only: Option<&[String]>,
        before: i64,
        busy: impl Fn(&str) -> bool,
    ) -> Result<Vec<String>> {
        let mut db = self.connect()?;
        let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let chats: Vec<String> = tx
            .prepare("SELECT id FROM conversations WHERE binned IS NOT NULL AND binned <= ?1")?
            .query_map([before], |row| row.get::<_, String>(0))?
            .collect::<rusqlite::Result<Vec<_>>>()?
            .into_iter()
            .filter(|chat| only.is_none_or(|ids| ids.contains(chat)) && !busy(chat))
            .collect();
        if chats.is_empty() {
            return Ok(chats);
        }
        let mut old_images = Vec::new();
        for chat in &chats {
            old_images.extend(Self::delete_in(&tx, chat)?);
        }
        old_images.sort_unstable();
        old_images.dedup();
        Self::queue_unused_files(&tx, &old_images)?;
        tx.commit()?;
        self.remove_files(&mut db);
        Ok(chats)
    }

    /// Those of `chats` the store has no more, in the bin or out of it: deleted for good.
    pub fn gone_chats(&self, chats: Vec<String>) -> Result<Vec<String>> {
        let db = self.connect()?;
        let mut gone = Vec::new();
        for chat in chats {
            if !Self::has_conversation(&db, &chat)? {
                gone.push(chat);
            }
        }
        Ok(gone)
    }

    /// Refuses a chat in the bin, as a page opens one: it isn't in the list.
    pub fn not_in_bin(&self, id: &str) -> Result<()> {
        Self::not_binned(&self.connect()?, id)
    }

    /// Refuses a chat in the bin, with the store's write lock held: a turn that has begun asks
    /// this before it writes, so a bin started before it has finished, and one started after it
    /// finds the turn running (see [`Store::bin_conversation`]).
    pub fn refuse_binned(&self, id: &str) -> Result<()> {
        let mut db = self.connect()?;
        let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
        Self::not_binned(&tx, id)
    }

    /// Refuses a change that would bring a binned chat back to the model or change it: a turn
    /// started, a message queued, written or deleted, a fork or a move. A chat not saved yet
    /// isn't in the bin.
    pub(super) fn not_binned(db: &Connection, id: &str) -> Result<()> {
        let binned: bool = db.query_row(
            "SELECT EXISTS(SELECT 1 FROM conversations WHERE id = ?1 AND binned IS NOT NULL)",
            [id],
            |row| row.get(0),
        )?;
        if binned { Err(IN_BIN) } else { Ok(()) }
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::super::conversations::tests::{chat, message};
    use super::*;

    #[test]
    fn the_days_are_a_setting_within_bounds() {
        let days = |value: Value| {
            let settings = json!({ "binDays": value });
            BinDays::from_settings(settings.as_object().unwrap())
        };
        assert_eq!(BinDays::from_settings(&Map::new()), BinDays::DEFAULT);
        assert_eq!(days(json!(7)), 7);
        assert_eq!(days(json!(0)), BinDays::LEAST);
        assert_eq!(days(json!(1000)), BinDays::MOST);
        assert_eq!(days(json!("soon")), BinDays::DEFAULT);
        assert_eq!(BinDays::millis(3), 3 * 86_400_000);
    }

    #[test]
    fn a_chat_is_binned_or_written_in_by_a_turn_never_both() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::open(dir.path()).unwrap();
        store.save_conversation(chat("a"), false).unwrap();
        // a turn has begun in it: the bin waits for nothing and refuses
        assert!(matches!(
            store.bin_conversation("a", 1, |chat| chat == "a"),
            Err(Error::Conflict(_))
        ));
        assert!(store.bin().unwrap().is_empty());
        store.refuse_binned("a").unwrap();
        // binned first: the turn's first write refuses it, and so does every write after
        store.bin_conversation("a", 1, |_| false).unwrap();
        assert!(matches!(store.refuse_binned("a"), Err(Error::Missing(_))));
        assert!(matches!(
            store.save_message("a", message("q", None, "Hi", &[])),
            Err(Error::Missing(_))
        ));
        assert!(matches!(
            store.save_conversation(chat("a"), false),
            Err(Error::Missing(_))
        ));
        // a chat not saved yet isn't in the bin
        store.refuse_binned("new").unwrap();
    }

    #[test]
    fn a_binned_chat_leaves_the_list_and_its_project_and_comes_back_to_it() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::open(dir.path()).unwrap();
        store.save_project("p", "Thesis", None).unwrap();
        let mut entry = chat("a");
        entry.project_id = Some("p".into());
        store.save_conversation(entry, false).unwrap();
        store
            .save_message("a", message("q", None, "a word", &[]))
            .unwrap();
        store.save_conversation(chat("b"), false).unwrap();

        store.bin_conversation("a", 5000, |_| false).unwrap();
        let ids = |list: Vec<crate::store::Conversation>| -> Vec<String> {
            list.into_iter().map(|c| c.id).collect()
        };
        assert_eq!(ids(store.conversations(None).unwrap()), ["b"]);
        assert!(store.conversations(Some("word")).unwrap().is_empty());
        assert_eq!(store.projects().unwrap()[0].count, 0);
        assert!(store.project_conversations("p").unwrap().is_empty());
        let bin = store.bin().unwrap();
        assert_eq!(bin.len(), 1);
        assert_eq!(bin[0].binned, 5000);
        assert_eq!(bin[0].project_id.as_deref(), Some("p"));
        // binned again, it keeps its first time
        store.bin_conversation("a", 9000, |_| false).unwrap();
        assert_eq!(store.bin().unwrap()[0].binned, 5000);

        store.restore_conversation("a").unwrap();
        assert!(store.bin().unwrap().is_empty());
        let (back, messages) = store.conversation("a").unwrap();
        assert_eq!(back.project_id.as_deref(), Some("p"));
        assert_eq!(messages.len(), 1);
        assert!(matches!(
            store.restore_conversation("none"),
            Err(Error::Missing(_))
        ));
    }

    #[test]
    fn a_chat_whose_project_went_meanwhile_is_restored_into_none() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::open(dir.path()).unwrap();
        store.save_project("p", "Thesis", None).unwrap();
        let mut entry = chat("a");
        entry.project_id = Some("p".into());
        store.save_conversation(entry, false).unwrap();
        store.bin_conversation("a", 1, |_| false).unwrap();
        store.delete_project("p", 2, |_| false).unwrap();
        assert_eq!(store.bin().unwrap()[0].project_id, None);
        store.restore_conversation("a").unwrap();
        assert_eq!(store.conversation("a").unwrap().0.project_id, None);
    }

    #[test]
    fn the_bin_is_emptied_of_the_chats_old_enough_and_not_busy() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::open(dir.path()).unwrap();
        for id in ["old", "new", "busy", "kept"] {
            store.save_conversation(chat(id), false).unwrap();
        }
        store.bin_conversation("old", 100, |_| false).unwrap();
        store.bin_conversation("busy", 100, |_| false).unwrap();
        store.bin_conversation("new", 300, |_| false).unwrap();
        let gone = store.purge_bin(200, |chat| chat == "busy").unwrap();
        assert_eq!(gone, ["old"]);
        assert!(matches!(store.conversation("old"), Err(Error::Missing(_))));
        let gone = store.purge_bin(i64::MAX, |_| false).unwrap();
        assert_eq!(gone.len(), 2);
        assert!(store.bin().unwrap().is_empty());
        assert_eq!(store.conversations(None).unwrap().len(), 1);
    }
}
