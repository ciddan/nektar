//! Messages queued while Nektar answers: each waits in its branch's queue, after the message it
//! follows, until the runner is free (turns/queue.rs sends them). A branch's queue is held after
//! its reply was stopped or failed, and every queue after a restart, until the user resumes it;
//! a message the user sends now goes ahead of the rest. A queued edit is sent as a new version of
//! the question it edits, beside it, rather than at the end of its branch; it waits in the queue of
//! the branch it was written on all the same. A message that steers doesn't wait for the reply
//! being written to end: its turn takes it up between tool calls ([`Store::steer_reply`]).

use rusqlite::{Connection, OptionalExtension, Row, TransactionBehavior, params};
use serde::{Deserialize, Deserializer, Serialize};
use serde_json::{Map, Value};

use super::attachments::valid_hash;
use super::conversations::{Conversation, Message, Role, attachments_of, branch, valid_message_id};
use super::{Error, Result, Store, now_ms};
use crate::turns::TurnSettings;
use crate::turns::finish::Finish;

/// The fields of a question a queued message keeps beside its text: its pictures, its documents'
/// text and the originals of what was attached.
const KEPT_FIELDS: [&str; 3] = ["images", "docs", "files"];

/// A message waiting to be sent, as the page sees it.
#[derive(Deserialize, Serialize, Clone, Debug, PartialEq)]
pub struct Queued {
    /// the page's id for the question, which it keeps once sent
    pub id: String,
    /// set by the store
    #[serde(default)]
    pub conversation: String,
    /// the message it follows; none for a chat's first
    #[serde(default)]
    pub after: Option<String>,
    /// the question it is a new version of, when it is an edit: it goes beside that question
    #[serde(default)]
    pub edits: Option<String>,
    /// when it was queued, in milliseconds; set by the store
    #[serde(default)]
    pub created: i64,
    /// it waits for the user to resume its queue; set by the store
    #[serde(default)]
    pub held: bool,
    /// the user asked to send it now: it goes first; set by the store
    #[serde(default)]
    pub ahead: bool,
    /// it steers the reply being written, taken up between its tool calls, when it can be;
    /// otherwise it waits for the reply to end
    #[serde(default)]
    pub steer: bool,
    pub content: String,
    /// the skill chosen for it
    #[serde(default)]
    pub skill: Option<String>,
    /// what it is written with, as the page had them when it was queued
    pub settings: TurnSettings,
    /// `images`, `docs` and `files`, as a question has them
    #[serde(flatten)]
    pub body: Map<String, Value>,
}

/// What the `body` column keeps of a queued message.
#[derive(Deserialize, Serialize)]
struct Kept {
    content: String,
    skill: Option<String>,
    #[serde(deserialize_with = "as_read")]
    settings: TurnSettings,
    body: Map<String, Value>,
}

/// Settings kept in a shape that can't be read are none at all, with no model: the queue is still
/// listed, and the message isn't sent.
fn as_read<'de, D: Deserializer<'de>>(kept: D) -> std::result::Result<TurnSettings, D::Error> {
    let kept = Value::deserialize(kept)?;
    Ok(TurnSettings::deserialize(kept).unwrap_or_default())
}

/// A queued message, sent: its conversation, the question and the reply as saved, and the branch
/// that ends with the question.
pub struct Started {
    pub conversation: Conversation,
    pub branch: Vec<Message>,
    pub question: Message,
    pub answer: Message,
}

/// The reply a turn is writing, and what the turn is written with that a message taken up in it
/// must share.
#[derive(Clone, Debug)]
pub struct Steering {
    pub conversation: String,
    pub reply: String,
    pub model: String,
    pub web: bool,
}

impl Steering {
    /// Whether the turn can take up `item`, which steers. One with a chosen skill waits: which
    /// tools the turn has was settled as it began.
    fn takes(&self, item: &Queued) -> bool {
        item.skill.as_deref().is_none_or(str::is_empty)
            && item.settings.model == self.model
            && item.settings.web == self.web
    }
}

/// A reply steered: what the user wrote, saved after it, and the reply that goes on from there.
pub struct Steered {
    pub messages: Vec<Message>,
    pub answer: Message,
}

const COLUMNS: &str = "id, conversation_id, after_id, created, held, ahead, body, edits_id, steer";
/// Oldest first, by `rowid` those queued in the same millisecond: it grows with each.
const ORDER: &str = "ORDER BY ahead DESC, created, rowid";

fn queued(row: &Row<'_>) -> rusqlite::Result<(Queued, String)> {
    let ahead: i64 = row.get(5)?;
    let item = Queued {
        id: row.get(0)?,
        conversation: row.get(1)?,
        after: row.get(2)?,
        edits: row.get(7)?,
        created: row.get(3)?,
        held: row.get(4)?,
        ahead: ahead > 0,
        steer: row.get(8)?,
        content: String::new(),
        skill: None,
        settings: TurnSettings::default(),
        body: Map::new(),
    };
    Ok((item, row.get(6)?))
}

/// A queued message read from its row and the JSON its body was kept as.
fn filled((mut item, body): (Queued, String)) -> Result<Queued> {
    let kept: Kept = serde_json::from_str(&body)?;
    item.content = kept.content;
    item.skill = kept.skill;
    item.settings = kept.settings;
    item.body = kept.body;
    Ok(item)
}

