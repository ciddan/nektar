//! A reply that stopped before it was done, gone on with (Continue): stopped by the user, cut off
//! at the output limit, out of rounds or of context, or failed. The turn takes it up as it left
//! it: its rounds of tool calls are the turn's own again, with their results as whole as the
//! reply's steps have them, and the model has its tools.
//!
//! What the request ends with is what the model goes on from: the results of its last calls; or
//! the text it was writing, and then [`CONTINUE`]; or the question again, when it had said and
//! done nothing. A round it was only thinking in is thought again. Work the model wrote a note of,
//! as it filled the context, is that note (progress.rs).

use serde_json::{Value, json};

use super::finish::Finish;
use super::progress::{from_note, note_on};
use super::replay::{Telling, replayed_as, round_ends};
use super::request::{InPaths, Sizes, UsedSkill, field_text, list, skill_exchange, tell_files};
use super::steps::{RoundEnd, State, Step, steps_of};
use super::tools::RUN_TOOL;
use crate::store::Message;

/// Sent after a text that was cut off, to have it go on.
const CONTINUE: &str = "Your last reply was cut off. Continue it from exactly where it stopped, \
    without repeating anything.";

/// What the last result of a reply that ran code says besides, as it goes on.
const SANDBOX_NEW: &str = "(The answer stopped here and goes on now, in a new sandbox: Python's \
    variables and imports, the shell's folder and exports, /tmp and background processes are gone.)";

/// Readies a saved reply to go on, being written again: a call that never ended has stopped, the
/// calls after its last round's end are a round of their own, and what it says next is a new
/// paragraph, unless it is the text that goes on.
pub fn take_up(m: &mut Message) {
    m.body.remove("error");
    Finish::Running.set(&mut m.body);
    if let Some(steps) = m.body.get_mut("steps").and_then(Value::as_array_mut) {
        for step in steps {
            Step::change(step, |step| {
                // pictures made in the background have a job that follows them
                let left = step.goes_on() && !step.is_background();
                if left {
                    step.set_state(State::Stopped);
                }
                left
            });
        }
    }

    let ends = round_ends(m);
    let last = ends.last().copied();
    let (mut text, done) = last.map_or((0, 0), |end| (end.content, end.steps));
    let mut rounds = if ends.is_empty() {
        Vec::new()
    } else {
        list(m, "rounds").to_vec()
    };
    let steps = steps_of(&m.body);
    // room made in the context comes before a round, and isn't one
    let mut after = steps[done..].iter().rev();
    if let Some(step) = after.find(|step| !matches!(step, Step::Compact(_))) {
        // a reply without round ends said its text after its calls, unless it stopped in one
        let said_before = last.is_some() || step.state() == State::Stopped;
        text = if said_before { m.content.len() } else { 0 };
        rounds.push(json!(RoundEnd {
            reasoning: field_text(m, "reasoning").encode_utf16().count(),
            content: m.content[..text].encode_utf16().count(),
            steps: steps.len(),
        }));
    }
    if !rounds.is_empty() || m.body.contains_key("rounds") {
        m.body.insert("rounds".into(), json!(rounds));
    }

    // the text that goes on keeps the space or the line's end it was cut off at: a model doesn't
    // begin a message with one
    let goes_on = text == 0 || !m.content[text..].trim().is_empty();
    if m.content.trim().is_empty() {
        m.content.clear();
    } else if !goes_on && !m.content.ends_with('\n') {
        m.content.push_str("\n\n");
    }
}

/// What a reply that goes on sends of itself, after the question.
#[derive(Default)]
pub(super) struct Own {
    /// the skills it loaded
    pub(super) skills: Vec<Value>,
    /// its rounds and their results, and the text it goes on from
    pub(super) work: Vec<Value>,
}

