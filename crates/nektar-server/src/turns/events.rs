//! What a turn tells the pages following it: the events of `GET /turns/{turn}/events`, each a
//! JSON object that says its `type`. The page's side of them is `TurnEvent` in `turns-api.ts`.

use serde::ser::SerializeMap;
use serde::{Serialize, Serializer};
use serde_json::{Map, Value};

use crate::store::Message;

/// What a turn is doing, as the page shows it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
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
#[derive(Serialize)]
#[serde(tag = "type", rename_all = "lowercase")]
pub enum TurnEvent<'a> {
    /// the reply, as saved before anything is written
    Start {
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

/// How a turn's work ended.
pub enum End<'a> {
    /// with the reply, as saved: one that failed says so in its `finish` and `error`
    Reply(&'a Message),
    /// with a summary alone, for a turn that writes one
    Summary(&'a str),
    /// without a reply to show: this went wrong
    Failed(&'a str),
    /// the user stopped a summary
    Stopped,
}

impl Serialize for End<'_> {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let mut map = serializer.serialize_map(Some(1))?;
        match self {
            End::Reply(reply) => map.serialize_entry("reply", reply)?,
            End::Summary(summary) => map.serialize_entry("summary", summary)?,
            End::Failed(why) => map.serialize_entry("error", why)?,
            End::Stopped => map.serialize_entry("stopped", &true)?,
        }
        map.end()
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
            sent(&TurnEvent::End(End::Reply(&reply))),
            json!({"type": "end", "reply": reply_json})
        );
        assert_eq!(
            sent(&TurnEvent::End(End::Summary("So far"))),
            json!({"type": "end", "summary": "So far"})
        );
        assert_eq!(
            sent(&TurnEvent::End(End::Failed("no model"))),
            json!({"type": "end", "error": "no model"})
        );
        assert_eq!(
            sent(&TurnEvent::End(End::Stopped)),
            json!({"type": "end", "stopped": true})
        );
    }
}
