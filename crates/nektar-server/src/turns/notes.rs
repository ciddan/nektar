//! Notes from Nektar in a chat, of something that happened while no one asked: pictures made in
//! the background ([`super::jobs`]), and trainings (`runpod/tell.rs`). A note is a user message
//! the model reads, at the end of the branch the reply it is about was written on, and marks the
//! conversation unread. The model may answer it, in a turn the server starts.
//!
//! The notes of trainings are kept in the store until they are in their chats, as a training
//! outlives the server. A page asks for those that came since it last did (`GET
//! /trainings/notes`), and has the older ones with the conversation.

use std::collections::VecDeque;
use std::sync::Arc;
use std::time::Duration;

use parking_lot::Mutex;
use serde_json::{Map, Value, json};

use super::begin::start_reply;
use super::{Begun, Kind, TurnSettings, empty_reply, give_up};
use crate::App;
use crate::store::{Error, Message, Role, Store, TrainingNote, now_ms};

/// A note to put in a chat.
pub(super) struct Note {
    pub(super) conversation: String,
    /// the reply it is about
    pub(super) about: String,
    /// what the store keeps it under, of a training's: it may be withdrawn there meanwhile
    pub(super) key: Option<String>,
    /// what the model reads
    pub(super) text: String,
    /// what the page shows it by
    pub(super) body: Map<String, Value>,
    /// the model answers it, with these
    pub(super) answered: Option<TurnSettings>,
}

/// What came of a note.
pub(super) enum Posted {
    /// a reply is being written: later
    Busy,
    /// the reply it is about is gone, its chat is in the bin, or the chat was told another way
    Nowhere,
    /// the store failed, which is logged: later too, but another chat's may go in now
    Failed,
    Quiet(Message),
    /// with the model's answer, which the turn writes
    Answered {
        note: Message,
        answer: Message,
        turn: String,
    },
}

impl Posted {
    /// What came of a note that couldn't be put in its chat.
    fn not(error: &Error) -> Self {
        match error {
            Error::Missing(_) | Error::Invalid(_) => Posted::Nowhere,
            Error::Conflict(_) | Error::Internal(_) => {
                tracing::warn!("putting a note in a chat: {error}");
                Posted::Failed
            }
        }
    }
}

/// Puts a note in its chat, and has the model answer it, if it is to.
pub(super) async fn put_in_chat(app: &Arc<App>, note: Note) -> Posted {
    let Note {
        conversation,
        about,
        key,
        text,
        body,
        answered,
    } = note;
    let answer_id = answered.as_ref().map(|_| crate::random_hex(32));
    // the runner, held while the note goes in, so no question goes in beside it
    let Ok(turn) = app.turns.begin(
        Kind::Event,
        &conversation,
        answer_id.as_deref().unwrap_or(""),
    ) else {
        return Posted::Busy;
    };
    let id = conversation.clone();
    let end = app
        .store
        .run(move |store| {
            // with the runner held: a chat binned since doesn't hear of it
            store.refuse_binned(&id)?;
            // and a reply that told the chat what the note says is over by now
            if let Some(key) = &key
                && !store.training_note_waits(key)?
            {
                return Ok(None);
            }
            store.branch_end_from(&id, &about)
        })
        .await;
    let end = match end {
        Ok(Some(end)) => end,
        nowhere => {
            give_up(app, &turn);
            return nowhere.map_or_else(|error| Posted::not(&error), |_| Posted::Nowhere);
        }
    };
    let created = now_ms();
    let note = Message {
        id: crate::random_hex(32),
        parent: Some(end),
        created,
        role: Role::User,
        content: text,
        body,
    };

    let (Some(answer_id), Some(settings)) = (answer_id, answered) else {
        let saved = note.clone();
        let posted = app
            .store
            .run(move |store| store.add_event(&conversation, saved, None))
            .await;
        give_up(app, &turn);
        return match posted {
            Ok(_) => Posted::Quiet(note),
            Err(error) => Posted::not(&error),
        };
    };
    // the answer: written as the reply the note is about was
    let answer = empty_reply(answer_id, &note.id, created + 1);
    let begun = Begun::Event(note.clone(), answer.clone());
    let save = move |store: &Store| {
        let (entry, _) = store.conversation(&conversation)?;
        Ok((begun.save(store, entry, None)?, ()))
    };
    if let Err(error) = start_reply(app, &turn, settings, None, save).await {
        return Posted::not(&error);
    }
    Posted::Answered {
        note,
        answer,
        turn: turn.id.clone(),
    }
}

/// How long the pages can ask for a note that came: a training takes hours, in which the
/// computer a page is open on may sleep.
const ARRIVED_FOR: Duration = Duration::from_hours(48);

/// The notes of trainings put in chats since the server began, for the pages open then.
pub struct Arrived(Mutex<Came>);

struct Came {
    /// before this, notes may have come that aren't in `notes`
    whole_from: u64,
    /// each with the time it came, which no other has
    notes: VecDeque<(u64, Value)>,
}

