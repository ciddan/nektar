//! A turn's own work, in a note: when what a turn has done fills the context, the model writes down where it is, and goes on from that. What it
//! called and thought until then is no longer sent; the reply's steps keep it.
//!
//! The request becomes the question, the note as something the model said, a word from Nektar,
//! and the latest round whole. The note is kept on the step that shows it was written, so a reply
//! that goes on (going_on.rs) begins from it too.
//!
//! The note is asked for in a message from the user. Asked at the end of the last result, Qwen and
//! Gemma wrote the call they would have made next, as text, in four notes of five. In a message,
//! Qwen still does in one of four, but never without tools. The tools are left in at first all the
//! same: they are at the start of the prompt, so without them the runner reads all of a full
//! context again, which takes over a minute for a large one. A llama.cpp model can't write a call
//! then, as the token that opens one is forbidden (`forbid_calls`, chat.rs). When a call was written
//! all the same, the note is asked for again without the tools. A llama.cpp model also thinks at the
//! turn's level, but briefly: templates say at the start of the prompt whether, or how much, the
//! model is to think.

use serde_json::{Value, json};

use super::request::{cut, join_neighbours};
use super::room::{Measure, guess_sent_messages};
use super::steps::{RoundEnd, Step, steps_of};
use super::tools::SKILL_TOOL;
use crate::reasoning;
use crate::store::Message;

/// The most notes a turn has: one that fills the context again and again isn't getting on. A long
/// job in a small context needs several.
pub(super) const MOST: usize = 6;

/// How long a note may be: this share of the context, and no more than [`LONGEST`] tokens.
const SHARE: u64 = 10;
const LONGEST: u64 = 4000;
/// How much a llama.cpp model may think before it writes its note, in tokens, with the line that
/// closes its thinking.
const THINKS: u64 = 1024 + 16;

/// How much of each long part of a call or a result is shown to the model writing its note, when
/// all of them don't fit, in characters.
const SHORTENED: usize = 400;

/// Asks for the note.
const ASK: &str = "(From Nektar, not the user: the context is full. Write a note of your progress now, without \
    calling a tool. It takes the place of all your work so far: you go on from the note and your \
    latest tool call alone, so what isn't in it is lost. Write it for yourself, in this order:\n\
    1. The task, with every condition the user set, and anything the user wrote since.\n\
    2. What you did and what each step gave, one line each. Keep exact values, names, paths, \
    addresses and source numbers: every result the answer needs.\n\
    3. The files written, by path.\n\
    4. What is left to do, in order.\n\
    Write only the note.)";

/// Follows the note in the request.
const GO_ON: &str = "(From Nektar, not the user: the context was full, so the note above, which \
    you wrote, stands in for your work until then. It is done: don't do it again. Go on with what \
    is left, and answer the user when it is all done, without mentioning the note.)";

/// How many tokens a note may take in a context of `size`.
pub(super) fn longest(size: u64) -> u64 {
    (size / SHARE).min(LONGEST)
}

/// Where the latest round begins in a turn's `own` messages: what comes before it goes into a
/// note. None when nothing does.
pub(super) fn latest_round(own: &[Value]) -> Option<usize> {
    own.iter()
        .rposition(|m| m["tool_calls"].is_array())
        .filter(|&at| at > 0)
}

/// About how many tokens the note takes the place of: `own` messages before the latest round, at
/// `latest`, but for the skills loaded.
pub(super) fn takes(own: &[Value], latest: usize, measure: Measure) -> u64 {
    let skills = guess_sent_messages(&skills_loaded(&own[..latest]));
    let older = guess_sent_messages(&own[..latest]);
    measure.scaled(older.saturating_sub(skills))
}