/// What reply `m`, taken up, sends of itself; `key` names its calls, and `output` is how much of a
/// run's output its result has, in characters.
pub(super) fn own_messages(
    m: &Message,
    key: &str,
    in_paths: &InPaths,
    sizes: &Sizes,
    output: usize,
) -> Own {
    let loaded: Vec<UsedSkill> = list(m, "skills")
        .iter()
        .filter_map(UsedSkill::from_record)
        .collect();
    let skills = if loaded.is_empty() {
        Vec::new()
    } else {
        skill_exchange(&loaded, key)
    };
    let replayed = replayed_as(m, key, in_paths, sizes, Telling::Whole { output });
    let mut work = replayed.work;
    tell_files(&mut work, m, in_paths);
    let ran = work.iter().any(|sent| sent["name"] == RUN_TOOL);
    if let Some(last) = work.last_mut().filter(|_| ran) {
        let result = last["content"].as_str().unwrap_or_default();
        last["content"] = json!(format!("{result}\n\n{SANDBOX_NEW}"));
    }
    if let Some((note, _)) = note_on(m, &round_ends(m)) {
        work.splice(..0, from_note(&note));
    }
    if !replayed.answer.trim().is_empty() {
        let mut said = json!({"role": "assistant", "content": replayed.answer.trim_end()});
        if !replayed.thought.trim().is_empty() {
            said["reasoning_content"] = json!(replayed.thought);
        }
        work.push(said);
        work.push(json!({"role": "user", "content": CONTINUE}));
    }
    Own { skills, work }
}

#[cfg(test)]
mod tests {
    use serde_json::{Value, json};

    use super::{CONTINUE, own_messages, take_up};
    use crate::store::Message;
    use crate::turns::request::{InPaths, Sizes};

    fn reply(content: &str, body: Value) -> Message {
        let mut message = json!({"id": "r", "role": "assistant", "content": content});
        for (field, value) in body.as_object().unwrap() {
            message[field] = value.clone();
        }
        serde_json::from_value(message).unwrap()
    }

    fn ran(code: &str, state: &str) -> Value {
        json!({"kind": "run", "language": "bash", "code": code, "state": state, "exit": 0,
               "stdout": code.repeat(2000), "stderr": ""})
    }

