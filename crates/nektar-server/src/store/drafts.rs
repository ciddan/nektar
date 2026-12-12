//! What is written and attached in the message box and not yet sent, by conversation.

use std::time::Duration;

use rusqlite::{Connection, OptionalExtension, TransactionBehavior, params};
use serde::{Deserialize, Serialize};

use super::attachments::{Original, valid_hash};
use super::conversations::valid_message_id;
use super::{Error, Result, Store, now_ms};
use crate::num::millis;

/// The key of the new chat's draft: it has no conversation until its first message is sent.
pub const NEW_CHAT: &str = "new";

/// A draft not saved for this long is dropped when the store opens.
const DRAFTS_KEPT: Duration = Duration::from_secs(30 * 24 * 60 * 60);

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

impl Store {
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
    pub(super) fn drop_old_drafts(db: &Connection) -> Result<()> {
        let before = now_ms() - millis(DRAFTS_KEPT);
        db.execute(
            "DELETE FROM drafts WHERE updated < ?1
                OR (conversation_id != ?2
                    AND NOT EXISTS (SELECT 1 FROM conversations WHERE id = conversation_id))",
            params![before, NEW_CHAT],
        )?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::super::attachments::ABANDONED_AFTER;
    use super::super::attachments::tests::{age, original};
    use super::super::conversations::tests::chat;
    use super::*;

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
        let long_ago = now_ms() - millis(DRAFTS_KEPT) - 60_000;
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
}
