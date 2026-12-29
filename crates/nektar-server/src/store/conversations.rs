//! Conversations and their messages: a tree, of which one branch is shown.

use rusqlite::{OptionalExtension, Row, params};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use super::attachments::valid_hash;
use super::skills::skill_files_of;
use super::writing::{Reads, Writing};
use super::{Error, Result, Store, now_ms};
use crate::chat_folders::is_id;
use crate::reasoning::Effort;
use crate::turns::steps::{IN_BACKGROUND, Step, steps_of};

#[derive(Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Conversation {
    #[serde(default)]
    pub id: String,
    pub title: String,
    pub created: i64,
    pub updated: i64,
    pub prompt_id: Option<String>,
    /// how much its model reasons; none: as Settings' default (`reasoning`) says
    #[serde(default)]
    pub reasoning: Option<Effort>,
    /// its replies are read aloud as they're written; none: as the page last had it, or off
    #[serde(default)]
    pub speak: Option<bool>,
    /// it is given memories, and may save them; none: as the page last had it, or on
    #[serde(default)]
    pub memories: Option<bool>,
    /// the project it is in, if any: kept when it is first saved (a project that isn't there,
    /// deleted meanwhile, is none), and changed only by [`Store::move_conversation`], so a rename
    /// from a page that doesn't send it leaves it
    #[serde(default)]
    pub project_id: Option<String>,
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
    /// how many messages wait in its queues (see [`Store::enqueue`]); set by the store, not saved
    #[serde(default)]
    pub queued: u32,
}

/// Who a message is from.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize, Serialize, ts_rs::TS)]
#[serde(rename_all = "lowercase")]
pub enum Role {
    User,
    Assistant,
}

impl Role {
    /// As the database and the page have it.
    pub fn as_str(self) -> &'static str {
        match self {
            Role::User => "user",
            Role::Assistant => "assistant",
        }
    }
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
    pub role: Role,
    pub content: String,
    #[serde(flatten)]
    pub body: Map<String, Value>,
}

/// What [`conversation`] reads, in its order, of `conversations AS c`.
const COLUMNS: &str = "c.id, c.title, c.created, c.updated, c.prompt_id, c.leaf_id,
    EXISTS(SELECT 1 FROM drafts AS d WHERE d.conversation_id = c.id), c.unread,
    (SELECT COUNT(*) FROM queued AS q WHERE q.conversation_id = c.id), c.reasoning,
    c.project_id, c.speak, c.memories";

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
        queued: row.get(8)?,
        reasoning: row
            .get::<_, Option<String>>(9)?
            .as_deref()
            .and_then(Effort::named),
        project_id: row.get(10)?,
        speak: row.get::<_, Option<bool>>(11)?,
        memories: row.get::<_, Option<bool>>(12)?,
    })
}

/// A message id the page made: a UUID, or `m<position>` from before conversations were trees.
pub(super) fn valid_message_id(id: &str) -> bool {
    id.len() <= 64 && is_id(id)
}

