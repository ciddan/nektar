//! Turns, from the question to what is saved: starting, queueing and following them, and reading
//! what the model was sent.

use super::*;

/// Asks a question with web search on, and answers the reply when it's done.
pub(super) async fn asked_with_web(
    nektar: &Nektar,
    id: &str,
    parent: Option<&str>,
    reply: &str,
) -> Value {
    let settings = json!({"model": "qwen3:0.6b", "web": true});
    let start = turn_request("chat", question(id, parent, "Find it."), reply, settings);
    let started = call(nektar, "POST", "/turns", Some(start), &PAGE).await;
    assert_eq!(started.status, 200, "{}", started.text());
    finished_reply(nektar, "chat", reply).await
}

/// What `request` has the model saying and calling: each of its messages, with its calls' names
/// and arguments.
pub(super) fn said_and_called(request: &Value) -> Vec<(String, Vec<(String, String)>)> {
    let text = |value: &Value| value.as_str().unwrap_or_default().to_owned();
    request["messages"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|m| m["role"] == "assistant")
        .map(|m| {
            let calls = m["tool_calls"].as_array().into_iter().flatten();
            let calls = calls.map(|call| &call["function"]);
            let calls = calls.map(|f| (text(&f["name"]), text(&f["arguments"])));
            (text(&m["content"]), calls.collect())
        })
        .collect()
}

/// The requests of the turn's rounds: those that end with the question or a tool's result.
pub(super) fn round_requests(nektar: &Nektar) -> Vec<Value> {
    let mut requests = nektar.flm.requests();
    requests.retain(|request| {
        let last = request["messages"].as_array().and_then(|m| m.last());
        request.get("tools").is_some()
            && last.is_some_and(|m| m["role"] == "tool" || m["content"] == "Find it.")
    });
    requests
}

/// What the last tool result says in the last round.
pub(super) const LAST_CALL: &str = "That was the last tool call of this answer: answer now. If the results \
                         don't hold all of it, don't guess the rest: say what you found and what \
                         is left to do, and that the user can ask you to go on.";

/// What the model was told of the earlier tool calls, in the request that asked `question`.
pub(super) fn sent_tool_answers(nektar: &Nektar, question: &str) -> Vec<String> {
    let sent = nektar
        .flm
        .requests()
        .into_iter()
        .rfind(|r| r["messages"].as_array().unwrap().last().unwrap()["content"] == question)
        .expect("the question asked");
    sent["messages"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|m| m["role"] == "tool")
        .map(|m| m["content"].as_str().unwrap().to_owned())
        .collect()
}

/// Asks `question` in `conversation` as reply `id`, after `parent`, and answers the reply once
/// it is done.
pub(super) async fn ask(
    nektar: &Nektar,
    conversation: &str,
    parent: Option<&str>,
    question_text: &str,
    id: &str,
) -> Value {
    let start = turn_request(
        conversation,
        question(&format!("q{id}"), parent, question_text),
        id,
        json!({"model": "qwen3:0.6b"}),
    );
    let started = call(nektar, "POST", "/turns", Some(start), &PAGE).await;
    assert_eq!(started.status, 200, "{}", started.text());
    finished_reply(nektar, conversation, id).await
}

/// A turn's start, as the page sends it: a question in conversation `conversation`, its reply's
/// id, and the settings.
pub(super) fn turn_request(
    conversation: &str,
    question: Value,
    reply: &str,
    settings: Value,
) -> Value {
    json!({
        "conversation": {"id": conversation, "title": "Turns", "created": 1, "updated": 1, "promptId": null},
        "kind": "send",
        "question": question,
        "reply": reply,
        "settings": settings,
    })
}

pub(super) fn question(id: &str, parent: Option<&str>, content: &str) -> Value {
    json!({"id": id, "parent": parent, "created": 5, "role": "user", "content": content})
}

/// A turn's events, each with its number.
pub(super) fn turn_events(reply: &Reply) -> Vec<(u64, Value)> {
    reply
        .text()
        .split("\n\n")
        .filter_map(|frame| {
            let mut id = None;
            let mut data = None;
            for line in frame.lines() {
                if let Some(n) = line.strip_prefix("id: ") {
                    id = n.parse().ok();
                } else if let Some(d) = line.strip_prefix("data: ") {
                    data = serde_json::from_str(d).ok();
                }
            }
            Some((id?, data?))
        })
        .collect()
}

/// A saved message of a conversation.
pub(super) async fn saved_message(nektar: &Nektar, conversation: &str, id: &str) -> Value {
    let detail = call(
        nektar,
        "GET",
        &format!("/store/conversations/{conversation}"),
        None,
        &PAGE,
    )
    .await
    .json();
    detail["messages"]
        .as_array()
        .unwrap()
        .iter()
        .find(|m| m["id"] == id)
        .cloned()
        .unwrap_or(Value::Null)
}