/// The request that asks for the note: `body` up to the latest round, at `end` in its messages.
/// The turn's own begin at `start`. When it wouldn't leave the note its room in a context of `size`, the long parts
/// of the oldest calls, then thoughts, then results are shortened. None when that isn't enough.
pub(super) fn asking(
    body: &Value,
    (start, end): (usize, usize),
    size: u64,
    measure: Measure,
    llama: bool,
) -> Option<Value> {
    let longest = longest(size);
    let thinks = if llama { THINKS } else { 0 };
    let mut asking = body.clone();
    let messages = asking["messages"].as_array_mut()?;
    messages.truncate(end);
    let asked = json!({"role": "user", "content": ASK});
    let last = messages.pop_if(|last| last["role"] == "user");
    messages.extend(join_neighbours(last.into_iter().chain([asked]).collect()));
    // the guess at a prompt is about right, not exact
    let most = size.saturating_sub(longest + thinks + size / 32);
    let shorter: [fn(&mut Value); 3] = [shorten_calls, forget_thoughts, shorten_result];
    let mut steps = shorter
        .into_iter()
        .flat_map(|shorten| (start..end).map(move |at| (shorten, at)));
    while measure.of(&asking) > most {
        let (shorten, at) = steps.next()?;
        shorten(&mut asking["messages"][at]);
    }
    let fields = asking.as_object_mut()?;
    fields.remove("reasoning_room");
    if fields.contains_key("tools") {
        fields.insert("tool_choice".into(), json!("none"));
    }
    fields.insert("temperature".into(), json!(0.2));
    if llama {
        let room = reasoning::Room {
            room: longest + THINKS,
            reserve: longest,
        };
        fields.insert("reasoning_room".into(), json!(room));
        fields.insert("forbid_calls".into(), json!(true));
    } else {
        // the least the model reasons, as for a summary
        fields.insert("reasoning".into(), json!("none"));
    }
    fields.insert("max_completion_tokens".into(), json!(longest));
    Some(asking)
}

/// How models write a tool call, when it is left in their text.
const CALLS: [&str; 3] = ["<tool_call>", "<|tool_call>", "<function="];

/// Where in what the model `wrote` for a note it went on to a tool call, as text.
fn call_in(wrote: &str) -> Option<usize> {
    CALLS.iter().filter_map(|call| wrote.find(call)).min()
}

/// The request to ask for the note with again, `asking` without its tools, when the model `wrote`
/// a call.
pub(super) fn ask_again(mut asking: Value, wrote: &str) -> Option<Value> {
    call_in(wrote)?;
    let fields = asking.as_object_mut()?;
    fields.remove("tools")?;
    fields.remove("tool_choice");
    fields.remove("forbid_calls");
    // the runner reads all of it again as it is
    fields.remove("reasoning_room");
    fields.insert("reasoning".into(), json!("none"));
    Some(asking)
}

/// What the model `wrote` for a note, without a call it went on to write. None when that was all.
pub(super) fn note_of(wrote: &str) -> Option<&str> {
    let note = wrote[..call_in(wrote).unwrap_or(wrote.len())].trim();
    (!note.is_empty()).then_some(note)
}

/// Shortens the long texts among the arguments of a message's calls: the code it wrote, mostly.
fn shorten_calls(message: &mut Value) {
    for call in message["tool_calls"].as_array_mut().into_iter().flatten() {
        let written = &mut call["function"]["arguments"];
        let args = written.as_str().map(serde_json::from_str::<Value>);
        if let Some(Ok(Value::Object(mut args))) = args {
            for value in args.values_mut() {
                if let Some(text) = value.as_str() {
                    *value = json!(cut(text, SHORTENED));
                }
            }
            *written = json!(Value::Object(args).to_string());
        }
    }
}

fn forget_thoughts(message: &mut Value) {
    if let Some(message) = message.as_object_mut() {
        message.remove("reasoning_content");
    }
}

fn shorten_result(message: &mut Value) {
    if message["role"] == "tool"
        && let Some(text) = message["content"].as_str()
    {
        message["content"] = json!(cut(text, SHORTENED));
    }
}

