//! The reply as a turn writes it: each change is saved in time, and sent to the pages
//! following.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use serde_json::{Map, Value, json};

use super::steps::{RoundEnd, Step};
use super::{Phase, Turn, TurnEvent};
use crate::App;
use crate::store::Message;

/// How often a reply being written is saved, at most.
const SAVE_EVERY: Duration = Duration::from_secs(1);

/// Where something begins in the reply's text and reasoning.
#[derive(Clone, Copy)]
pub(super) struct Mark {
    content: usize,
    reasoning: usize,
}

/// The reply as it is written: each change saved in time and sent to the pages following.
pub(super) struct Reply {
    pub(super) app: Arc<App>,
    pub(super) turn: Arc<Turn>,
    pub(super) conversation: String,
    pub(super) message: Message,
    pub(super) saved: Instant,
    /// the speech session the reply's text is read into, when it's read aloud
    pub(super) speech: Option<crate::speech::Feed>,
    /// how many messages the user steering the turn added: theirs, and the replies after them
    pub(super) added: i64,
    /// the call being answered did nothing, being past its tool's limit for the answer
    past_limit: AtomicBool,
}

impl Reply {
    /// The reply `message` of `conversation`, as it is saved when the turn starts.
    pub(super) fn new(
        app: Arc<App>,
        turn: Arc<Turn>,
        conversation: String,
        message: Message,
        speech: Option<crate::speech::Feed>,
    ) -> Self {
        Reply {
            app,
            turn,
            conversation,
            message,
            saved: Instant::now(),
            speech,
            added: 0,
            past_limit: AtomicBool::new(false),
        }
    }

    /// Notes that the call being answered does nothing, being past its tool's limit for the
    /// answer, and gives back `told`, what the model is told of it. The turn counts such calls,
    /// to end an answer whose model keeps making them (last_round.rs): it goes by this, and
    /// not by how a tool words it.
    pub(super) fn past_limit(&self, told: String) -> String {
        self.past_limit.store(true, Ordering::Relaxed);
        told
    }

    /// Whether a call answered since this was last asked was past its tool's limit.
    pub(super) fn was_past_limit(&mut self) -> bool {
        std::mem::take(self.past_limit.get_mut())
    }

    /// The turn goes on in another reply, saved already: the user steered this one with `said`
    /// messages, and it is saved as it ended. What is read aloud goes on.
    pub(super) fn goes_on_as(&mut self, message: Message, said: i64) {
        self.message = message;
        self.added += said + 1;
        self.saved = Instant::now();
    }

    pub(super) fn phase(&self, phase: Phase) {
        self.turn.phase(phase);
    }

    pub(super) fn content(&self) -> &str {
        &self.message.content
    }

    pub(super) fn reasoning(&self) -> &str {
        self.message
            .body
            .get("reasoning")
            .and_then(Value::as_str)
            .unwrap_or("")
    }

    pub(super) fn add_content(&mut self, text: &str) {
        self.message.content.push_str(text);
        if let Some(speech) = self.speech.as_mut() {
            speech.say(text);
        }
        self.turn.emit(TurnEvent::Content { text });
    }

    pub(super) fn add_reasoning(&mut self, text: &str) {
        match self.message.body.get_mut("reasoning") {
            Some(Value::String(reasoning)) => reasoning.push_str(text),
            _ => {
                self.message.body.insert("reasoning".into(), json!(text));
            }
        }
        self.turn.emit(TurnEvent::Reasoning { text });
    }

    /// The end of what is written so far: a round begins here.
    pub(super) fn mark(&self) -> Mark {
        Mark {
            content: self.content().len(),
            reasoning: self.reasoning().len(),
        }
    }

    /// Whether what was written since `mark` can be taken back: text already read aloud can't be
    /// unsaid.
    pub(super) fn can_cut_back(&self, mark: Mark) -> bool {
        self.speech.is_none() || self.content().len() == mark.content
    }

    /// Takes back the text written since `mark` but its first `kept` bytes. What was thought
    /// stays.
    pub(super) fn cut_text_back(&mut self, mark: Mark, kept: usize) {
        self.cut_back(Mark {
            content: mark.content + kept,
            reasoning: self.reasoning().len(),
        });
    }

    /// Takes back what was written since `mark`, here and on the pages.
    pub(super) fn cut_back(&mut self, mark: Mark) {
        self.message.content.truncate(mark.content);
        if let Some(Value::String(reasoning)) = self.message.body.get_mut("reasoning") {
            reasoning.truncate(mark.reasoning);
        }
        let fields = Map::from_iter([
            ("content".to_owned(), json!(self.content())),
            ("reasoning".to_owned(), json!(self.reasoning())),
        ]);
        self.turn.emit(TurnEvent::Reply { fields });
    }

    /// Sets one of the reply's other fields: its web steps, sources, skills. The steps and files
    /// of pictures being made in the background are as their jobs have them, which are newer.
    pub(super) fn set(&mut self, field: &str, mut value: Value) {
        self.message.body.insert(field.into(), value.clone());
        if field == "steps" || field == "files" {
            self.app.jobs.merge_into(&mut self.message);
            value = self.message.body[field].clone();
        }
        let fields = Map::from_iter([(field.to_owned(), value)]);
        self.turn.emit(TurnEvent::Reply { fields });
    }

    pub(super) fn field(&self, field: &str) -> Vec<Value> {
        self.message
            .body
            .get(field)
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default()
    }

    /// Adds a step to the reply, and answers where it is.
    pub(super) fn add_step(&mut self, step: Step) -> usize {
        let mut steps = self.field("steps");
        steps.push(json!(step));
        self.set("steps", json!(steps));
        steps.len() - 1
    }

    /// Sets the reply's step `at`, as it is now.
    pub(super) fn set_step(&mut self, at: usize, step: Step) {
        let mut steps = self.field("steps");
        steps[at] = json!(step);
        self.set("steps", json!(steps));
    }

    /// A round of tool calls is over: where it ended is kept on the reply (`rounds`), so that
    /// its reasoning, its text and its steps can be told from the next round's.
    pub(super) fn end_round(&mut self) {
        let end = RoundEnd {
            reasoning: self.reasoning().encode_utf16().count(),
            content: self.message.content.encode_utf16().count(),
            steps: self.field("steps").len(),
        };
        let mut rounds = self.field("rounds");
        rounds.push(json!(end));
        self.set("rounds", json!(rounds));
    }

    pub(super) async fn save(&mut self) {
        self.saved = Instant::now();
        self.app.jobs.merge_into(&mut self.message);
        let message = self.message.clone();
        let conversation = self.conversation.clone();
        let app = self.app.clone();
        // what pictures being made in the background have of it, as the save begins: a job may
        // have saved a newer step since
        let saved = self
            .app
            .store
            .run(move |store| {
                store.save_reply_merged(&conversation, &message, |reply| {
                    app.jobs.merge_into(reply);
                })
            })
            .await;
        if let Err(error) = saved {
            tracing::warn!("saving the reply being written: {error}");
        }
    }

    pub(super) async fn save_in_time(&mut self) {
        if self.saved.elapsed() >= SAVE_EVERY {
            self.save().await;
        }
    }
}