/// Waits until no turn that `is` so runs.
pub(super) async fn once_no_turn(nektar: &Nektar, is: impl Fn(&Value) -> bool) {
    eventually("such a turn is over", async || {
        let running = call(nektar, "GET", "/turns", None, &PAGE).await.json();
        found_if(!running.as_array().unwrap().iter().any(&is), running)
    })
    .await;
}

/// The reply once it is no longer being written, and its turn makes room for the next: that is a
/// moment after the reply is saved.
pub(super) async fn finished_reply(nektar: &Nektar, conversation: &str, id: &str) -> Value {
    let ended = |reply: &Value| reply["finish"] != "running" && !reply.is_null();
    let reply = once_saved(nektar, conversation, id, ended).await;
    once_no_turn(nektar, |turn| turn["reply"] == id).await;
    reply
}

/// Reply `id` of the conversation, as saved, once it is as `is` has it.
pub(super) async fn once_saved(
    nektar: &Nektar,
    conversation: &str,
    id: &str,
    is: impl Fn(&Value) -> bool,
) -> Value {
    let what = format!("{id} in {conversation} is saved as it is to be");
    eventually(what, async || {
        let reply = saved_message(nektar, conversation, id).await;
        found_if(is(&reply), reply)
    })
    .await
}

/// The id of the message the conversation's shown branch ends with, once it has one: what is
/// queued in a new conversation is sent as soon as nothing runs, and then its reply is there.
pub(super) async fn once_begun(nektar: &Nektar, conversation: &str) -> String {
    let path = format!("/store/conversations/{conversation}");
    eventually(format!("{conversation} has a reply"), async || {
        let chat = call(nektar, "GET", &path, None, &PAGE).await.json();
        chat["leaf"].as_str().map(str::to_owned).ok_or(chat)
    })
    .await
}

/// Waits until FLM has been asked for a reply.
pub(super) async fn flm_asked(nektar: &Nektar) {
    let asked = async || !nektar.flm.requests().is_empty();
    eventually("FLM is asked for a reply", asked).await;
}

/// Queues message `id` in conversation `conversation`, after `after`.
pub(super) async fn enqueue(
    nektar: &Nektar,
    conversation: &str,
    id: &str,
    after: Option<&str>,
) -> Reply {
    let asked = json!({
        "conversation": {"id": conversation, "title": "Queue", "created": 1, "updated": 1, "promptId": null},
        "message": {
            "id": id, "after": after, "content": format!("Queued {id}"), "skill": null,
            "settings": {"model": "qwen3:0.6b"},
        },
    });
    call(nektar, "POST", "/queue", Some(asked), &PAGE).await
}

/// A turn's events, followed to its end: the stream closes once it has said what runs next.
pub(super) async fn followed(nektar: &Nektar, turn: &str) -> Vec<Value> {
    let events = call(nektar, "GET", &format!("/turns/{turn}/events"), None, &PAGE).await;
    turn_events(&events).into_iter().map(|(_, e)| e).collect()
}

/// The turn a turn's events say runs next, with its question and reply.
pub(super) fn next_of(events: &[Value]) -> Option<&Value> {
    events.iter().find(|e| e["type"] == "next")
}

pub(super) async fn queue_of(nektar: &Nektar, conversation: &str) -> Value {
    let path = format!("/queue?conversation={conversation}");
    call(nektar, "GET", &path, None, &PAGE).await.json()
}

pub(super) async fn start_turn(nektar: &Nektar, conversation: &str, q: &str, r: &str) -> String {
    let start = turn_request(
        conversation,
        question(q, None, "slow please"),
        r,
        json!({"model": "qwen3:0.6b"}),
    );
    let started = call(nektar, "POST", "/turns", Some(start), &PAGE).await;
    assert_eq!(started.status, 200, "{}", started.text());
    started.json()["turn"].as_str().unwrap().to_owned()
}

/// Waits until no turn runs, nor ends.
pub(super) async fn all_quiet(nektar: &Nektar) {
    eventually("no turn runs, nor ends", async || nektar.server.is_idle()).await;
}

/// Follows a turn until it has said something that `is` so.
pub(super) async fn once_told(
    nektar: &Nektar,
    turn: &str,
    what: &str,
    is: impl Fn(&Value) -> bool,
) {
    let url = format!("{}/turns/{turn}/events", nektar.server.url());
    let (name, value) = PAGE[0];
    let asked = reqwest::Client::new().get(url).header(name, value);
    let mut events = in_time("the turn's events", asked.send()).await.unwrap();
    let told = async {
        let mut read = Vec::new();
        while let Some(more) = events.chunk().await.unwrap() {
            read.extend_from_slice(&more);
            let text = String::from_utf8_lossy(&read);
            let mut said = text.lines().filter_map(|line| {
                serde_json::from_str::<Value>(line.strip_prefix("data: ")?).ok()
            });
            if said.any(|event| is(&event)) {
                return true;
            }
        }
        false
    };
    assert!(
        in_time(what, told).await,
        "the turn ended, and never: {what}"
    );
}

/// The steps of a turn's reply as the events told so far have them, as a page puts them together.
#[derive(Default)]
pub(super) struct StepsTold(Vec<Value>);

