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
    /// the model couldn't be reached, was busy or broke off, and is asked again in a moment
    Retrying,
    Thinking,
    Writing,
    /// the model writes a tool call's arguments: a picture's prompt may take it a while
    Calling,
    /// the web is searched, or a page of it read
    Searching,
    /// places are looked up for a map
    Locating,
    /// code runs in the sandbox
    Running,
    /// a git repository is cloned for it
    Cloning,
    /// packages are installed for it
    Installing,
    /// a file is downloaded for it
    Downloading,
    /// a workflow makes a picture
    Generating,
    Summarizing,
}

/// One event of a turn.
#[derive(Serialize, TS)]
#[serde(tag = "type", rename_all = "lowercase")]
pub enum TurnEvent<'a> {
    /// the reply, as saved before anything is written, and what the turn is written with: a
    /// message that steers it must be for the same model and web search
    Start {
        #[ts(type = "Msg")]
        reply: &'a Message,
        model: &'a str,
        web: bool,
    },
    /// more of the reply's text
    Content {
        text: &'a str,
    },
    /// more of its reasoning
    Reasoning {
        text: &'a str,
    },
    /// others of the reply's fields, each whole: its files, sources, skills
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
    /// step `at` of `reply` as it is now, one after its last if it is new; from a job, with the
    /// files the job added to the reply
    Step {
        reply: &'a str,
        at: usize,
        #[ts(type = "Step")]
        step: &'a Value,
        #[ts(type = "StoredFile[]")]
        files: &'a [Value],
    },
    /// a job's: ComfyUI is done, and its note waits for the runner; with `look`, Nektar looks
    /// at the pictures then
    Landed {
        look: bool,
    },
    /// the reply is read aloud as it's written: its audio is at `GET /v1/audio/speech/{id}`;
    /// or, with `error`, why it isn't
    Speech {
        #[serde(skip_serializing_if = "Option::is_none")]
        #[ts(optional)]
        id: Option<&'a str>,
        #[serde(skip_serializing_if = "Option::is_none")]
        #[ts(optional)]
        error: Option<&'a str>,
    },
    /// the user steered the reply: `ended`, the reply so far, is as saved; what the user wrote,
    /// `messages`, follows it, and the events after this one are those of `reply`, which goes on
    /// from there
    Steer {
        #[ts(type = "Msg")]
        ended: &'a Message,
        #[ts(type = "Msg[]")]
        messages: &'a [Message],
        #[ts(type = "Msg")]
        reply: &'a Message,
    },
    /// the turn's work is done; a job's note is in the conversation, or there is none
    End(End<'a>),
    /// after the end: a queued message was sent, `question`, and turn `turn` writes its reply,
    /// `reply`, in conversation `conversation`
    Next {
        turn: &'a str,
        conversation: &'a str,
        #[ts(type = "Msg")]
        question: &'a Message,
        #[ts(type = "Msg")]
        reply: &'a Message,
    },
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
    /// a job's: the note that says how its pictures went, as it is in the conversation
    #[serde(skip_serializing_if = "Option::is_none")]
    #[ts(type = "Msg", optional)]
    note: Option<&'a Message>,
    /// a job's: the turn that writes Nektar's look at the pictures, whose reply `reply` is
    #[serde(skip_serializing_if = "Option::is_none")]
    turn: Option<&'a str>,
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

    /// A job's end: its note, with no look at the pictures.
    pub fn note(note: &'a Message) -> Self {
        End {
            note: Some(note),
            ..End::default()
        }
    }

    /// A job's end: its note, and Nektar's look, which `turn` writes as `reply`.
    pub fn look(note: &'a Message, reply: &'a Message, turn: &'a str) -> Self {
        End {
            note: Some(note),
            reply: Some(reply),
            turn: Some(turn),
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
            sent(&TurnEvent::Start {
                reply: &reply,
                model: "m",
                web: true
            }),
            json!({"type": "start", "reply": reply_json, "model": "m", "web": true})
        );
        assert_eq!(
            sent(&TurnEvent::Content { text: "Hi" }),
            json!({"type": "content", "text": "Hi"})
        );
        assert_eq!(
            sent(&TurnEvent::Reasoning { text: "Hm" }),
            json!({"type": "reasoning", "text": "Hm"})
        );
        let fields = Map::from_iter([("sources".to_owned(), json!([]))]);
        assert_eq!(
            sent(&TurnEvent::Reply { fields }),
            json!({"type": "reply", "fields": {"sources": []}})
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

    #[test]
    fn a_job_tells_its_step_that_it_landed_and_its_note() {
        use crate::turns::steps::{ImageStep, State, Step};

        let step = ImageStep {
            skill: "Portraits".into(),
            file: "portrait.json".into(),
            slots: Map::new(),
            state: State::Running,
            ahead: None,
            node: None,
            progress: None,
            started: None,
            seconds: None,
            pictures: None,
            err: None,
            background: Some(true),
            waited: None,
        };
        let files = [json!({"name": "fox.png", "hash": "abc"})];
        assert_eq!(
            sent(&TurnEvent::Step {
                reply: "r1",
                at: 0,
                step: &json!(Step::Image(step.clone())),
                files: &files,
            }),
            json!({"type": "step", "reply": "r1", "at": 0, "files": [{"name": "fox.png", "hash": "abc"}],
                   "step": {"kind": "image", "skill": "Portraits", "file": "portrait.json",
                            "slots": {}, "state": "running", "background": true}})
        );
        assert_eq!(
            sent(&TurnEvent::Landed { look: true }),
            json!({"type": "landed", "look": true})
        );
        let message = |id: &str, role: &str| -> Message {
            serde_json::from_value(json!({"id": id, "role": role, "content": ""})).unwrap()
        };
        let (note, reply) = (message("n1", "user"), message("r2", "assistant"));
        let as_sent = |message: &Message| serde_json::to_value(message).unwrap();
        assert_eq!(
            sent(&TurnEvent::End(End::note(&note))),
            json!({"type": "end", "note": as_sent(&note)})
        );
        assert_eq!(
            sent(&TurnEvent::End(End::look(&note, &reply, "t2"))),
            json!({"type": "end", "note": as_sent(&note), "reply": as_sent(&reply), "turn": "t2"})
        );
        assert_eq!(
            sent(&TurnEvent::End(End::default())),
            json!({"type": "end"})
        );
    }
}