/// A message's id and its parent's.
type Link = (String, Option<String>);

/// The end of the branch `from` is on: from it down, the oldest of each message's children, as
/// [`Store::branch_end_from`] has it. `links`: the conversation's messages, oldest first.
fn end_from(links: &[Link], from: &str) -> String {
    let mut end = from.to_owned();
    while let Some((next, _)) = links
        .iter()
        .find(|(_, parent)| parent.as_deref() == Some(end.as_str()))
    {
        end.clone_from(next);
    }
    end
}

/// Where a message that names `after` goes: after it, or after the reply that goes on from it
/// when it was steered, which the page that queued the message hadn't heard of yet.
fn past_steering(db: &Connection, conversation: &str, after: &str) -> Result<String> {
    let steered: bool = db.query_row(
        "SELECT json_extract(body, '$.finish') IS ?3 FROM messages
         WHERE conversation_id = ?1 AND id = ?2",
        params![conversation, after, Finish::Steered.word()],
        |row| row.get(0),
    )?;
    if !steered {
        return Ok(after.to_owned());
    }
    let mut stmt = db.prepare(
        "SELECT id, parent_id FROM messages WHERE conversation_id = ?1 ORDER BY created, id",
    )?;
    let links: Vec<Link> = stmt
        .query_map([conversation], |row| Ok((row.get(0)?, row.get(1)?)))?
        .collect::<rusqlite::Result<_>>()?;
    Ok(end_from(&links, after))
}

/// The queued messages the turn writing a reply can take up now, in the order they go: those
/// that steer it, up to the first it can't take, as the user meant that one to be read before
/// the rest.
fn steering_now(db: &Connection, turn: &Steering) -> Result<Vec<Queued>> {
    let mut stmt = db.prepare(&format!(
        "SELECT {COLUMNS} FROM queued
         WHERE conversation_id = ?1 AND after_id = ?2
           AND steer = 1 AND held = 0 AND edits_id IS NULL {ORDER}"
    ))?;
    let rows = stmt
        .query_map([&turn.conversation, &turn.reply], queued)?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    let mut taken = Vec::new();
    for row in rows {
        let item = filled(row)?;
        if !turn.takes(&item) {
            break;
        }
        taken.push(item);
    }
    Ok(taken)
}

/// A queued edit's question: saved in `conversation`, and a question, not a reply.
fn check_edited(db: &Connection, conversation: &str, edits: &str) -> Result<()> {
    let role: Option<String> = db
        .query_row(
            "SELECT role FROM messages WHERE conversation_id = ?1 AND id = ?2",
            params![conversation, edits],
            |row| row.get(0),
        )
        .optional()?;
    match role.as_deref() {
        None => Err(Error::Missing("The message it edits was not found.")),
        Some("user") => Ok(()),
        Some(_) => Err(Error::Invalid("Only a question is sent again.")),
    }
}