    /// What the reply sends of itself once taken up: each message's role and text, with what it
    /// thought and called.
    fn sent(m: &mut Message) -> Vec<String> {
        take_up(m);
        own_messages(m, "1", &InPaths::new(), &Sizes::new(), 3000)
            .work
            .iter()
            .map(|sent| {
                let calls: Vec<&str> = sent["tool_calls"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .map(|c| c["function"]["arguments"].as_str().unwrap())
                    .collect();
                let thought = sent["reasoning_content"].as_str().unwrap_or_default();
                let text = sent["content"].as_str().unwrap();
                let text = text.split("\n\n").next().unwrap();
                format!("{}: {text} ({thought}) {}", sent["role"], calls.len())
            })
            .collect()
    }

    #[test]
    fn a_reply_stopped_in_a_call_goes_on_from_its_results() {
        let mut m = reply(
            "First.\n\nThen.",
            json!({"reasoning": "hm\n\nso", "finish": "aborted",
                   "steps": [ran("a", "ok"), ran("b", "run")],
                   "rounds": [{"reasoning": 2, "content": 6, "steps": 1}]}),
        );
        assert_eq!(
            sent(&mut m),
            [
                r#""assistant": First. (hm) 1"#,
                r#""tool": Exit code 0. () 0"#,
                r#""assistant": Then. (so) 1"#,
                r#""tool": The user stopped it. () 0"#,
            ]
        );
        // the calls after the last round are one of their own, and what is said next is apart
        assert_eq!(m.body["steps"][1]["state"], "stopped");
        assert_eq!(
            m.body["rounds"][1],
            json!({"reasoning": 6, "content": 13, "steps": 2})
        );
        assert_eq!(m.content, "First.\n\nThen.\n\n");
        assert_eq!(m.body["finish"], "running");
        // taken up again with nothing done since, it is as it was
        let before = m.clone();
        take_up(&mut m);
        assert_eq!((m.content, m.body), (before.content, before.body));
    }

    #[test]
    fn its_results_are_whole_and_say_the_sandbox_is_new() {
        let mut m = reply("", json!({"steps": [ran("a", "ok")]}));
        take_up(&mut m);
        let own = own_messages(&m, "1", &InPaths::new(), &Sizes::new(), 3000);
        let result = own.work[1]["content"].as_str().unwrap();
        // past what a later turn is told of a run
        assert!(result.contains(&"a".repeat(2000)), "{result}");
        assert!(
            result.ends_with("background processes are gone.)"),
            "{result}"
        );
    }

    #[test]
    fn a_text_cut_off_goes_on_where_it_stopped() {
        let mut m = reply(
            "Look.\n\nThe answer is ",
            json!({"reasoning": "ab", "finish": "length", "steps": [ran("a", "ok")],
                   "rounds": [{"reasoning": 1, "content": 5, "steps": 1}]}),
        );
        let sent = sent(&mut m);
        assert_eq!(sent[2], r#""assistant": The answer is (b) 0"#);
        assert_eq!(sent[3], format!(r#""user": {CONTINUE} () 0"#));
        assert_eq!(m.content, "Look.\n\nThe answer is ");
    }

    #[test]
    fn a_reply_that_only_thought_is_asked_again() {
        let mut m = reply(" ", json!({"reasoning": "hm", "error": "Error: gone"}));
        assert!(sent(&mut m).is_empty());
        assert!(!m.body.contains_key("error"));
        assert_eq!(m.content, "");
    }

    #[test]
    fn a_reply_whose_round_ends_don_t_fit_has_its_calls_in_one_round_before_its_text() {
        // its text was edited since
        let mut m = reply(
            "Short",
            json!({"steps": [ran("a", "ok"), ran("b", "ok")],
                   "rounds": [{"reasoning": 0, "content": 60, "steps": 1}]}),
        );
        let sent = sent(&mut m);
        assert_eq!(sent[0], r#""assistant":  () 2"#);
        assert_eq!(sent[3], r#""assistant": Short () 0"#);
        assert_eq!(
            m.body["rounds"],
            json!([{"reasoning": 0, "content": 0, "steps": 2}])
        );
    }

    #[test]
    fn a_reply_with_a_note_of_its_work_goes_on_from_the_note() {
        let noted = json!({"kind": "compact", "how": "noted", "state": "ok", "note": "I ran a."});
        let mut m = reply(
            "One.\n\nTwo.\n\nThree.\n\n",
            json!({"reasoning": "hm\n\nso", "steps": [ran("a", "ok"), ran("b", "ok"), noted,
                                                     ran("c", "ok")],
                   "rounds": [{"reasoning": 2, "content": 4, "steps": 1},
                              {"reasoning": 6, "content": 10, "steps": 2},
                              {"reasoning": 6, "content": 18, "steps": 4}]}),
        );
        let sent = sent(&mut m);
        assert_eq!(sent[0], r#""assistant": I ran a. () 0"#);
        assert!(
            sent[1].starts_with(r#""user": (From Nektar"#),
            "{}",
            sent[1]
        );
        // the round it was kept with, whole, and those since
        assert_eq!(sent[2], r#""assistant": Two. (so) 1"#);
        assert_eq!(sent[4], r#""assistant": Three. () 1"#);
        assert_eq!(sent.len(), 6);
    }

    #[test]
    fn room_made_in_the_context_is_no_round() {
        let room = json!({"kind": "compact", "how": "cleared", "results": 1, "state": "ok"});
        let mut m = reply(
            "Look.\n\nSo",
            json!({"steps": [ran("a", "ok"), room],
                   "rounds": [{"reasoning": 0, "content": 5, "steps": 1}]}),
        );
        assert_eq!(sent(&mut m)[2], r#""assistant": So () 0"#);
        assert_eq!(m.body["rounds"].as_array().unwrap().len(), 1);
    }
}