impl Default for Arrived {
    fn default() -> Self {
        Self(Mutex::new(Came {
            whole_from: now(),
            notes: VecDeque::new(),
        }))
    }
}

fn now() -> u64 {
    u64::try_from(now_ms()).unwrap_or_default()
}

impl Arrived {
    fn add(&self, note: Value) {
        let mut came = self.0.lock();
        let kept_from = now().saturating_sub(millis(ARRIVED_FOR));
        while let Some((at, _)) = came.notes.front()
            && *at < kept_from
        {
            came.whole_from = at + 1;
            came.notes.pop_front();
        }
        let after = came.notes.back().map_or(0, |(last, _)| last + 1);
        came.notes.push_back((now().max(after), note));
    }

    /// The notes after `seen`, the oldest first, and the time to ask from next; `missed`: others
    /// came that aren't here any more, so the page reads its conversation again. With 0 there are
    /// none: a page that begins has them with its conversations.
    pub fn after(&self, seen: u64) -> Value {
        let came = self.0.lock();
        let new = came.notes.iter().filter(|(at, _)| seen > 0 && *at > seen);
        let new: Vec<&Value> = new.map(|(_, note)| note).collect();
        let last = came.notes.back().map(|(at, _)| *at);
        // not simply the time now: a note may come in the same millisecond
        let next = last.unwrap_or(came.whole_from).max(seen);
        json!({"notes": new, "after": next, "missed": seen > 0 && seen < came.whole_from})
    }
}

fn millis(time: Duration) -> u64 {
    u64::try_from(time.as_millis()).unwrap_or(u64::MAX)
}

/// Puts the notes of trainings that wait in their chats, the oldest first, while the runner is
/// free. Of several for one chat only the last is answered, for all of them. A chat whose note the
/// store failed to keep is passed over, with its later ones, until this is next called: also one
/// of those that `failed` already, whose other notes come first.
pub(super) async fn post_training_notes(app: &Arc<App>, mut failed: Vec<String>) {
    let waiting = match app.store.run(|store| store.training_notes_waiting()).await {
        Ok(waiting) => waiting,
        Err(error) => {
            tracing::warn!("the notes of trainings: {error}");
            return;
        }
    };
    // the chats with a note that is to be answered, by a later one
    let mut unanswered: Vec<String> = Vec::new();
    for (i, waits) in waiting.iter().enumerate() {
        let conversation = &waits.ask.conversation;
        if failed.contains(conversation) {
            continue;
        }
        let more = waiting[i + 1..]
            .iter()
            .any(|later| later.ask.conversation == *conversation);
        let answered = waits.note["look"] == true || unanswered.contains(conversation);
        if answered && more {
            unanswered.push(conversation.clone());
        }
        match put_in_chat(app, training_note(waits, answered && !more)).await {
            Posted::Busy => return,
            Posted::Failed => {
                failed.push(conversation.clone());
                continue;
            }
            Posted::Nowhere => {}
            Posted::Quiet(note) => {
                let came = json!({"conversation": conversation, "note": note});
                app.arrived.add(came);
            }
            Posted::Answered { note, answer, turn } => {
                let came = json!({
                    "conversation": conversation, "note": note, "reply": answer, "turn": turn,
                });
                app.arrived.add(came);
            }
        }
        let (key, now) = (waits.key.clone(), app.clock.now_ms());
        let posted = app.store.run(move |s| s.training_note_posted(&key, now));
        if let Err(error) = posted.await {
            tracing::warn!("the notes of trainings: {error}");
            return;
        }
    }
}

fn training_note(waits: &TrainingNote, answered: bool) -> Note {
    let TrainingNote { key, ask, note } = waits;
    let mut body = note["shown"].as_object().cloned().unwrap_or_default();
    body.insert("event".into(), json!("training"));
    body.insert("about".into(), json!(ask.message));
    body.insert("step".into(), json!(ask.step));
    let settings = || serde_json::from_value(ask.settings.clone()).ok();
    Note {
        conversation: ask.conversation.clone(),
        about: ask.message.clone(),
        key: Some(key.clone()),
        text: note["text"].as_str().unwrap_or_default().to_owned(),
        body,
        answered: answered.then(settings).flatten(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_page_is_given_the_notes_since_it_last_asked() {
        let arrived = Arrived::default();
        arrived.add(json!("before"));
        let first = arrived.after(0);
        assert_eq!(first["notes"], json!([]));
        arrived.add(json!("one"));
        arrived.add(json!("two"));
        let next = arrived.after(first["after"].as_u64().unwrap());
        assert_eq!(next["notes"], json!(["one", "two"]));
        assert_eq!(next["missed"], false);
        let last = arrived.after(next["after"].as_u64().unwrap());
        assert_eq!(last["notes"], json!([]));
        assert_eq!(last["after"], next["after"]);
    }

    #[test]
    fn a_page_that_asks_from_before_a_restart_is_told_it_may_have_missed_some() {
        let arrived = Arrived::default();
        assert_eq!(arrived.after(5)["missed"], true);
        assert_eq!(arrived.after(0)["missed"], false);
    }
}
