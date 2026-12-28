//! What a turn sends the model, whole: every request of turns that make room in the context, take
//! up a message, go round in circles and have their last round. The runner's cache of the prompt
//! rests on it, so each must stay the same to the byte (`whole_requests.txt`; written anew with
//! `NEKTAR_WRITE_REQUESTS=1`, which only a change to what the model is told calls for).

use super::*;

const KEPT: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/tests/server/whole_requests.txt"
);

/// The least times a character comes in a row to be written once, with how many there are.
const RUN: usize = 40;

/// `text` with what a test filled it with, one character over and over, written as "n×7000".
fn squeezed(text: &str) -> String {
    let mut out = String::new();
    let mut rest = text;
    while let Some(first) = rest.chars().next() {
        let end = rest.find(|c: char| c != first).unwrap_or(rest.len());
        let times = rest[..end].chars().count();
        if times >= RUN {
            out.push_str(&format!("{first}×{times}"));
        } else {
            out.push_str(&rest[..end]);
        }
        rest = &rest[end..];
    }
    out
}

/// `text` without the date it gives the model as today's.
fn undated(text: &str) -> String {
    let (before, after) = ("Today is ", ". You have");
    let day = text.split_once(before).and_then(|(said, rest)| {
        let (_, rest) = rest.split_once(after)?;
        Some(format!("{said}{before}(the day){after}{rest}"))
    });
    day.unwrap_or_else(|| text.to_owned())
}

/// The same to the byte: two values are equal whatever the order of their fields.
fn is_same(a: &Value, b: &Value) -> bool {
    let (a, b) = (a.to_string(), b.to_string());
    a == b
}

/// Whether the request asks for the chat's title: that comes after the turn, whenever it does.
fn names_the_chat(request: &Value) -> bool {
    request
        .to_string()
        .contains("Write a title for this conversation")
}

/// The requests as text, each field in the order it is sent in. What is as it was in the request
/// before is only said to be, so that what a round changed shows.
fn written(name: &str, requests: &[Value]) -> String {
    let mut out = format!("==== {name}\n");
    let nothing = json!({});
    let mut before = &nothing;
    let of_the_turn = requests.iter().filter(|request| !names_the_chat(request));
    for (n, request) in of_the_turn.enumerate() {
        out.push_str(&format!("-- request {}\n", n + 1));
        for (field, value) in request.as_object().unwrap() {
            if field == "messages" {
                let sent = value.as_array().unwrap();
                let had = before[field].as_array().map_or(&[][..], Vec::as_slice);
                let same = sent
                    .iter()
                    .zip(had)
                    .take_while(|(a, b)| is_same(a, b))
                    .count();
                out.push_str(&format!("messages: the first {same} as before\n"));
                for message in &sent[same..] {
                    out.push_str(&format!("  {}\n", squeezed(&undated(&message.to_string()))));
                }
            } else if before.get(field).is_some_and(|had| is_same(had, value)) {
                out.push_str(&format!("{field}: as before\n"));
            } else {
                out.push_str(&format!("{field}: {}\n", squeezed(&value.to_string())));
            }
        }
        before = request;
    }
    out
}

/// A turn whose rounds fill the context: its older results are cleared, it is told how full the
/// context is, and it has suggestions written at its end.
async fn filled() -> Vec<Value> {
    let nektar = nektar().await;
    without_memories(&nektar).await;
    let prompt = json!({"name": "Suggesting", "text": "Be brief.", "updated": 5, "suggest": true});
    call(&nektar, "PUT", "/store/prompts/s", Some(prompt), &PAGE).await;
    let size = qwen_context(&nektar).await;
    let chars = usize::try_from(size).unwrap() * 2 * 48 / 100;
    let mut start = stored_conversation(&nektar, chars, None).await;
    start["conversation"]["promptId"] = json!("s");
    reading_notes(&nektar, 6).await;
    let reply = ended_reply(&whole_turn(&nektar, start).await);
    assert!(!steps_of(&reply, "compact").is_empty(), "{reply}");
    nektar.flm.requests()
}

/// A round whose results alone don't fit: they are shortened.
async fn shortened() -> Vec<Value> {
    let nektar = nektar().await;
    without_memories(&nektar).await;
    let size = qwen_context(&nektar).await;
    reading_notes(&nektar, 1).await;
    let read = json!({"skill": "Notes", "file": "notes.txt"});
    let count = usize::try_from(size / 3000).unwrap() + 2;
    let calls = vec![("read_skill_file", read); count];
    nektar.flm.say_and_call("Now the rest.", &calls);
    let settings = json!({"model": "qwen3:0.6b"});
    let start = turn_request("chat", question("q1", None, "Read them."), "r1", settings);
    let reply = ended_reply(&whole_turn(&nektar, start).await);
    let how: Vec<Value> = steps_of(&reply, "compact");
    assert!(how.iter().any(|s| s["how"] == "shortened"), "{how:?}");
    nektar.flm.requests()
}