impl Store {
    /// Queues `item` in `conversation`, which is saved first if it is new (a chat whose first
    /// message is queued). It joins a held queue held.
    pub fn enqueue(&self, conversation: &Conversation, mut item: Queued) -> Result<Queued> {
        if !valid_message_id(&conversation.id) {
            return Err(Error::Invalid("Invalid conversation id."));
        }
        if !valid_message_id(&item.id) {
            return Err(Error::Invalid("Invalid message id."));
        }
        item.body
            .retain(|key, _| KEPT_FIELDS.contains(&key.as_str()));
        if item.content.trim().is_empty() && item.body.is_empty() {
            return Err(Error::Invalid("The message is empty."));
        }
        let hashes: Vec<String> = attachments_of(&item.body)?
            .into_iter()
            .map(str::to_owned)
            .collect();
        if hashes.iter().any(|hash| !valid_hash(hash)) {
            return Err(Error::Invalid("Invalid attachment hash."));
        }

        let mut db = self.connect()?;
        let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
        Self::not_binned(&tx, &conversation.id)?;
        for hash in &hashes {
            if !Self::has_attachment(&tx, hash)? {
                return Err(Error::Missing("Attachment not found."));
            }
        }
        tx.execute(
            "INSERT INTO conversations (id, title, created, updated, prompt_id, reasoning)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6) ON CONFLICT(id) DO NOTHING",
            params![
                conversation.id,
                conversation.title,
                conversation.created,
                conversation.updated,
                conversation.prompt_id,
                conversation.reasoning.map(crate::reasoning::Effort::name)
            ],
        )?;
        let id = &conversation.id;
        if let Some(after) = &item.after
            && !Self::has_message(&tx, id, after)?
        {
            return Err(Error::Missing("The message it follows was not found."));
        }
        if let Some(after) = &item.after {
            item.after = Some(past_steering(&tx, id, after)?);
        }
        if let Some(edits) = &item.edits {
            check_edited(&tx, id, edits)?;
        }
        let taken: bool = tx.query_row(
            "SELECT EXISTS(SELECT 1 FROM queued WHERE id = ?1)
                 OR EXISTS(SELECT 1 FROM messages WHERE conversation_id = ?2 AND id = ?1)",
            params![item.id, id],
            |row| row.get(0),
        )?;
        if taken {
            return Err(Error::Invalid("That message is already saved."));
        }
        item.conversation = id.clone();
        item.created = now_ms();
        item.ahead = false;
        // an edit begins a branch of its own, so it steers nothing
        item.steer &= item.edits.is_none();
        item.held = tx.query_row(
            "SELECT EXISTS(SELECT 1 FROM queued
                 WHERE conversation_id = ?1 AND after_id IS ?2 AND held = 1)",
            params![id, item.after],
            |row| row.get(0),
        )?;
        let kept = Kept {
            content: item.content.clone(),
            skill: item.skill.clone(),
            settings: item.settings.clone(),
            body: item.body.clone(),
        };
        tx.execute(
            "INSERT INTO queued (id, conversation_id, after_id, created, held, body, edits_id, steer)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
            params![
                item.id,
                id,
                item.after,
                item.created,
                item.held,
                serde_json::to_string(&kept)?,
                item.edits,
                item.steer
            ],
        )?;
        let mut name = tx.prepare(
            "INSERT OR IGNORE INTO queued_attachments (queued_id, hash) VALUES (?1, ?2)",
        )?;
        for hash in &hashes {
            name.execute(params![item.id, hash])?;
        }
        drop(name);
        tx.commit()?;
        Ok(item)
    }

    /// A conversation's queued messages, every branch's, in the order they will go.
    pub fn queued(&self, conversation: &str) -> Result<Vec<Queued>> {
        let db = self.connect()?;
        let mut stmt = db.prepare(&format!(
            "SELECT {COLUMNS} FROM queued WHERE conversation_id = ?1 {ORDER}"
        ))?;
        let rows = stmt
            .query_map([conversation], queued)?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        rows.into_iter().map(filled).collect()
    }

    /// The message to send next: the newest the user asked to send now, else the oldest whose
    /// queue isn't held. None in a chat in the bin.
    pub fn next_queued(&self) -> Result<Option<Queued>> {
        let db = self.connect()?;
        let row = db
            .query_row(
                &format!(
                    "SELECT {COLUMNS} FROM queued
                     WHERE (held = 0 OR ahead > 0)
                       AND conversation_id IN (SELECT id FROM conversations WHERE binned IS NULL)
                     {ORDER} LIMIT 1"
                ),
                [],
                queued,
            )
            .optional()?;
        row.map(filled).transpose()
    }

    /// Takes a message out of its queue; answers it, as the page puts it back in the box to edit.
    /// Its pictures are left for the sweep, as an unsent upload is.
    pub fn remove_queued(&self, id: &str) -> Result<Queued> {
        let mut db = self.connect()?;
        let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let item = tx
            .query_row(
                &format!("SELECT {COLUMNS} FROM queued WHERE id = ?1"),
                [id],
                queued,
            )
            .optional()?
            .ok_or(Error::Missing("No such queued message."))?;
        tx.execute("DELETE FROM queued WHERE id = ?1", [id])?;
        tx.commit()?;
        filled(item)
    }

    /// The user asked to send message `id` now: it goes ahead of every other, held or not. Answers
    /// whether `turn`, the one running if it writes a reply, can take it up: then it steers it.
    pub fn send_queued_now(&self, id: &str, turn: Option<&Steering>) -> Result<bool> {
        let mut db = self.connect()?;
        let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let row = tx
            .query_row(
                &format!("SELECT {COLUMNS} FROM queued WHERE id = ?1"),
                [id],
                queued,
            )
            .optional()?
            .ok_or(Error::Missing("No such queued message."))?;
        let item = filled(row)?;
        let steers = turn.is_some_and(|turn| {
            item.conversation == turn.conversation
                && item.after.as_ref() == Some(&turn.reply)
                && item.edits.is_none()
                && turn.takes(&item)
        });
        tx.execute(
            "UPDATE queued SET ahead = ?1, steer = steer OR ?2, held = held AND NOT ?2
             WHERE id = ?3",
            params![now_ms(), steers, id],
        )?;
        tx.commit()?;
        Ok(steers)
    }

    /// Whether message `id` steers the reply being written, or waits for it to end. Answers it as
    /// it is then: an edit always waits.
    pub fn set_steer(&self, id: &str, steer: bool) -> Result<Queued> {
        let row = self
            .connect()?
            .query_row(
                &format!(
                    "UPDATE queued SET steer = (?1 AND edits_id IS NULL) WHERE id = ?2
                     RETURNING {COLUMNS}"
                ),
                params![steer, id],
                queued,
            )
            .optional()?
            .ok_or(Error::Missing("No such queued message."))?;
        filled(row)
    }

    /// Whether a message waits that `turn` can take up now.
    pub fn steer_waits(&self, turn: &Steering) -> Result<bool> {
        Ok(!steering_now(&self.connect()?, turn)?.is_empty())
    }

    /// Takes up the messages that steer `turn`, in one transaction, so that one removed at the
    /// same moment is either removed or taken, never both. The reply so far, `ended`, is saved as
    /// it is, with what `merge` puts in it as the transaction begins (as
    /// [`Store::save_reply_merged`]); the messages follow it, one after another; and the reply
    /// `answer` makes of the last of them goes on from there. The conversation shows them if it
    /// showed the reply, and the rest of its queue follows the new one. None when none waits.
    pub fn steer_reply(
        &self,
        turn: &Steering,
        ended: &Message,
        merge: impl FnOnce(&mut Message),
        answer: impl FnOnce(&Message) -> Message,
    ) -> Result<Option<Steered>> {
        let mut db = self.connect()?;
        let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let taken = steering_now(&tx, turn)?;
        if taken.is_empty() {
            return Ok(None);
        }
        let mut ended = ended.clone();
        merge(&mut ended);
        Self::write_reply(&tx, &turn.conversation, &ended)?;
        let mut messages: Vec<Message> = Vec::new();
        for item in taken {
            let before = messages.last().unwrap_or(&ended);
            let message = Message {
                id: item.id,
                parent: Some(before.id.clone()),
                created: now_ms().max(before.created + 1),
                role: Role::User,
                content: item.content,
                body: item.body,
            };
            Self::write_message(&tx, &turn.conversation, message.clone())?;
            tx.execute("DELETE FROM queued WHERE id = ?1", [&message.id])?;
            messages.push(message);
        }
        let answer = answer(messages.last().unwrap_or(&ended));
        Self::write_message(&tx, &turn.conversation, answer.clone())?;
        tx.execute(
            "UPDATE conversations SET leaf_id = ?1
             WHERE id = ?2 AND (leaf_id IS ?3 OR leaf_id IS NULL)",
            params![answer.id, turn.conversation, ended.id],
        )?;
        tx.execute(
            "UPDATE queued SET after_id = ?1 WHERE conversation_id = ?2 AND after_id IS ?3",
            params![answer.id, turn.conversation, ended.id],
        )?;
        tx.commit()?;
        Ok(Some(Steered { messages, answer }))
    }

    /// Holds the queue that follows `after` in a conversation, or lets it go on.
    pub fn hold_queue(&self, conversation: &str, after: Option<&str>, held: bool) -> Result<usize> {
        Ok(self.connect()?.execute(
            "UPDATE queued SET held = ?1 WHERE conversation_id = ?2 AND after_id IS ?3",
            params![held, conversation, after],
        )?)
    }

    /// Empties the queue that follows `after` in a conversation.
    pub fn clear_queue(&self, conversation: &str, after: Option<&str>) -> Result<usize> {
        Ok(self.connect()?.execute(
            "DELETE FROM queued WHERE conversation_id = ?1 AND after_id IS ?2",
            params![conversation, after],
        )?)
    }

    /// How many messages wait in all the queues, held or not.
    pub fn queue_length(&self) -> Result<u64> {
        let count: i64 = self
            .connect()?
            .query_row("SELECT COUNT(*) FROM queued", [], |row| row.get(0))?;
        Ok(count.unsigned_abs())
    }

    /// Holds every queue, as the store opens: nothing is sent after a restart until the user
    /// says so.
    pub(super) fn hold_all_queued(db: &Connection) -> Result<()> {
        db.execute("UPDATE queued SET held = 1, ahead = 0", [])?;
        Ok(())
    }

    /// Sends queued message `id`: the question goes at the end of the branch it follows, or beside
    /// the question it edits, with the reply `answer` makes of it; the conversation shows them if
    /// it showed that branch. The rest of its queue follows the reply from now on.
    pub fn start_queued(
        &self,
        id: &str,
        answer: impl FnOnce(&Message) -> Message,
    ) -> Result<Started> {
        let item = {
            let db = self.connect()?;
            db.query_row(
                &format!("SELECT {COLUMNS} FROM queued WHERE id = ?1"),
                [id],
                queued,
            )
            .optional()?
            .ok_or(Error::Missing("No such queued message."))?
        };
        let item = filled(item)?;
        // the runner's turn has begun: a chat binned before it isn't written to
        self.refuse_binned(&item.conversation)?;
        let (entry, messages) = self.conversation(&item.conversation)?;
        let on = |id: &String| messages.iter().any(|m| &m.id == id);
        let links: Vec<Link> = messages
            .iter()
            .map(|m| (m.id.clone(), m.parent.clone()))
            .collect();
        // the end of the branch it was queued on, which the conversation may show
        let end = match item.after.as_ref().filter(|after| on(after)) {
            Some(after) => Some(end_from(&links, after)),
            None => entry.leaf.clone().filter(on),
        };
        let mut body = item.body;
        let parent = match &item.edits {
            None => end.clone(),
            Some(edits) => {
                let edited = messages
                    .iter()
                    .find(|m| &m.id == edits)
                    .ok_or(Error::Missing("The message it edits was not found."))?;
                // a summary of what came before it stands in for that here too
                if let Some(summary) = edited.body.get("summary") {
                    body.insert("summary".into(), summary.clone());
                }
                edited.parent.clone()
            }
        };
        let parent_created = parent
            .as_ref()
            .and_then(|p| messages.iter().find(|m| &m.id == p))
            .map_or(0, |m| m.created);
        let question = Message {
            id: item.id.clone(),
            parent: parent.clone(),
            created: now_ms().max(parent_created + 1),
            role: Role::User,
            content: item.content,
            body,
        };
        let answer = answer(&question);

        let mut db = self.connect()?;
        let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
        Self::write_message(&tx, &item.conversation, question.clone())?;
        Self::write_message(&tx, &item.conversation, answer.clone())?;
        tx.execute(
            "UPDATE conversations SET leaf_id = ?1
             WHERE id = ?2 AND (leaf_id IS ?3 OR leaf_id IS NULL)",
            params![answer.id, item.conversation, end],
        )?;
        // removed since it was read: it isn't sent
        if tx.execute("DELETE FROM queued WHERE id = ?1", [&item.id])? == 0 {
            return Err(Error::Missing("No such queued message."));
        }
        tx.execute(
            "UPDATE queued SET after_id = ?1 WHERE conversation_id = ?2 AND after_id IS ?3",
            params![answer.id, item.conversation, item.after],
        )?;
        tx.commit()?;

        let (conversation, mut messages) = self.conversation(&item.conversation)?;
        let branch = branch(&mut messages, Some(&question.id));
        Ok(Started {
            conversation,
            branch,
            question,
            answer,
        })
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use serde_json::json;

    use super::super::attachments::ABANDONED_AFTER;
    use super::super::attachments::tests::age;
    use super::super::conversations::tests::{chat, message};
    use super::*;

    fn item(id: &str, after: Option<&str>, text: &str) -> Queued {
        Queued {
            id: id.into(),
            conversation: String::new(),
            after: after.map(str::to_owned),
            edits: None,
            created: 0,
            held: false,
            ahead: false,
            steer: false,
            content: text.into(),
            skill: Some("brief".into()),
            settings: serde_json::from_value(json!({"model": "m"})).unwrap(),
            body: Map::new(),
        }
    }

    fn reply_to(id: &str) -> impl FnOnce(&Message) -> Message {
        move |question| {
            serde_json::from_value(json!({"id": id, "parent": question.id,
                "created": question.created + 1, "role": "assistant", "content": ""}))
            .unwrap()
        }
    }

    /// A conversation with a question and its reply: q, then r.
    fn answered(store: &Store, id: &str) {
        store.save_conversation(chat(id), true).unwrap();
        store
            .save_message(id, message("q", None, "Hi", &[]))
            .unwrap();
        let reply = serde_json::from_value(
            json!({"id": "r", "parent": "q", "role": "assistant", "content": "Hello"}),
        )
        .unwrap();
        store.save_message(id, reply).unwrap();
    }

    fn ids(items: &[Queued]) -> Vec<&str> {
        items.iter().map(|q| q.id.as_str()).collect()
    }

    #[test]
    fn a_queued_message_round_trips_with_what_is_attached() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::open(dir.path()).unwrap();
        answered(&store, "a");
        let picture = store.upload("image/jpeg", b"a cat").unwrap();
        let mut asked = item("n1", Some("r"), "And this?");
        asked.body.insert("images".into(), json!([picture]));
        asked.body.insert(
            "docs".into(),
            json!([{"name": "notes.txt", "pages": 0, "text": "Notes"}]),
        );
        asked.body.insert("role".into(), json!("assistant"));
        let saved = store.enqueue(&chat("a"), asked).unwrap();
        assert!(saved.created > 0 && !saved.held);
        assert!(!saved.body.contains_key("role"));

        let listed = store.queued("a").unwrap();
        assert_eq!(listed, std::slice::from_ref(&saved));
        assert_eq!(store.conversations(None).unwrap()[0].queued, 1);
        assert_eq!(store.next_queued().unwrap(), Some(saved));
    }

    #[test]
    fn messages_queued_in_the_same_millisecond_go_in_the_order_they_came() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::open(dir.path()).unwrap();
        answered(&store, "a");
        // ids that sort otherwise
        for id in ["n3", "n1", "n2"] {
            store.enqueue(&chat("a"), item(id, Some("r"), id)).unwrap();
        }
        let db = store.connect().unwrap();
        db.execute("UPDATE queued SET created = 1", []).unwrap();
        assert_eq!(ids(&store.queued("a").unwrap()), ["n3", "n1", "n2"]);
        assert_eq!(store.next_queued().unwrap().unwrap().id, "n3");
    }

    #[test]
    fn a_queued_message_needs_what_it_follows_and_names_only_pictures_in_the_store() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::open(dir.path()).unwrap();
        answered(&store, "a");
        assert!(matches!(
            store.enqueue(&chat("a"), item("n1", Some("nowhere"), "x")),
            Err(Error::Missing(_))
        ));
        let mut unknown = item("n1", Some("r"), "x");
        unknown
            .body
            .insert("images".into(), json!(["0".repeat(64)]));
        assert!(matches!(
            store.enqueue(&chat("a"), unknown),
            Err(Error::Missing(_))
        ));
        assert!(matches!(
            store.enqueue(&chat("a"), item("q", Some("r"), "x")),
            Err(Error::Invalid(_))
        ));
        assert!(matches!(
            store.enqueue(&chat("a"), item("n1", Some("r"), " ")),
            Err(Error::Invalid(_))
        ));
        assert!(store.queued("a").unwrap().is_empty());
    }

    #[test]
    fn a_new_chat_s_first_message_can_be_queued() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::open(dir.path()).unwrap();
        store
            .enqueue(&chat("new-chat"), item("n1", None, "Hi"))
            .unwrap();
        let (entry, messages) = store.conversation("new-chat").unwrap();
        assert!(messages.is_empty());
        assert_eq!(entry.queued, 1);

        let started = store.start_queued("n1", reply_to("r1")).unwrap();
        assert_eq!(started.question.parent, None);
        assert_eq!(started.conversation.leaf.as_deref(), Some("r1"));
        assert_eq!(ids(&store.queued("new-chat").unwrap()), Vec::<&str>::new());
    }

    #[test]
    fn a_queue_s_messages_follow_each_other_s_replies() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::open(dir.path()).unwrap();
        answered(&store, "a");
        store
            .enqueue(&chat("a"), item("n1", Some("r"), "One"))
            .unwrap();
        store
            .enqueue(&chat("a"), item("n2", Some("r"), "Two"))
            .unwrap();

        let next = store.next_queued().unwrap().unwrap();
        assert_eq!(next.id, "n1");
        let first = store.start_queued("n1", reply_to("r1")).unwrap();
        assert_eq!(first.question.parent.as_deref(), Some("r"));
        assert_eq!(first.question.content, "One");
        let path: Vec<_> = first.branch.iter().map(|m| m.id.as_str()).collect();
        assert_eq!(path, ["q", "r", "n1"]);
        assert_eq!(store.queued("a").unwrap()[0].after.as_deref(), Some("r1"));

        let second = store.start_queued("n2", reply_to("r2")).unwrap();
        assert_eq!(second.question.parent.as_deref(), Some("r1"));
        assert_eq!(second.conversation.leaf.as_deref(), Some("r2"));
        assert!(store.next_queued().unwrap().is_none());
    }

    #[test]
    fn a_queued_message_leaves_the_shown_branch_where_it_was_on_another() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::open(dir.path()).unwrap();
        answered(&store, "a");
        store
            .enqueue(&chat("a"), item("n1", Some("r"), "One"))
            .unwrap();
        // the page shows another branch meanwhile: an edited question beside q
        store
            .save_message("a", message("q2", None, "Hi again", &[]))
            .unwrap();
        let mut shown = chat("a");
        shown.leaf = Some("q2".into());
        store.save_conversation(shown, true).unwrap();

        let started = store.start_queued("n1", reply_to("r1")).unwrap();
        assert_eq!(started.question.parent.as_deref(), Some("r"));
        assert_eq!(started.conversation.leaf.as_deref(), Some("q2"));
    }

    #[test]
    fn the_queues_of_two_branches_keep_apart() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::open(dir.path()).unwrap();
        answered(&store, "a");
        store
            .save_message("a", message("q2", None, "Other", &[]))
            .unwrap();
        store
            .enqueue(&chat("a"), item("x1", Some("r"), "On r"))
            .unwrap();
        store
            .enqueue(&chat("a"), item("y1", Some("q2"), "On q2"))
            .unwrap();
        store
            .enqueue(&chat("a"), item("x2", Some("r"), "On r again"))
            .unwrap();

        store.hold_queue("a", Some("r"), true).unwrap();
        assert_eq!(store.next_queued().unwrap().unwrap().id, "y1");
        let started = store.start_queued("y1", reply_to("ry")).unwrap();
        assert_eq!(started.question.parent.as_deref(), Some("q2"));
        // the held queue keeps its place, and a message sent now goes alone
        let held: Vec<_> = store.queued("a").unwrap();
        assert!(
            held.iter()
                .all(|q| q.held && q.after.as_deref() == Some("r"))
        );
        store.send_queued_now("x2", None).unwrap();
        assert_eq!(store.next_queued().unwrap().unwrap().id, "x2");
        store.start_queued("x2", reply_to("rx2")).unwrap();
        let left = store.queued("a").unwrap();
        assert_eq!(ids(&left), ["x1"]);
        assert!(left[0].held);
        assert_eq!(left[0].after.as_deref(), Some("rx2"));
        assert!(store.next_queued().unwrap().is_none());

        store.hold_queue("a", Some("rx2"), false).unwrap();
        assert_eq!(store.next_queued().unwrap().unwrap().id, "x1");
        // a message joining a held queue is held
        store.hold_queue("a", Some("rx2"), true).unwrap();
        store
            .enqueue(&chat("a"), item("x3", Some("rx2"), "Three"))
            .unwrap();
        assert!(store.queued("a").unwrap().iter().all(|q| q.held));
        assert_eq!(store.clear_queue("a", Some("rx2")).unwrap(), 2);
    }

    #[test]
    fn a_queued_edit_goes_beside_the_question_it_edits_and_the_rest_follow_its_reply() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::open(dir.path()).unwrap();
        answered(&store, "a");
        let summary = json!("What came before");
        store
            .save_message(
                "a",
                serde_json::from_value(json!({"id": "q", "role": "user", "content": "Hi",
                    "summary": summary}))
                .unwrap(),
            )
            .unwrap();
        let mut edit = item("e1", Some("r"), "Hello instead");
        edit.edits = Some("q".into());
        let saved = store.enqueue(&chat("a"), edit).unwrap();
        assert_eq!(saved.edits.as_deref(), Some("q"));
        store
            .enqueue(&chat("a"), item("n1", Some("r"), "And then"))
            .unwrap();
        assert_eq!(store.queued("a").unwrap()[0].edits.as_deref(), Some("q"));

        let started = store.start_queued("e1", reply_to("re")).unwrap();
        assert_eq!(started.question.parent, None);
        assert_eq!(started.question.body.get("summary"), Some(&summary));
        let path: Vec<_> = started.branch.iter().map(|m| m.id.as_str()).collect();
        assert_eq!(path, ["e1"]);
        // the conversation showed the branch it was queued on: it shows the new version
        assert_eq!(started.conversation.leaf.as_deref(), Some("re"));
        let left = store.queued("a").unwrap();
        assert_eq!(left[0].after.as_deref(), Some("re"));
        assert_eq!(left[0].edits, None);
    }

    #[test]
    fn only_a_saved_question_can_be_edited_and_deleting_it_drops_its_edit() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::open(dir.path()).unwrap();
        answered(&store, "a");
        let edit = |of: &str| {
            let mut edit = item("e1", Some("r"), "Again");
            edit.edits = Some(of.into());
            edit
        };
        assert!(matches!(
            store.enqueue(&chat("a"), edit("nowhere")),
            Err(Error::Missing(_))
        ));
        assert!(matches!(
            store.enqueue(&chat("a"), edit("r")),
            Err(Error::Invalid(_))
        ));
        store.enqueue(&chat("a"), edit("q")).unwrap();
        store.delete_message("a", "q").unwrap();
        assert!(store.queued("a").unwrap().is_empty());
    }

    #[test]
    fn deleting_what_a_queue_follows_moves_it_up_and_deleting_the_chat_empties_it() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::open(dir.path()).unwrap();
        answered(&store, "a");
        store
            .enqueue(&chat("a"), item("n1", Some("r"), "One"))
            .unwrap();
        store.delete_message("a", "r").unwrap();
        assert_eq!(store.queued("a").unwrap()[0].after.as_deref(), Some("q"));
        assert_eq!(store.remove_queued("n1").unwrap().content, "One");
        assert!(matches!(store.remove_queued("n1"), Err(Error::Missing(_))));

        store
            .enqueue(&chat("a"), item("n2", Some("q"), "Two"))
            .unwrap();
        store.delete_conversation("a").unwrap();
        assert!(store.queued("a").unwrap().is_empty());
    }

    #[test]
    fn a_queued_message_keeps_its_pictures_and_a_restart_holds_every_queue() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::open(dir.path()).unwrap();
        answered(&store, "a");
        let picture = store.upload("image/jpeg", b"a cat").unwrap();
        let mut asked = item("n1", Some("r"), "Look");
        asked.body.insert("images".into(), json!([picture]));
        store.enqueue(&chat("a"), asked).unwrap();
        store.send_queued_now("n1", None).unwrap();
        age(&store, &picture, ABANDONED_AFTER + Duration::from_secs(60));

        let reopened = Store::open(dir.path()).unwrap();
        assert_eq!(reopened.attachment(&picture).unwrap().1, b"a cat");
        let kept = reopened.queued("a").unwrap();
        assert!(kept[0].held && !kept[0].ahead);
        assert!(reopened.next_queued().unwrap().is_none());

        reopened.remove_queued("n1").unwrap();
        let reopened = Store::open(dir.path()).unwrap();
        assert!(matches!(
            reopened.attachment(&picture),
            Err(Error::Missing(_))
        ));
    }

    /// A message that steers reply `after`, written with the turn's own settings.
    fn steers(id: &str, after: &str) -> Queued {
        Queued {
            steer: true,
            skill: None,
            ..item(id, Some(after), id)
        }
    }

    fn turn(reply: &str) -> Steering {
        Steering {
            conversation: "a".into(),
            reply: reply.into(),
            model: "m".into(),
            web: false,
        }
    }

    /// The reply `id` of chat a, ended by steering it.
    fn steered(store: &Store, id: &str, next: &str) -> Option<Steered> {
        let (_, messages) = store.conversation("a").unwrap();
        let mut ended = messages.into_iter().find(|m| m.id == id).unwrap();
        ended.body.insert("finish".into(), json!("steered"));
        let merge = |m: &mut Message| {
            m.body.insert("merged".into(), json!(true));
        };
        store
            .steer_reply(&turn(id), &ended, merge, reply_to(next))
            .unwrap()
    }

    #[test]
    fn messages_that_steer_a_reply_follow_it_and_a_new_reply_follows_them() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::open(dir.path()).unwrap();
        answered(&store, "a");
        assert!(!store.steer_waits(&turn("r")).unwrap());
        assert!(steered(&store, "r", "r1").is_none());
        store
            .enqueue(&chat("a"), item("w", Some("r"), "After"))
            .unwrap();
        // one that waits for the reply doesn't steer it, nor stands in the way
        assert!(!store.steer_waits(&turn("r")).unwrap());
        for id in ["n1", "n2"] {
            assert!(store.enqueue(&chat("a"), steers(id, "r")).unwrap().steer);
        }
        assert!(store.steer_waits(&turn("r")).unwrap());
        // of another reply, or another chat, it is none
        assert!(!store.steer_waits(&turn("q")).unwrap());

        let taken = steered(&store, "r", "r1").unwrap();
        let parents: Vec<_> = taken
            .messages
            .iter()
            .chain([&taken.answer])
            .map(|m| (m.id.as_str(), m.parent.as_deref().unwrap()))
            .collect();
        assert_eq!(parents, [("n1", "r"), ("n2", "n1"), ("r1", "n2")]);
        let (entry, saved) = store.conversation("a").unwrap();
        assert_eq!(entry.leaf.as_deref(), Some("r1"));
        let ended = saved.iter().find(|m| m.id == "r").unwrap();
        assert_eq!(ended.body["finish"], "steered");
        assert_eq!(ended.body["merged"], true);
        let left = store.queued("a").unwrap();
        assert_eq!(ids(&left), ["w"]);
        assert_eq!(left[0].after.as_deref(), Some("r1"));

        // one that reaches the server just after the reply was steered steers the new one
        let late = store.enqueue(&chat("a"), steers("n3", "r")).unwrap();
        assert_eq!(late.after.as_deref(), Some("r1"));
        assert!(store.steer_waits(&turn("r1")).unwrap());
        assert_eq!(steered(&store, "r1", "r2").unwrap().messages[0].id, "n3");
    }

    #[test]
    fn a_message_sent_now_steers_the_reply_it_follows_when_the_turn_can_take_it() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::open(dir.path()).unwrap();
        answered(&store, "a");
        let now = turn("r");
        store.enqueue(&chat("a"), steers("n1", "r")).unwrap();
        let mut waits = steers("n2", "r");
        waits.steer = false;
        store.enqueue(&chat("a"), waits).unwrap();
        store.hold_queue("a", Some("r"), true).unwrap();
        // it goes first, steering, and held no more; the rest are as they were
        assert!(store.send_queued_now("n2", Some(&now)).unwrap());
        let queue = store.queued("a").unwrap();
        assert_eq!(ids(&queue), ["n2", "n1"]);
        let state = |q: &Queued| (q.ahead, q.steer, q.held);
        assert_eq!(state(&queue[0]), (true, true, false));
        assert_eq!(state(&queue[1]), (false, true, true));
        assert_eq!(steered(&store, "r", "r1").unwrap().messages.len(), 1);

        // another reply's, one the turn can't take, or none running: it goes next
        store.enqueue(&chat("a"), steers("n3", "r1")).unwrap();
        assert!(!store.send_queued_now("n3", Some(&now)).unwrap());
        assert!(!store.send_queued_now("n3", None).unwrap());
        let mut other = turn("r1");
        other.model = "another".into();
        assert!(!store.send_queued_now("n3", Some(&other)).unwrap());
    }

    #[test]
    fn what_a_turn_cannot_take_up_waits_with_what_was_written_after_it() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::open(dir.path()).unwrap();
        answered(&store, "a");
        let other = |change: fn(&mut Queued)| {
            let mut item = steers("n1", "r");
            change(&mut item);
            store.enqueue(&chat("a"), item).unwrap();
            store.enqueue(&chat("a"), steers("n2", "r")).unwrap();
            let waits = store.steer_waits(&turn("r")).unwrap();
            store.remove_queued("n1").unwrap();
            // nothing in its way now
            assert!(store.steer_waits(&turn("r")).unwrap());
            store.remove_queued("n2").unwrap();
            waits
        };
        assert!(!other(|q| q.skill = Some("brief".into())));
        assert!(!other(|q| q.settings.model = "another".into()));
        assert!(!other(|q| q.settings.web = true));

        // an edit never steers, whatever it asks
        let mut edit = steers("e1", "r");
        edit.edits = Some("q".into());
        assert!(!store.enqueue(&chat("a"), edit).unwrap().steer);
        assert!(!store.set_steer("e1", true).unwrap().steer);
        assert!(!store.steer_waits(&turn("r")).unwrap());
        // a message changes its mind, and a held one waits
        store.enqueue(&chat("a"), steers("n1", "r")).unwrap();
        assert!(!store.set_steer("n1", false).unwrap().steer);
        assert!(!store.steer_waits(&turn("r")).unwrap());
        assert!(store.set_steer("n1", true).unwrap().steer);
        assert!(store.steer_waits(&turn("r")).unwrap());
        store.hold_queue("a", Some("r"), true).unwrap();
        assert!(!store.steer_waits(&turn("r")).unwrap());
        assert!(matches!(
            store.set_steer("gone", true),
            Err(Error::Missing(_))
        ));
    }

    #[test]
    fn a_message_queued_before_its_chat_was_binned_is_not_started() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::open(dir.path()).unwrap();
        answered(&store, "c");
        store
            .enqueue(&chat("c"), item("n1", Some("r"), "And?"))
            .unwrap();
        // the runner took it just before the chat went to the bin
        let taken = store.next_queued().unwrap().unwrap();
        store.bin_conversation("c", 1, |_| false).unwrap();
        assert!(matches!(
            store.start_queued(&taken.id, reply_to("r1")),
            Err(Error::Missing(_))
        ));
        // it waits, held, with the chat
        assert_eq!(ids(&store.queued("c").unwrap()), ["n1"]);
        assert!(store.next_queued().unwrap().is_none());
    }
}
