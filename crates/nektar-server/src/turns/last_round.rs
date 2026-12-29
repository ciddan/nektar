//! The last round of an answer that has had its rounds of tool calls: it is for answering. The
//! tools stay in the request, as the runner's cached prompt has them, but aren't to be called,
//! and the result of the last call says so: a model that isn't told goes on calling, and ends
//! with no answer.

use serde_json::{Value, json};

/// How many rounds in a row may do nothing, as no call in them can be read (unread.rs) or each is
/// past its tool's limit (`Outcome::past_limit`), before the model is asked to answer. Told only
/// that the limit was reached, Gemma 4 made the call over 30 times more, thinking anew each time.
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

/// The `result` of the last call, as the last round has it: it says to answer.
pub(super) fn told(result: &Value) -> Value {
    let mut told = result.clone();
    if let Some(said) = result["content"].as_str() {
        told["content"] = json!(format!("{said}{TOLD}"));
    }
    told
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::{TOLD, is_last, reserve, told};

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
    fn a_result_is_told_to_be_the_last_after_what_it_says() {
        let result = json!({"role": "tool", "name": "open", "content": "found"});
        let last = told(&result);
        assert_eq!(last["content"], format!("found{TOLD}"));
        assert_eq!(last["name"], "open");
        // one that isn't text has no place for it
        let parts = json!({"role": "tool", "content": [{"type": "text", "text": "found"}]});
        assert_eq!(told(&parts), parts);
    }
}