/// A turn that summarizes what came before its question between its rounds, and goes on with them.
async fn summarized() -> Vec<Value> {
    let nektar = nektar().await;
    without_memories(&nektar).await;
    let size = qwen_context(&nektar).await;
    let chars = usize::try_from(size).unwrap() * 2 * 78 / 100;
    let start = stored_conversation(&nektar, chars, Some(undercounted())).await;
    reading_notes(&nektar, 4).await;
    let reply = ended_reply(&whole_turn(&nektar, start).await);
    let how: Vec<Value> = steps_of(&reply, "compact");
    assert!(how.iter().any(|s| s["how"] == "summarized"), "{how:?}");
    nektar.flm.requests()
}

/// A turn whose calls alone fill the context: it goes on from a note of its work.
async fn noted() -> Vec<Value> {
    let nektar = nektar().await;
    without_memories(&nektar).await;
    long_calls(&nektar, 12, 2).await;
    let reply = asked_with_web(&nektar, "q1", None, "r1").await;
    let how: Vec<Value> = steps_of(&reply, "compact");
    assert!(how.iter().any(|s| s["how"] == "noted"), "{how:?}");
    nektar.flm.requests()
}

/// A model that goes round in circles after a call, and is told so.
async fn circled() -> Vec<Value> {
    let nektar = nektar().await;
    without_memories(&nektar).await;
    nektar.flm.circle_times(1);
    nektar.flm.call_tool("open", json!({"url": "nowhere"}));
    nektar.flm.call_tool("open", json!({"url": "nowhere-else"}));
    let settings = json!({"model": "qwen3:0.6b", "web": true});
    let (_, reply) = asked_to_circle(&nektar, "Think in circles aloud", settings).await;
    assert_eq!(reply["finish"], "stop", "{reply}");
    nektar.flm.requests()
}

/// An answer told that its calls are over, then steered: what it was told is taken back, and said
/// again at its new last round.
async fn told_to_answer_then_steered() -> Vec<Value> {
    let nektar = nektar().await;
    without_memories(&nektar).await;
    for _ in 0..3 {
        nektar.flm.call_tool_badly("open", "{\"url\": ");
    }
    let turn = start_slow(&nektar, 100).await;
    let is_last = |r: &Value| r["tool_choice"] == "none";
    for _ in 0..600 {
        if nektar.flm.requests().iter().any(is_last) {
            break;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    nektar.flm.set_delay(Duration::ZERO);
    nektar.flm.call_tool("open", json!({"url": "nowhere"}));
    for _ in 0..3 {
        nektar.flm.call_tool_badly("open", "{\"url\": ");
    }
    steer_with(&nektar, "n1", "r1", json!({})).await;
    send_it_now(&nektar, "n1").await;
    followed(&nektar, &turn).await;
    let requests = nektar.flm.requests();
    let last: Vec<bool> = requests.iter().map(is_last).collect();
    let taken_back = last.windows(2).filter(|w| *w == [true, false]).count();
    assert!(taken_back > 0, "{last:?}");
    requests
}

/// A turn on llama.cpp, which is told how much it may think, then its suggestions.
async fn thinking() -> Vec<Value> {
    let (nektar, llama) = llama_with_levels().await;
    without_memories(&nektar).await;
    let prompt = json!({"name": "Suggesting", "text": "Be brief.", "updated": 5, "suggest": true});
    call(&nektar, "PUT", "/store/prompts/s", Some(prompt), &PAGE).await;
    let mut start = stored_conversation(&nektar, 2000, None).await;
    start["settings"]["model"] = json!("gemma-4-26b-a4b");
    start["conversation"]["promptId"] = json!("s");
    start["conversation"]["reasoning"] = json!("high");
    let events = whole_turn(&nektar, start).await;
    assert!(events.last().unwrap()["fields"]["suggestions"].is_array());
    llama.requests()
}

#[tokio::test]
async fn every_request_of_a_turn_is_sent_as_it_was() {
    let (filled, shortened, summarized, noted, circled, steered, thinking) = tokio::join!(
        filled(),
        shortened(),
        summarized(),
        noted(),
        circled(),
        told_to_answer_then_steered(),
        thinking(),
    );
    let now = [
        written("room made of older results, then suggestions", &filled),
        written("the latest results shortened", &shortened),
        written("what came before summarized", &summarized),
        written("a note of the work", &noted),
        written("told of its circles", &circled),
        written("told to answer, then steered", &steered),
        written("llama.cpp, told how much to think", &thinking),
    ]
    .concat();
    if std::env::var_os("NEKTAR_WRITE_REQUESTS").is_some() {
        std::fs::write(KEPT, &now).unwrap();
    }
    let kept = std::fs::read_to_string(KEPT).unwrap();
    for (n, (now, kept)) in now.lines().zip(kept.lines()).enumerate() {
        assert_eq!(now, kept, "line {}", n + 1);
    }
    assert_eq!(now.len(), kept.len());
}
