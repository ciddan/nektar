//! What a turn tells the pages following it: the events of `GET /turns/{turn}/events`, each a
//! JSON object that says its `type`. The page's side of them is `TurnEvent` in `turns-api.ts`.

use serde::Serialize;
use serde_json::{Map, Value};
use ts_rs::TS;

use crate::store::Message;

/// What a turn is doing, as the page shows it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, TS)]
#[serde(rename_all = "lowercase")]
#[ts(rename = "TurnPhase")]
pub enum Phase {
    /// ComfyUI has the GPU, and the reply waits for it
    Waiting,
    /// the model is loading
    Loading,
    /// the model reads the prompt
    Reading,
    Thinking,
    Writing,
    /// the web is searched, or a page of it read
    Searching,
    /// code runs in the sandbox
    Running,
    /// a workflow makes a picture
    Generating,
    Summarizing,
}

/// One event of a turn.
#[derive(Serialize, TS)]
#[serde(tag = "type", rename_all = "lowercase")]
pub enum TurnEvent<'a> {
    /// the reply, as saved before anything is written
    Start {
        #[ts(type = "Msg")]
        reply: &'a Message,
    },
    /// more of the reply's text
    Content {
        text: &'a str,
    },
    /// more of its reasoning
    Reasoning {
        text: &'a str,
    },
    /// others of the reply's fields, each whole: its steps, sources, skills
    Reply {
        #[ts(type = "Partial<Msg>")]
        fields: Map<String, Value>,
    },
    Phase {
        phase: Phase,
    },
    /// the title the model gave the conversation
    Title {
        title: &'a str,
    },
    /// the summary kept on a message, of what comes before it
    Summary {
        message: &'a str,
        summary: &'a str,
    },
    /// a picture being made by the reply's step `step`, as far as it is. Sent in place of the
    /// one before and not kept: a page that comes later gets only the newest.
    Preview {
        step: usize,
        src: &'a str,
    },
    /// the turn's work is done
    End(End<'a>),
}

/// How a turn's work ended: with one of these.
#[derive(Default, Serialize, TS)]
#[ts(rename = "TurnEnd", optional_fields)]
pub struct End<'a> {
    /// the reply, as saved: one that failed says so in its `finish` and `error`
    #[serde(skip_serializing_if = "Option::is_none")]
    #[ts(type = "Msg", optional)]
    reply: Option<&'a Message>,
    /// the summary, for a turn that writes one alone
    #[serde(skip_serializing_if = "Option::is_none")]
    summary: Option<&'a str>,
    /// what went wrong, when there is no reply to show
    #[serde(skip_serializing_if = "Option::is_none")]
    error: Option<&'a str>,
    /// the user stopped a summary
    #[serde(skip_serializing_if = "Option::is_none")]
    stopped: Option<bool>,
}

impl<'a> End<'a> {
    pub fn reply(reply: &'a Message) -> Self {
        End {
            reply: Some(reply),
            ..End::default()
        }
    }

    pub fn summary(summary: &'a str) -> Self {
        End {
            summary: Some(summary),
            ..End::default()
        }
    }

    pub fn failed(why: &'a str) -> Self {
        End {
            error: Some(why),
            ..End::default()
        }
    }

    pub fn stopped() -> Self {
        End {
            stopped: Some(true),
            ..End::default()
        }
    }
}

impl TurnEvent<'_> {
    /// The event as the pages are sent it.
    pub fn json(&self) -> String {
        serde_json::to_string(self).expect("an event serializes")
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn sent(event: &TurnEvent) -> Value {
        serde_json::from_str(&event.json()).unwrap()
    }

    #[test]
    fn each_event_is_sent_as_the_page_reads_it() {
        let reply: Message = serde_json::from_value(json!({
            "id": "r1", "parent": "q1", "created": 5, "role": "assistant", "content": "",
            "finish": "running",
        }))
        .unwrap();
        let reply_json = serde_json::to_value(&reply).unwrap();
        assert_eq!(
            sent(&TurnEvent::Start { reply: &reply }),
            json!({"type": "start", "reply": reply_json})
        );
        assert_eq!(
            sent(&TurnEvent::Content { text: "Hi" }),
            json!({"type": "content", "text": "Hi"})
        );
        assert_eq!(
            sent(&TurnEvent::Reasoning { text: "Hm" }),
            json!({"type": "reasoning", "text": "Hm"})
        );
        let fields = Map::from_iter([("steps".to_owned(), json!([]))]);
        assert_eq!(
            sent(&TurnEvent::Reply { fields }),
            json!({"type": "reply", "fields": {"steps": []}})
        );
        assert_eq!(
            sent(&TurnEvent::Phase {
                phase: Phase::Summarizing
            }),
            json!({"type": "phase", "phase": "summarizing"})
        );
        assert_eq!(
            sent(&TurnEvent::Title { title: "Birds" }),
            json!({"type": "title", "title": "Birds"})
        );
        assert_eq!(
            sent(&TurnEvent::Summary {
                message: "q2",
                summary: "So far"
            }),
            json!({"type": "summary", "message": "q2", "summary": "So far"})
        );
        assert_eq!(
            sent(&TurnEvent::Preview {
                step: 2,
                src: "data:image/png;base64,AAAA"
            }),
            json!({"type": "preview", "step": 2, "src": "data:image/png;base64,AAAA"})
        );
    }

    #[test]
    fn a_turn_ends_with_a_reply_a_summary_or_why_not() {
        let reply: Message = serde_json::from_value(json!({
            "id": "r1", "role": "assistant", "content": "Hello", "finish": "stop",
        }))
        .unwrap();
        let reply_json = serde_json::to_value(&reply).unwrap();
        assert_eq!(
            sent(&TurnEvent::End(End::reply(&reply))),
            json!({"type": "end", "reply": reply_json})
        );
        assert_eq!(
            sent(&TurnEvent::End(End::summary("So far"))),
            json!({"type": "end", "summary": "So far"})
        );
        assert_eq!(
            sent(&TurnEvent::End(End::failed("no model"))),
            json!({"type": "end", "error": "no model"})
        );
        assert_eq!(
            sent(&TurnEvent::End(End::stopped())),
            json!({"type": "end", "stopped": true})
        );
    }
}
