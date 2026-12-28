//! How a reply ended, or that it is still being written: its `finish`, as it is kept.

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};
use ts_rs::TS;

/// A reply's field that says how it ended.
const FIELD: &str = "finish";

/// How a reply ended, or that it is being written.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "lowercase")]
pub enum Finish {
    /// it is being written
    Running,
    /// the model said all it had to
    Stop,
    /// the model's output reached its limit
    Length,
    /// the context is full
    Full,
    /// the turn was out of rounds of tool calls, with calls left that weren't run
    Limit,
    /// the user stopped it
    Aborted,
    /// the user steered it: another reply goes on from it
    Steered,
    /// it failed, and the reply's `error` says why
    Error,
    /// the runner's answer ended without saying how, or the server stopped
    Incomplete,
    /// what else the runner said its answer ended with, in its own word
    #[serde(untagged)]
    #[ts(skip)]
    Other(String),
}

impl Finish {
    /// What a reply's `body` says; none when it doesn't, as one written before it was kept.
    pub fn of(body: &Map<String, Value>) -> Option<Self> {
        Self::deserialize(body.get(FIELD)?).ok()
    }

    /// How a runner said its answer ended (`finish_reason`).
    pub fn said(reason: &str) -> Self {
        serde_json::from_value(json!(reason)).unwrap_or_else(|_| Finish::Other(reason.to_owned()))
    }

    /// Writes it in a reply's `body`.
    pub fn set(&self, body: &mut Map<String, Value>) {
        body.insert(FIELD.into(), json!(self));
    }

    /// The word it is kept as, which the store's queries go by.
    pub fn word(&self) -> String {
        match json!(self) {
            Value::String(word) => word,
            other => other.to_string(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_reply_s_end_is_kept_in_the_words_it_always_was() {
        for (finish, word) in [
            (Finish::Running, "running"),
            (Finish::Stop, "stop"),
            (Finish::Length, "length"),
            (Finish::Full, "full"),
            (Finish::Limit, "limit"),
            (Finish::Aborted, "aborted"),
            (Finish::Steered, "steered"),
            (Finish::Error, "error"),
            (Finish::Incomplete, "incomplete"),
            // a runner's own
            (Finish::Other("tool_calls".to_owned()), "tool_calls"),
        ] {
            let mut body = Map::new();
            finish.set(&mut body);
            assert_eq!(Value::Object(body.clone()), json!({"finish": word}));
            assert_eq!(Finish::of(&body), Some(finish.clone()));
            assert_eq!((finish.word().as_str(), Finish::said(word)), (word, finish));
        }
        for unsaid in [json!({}), json!({"finish": null}), json!({"finish": 3})] {
            assert_eq!(Finish::of(unsaid.as_object().unwrap()), None);
        }
    }
}
