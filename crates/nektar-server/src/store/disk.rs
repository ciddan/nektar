//! What each chat keeps in the store, for Settings' "Disk use" (disk_use.rs): the text of its
//! messages, its draft and its queued messages, and the files they name.

use super::{Result, Store};

/// A chat as the store has it, by size.
#[derive(Debug, PartialEq)]
pub struct ChatStored {
    pub id: String,
    pub title: String,
    /// in the bin, waiting to go for good
    pub binned: bool,
    /// the text of its messages, of every branch, its draft and its queued messages, in bytes
    pub messages: u64,
    /// the files those name, each once, in bytes: a file named in another chat as well counts
    /// in both
    pub files: u64,
}

impl Store {
    /// Every chat, the bin's included, with what it keeps in the store.
    pub fn chats_stored(&self) -> Result<Vec<ChatStored>> {
        let db = self.connect()?;
        let mut stmt = db.prepare(
            "SELECT c.id, c.title, c.binned IS NOT NULL,
                 COALESCE((SELECT SUM(length(CAST(m.content AS BLOB)) + length(CAST(m.body AS BLOB)))
                           FROM messages AS m WHERE m.conversation_id = c.id), 0)
                 + COALESCE((SELECT length(CAST(d.body AS BLOB))
                             FROM drafts AS d WHERE d.conversation_id = c.id), 0)
                 + COALESCE((SELECT SUM(length(CAST(q.body AS BLOB)))
                             FROM queued AS q WHERE q.conversation_id = c.id), 0),
                 COALESCE((SELECT SUM(a.bytes) FROM attachments AS a WHERE a.hash IN (
                     SELECT hash FROM message_attachments WHERE conversation_id = c.id
                     UNION SELECT hash FROM draft_attachments WHERE conversation_id = c.id
                     UNION SELECT qa.hash FROM queued_attachments AS qa
                           JOIN queued AS q ON q.id = qa.queued_id
                           WHERE q.conversation_id = c.id)), 0)
             FROM conversations AS c",
        )?;
        let chats = stmt
            .query_map([], |row| {
                Ok(ChatStored {
                    id: row.get(0)?,
                    title: row.get(1)?,
                    binned: row.get(2)?,
                    messages: u64::try_from(row.get::<_, i64>(3)?).unwrap_or_default(),
                    files: u64::try_from(row.get::<_, i64>(4)?).unwrap_or_default(),
                })
            })?
            .collect::<rusqlite::Result<_>>()?;
        Ok(chats)
    }
}

#[cfg(test)]
mod tests {
    use super::super::conversations::tests::{chat, message};
    use super::*;

    #[test]
    fn a_chat_counts_its_messages_and_each_file_it_names_once() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::open(dir.path()).unwrap();
        let photo = store.upload("image/jpeg", &[7; 1000]).unwrap();
        let other = store.upload("image/jpeg", &[8; 300]).unwrap();
        store.save_conversation(chat("a"), false).unwrap();
        store
            .save_message("a", message("q1", None, "Hello", &[&photo]))
            .unwrap();
        // the same photo again, in a second message: counted once
        store
            .save_message("a", message("q2", Some("q1"), "Again", &[&photo, &other]))
            .unwrap();
        store.save_conversation(chat("b"), false).unwrap();
        store
            .save_message("b", message("q1", None, "Hi", &[&photo]))
            .unwrap();
        store.save_conversation(chat("empty"), false).unwrap();
        store.bin_conversation("b", 1, |_| false).unwrap();

        let mut chats = store.chats_stored().unwrap();
        chats.sort_by(|x, y| x.id.cmp(&y.id));
        let files: Vec<_> = chats.iter().map(|c| (c.id.as_str(), c.files)).collect();
        assert_eq!(files, [("a", 1300), ("b", 1000), ("empty", 0)]);
        assert!(chats[0].messages > "HelloAgain".len() as u64);
        assert_eq!(chats[2].messages, 0);
        let binned: Vec<_> = chats.iter().map(|c| c.binned).collect();
        assert_eq!(binned, [false, true, false]);
        assert_eq!(chats[0].title, "Chat");
    }
}