/// The attachments a message names: its pictures (`images`, hashes) and the originals of what was
/// attached (`files`, each `{name, hash, mime, size}`).
pub(super) fn attachments_of(body: &Map<String, Value>) -> Result<Vec<&str>> {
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

/// The pictures a reply's steps keep ([`Step::pictures_kept`]), which the message names as long as
/// the store has them: a chat imported without them shows its steps without pictures.
pub(super) fn step_pictures_of(body: &Map<String, Value>) -> Vec<String> {
    let steps = steps_of(body);
    let kept = steps.iter().flat_map(Step::pictures_kept);
    let kept = kept.filter(|hash| valid_hash(hash));
    kept.map(str::to_owned).collect()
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

impl Message {
    /// Whether the message, a reply, read something from outside, however that ended.
    pub fn is_from_outside(&self) -> bool {
        let sources = self.body.get("sources").and_then(Value::as_array);
        sources.is_some_and(|sources| !sources.is_empty())
            || steps_of(&self.body).iter().any(Step::is_from_outside)
    }
}

impl Store {
    /// The chats in the list, those the search finds with `query`: not those in the bin.
    pub fn conversations(&self, query: Option<&str>) -> Result<Vec<Conversation>> {
        let db = self.connect()?;
        let mut stmt = db.prepare(&format!(
            "SELECT {COLUMNS} FROM conversations AS c
             WHERE c.binned IS NULL
               AND (?1 IS NULL OR c.title LIKE ?1 ESCAPE '!'
                    OR EXISTS (SELECT 1 FROM messages AS m WHERE m.conversation_id = c.id
                               AND m.content LIKE ?1 ESCAPE '!'))
             ORDER BY updated DESC, id"
        ))?;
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
        let tx = db.snapshot()?;
        let conversation = Self::entry(&tx, id)?;
        let messages = Self::messages(&tx, id)?;
        Ok((conversation, messages))
    }

    /// A conversation without its messages.
    pub fn conversation_entry(&self, id: &str) -> Result<Conversation> {
        Self::entry(&*self.connect()?, id)
    }

    fn entry(db: &Reads, id: &str) -> Result<Conversation> {
        db.query_row(
            &format!("SELECT {COLUMNS} FROM conversations AS c WHERE id = ?1"),
            [id],
            conversation,
        )
        .optional()?
        .ok_or(Error::Missing("Conversation not found."))
    }

    /// A conversation's messages, every branch's, oldest first.
    fn messages(db: &Reads, id: &str) -> Result<Vec<Message>> {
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
                role: serde_json::from_value(Value::String(role))?,
                content,
                body: serde_json::from_str(&body)?,
            })
        })
        .collect()
    }

    /// Saves a conversation's title, prompt and times, and with `set_leaf` its shown branch: a
    /// rename leaves the branch as it is.
    pub fn save_conversation(&self, entry: Conversation, set_leaf: bool) -> Result<()> {
        let db = self.connect()?;
        Self::not_binned(&db, &entry.id)?;
        db.execute(
            "INSERT INTO conversations
                 (id, title, created, updated, prompt_id, leaf_id, reasoning, project_id, speak,
                  memories)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?8, (SELECT id FROM projects WHERE id = ?9), ?10,
                     ?11)
             ON CONFLICT(id) DO UPDATE SET title = excluded.title,
                 updated = MAX(conversations.updated, excluded.updated), prompt_id = excluded.prompt_id,
                 leaf_id = CASE WHEN ?7 THEN excluded.leaf_id ELSE conversations.leaf_id END,
                 reasoning = COALESCE(excluded.reasoning, conversations.reasoning),
                 speak = COALESCE(excluded.speak, conversations.speak),
                 memories = COALESCE(excluded.memories, conversations.memories)",
            params![
                entry.id,
                entry.title,
                entry.created,
                entry.updated,
                entry.prompt_id,
                entry.leaf,
                set_leaf,
                entry.reasoning.map(Effort::name),
                entry.project_id,
                entry.speak,
                entry.memories
            ],
        )?;
        Ok(())
    }

    /// Starts a turn: the conversation made if it's new, else given `entry`'s prompt; the
    /// question saved, and the reply after it, empty, as the shown branch's end. Answers the
    /// branch to the question, which the request is made of. All of it is saved, or none of it.
    pub fn start_turn(
        &self,
        entry: Conversation,
        question: Message,
        reply: Message,
    ) -> Result<Vec<Message>> {
        let mut db = self.connect()?;
        let tx = db.write()?;
        Self::not_binned(&tx, &entry.id)?;
        for id in [&question.id, &reply.id] {
            if Self::has_message(&tx, &entry.id, id)? {
                return Err(Error::Invalid("That message is already saved."));
            }
        }
        tx.execute(
            "INSERT INTO conversations
                 (id, title, created, updated, prompt_id, reasoning, project_id, speak,
                  memories)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, (SELECT id FROM projects WHERE id = ?7), ?8, ?9)
             ON CONFLICT(id) DO UPDATE SET prompt_id = excluded.prompt_id,
                 reasoning = COALESCE(excluded.reasoning, conversations.reasoning),
                 speak = COALESCE(excluded.speak, conversations.speak),
                 memories = COALESCE(excluded.memories, conversations.memories)",
            params![
                entry.id,
                entry.title,
                entry.created,
                entry.updated,
                entry.prompt_id,
                entry.reasoning.map(Effort::name),
                entry.project_id,
                entry.speak,
                entry.memories
            ],
        )?;
        let (question_id, reply_id) = (question.id.clone(), reply.id.clone());
        Self::write_message(&tx, &entry.id, question)?;
        Self::write_message(&tx, &entry.id, reply)?;
        let branch = Self::lead_to(&tx, &entry.id, &reply_id, &question_id)?;
        tx.commit()?;
        Ok(branch)
    }

    /// Whether the conversation's replies are read aloud, as it's kept.
    pub fn speaks(&self, id: &str) -> Result<bool> {
        let speak: Option<Option<bool>> = self
            .connect()?
            .query_row(
                "SELECT speak FROM conversations WHERE id = ?1",
                [id],
                |row| row.get(0),
            )
            .optional()?;
        Ok(speak.flatten().unwrap_or(false))
    }

    /// Whether something was read from outside in a conversation, though the message that read it
    /// is gone from it (see [`Message::is_from_outside`] for those that are there).
    pub fn read_outside(&self, id: &str) -> Result<bool> {
        Ok(Self::outside_kept(&*self.connect()?, id)?)
    }

    fn outside_kept(db: &Reads, id: &str) -> rusqlite::Result<bool> {
        db.query_row(
            "SELECT EXISTS(SELECT 1 FROM conversations WHERE id = ?1 AND outside)",
            [id],
            |row| row.get(0),
        )
    }

    /// Keeps the conversation's prompt, reasoning level, reading aloud and memories as the page
    /// has them when a turn starts in it. A page that doesn't send one of these leaves the one
    /// kept.
    fn set_prompt(db: &Writing<'_>, entry: &Conversation) -> Result<()> {
        Self::not_binned(db, &entry.id)?;
        let count = db.execute(
            "UPDATE conversations SET prompt_id = ?1, reasoning = COALESCE(?3, reasoning),
                 speak = COALESCE(?4, speak), memories = COALESCE(?5, memories)
             WHERE id = ?2",
            params![
                entry.prompt_id,
                entry.id,
                entry.reasoning.map(Effort::name),
                entry.speak,
                entry.memories
            ],
        )?;
        if count == 0 {
            return Err(Error::Missing("Conversation not found."));
        }
        Ok(())
    }

    /// Makes `leaf` the end of the conversation's shown branch in `tx`; answers the branch to `to`.
    fn lead_to(tx: &Writing<'_>, id: &str, leaf: &str, to: &str) -> Result<Vec<Message>> {
        tx.execute(
            "UPDATE conversations SET leaf_id = ?1 WHERE id = ?2",
            params![leaf, id],
        )?;
        let mut messages = Self::messages(tx, id)?;
        Ok(branch(&mut messages, Some(to)))
    }

    /// A reply to be written again, beside the question's others: saved, empty, as the shown
    /// branch's end, or not at all. Answers the branch to the question.
    pub fn start_again(&self, entry: &Conversation, reply: Message) -> Result<Vec<Message>> {
        let mut db = self.connect()?;
        let tx = db.write()?;
        Self::set_prompt(&tx, entry)?;
        let messages = Self::messages(&tx, &entry.id)?;
        if messages.iter().any(|m| m.id == reply.id) {
            return Err(Error::Invalid("That message is already saved."));
        }
        let Some(question) = reply.parent.clone() else {
            return Err(Error::Invalid("A reply answers a question."));
        };
        if !messages
            .iter()
            .any(|m| m.id == question && m.role == Role::User)
        {
            return Err(Error::Invalid("A reply answers a question."));
        }
        let reply_id = reply.id.clone();
        Self::write_message(&tx, &entry.id, reply)?;
        let branch = Self::lead_to(&tx, &entry.id, &reply_id, &question)?;
        tx.commit()?;
        Ok(branch)
    }

    /// The reply ending the shown branch, stopped before it was done, to go on: saved as
    /// `take_up` readies it (`turns::going_on`), or not at all. Answers the branch to it, and it.
    pub fn start_continue(
        &self,
        entry: &Conversation,
        reply: &str,
        take_up: impl FnOnce(&mut Message),
    ) -> Result<(Vec<Message>, Message)> {
        let mut db = self.connect()?;
        let tx = db.write()?;
        Self::set_prompt(&tx, entry)?;
        let leaf: Option<String> = tx.query_row(
            "SELECT leaf_id FROM conversations WHERE id = ?1",
            [&entry.id],
            |row| row.get(0),
        )?;
        if leaf.as_deref() != Some(reply) {
            return Err(Error::Invalid("Only the last reply can go on."));
        }
        let Some(mut message) = Self::messages(&tx, &entry.id)?
            .into_iter()
            .find(|m| m.id == reply && m.role == Role::Assistant)
        else {
            return Err(Error::Invalid("Only a reply can go on."));
        };
        take_up(&mut message);
        Self::write_reply(&tx, &entry.id, &message)?;
        let branch = Self::lead_to(&tx, &entry.id, reply, reply)?;
        tx.commit()?;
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
        let tx = db.write()?;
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
        let tx = db.write()?;
        let row = tx
            .query_row(
                "SELECT parent_id, created, content, body FROM messages
                 WHERE conversation_id = ?1 AND id = ?2 AND role = 'assistant'",
                params![id, message],
                |row| {
                    Ok((
                        row.get(0)?,
                        row.get(1)?,
                        row.get(2)?,
                        row.get::<_, String>(3)?,
                    ))
                },
            )
            .optional()?;
        let Some((parent, created, content, body)) = row else {
            return Ok(None);
        };
        let mut reply = Message {
            id: message.to_owned(),
            parent,
            created,
            role: Role::Assistant,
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
        // in one transaction, so no one reads the note before the conversation is unread
        let mut db = self.connect()?;
        let tx = db.write()?;
        Self::write_message(&tx, id, event)?;
        if let Some(reply) = reply {
            Self::write_message(&tx, id, reply)?;
        }
        tx.execute(
            "UPDATE conversations SET unread = 1,
                 leaf_id = CASE WHEN ?1 THEN ?2 ELSE leaf_id END
             WHERE id = ?3",
            params![follows_leaf, last, id],
        )?;
        tx.commit()?;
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

    /// The pictures being made in the background when the server stopped, marked failed: no one
    /// follows them any more. A reply that can't be read is passed over, and doesn't keep the
    /// others' from being marked.
    pub(super) fn fail_background_pictures(db: &Writing<'_>) -> Result<()> {
        let mut stmt = db.prepare(
            "SELECT conversation_id, id, body FROM messages
             WHERE role = 'assistant' AND instr(body, ?1)",
        )?;
        let rows: Vec<(String, String, String)> = stmt
            .query_map([IN_BACKGROUND], |row| {
                Ok((row.get(0)?, row.get(1)?, row.get(2)?))
            })?
            .collect::<rusqlite::Result<_>>()?;
        for (conversation, id, body) in rows {
            let mut body: Map<String, Value> = match serde_json::from_str(&body) {
                Ok(body) => body,
                Err(error) => {
                    tracing::warn!(
                        "the pictures of reply {id} in conversation {conversation}, made at the \
                         last stop, are left as they are: it can't be read: {error}"
                    );
                    continue;
                }
            };
            let Some(steps) = body.get_mut("steps").and_then(Value::as_array_mut) else {
                continue;
            };
            let mut changed = false;
            for step in steps {
                changed |= Step::change(step, |step| match step {
                    Step::Image(step) => step.fail_in_background(
                        "The server restarted while ComfyUI made this picture.",
                    ),
                    _ => false,
                });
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

    /// Saves a reply's text and the rest in `tx`, keeping whether the reader left its Reasoning
    /// block open, and the files it names.
    pub(super) fn write_reply(tx: &Writing<'_>, id: &str, reply: &Message) -> Result<()> {
        let mut body = reply.body.clone();
        body.remove("thinkOpen");
        let mut files = attachments_of(&body)?;
        files.extend(skill_files_of(&body));
        let of_steps = step_pictures_of(&body);
        files.extend(of_steps.iter().map(String::as_str));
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
        let mut db = self.connect()?;
        let tx = db.write()?;
        Self::not_binned(&tx, id)?;
        let count = tx.execute(
            "UPDATE messages SET body = json_set(body, '$.summary', ?1)
             WHERE conversation_id = ?2 AND id = ?3",
            params![summary, id, message],
        )?;
        if count == 0 {
            return Err(Error::Missing("Message not found."));
        }
        Self::touch(&tx, id, now_ms())?;
        tx.commit()?;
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
        let mut db = self.connect()?;
        let tx = db.write()?;
        let old_images = Self::write_message(&tx, id, message)?;
        tx.commit()?;
        if !old_images.is_empty() {
            self.remove_files(&mut db);
        }
        Ok(())
    }

    /// Writes `message` into conversation `id` within `tx`, for save_message and add_event.
    /// Answers the attachments the message had before, which may be left unused now.
    pub(super) fn write_message(
        tx: &Writing<'_>,
        id: &str,
        message: Message,
    ) -> Result<Vec<String>> {
        if !valid_message_id(&message.id) {
            return Err(Error::Invalid("Invalid message id."));
        }
        Self::not_binned(tx, id)?;
        let images = attachments_of(&message.body)?;
        let now = now_ms();
        Self::touch(tx, id, now)?;
        if let Some(parent) = &message.parent
            && (parent == &message.id || !Self::has_message(tx, id, parent)?)
        {
            return Err(Error::Missing("The message's parent was not found."));
        }
        for hash in &images {
            if !Self::has_attachment(tx, hash)? {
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

        let old_images = Self::message_attachments(tx, id, Some(&message.id))?;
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
                message.role.as_str(),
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
        let of_steps = step_pictures_of(&message.body);
        for hash in skill_files_of(&message.body)
            .into_iter()
            .chain(of_steps.iter().map(String::as_str))
        {
            if Self::has_attachment(tx, hash)? {
                tx.execute(
                    "INSERT OR IGNORE INTO message_attachments (conversation_id, message_id, hash)
                     VALUES (?1, ?2, ?3)",
                    params![id, message.id, hash],
                )?;
            }
        }
        Self::queue_unused_files(tx, &old_images)?;
        Ok(old_images)
    }

    /// Saves the reader's preference without rewriting the turn.
    pub fn save_reasoning_open(&self, id: &str, message: &str, open: bool) -> Result<()> {
        let db = self.connect()?;
        Self::not_binned(&db, id)?;
        let count = db.execute(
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
        let tx = db.write()?;
        Self::not_binned(&tx, id)?;
        let deleted = Self::messages(&tx, id)?
            .into_iter()
            .find(|m| m.id == message);
        if deleted.is_some_and(|m| m.is_from_outside()) {
            // what was said after it may still go by it
            tx.execute("UPDATE conversations SET outside = 1 WHERE id = ?1", [id])?;
        }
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
        // a queue that followed it follows its parent; an edit of it goes with it
        tx.execute(
            "UPDATE queued SET after_id = ?1 WHERE conversation_id = ?2 AND after_id = ?3",
            params![parent, id, message],
        )?;
        tx.execute(
            "DELETE FROM queued WHERE conversation_id = ?1 AND edits_id = ?2",
            params![id, message],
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
        let tx = db.write()?;
        Self::not_binned(&tx, id)?;
        let source = tx
            .query_row(
                &format!("SELECT {COLUMNS} FROM conversations AS c WHERE id = ?1"),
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
        let outside = Self::outside_kept(&tx, id)?
            || (fork.mode == ForkMode::From && path[..at].iter().any(Message::is_from_outside));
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
            reasoning: source.reasoning,
            speak: source.speak,
            memories: source.memories,
            // beside its original
            project_id: source.project_id,
            leaf: kept.last().map(|m| m.id.clone()),
            draft: false,
            unread: false,
            queued: 0,
        };
        tx.execute(
            "INSERT INTO conversations
                 (id, title, created, updated, prompt_id, leaf_id, reasoning, project_id, speak,
                  memories, outside)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11)",
            params![
                copy.id,
                copy.title,
                copy.created,
                copy.updated,
                copy.prompt_id,
                copy.leaf,
                copy.reasoning.map(Effort::name),
                copy.project_id,
                copy.speak,
                copy.memories,
                outside
            ],
        )?;
        Self::copy_messages(&tx, id, &copy.id, &kept)?;
        tx.commit()?;
        Ok((copy, kept))
    }

    /// Puts the messages `kept` of conversation `from` in conversation `into`, with their files.
    fn copy_messages(db: &Writing<'_>, from: &str, into: &str, kept: &[Message]) -> Result<()> {
        for message in kept {
            db.execute(
                "INSERT INTO messages (conversation_id, id, parent_id, created, role, content, body)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
                params![
                    into,
                    message.id,
                    message.parent,
                    message.created,
                    message.role.as_str(),
                    message.content,
                    serde_json::to_string(&message.body)?
                ],
            )?;
            db.execute(
                "INSERT INTO message_attachments (conversation_id, message_id, hash)
                 SELECT ?1, message_id, hash FROM message_attachments
                 WHERE conversation_id = ?2 AND message_id = ?3",
                params![into, from, message.id],
            )?;
        }
        Ok(())
    }

    /// Deletes a conversation for good, from the bin or the list.
    pub fn delete_conversation(&self, id: &str) -> Result<()> {
        let mut db = self.connect()?;
        let tx = db.write()?;
        let old_images = Self::delete_in(&tx, id)?;
        Self::queue_unused_files(&tx, &old_images)?;
        tx.commit()?;
        self.remove_files(&mut db);
        Ok(())
    }

    /// Deletes a conversation within `tx`, its messages and draft with it. Answers the pictures
    /// its messages named, for the caller to queue once nothing else it deletes names them.
    pub(super) fn delete_in(tx: &Writing<'_>, id: &str) -> Result<Vec<String>> {
        let old_images = Self::message_attachments(tx, id, None)?;
        tx.execute("DELETE FROM conversations WHERE id = ?1", [id])?;
        // its draft's pictures are left for the sweep, as an unsent upload is
        tx.execute("DELETE FROM drafts WHERE conversation_id = ?1", [id])?;
        Self::drop_chat_memory_changes(tx, id)?;
        Ok(old_images)
    }

    /// Marks a conversation changed, or answers that there is none.
    fn touch(db: &Writing<'_>, id: &str, now: i64) -> Result<()> {
        if db.execute(
            "UPDATE conversations SET updated = MAX(updated, ?1) WHERE id = ?2",
            params![now, id],
        )? == 0
        {
            return Err(Error::Missing("Conversation not found."));
        }
        Ok(())
    }

    pub(super) fn has_conversation(db: &Reads, id: &str) -> Result<bool> {
        Ok(db.query_row(
            "SELECT EXISTS(SELECT 1 FROM conversations WHERE id = ?1)",
            [id],
            |row| row.get(0),
        )?)
    }

    pub(super) fn has_message(db: &Reads, id: &str, message: &str) -> Result<bool> {
        Ok(db.query_row(
            "SELECT EXISTS(SELECT 1 FROM messages WHERE conversation_id = ?1 AND id = ?2)",
            params![id, message],
            |row| row.get(0),
        )?)
    }

    /// The pictures a conversation's messages name: one message's, or all of them.
    fn message_attachments(db: &Reads, id: &str, message: Option<&str>) -> Result<Vec<String>> {
        let mut stmt = db.prepare(
            "SELECT DISTINCT hash FROM message_attachments
             WHERE conversation_id = ?1 AND (?2 IS NULL OR message_id = ?2)",
        )?;
        Ok(stmt
            .query_map(params![id, message], |row| row.get(0))?
            .collect::<rusqlite::Result<_>>()?)
    }
}

#[cfg(test)]
pub(super) mod tests {
    use serde_json::json;

    use super::*;

    pub(crate) fn chat(id: &str) -> Conversation {
        Conversation {
            id: id.into(),
            title: "Chat".into(),
            created: 1,
            updated: 1,
            prompt_id: None,
            reasoning: None,
            speak: None,
            memories: None,
            project_id: None,
            leaf: None,
            draft: false,
            unread: false,
            queued: 0,
        }
    }

    #[test]
    fn a_conversation_keeps_its_reasoning_level() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::open(dir.path()).unwrap();
        // from before there were levels: none kept, so Settings' default
        store.save_conversation(chat("old"), true).unwrap();
        assert_eq!(store.conversation("old").unwrap().0.reasoning, None);

        let mut entry = chat("chat");
        entry.reasoning = Some(Effort::Xhigh);
        store.save_conversation(entry, true).unwrap();
        let level = |id: &str| store.conversation(id).unwrap().0.reasoning;
        assert_eq!(level("chat"), Some(Effort::Xhigh));
        let listed = store.conversations(None).unwrap();
        assert_eq!(
            listed.iter().find(|c| c.id == "chat").unwrap().reasoning,
            Some(Effort::Xhigh)
        );
        // a page that doesn't say, as a rename, leaves it
        store.save_conversation(chat("chat"), false).unwrap();
        assert_eq!(level("chat"), Some(Effort::Xhigh));
        // a turn started with another level keeps that one
        let mut turned = chat("chat");
        turned.reasoning = Some(Effort::None);
        store
            .start_turn(
                turned,
                message("q1", None, "hi", &[]),
                message("a1", Some("q1"), "", &[]),
            )
            .unwrap();
        assert_eq!(level("chat"), Some(Effort::None));
        let mut again = chat("chat");
        again.reasoning = Some(Effort::Low);
        store
            .start_again(&again, message("a1b", Some("q1"), "", &[]))
            .unwrap();
        assert_eq!(level("chat"), Some(Effort::Low));
        // the page's name for it
        let json = serde_json::to_value(store.conversation("chat").unwrap().0).unwrap();
        assert_eq!(json["reasoning"], "low");
        // a fork takes it along
        let fork = Fork {
            into: "copy".into(),
            title: "Copy".into(),
            message: "q1".into(),
            leaf: None,
            mode: ForkMode::To,
            summary: None,
        };
        store.fork("chat", fork).unwrap();
        assert_eq!(level("copy"), Some(Effort::Low));
    }

    pub(crate) fn message(
        id: &str,
        parent: Option<&str>,
        content: &str,
        images: &[&str],
    ) -> Message {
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
    fn a_reply_that_can_t_be_read_at_a_restart_keeps_no_other_s_pictures_from_failing() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::open(dir.path()).unwrap();
        for id in ["before", "odd", "after"] {
            store.save_conversation(chat(id), true).unwrap();
            let reply: Message = serde_json::from_value(json!({"id": id, "parent": null,
                "role": "assistant", "content": "It's on its way.", "finish": "stop", "steps": [
                    {"kind": "image", "state": "running", "background": true}]}))
            .unwrap();
            store.save_message(id, reply).unwrap();
        }
        // JSON, but not a message's
        let odd = "UPDATE messages SET body = json_array(json(body)) WHERE id = 'odd'";
        assert_eq!(store.connect().unwrap().execute(odd, []).unwrap(), 1);
        drop(store);

        let store = Store::open(dir.path()).unwrap();
        for id in ["before", "after"] {
            let (_, messages) = store.conversation(id).unwrap();
            assert_eq!(messages[0].body["steps"][0]["state"], "err", "{id}");
        }
    }

    #[test]
    fn a_reply_that_isn_t_json_keeps_the_store_from_nothing_but_its_own_chat() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::open(dir.path()).unwrap();
        for id in ["before", "cut", "after"] {
            store.save_conversation(chat(id), true).unwrap();
            let reply: Message = serde_json::from_value(json!({"id": id, "parent": null,
                "role": "assistant", "content": "It's on", "finish": "running", "steps": [
                    {"kind": "image", "state": "running", "background": true}]}))
            .unwrap();
            store.save_message(id, reply).unwrap();
        }
        // cut short, as by a disk that filled
        let cut = "UPDATE messages SET body = substr(body, 1, length(body) / 2) WHERE id = 'cut'";
        assert_eq!(store.connect().unwrap().execute(cut, []).unwrap(), 1);
        drop(store);

        let store = Store::open(dir.path()).unwrap();
        for id in ["before", "after"] {
            let (_, messages) = store.conversation(id).unwrap();
            assert_eq!(messages[0].body["finish"], "incomplete", "{id}");
            assert_eq!(messages[0].body["steps"][0]["state"], "err", "{id}");
        }
        assert_eq!(store.conversations(None).unwrap().len(), 3);
        assert_eq!(store.conversations(Some("on")).unwrap().len(), 3);
        assert!(store.conversation("cut").is_err());
        // and it opens again, with the reply as it is
        drop(store);
        let store = Store::open(dir.path()).unwrap();
        // the chat can be thrown away
        store.bin_conversation("cut", 1, |_| false).unwrap();
        assert_eq!(
            store.empty_bin(&["cut".into()], |_| false).unwrap(),
            ["cut"]
        );
        assert_eq!(store.conversations(None).unwrap().len(), 2);
    }

    #[test]
    fn a_message_is_saved_and_edited_in_its_place_in_the_tree() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::open(dir.path()).unwrap();
        store.save_conversation(chat("chat"), true).unwrap();
        save_line(&store, "chat", &["question", "answer", "next"]);
        // another answer beside the first, and the first edited: nothing else changes. Messages
        // are in the order they were saved, to the millisecond, so this one is saved a later one.
        std::thread::sleep(std::time::Duration::from_millis(2));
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
    fn a_summary_whose_saving_fails_halfway_isn_t_kept() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::open(dir.path()).unwrap();
        store.save_conversation(chat("chat"), true).unwrap();
        store
            .save_message("chat", message("q", None, "first", &[]))
            .unwrap();
        let db = store.connect().unwrap();
        db.execute(
            "CREATE TRIGGER full BEFORE UPDATE OF updated ON conversations
             BEGIN SELECT RAISE(ABORT, 'database or disk is full'); END",
            [],
        )
        .unwrap();
        assert!(store.save_summary("chat", "q", "Earlier").is_err());
        let (_, messages) = store.conversation("chat").unwrap();
        assert_eq!(messages[0].body.get("summary"), None);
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
}