/// A turn's own messages once `note` stands in for those before its latest round, at `latest`:
/// the skills it loaded, whose instructions still hold, the note, and that round.
pub(super) fn noted(note: &str, own: &[Value], latest: usize) -> Vec<Value> {
    let mut messages = skills_loaded(&own[..latest]);
    messages.extend(from_note(note));
    messages.extend_from_slice(&own[latest..]);
    messages
}

/// A note as the request has it.
pub(super) fn from_note(note: &str) -> [Value; 2] {
    [
        json!({"role": "assistant", "content": note}),
        json!({"role": "user", "content": GO_ON}),
    ]
}

/// The calls among `own` that loaded skills, with their results.
fn skills_loaded(own: &[Value]) -> Vec<Value> {
    let mut loaded = Vec::new();
    let mut ids: Vec<Value> = Vec::new();
    for message in own {
        let calls: Vec<Value> = message["tool_calls"]
            .as_array()
            .into_iter()
            .flatten()
            .filter(|call| call["function"]["name"] == SKILL_TOOL)
            .cloned()
            .collect();
        if !calls.is_empty() {
            ids = calls.iter().map(|call| call["id"].clone()).collect();
            loaded.push(json!({"role": "assistant", "content": "", "tool_calls": calls}));
        } else if message["role"] == "tool" && ids.contains(&message["tool_call_id"]) {
            loaded.push(message.clone());
        }
    }
    loaded
}

/// The latest note on reply `m`, and how many of its rounds, which end at `ends`, it stands in
/// for: those before the last that had ended when it was written.
pub(super) fn note_on(m: &Message, ends: &[RoundEnd]) -> Option<(String, usize)> {
    let steps = steps_of(&m.body).into_iter().enumerate().rev();
    let (at, note) = steps
        .filter_map(|(at, step)| match step {
            Step::Compact(step) => Some((at, step.note?)),
            _ => None,
        })
        .next()?;
    let ended = ends.iter().filter(|end| end.steps <= at).count();
    Some((note, ended.saturating_sub(1)))
}

#[cfg(test)]
mod tests {
    use serde_json::{Value, json};

    use super::{ASK, GO_ON, ask_again, asking, latest_round, longest, note_of, note_on, noted};
    use crate::store::Message;
    use crate::turns::room::Measure;
    use crate::turns::steps::RoundEnd;

    fn round(id: &str, tool: &str, code: &str, result: &str) -> [Value; 2] {
        [
            json!({"role": "assistant", "content": "", "reasoning_content": format!("think {id}"),
                   "tool_calls": [{"id": id, "type": "function", "function":
                        {"name": tool, "arguments": json!({"code": code}).to_string()}}]}),
            json!({"role": "tool", "tool_call_id": id, "name": tool, "content": result}),
        ]
    }

    fn body(rounds: &[[Value; 2]]) -> Value {
        let mut messages = vec![json!({"role": "user", "content": "Do it."})];
        messages.extend(rounds.iter().flatten().cloned());
        json!({"model": "m", "messages": messages, "reasoning_room": {}})
    }

    #[test]
    fn the_note_takes_the_place_of_all_but_the_latest_round_and_the_skills() {
        let rounds = [
            round("a", "use_skill", "", "Skill \"S\""),
            round("b", "run", "ls", "one"),
            round("c", "run", "cat", "two"),
        ];
        let own = rounds.concat();
        let latest = latest_round(&own).unwrap();
        assert_eq!(latest, 4);
        let after = noted("I listed one.", &own, latest);
        let texts: Vec<&str> = after
            .iter()
            .map(|m| m["content"].as_str().unwrap())
            .collect();
        assert_eq!(
            texts,
            ["", "Skill \"S\"", "I listed one.", GO_ON, "", "two"]
        );
        assert_eq!(after[4], own[4]);
        // a turn's first round has nothing before it
        assert_eq!(latest_round(&own[..2]), None);
    }

    #[test]
    fn a_call_written_as_text_is_no_part_of_a_note() {
        assert_eq!(note_of(" Read a.\n"), Some("Read a."));
        let qwen = "Read a.\n<tool_call>\n<function=run>";
        assert_eq!(note_of(qwen), Some("Read a."));
        assert_eq!(note_of("<|tool_call>call:run{}<tool_call|>"), None);
    }

