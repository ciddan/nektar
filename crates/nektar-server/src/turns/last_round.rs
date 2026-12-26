//! The last round of an answer that has had its rounds of tool calls: it is for answering. The
//! tools stay in the request, as the runner's cached prompt has them, but aren't to be called,
//! and the result of the last call says so: a model that isn't told goes on calling, and ends
//! with no answer.

use serde_json::{Value, json};

/// How many rounds in a row may do nothing, as no call in them can be read (unread.rs) or each is
/// past its tool's limit, before the model is asked to answer. Told only that the limit was
/// reached, Gemma 4 made the call over 30 times more, thinking anew each time.
const MOST_IDLE_ROUNDS: usize = 3;

/// What the last tool result of an answer ends with.
const TOLD: &str = "\n\nThat was the last tool call of this answer: answer now. If the results \
                    don't hold all of it, don't guess the rest: say what you found and what is \
                    left to do, and that the user can ask you to go on.";

/// The most a model thinks before it answers, in tokens. There is nothing left to plan, and one
/// that wants another call may go over it again and again: Gemma 4 did for 20,000 tokens.
const MOST_THOUGHT: u64 = 8192;

/// Whether the round about to be written, number `round` from 0, is the last, for an answer with
/// `most` rounds of calls; `idle`: the rounds just before it whose calls did nothing.
pub(super) fn is_last(round: usize, most: usize, idle: usize) -> bool {
    round >= most || idle >= MOST_IDLE_ROUNDS
}

/// What of the `left` tokens is kept for the answer, at least `reserve`: all that isn't for
/// thinking.
pub(super) fn reserve(left: u64, reserve: u64) -> u64 {
    reserve.max(left.saturating_sub(MOST_THOUGHT))
}

/// What the result of a call past its tool's limit has after the tool's name.
const PAST_LIMIT: &str = " limit reached for this answer";

/// Whether a call's `result` says it did nothing, being past its tool's limit.
pub(super) fn past_limit(result: &str) -> bool {
    let before = result.split_once(PAST_LIMIT).map(|(before, _)| before);
    before.is_some_and(|tool| tool.chars().all(char::is_alphabetic))
}

/// Readies the request for a round, whose own messages begin at `start`: in the `last` the model
/// is told to answer. A message that steers the reply gives it more rounds, so what it was told
/// before is taken back.
pub(super) fn set(body: &mut Value, start: usize, last: bool) {
    if body.get("tools").is_none() {
        return;
    }
    body["tool_choice"] = json!(if last { "none" } else { "auto" });
    let Some(messages) = body["messages"].as_array_mut() else {
        return;
    };
    let mut results = messages
        .iter_mut()
        .skip(start)
        .rev()
        .filter(|m| m["role"] == "tool");
    if last {
        if let Some(result) = results.next()
            && let Some(told) = result["content"].as_str()
            && !told.ends_with(TOLD)
        {
            result["content"] = json!(format!("{told}{TOLD}"));
        }
        return;
    }
    for result in results {
        if let Some(before) = result["content"]
            .as_str()
            .and_then(|t| t.strip_suffix(TOLD))
        {
            result["content"] = json!(before);
        }
    }
}

#[cfg(test)]
mod tests {
    use serde_json::{Value, json};

    use super::{TOLD, is_last, past_limit, reserve, set};

    fn request() -> Value {
        json!({"tools": [{}], "tool_choice": "auto", "messages": [
            {"role": "tool", "content": "an earlier answer's"},
            {"role": "user", "content": "Find it."},
            {"role": "tool", "content": "first"},
            {"role": "tool", "content": "second"},
            {"role": "user", "content": "The pictures you made."},
        ]})
    }

    #[test]
    fn a_call_past_its_tool_s_limit_is_known_by_its_result() {
        assert!(past_limit(
            "Search limit reached for this answer: answer now."
        ));
        // a page that says so was read
        assert!(!past_limit(
            "[1] A page\nSearch limit reached for this answer: answer now."
        ));
        assert!(!past_limit("Exit code 0."));
    }

    #[test]
    fn the_last_round_thinks_for_some_of_a_large_room_and_answers_in_the_rest() {
        assert_eq!(reserve(100_000, 8192), 91_808);
        // where room is short, the answer has its reserve as in any round
        assert_eq!(reserve(9000, 2250), 2250);
    }

    #[test]
    fn the_last_round_comes_after_the_rounds_of_calls_or_three_that_can_t_be_read() {
        assert!(!is_last(5, 6, 0));
        assert!(is_last(6, 6, 0));
        assert!(!is_last(2, 6, 2));
        assert!(is_last(3, 6, 3));
    }

    #[test]
    fn the_last_result_says_to_answer_until_the_reply_has_more_rounds() {
        let before = request();
        let mut body = request();
        set(&mut body, 1, true);
        // once, however often the round is readied
        set(&mut body, 1, true);
        assert_eq!(body["tool_choice"], "none");
        assert_eq!(body["messages"][3]["content"], format!("second{TOLD}"));
        assert_eq!(body["messages"][2]["content"], "first");
        set(&mut body, 1, false);
        assert_eq!(body, before);
    }

    #[test]
    fn only_the_turn_s_own_results_are_told() {
        let mut body = request();
        set(&mut body, 4, true);
        assert_eq!(body["tool_choice"], "none");
        assert_eq!(body["messages"], request()["messages"]);
        // a request without tools has nothing to choose
        let mut plain = json!({"messages": []});
        set(&mut plain, 0, true);
        assert_eq!(plain, json!({"messages": []}));
    }
}