impl StepsTold {
    /// Takes an event in; answers whether it was one of a step.
    pub(super) fn take(&mut self, event: &Value) -> bool {
        if event["type"] == "start" {
            self.0.clear();
        }
        if event["type"] != "step" {
            return false;
        }
        let at = usize::try_from(event["at"].as_u64().unwrap()).unwrap();
        assert!(at <= self.0.len(), "no step is left out: {event}");
        if at == self.0.len() {
            self.0.push(Value::Null);
        }
        self.0[at] = event["step"].clone();
        true
    }

    /// The steps, on a reply.
    pub(super) fn reply(&self) -> Value {
        json!({"steps": self.0})
    }
}

/// Starts a turn and waits for its last event; answers the events.
pub(super) async fn whole_turn(nektar: &Nektar, start: Value) -> Vec<Value> {
    let started = call(nektar, "POST", "/turns", Some(start), &PAGE).await;
    assert_eq!(started.status, 200, "{}", started.text());
    let turn = started.json()["turn"].as_str().unwrap().to_owned();
    let events = call(nektar, "GET", &format!("/turns/{turn}/events"), None, &PAGE).await;
    turn_events(&events).into_iter().map(|(_, e)| e).collect()
}

/// A turn that asks "Hello" of the model, followed to its end: its events and its reply.
pub(super) async fn asked_hello(nektar: &Nektar) -> (Vec<Value>, Value) {
    let start = turn_request(
        "chat",
        question("q1", None, "Hello"),
        "r1",
        json!({"model": "qwen3:0.6b"}),
    );
    let events = whole_turn(nektar, start).await;
    let end = events.iter().find(|e| e["type"] == "end").unwrap();
    let reply = end["reply"].clone();
    (events, reply)
}

/// The reply's text and reasoning as a page following `events` has them at the end.
pub(super) fn as_followed(events: &[Value]) -> (String, String) {
    let (mut content, mut reasoning) = (String::new(), String::new());
    for event in events {
        match event["type"].as_str().unwrap() {
            "content" => content += event["text"].as_str().unwrap(),
            "reasoning" => reasoning += event["text"].as_str().unwrap(),
            "reply" => {
                for (field, text) in [("content", &mut content), ("reasoning", &mut reasoning)] {
                    if let Some(whole) = event["fields"][field].as_str() {
                        whole.clone_into(text);
                    }
                }
            }
            _ => {}
        }
    }
    (content, reasoning)
}

/// How many times the pages were told the model is asked again.
pub(super) fn retried(events: &[Value]) -> usize {
    let retrying = json!({"type": "phase", "phase": "retrying"});
    events.iter().filter(|e| **e == retrying).count()
}

/// A turn that asks the stand-in to go in circles, as `ask` says, followed to its end.
pub(super) async fn asked_to_circle(
    nektar: &Nektar,
    ask: &str,
    settings: Value,
) -> (Vec<Value>, Value) {
    without_memories(nektar).await;
    nektar.flm.set_delay(Duration::from_millis(2));
    let start = turn_request("chat", question("q1", None, ask), "r1", settings);
    let events = whole_turn(nektar, start).await;
    let reply = saved_message(nektar, "chat", "r1").await;
    (events, reply)
}

pub(super) fn summary_request(conversation: &str, kind: &str, message: Option<&str>) -> Value {
    json!({
        "conversation": {"id": conversation, "title": "Turns", "created": 1, "updated": 1, "promptId": null},
        "kind": kind,
        "message": message,
        "settings": {"model": "qwen3:0.6b"},
    })
}

/// The reply a turn's events end with.
pub(super) fn ended_reply(events: &[Value]) -> Value {
    events.iter().find(|e| e["type"] == "end").unwrap()["reply"].clone()
}

/// The reply's steps of `kind`.
pub(super) fn steps_of(reply: &Value, kind: &str) -> Vec<Value> {
    reply["steps"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|s| s["kind"] == kind)
        .cloned()
        .collect()
}

/// The last request of a turn's tool loop: the last that offered tools.
pub(super) fn last_with_tools(nektar: &Nektar) -> Value {
    let requests = nektar.flm.requests();
    requests
        .into_iter()
        .rev()
        .find(|r| r.get("tools").is_some())
        .unwrap()
}

/// The tool answers of the turn's last request, in order.
pub(super) fn tool_answers(nektar: &Nektar) -> Vec<String> {
    let sent = last_with_tools(nektar);
    sent["messages"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|m| m["role"] == "tool")
        .map(|m| m["content"].as_str().unwrap().to_owned())
        .collect()
}

/// Asks the model's queued calls in one turn of the conversation "chat".
pub(super) async fn turn_with_calls(nektar: &Nektar) {
    let start = turn_request(
        "chat",
        question("q1", None, "Jenny in a field"),
        "r1",
        json!({"model": "qwen3.6-hauhau:35b-a3b", "web": false}),
    );
    whole_turn(nektar, start).await;
}