    #[test]
    fn a_note_with_a_call_in_it_is_asked_for_again_without_tools_once() {
        let asking = json!({"messages": [], "tools": [{}], "tool_choice": "none"});
        assert_eq!(ask_again(asking.clone(), "Read a."), None);
        let again = ask_again(asking, "Read a.<tool_call>").unwrap();
        assert_eq!(again, json!({"messages": [], "reasoning": "none"}));
        assert_eq!(ask_again(again, "Read a.<tool_call>"), None);
    }

    #[test]
    fn the_note_is_asked_for_after_all_the_work_there() {
        let mut body = body(&[
            round("a", "run", "ls", "one"),
            round("b", "run", "cat", "two"),
        ]);
        body["tools"] = json!([{}]);
        body["tool_choice"] = json!("auto");
        let asked = asking(&body, (1, 3), 100_000, Measure::new(), false).unwrap();
        let messages = asked["messages"].as_array().unwrap();
        assert_eq!(messages.len(), 4);
        assert_eq!(messages[..3], body["messages"].as_array().unwrap()[..3]);
        assert_eq!(messages[3], json!({"role": "user", "content": ASK}));
        // the tools are left in, for the runner's prompt cache, but aren't to be called
        assert_eq!(asked["tools"], body["tools"]);
        assert_eq!(asked["tool_choice"], "none");
        assert_eq!(asked["max_completion_tokens"], 4000);
        assert!(asked.get("reasoning_room").is_none());
        assert_eq!(asked["reasoning"], "none");
        // and a llama.cpp model thinks at the turn's level, for the same cache, but not for long
        body["reasoning"] = json!("high");
        let asked = asking(&body, (1, 3), 100_000, Measure::new(), true).unwrap();
        assert_eq!(asked["reasoning"], "high");
        assert_eq!(
            asked["reasoning_room"],
            json!({"room": 5040, "reserve": 4000})
        );
        assert_eq!(asked["forbid_calls"], true);
    }

    #[test]
    fn work_too_long_to_note_is_shortened_the_oldest_calls_first() {
        let long = "x".repeat(6000);
        let rounds = [
            round("a", "run", &long, "one"),
            round("b", "run", &long, "two"),
            round("c", "run", "ls", "three"),
        ];
        let body = body(&rounds);
        let measure = Measure::new();
        let size = 4096;
        let asked = asking(&body, (1, 5), size, measure, false).unwrap();
        assert!(measure.of(&asked) + longest(size) < size);
        let code = |at: usize| {
            let args = &asked["messages"][at]["tool_calls"][0]["function"]["arguments"];
            let args: Value = serde_json::from_str(args.as_str().unwrap()).unwrap();
            args["code"].as_str().unwrap().len()
        };
        assert!(code(1) < 500);
        assert_eq!(code(3), 6000);
        assert_eq!(asked["messages"][1]["reasoning_content"], "think a");
        // and when nothing is left to shorten, there is no note
        assert!(asking(&body, (1, 5), 256, measure, false).is_none());
    }

    #[test]
    fn a_reply_s_note_stands_in_for_the_rounds_before_the_last_that_had_ended() {
        let m: Message = serde_json::from_value(json!({"id": "r", "role": "assistant",
            "content": "", "steps": [{"kind": "run"}, {"kind": "run"},
                {"kind": "compact", "how": "noted", "state": "ok", "note": "So far."},
                {"kind": "run"}]}))
        .unwrap();
        let ends = [1, 2, 4].map(|steps| RoundEnd {
            reasoning: 0,
            content: 0,
            steps,
        });
        assert_eq!(note_on(&m, &ends), Some(("So far.".to_owned(), 1)));
        // written as the reply began, after a message that steered the turn: of none of its own
        assert_eq!(note_on(&m, &[]), Some(("So far.".to_owned(), 0)));
    }
}
