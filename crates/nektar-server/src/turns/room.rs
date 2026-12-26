//! Room in the context between a turn's rounds. Each round of tool calls makes the next request
//! larger, so before every round the turn checks how much room is left. The room is made cheapest
//! first (run.rs does it). Once less than an eighth of the context is left, older tool results of
//! the turn are cleared: a model works worse in a context nearly full, and the round may need to
//! think, or to write a long call. Once the reply no longer has its reserve, the messages before
//! the question are summarized too. When neither is possible, or Settings' Auto-compaction is
//! off, the turn goes on until that reserve is gone, and then ends cleanly instead of sending a
//! round the runner would refuse.

use serde_json::{Value, json};

use super::context::{IMAGE_TOKENS, guess_tokens};
use crate::num::count;

/// The least room a reply's answer is kept, when Settings sets no output limit.
const ANSWER_LEAST: u64 = 2048;
/// The most room a reply's answer is kept, when Settings sets no output limit.
const ANSWER_MOST: u64 = 8192;
/// The least room an output limit set in Settings keeps.
const ANSWER_FLOOR: u64 = 1024;
/// Older tool results are cleared once less than this share of the context is left, within
/// [`EARLY_LEAST`] and [`EARLY_MOST`].
const EARLY: u64 = 8;
const EARLY_LEAST: u64 = ANSWER_LEAST;
const EARLY_MOST: u64 = 16_384;
/// Once tool results are cleared, they are cleared until this share of the context is free
/// besides the reply's reserve: clearing breaks the runner's prompt cache from the first result
/// cleared on, so it is done now and then, not every round.
const CLEAR_TO: u64 = 4;
/// The latest rounds whose tool results are always sent whole.
const KEEP_ROUNDS: usize = 2;
/// What each message adds besides its text: its role and the template's marks around it.
const MESSAGE_TOKENS: u64 = 4;
/// The most a tool call's arguments take in the note of its cleared result, in characters.
const ARGUMENTS_SHOWN: usize = 160;

/// The room a round keeps for the answer, when `room` tokens are left in the context: the
/// output limit set in Settings (`max_tokens`), but at least [`ANSWER_FLOOR`]; or a quarter of
/// the room, between [`ANSWER_LEAST`] and [`ANSWER_MOST`].
pub(super) fn answer_reserve(room: u64, max_tokens: Option<u64>) -> u64 {
    match max_tokens.filter(|&max| max > 0) {
        Some(max) => max.max(ANSWER_FLOOR),
        None => (room / 4).clamp(ANSWER_LEAST, ANSWER_MOST),
    }
}

/// Whether a prompt of `prompt` tokens leaves the reply its reserve in a context of `size`.
pub(super) fn fits(prompt: u64, size: u64, max_tokens: Option<u64>) -> bool {
    let room = size.saturating_sub(prompt);
    room >= answer_reserve(room, max_tokens)
}

/// Whether a prompt of `prompt` tokens leaves room enough in a context of `size` that nothing
/// need be cleared yet: more than [`fits`] asks for, so that room is made before it is needed.
pub(super) fn has_room(prompt: u64, size: u64, max_tokens: Option<u64>) -> bool {
    let early = (size / EARLY).clamp(EARLY_LEAST, EARLY_MOST);
    size.saturating_sub(prompt) >= early.max(max_tokens.unwrap_or(0))
        && fits(prompt, size, max_tokens)
}

/// What clearing tool results brings the prompt down to, once it has to: a quarter of the context
/// free besides the reply's reserve.
pub(super) fn low_mark(size: u64, max_tokens: Option<u64>) -> u64 {
    let free = size / CLEAR_TO;
    size.saturating_sub(free + answer_reserve(free, max_tokens))
}

/// A guess at the tokens a request's messages and tools take, from their text.
pub(super) fn guess_request(body: &Value) -> u64 {
    let messages = body["messages"]
        .as_array()
        .map_or(0, |messages| guess_sent_messages(messages));
    let tools = body
        .get("tools")
        .filter(|tools| !tools.is_null())
        .map_or(0, |tools| guess_tokens(&tools.to_string()));
    messages + tools
}

/// A guess at the tokens messages of a request take.
pub(super) fn guess_sent_messages(messages: &[Value]) -> u64 {
    messages.iter().map(guess_sent).sum()
}

/// A guess at the tokens one message of a request takes.
fn guess_sent(message: &Value) -> u64 {
    let mut text = String::new();
    let mut pictures = 0;
    match &message["content"] {
        Value::String(content) => text.push_str(content),
        Value::Array(parts) => {
            for part in parts {
                match part["text"].as_str() {
                    Some(part) => text.push_str(part),
                    None if part["type"] == "image_url" => pictures += 1,
                    None => {}
                }
            }
        }
        _ => {}
    }
    if let Some(reasoning) = message["reasoning_content"].as_str() {
        text.push_str(reasoning);
    }
    for call in message["tool_calls"].as_array().into_iter().flatten() {
        text.push_str(call["function"]["name"].as_str().unwrap_or(""));
        text.push_str(call["function"]["arguments"].as_str().unwrap_or(""));
    }
    guess_tokens(&text) + pictures * IMAGE_TOKENS + MESSAGE_TOKENS
}

/// The least and most the runner's count of a request may be of Nektar's guess at it, for the
/// guesses after it to be scaled by: past them, the count is taken as the runner's mistake.
const RATIO: (f64, f64) = (0.25, 4.0);

/// How many tokens a request takes, as near as Nektar can tell before sending it: its guess from
/// the text, scaled by how the runner's count of an earlier request compared with the guess at
/// that one.
#[derive(Clone, Copy, Debug)]
pub(super) struct Measure {
    ratio: f64,
}

impl Measure {
    pub(super) fn new() -> Self {
        Measure { ratio: 1.0 }
    }

    /// `counted` tokens, the runner's or the stats' count, for what Nektar guessed at `guessed`.
    pub(super) fn counted(&mut self, counted: u64, guessed: u64) {
        if counted > 0 && guessed > 0 {
            self.ratio = (counted as f64 / guessed as f64).clamp(RATIO.0, RATIO.1);
        }
    }

    /// About how many tokens sending `body` takes.
    pub(super) fn of(&self, body: &Value) -> u64 {
        count((guess_request(body) as f64 * self.ratio).round())
    }
}

/// A message of the turn's own that clearing may empty: a tool's result, or the pictures a round
/// showed the model. Where it is in the request is counted from where the turn's own messages
/// begin, so it stays right when the messages before them are summarized.
struct Clearable {
    at: usize,
    /// the tool and its arguments, shortened; none for pictures
    call: Option<String>,
    /// how many of the message's parts are the pictures', when the user's words follow them
    /// there: those stay
    parts: Option<usize>,
}

/// The turn's rounds of tool calls, as the request has them, for clearing their results oldest
/// first.
#[derive(Default)]
pub(super) struct Rounds {
    rounds: Vec<Vec<Clearable>>,
    /// how many of the clearables, oldest first, are cleared
    cleared: usize,
}

impl Rounds {
    /// The rounds in messages of a turn's own, as a reply that goes on begins with them.
    pub(super) fn of(own: &[Value]) -> Self {
        let mut rounds = Rounds::default();
        let mut calls: &[Value] = &[];
        for (at, message) in own.iter().enumerate() {
            if let Some(called) = message["tool_calls"].as_array() {
                calls = called;
                rounds.begin();
            }
            let call = calls
                .iter()
                .find(|call| message["role"] == "tool" && call["id"] == message["tool_call_id"]);
            if let Some(call) = call {
                let text = |key: &str| call["function"][key].as_str().unwrap_or_default();
                rounds.result(at, text("name"), text("arguments"));
            }
        }
        rounds
    }

    /// Begins a round: its clearables follow.
    pub(super) fn begin(&mut self) {
        self.rounds.push(Vec::new());
    }

    /// The result of the tool `name`, called with `arguments`, at `at` in the turn's own
    /// messages.
    pub(super) fn result(&mut self, at: usize, name: &str, arguments: &str) {
        let mut shown: String = arguments.chars().take(ARGUMENTS_SHOWN).collect();
        if shown.len() < arguments.len() {
            shown.push('…');
        }
        self.push(Clearable {
            at,
            call: Some(format!("{name} {shown}")),
            parts: None,
        });
    }

    /// The pictures shown after the round's results, at `at` in the turn's own messages.
    pub(super) fn pictures(&mut self, at: usize) {
        self.push(Clearable {
            at,
            call: None,
            parts: None,
        });
    }

    /// The user's words are to join the message at `at`, after its first `parts` parts. Answers
    /// whether that is the pictures just shown, with nothing of the user's in it yet.
    pub(super) fn said_after(&mut self, at: usize, parts: usize) -> bool {
        let last = self.rounds.last_mut().and_then(|round| round.last_mut());
        let shown = last.filter(|c| c.at == at && c.call.is_none() && c.parts.is_none());
        match shown {
            Some(shown) => {
                shown.parts = Some(parts);
                true
            }
            None => false,
        }
    }

    fn push(&mut self, clearable: Clearable) {
        if self.rounds.is_empty() {
            self.begin();
        }
        if let Some(round) = self.rounds.last_mut() {
            round.push(clearable);
        }
    }

    /// Clears the results of the oldest rounds in `body`, whose turn's own messages begin at
    /// `start`, until `enough` says so or only the latest [`KEEP_ROUNDS`] are left. Their calls
    /// stay, and each result is replaced by a note that the model may call the tool again.
    /// Answers how many it cleared.
    pub(super) fn clear(
        &mut self,
        body: &mut Value,
        start: usize,
        enough: impl Fn(&Value) -> bool,
    ) -> usize {
        let older = self.rounds.len().saturating_sub(KEEP_ROUNDS);
        let mut cleared = 0;
        for c in self.rounds[..older].iter().flatten().skip(self.cleared) {
            if enough(body) {
                break;
            }
            if let Some(message) = body["messages"].get_mut(start + c.at) {
                let note = cleared_note(c.call.as_deref());
                message["content"] = match (c.parts, message["content"].as_array()) {
                    (Some(pictures), Some(parts)) => {
                        let said = parts.iter().skip(pictures).cloned();
                        let note = json!({"type": "text", "text": note});
                        std::iter::once(note).chain(said).collect()
                    }
                    _ => json!(note),
                };
            }
            cleared += 1;
        }
        self.cleared += cleared;
        cleared
    }
}

/// What the model is sent in place of a cleared result.
fn cleared_note(call: Option<&str>) -> String {
    match call {
        Some(call) => format!(
            "(This result of {call} was cleared to make room in the context. Call the tool again \
             if you need it.)"
        ),
        None => "(The pictures shown here were cleared to make room in the context.)".to_owned(),
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn the_answer_keeps_a_quarter_of_the_room_within_bounds_or_the_limit_set() {
        assert_eq!(answer_reserve(100_000, None), ANSWER_MOST);
        assert_eq!(answer_reserve(20_000, None), 5_000);
        assert_eq!(answer_reserve(1_000, None), ANSWER_LEAST);
        assert_eq!(answer_reserve(100_000, Some(512)), ANSWER_FLOOR);
        assert_eq!(answer_reserve(100, Some(4_000)), 4_000);
        assert_eq!(answer_reserve(20_000, Some(0)), 5_000);
        // what is left must hold the reserve
        assert!(fits(16_384 - 2_048, 16_384, None));
        assert!(!fits(16_384 - 2_047, 16_384, None));
        assert!(!fits(20_000, 16_384, None));
        assert!(!fits(16_384 - 3_000, 16_384, Some(4_000)));
        // a quarter of the context free, besides the reserve the room then has
        assert_eq!(low_mark(16_384, None), 16_384 - 4_096 - 2_048);
        assert_eq!(low_mark(98_304, None), 98_304 - 24_576 - 6_144);
    }

    #[test]
    fn room_is_made_before_the_answer_s_reserve_is_gone() {
        // the largest prompt with room enough
        let acts_at = |size: u64, max: Option<u64>| {
            let at = (0..=size).rev().find(|&p| has_room(p, size, max)).unwrap();
            assert!(fits(at, size, max));
            assert!(low_mark(size, max) < at, "{size}");
            at
        };
        assert_eq!(acts_at(163_840, None), 147_456);
        assert_eq!(acts_at(98_304, None), 86_016);
        // a small context: at the answer's reserve
        assert_eq!(acts_at(16_384, None), 14_336);
        // an output limit larger than that share
        assert_eq!(acts_at(98_304, Some(20_000)), 78_304);
        assert_eq!(acts_at(98_304, Some(500)), 86_016);
    }

    #[test]
    fn a_request_is_guessed_from_its_text_pictures_and_tools() {
        let body = json!({"messages": [
            {"role": "system", "content": "abcdef"},
            {"role": "user", "content": [{"type": "text", "text": "abc"},
                                         {"type": "image_url", "image_url": {"url": "x"}}]},
            {"role": "assistant", "content": "", "reasoning_content": "abc",
             "tool_calls": [{"function": {"name": "run", "arguments": "{}"}}]},
        ], "tools": [{"a": 1}]});
        let tools = guess_tokens(&json!([{"a": 1}]).to_string());
        assert_eq!(
            guess_request(&body),
            2 + (1 + IMAGE_TOKENS) + 3 + 3 * MESSAGE_TOKENS + tools
        );
    }

    #[test]
    fn the_runner_s_count_scales_the_guesses_within_reason() {
        let body = json!({"messages": [{"role": "user", "content": "x".repeat(2_997)}]});
        let mut measure = Measure::new();
        assert_eq!(measure.of(&body), 1_003);
        measure.counted(500, 1_003);
        assert_eq!(measure.of(&body), 500);
        // a count far from any guess is the runner's mistake
        measure.counted(42, 1_003);
        assert_eq!(measure.of(&body), 251);
        measure.counted(0, 1_003);
        assert_eq!(measure.of(&body), 251);
    }

    /// A request of three rounds after the question, each a call and its result of 300
    /// characters: the results are at 2, 4 and 6.
    fn three_rounds() -> (Value, Rounds) {
        let mut messages = vec![json!({"role": "user", "content": "Go"})];
        let mut rounds = Rounds::default();
        for round in 0..3 {
            rounds.begin();
            messages.push(json!({"role": "assistant", "content": "",
                "tool_calls": [{"function": {"name": "run", "arguments": "{}"}}]}));
            messages.push(json!({"role": "tool", "content": "x".repeat(300)}));
            rounds.result(messages.len() - 1, "run", &format!("{{\"n\": {round}}}"));
        }
        (json!({"messages": messages}), rounds)
    }

    #[test]
    fn clearing_empties_the_oldest_results_and_keeps_the_latest_two_rounds() {
        let (mut body, mut rounds) = three_rounds();
        let cleared = rounds.clear(&mut body, 0, |_| false);
        assert_eq!(cleared, 1);
        assert_eq!(
            body["messages"][2]["content"],
            "(This result of run {\"n\": 0} was cleared to make room in the context. Call the \
             tool again if you need it.)"
        );
        // the calls stay, and the latest two rounds' results
        assert_eq!(
            body["messages"][1]["tool_calls"][0]["function"]["name"],
            "run"
        );
        assert_eq!(body["messages"][4]["content"], "x".repeat(300));
        assert_eq!(body["messages"][6]["content"], "x".repeat(300));
        // what is cleared isn't cleared again
        assert_eq!(rounds.clear(&mut body, 0, |_| false), 0);
        // a fourth round leaves the second one to clear
        rounds.begin();
        assert_eq!(rounds.clear(&mut body, 0, |_| false), 1);
        assert_ne!(body["messages"][4]["content"], "x".repeat(300));
    }

    #[test]
    fn clearing_pictures_keeps_what_the_user_said_after_them() {
        let picture = json!({"type": "image_url", "image_url": {"url": "x"}});
        let said = json!({"type": "text", "text": "Make it blue"});
        let shown = json!({"type": "text", "text": "The pictures"});
        let mut body = json!({"messages": [
            {"role": "tool", "content": "Made it"},
            {"role": "user", "content": [shown, picture, said]},
        ]});
        let mut rounds = Rounds::default();
        rounds.begin();
        rounds.result(0, "generate_image", "{}");
        rounds.pictures(1);
        assert!(!rounds.said_after(0, 1));
        assert!(rounds.said_after(1, 2));
        // more of theirs joins what is theirs
        assert!(!rounds.said_after(1, 3));
        rounds.begin();
        rounds.begin();
        assert_eq!(rounds.clear(&mut body, 0, |_| false), 2);
        let content = body["messages"][1]["content"].as_array().unwrap();
        assert_eq!(content.len(), 2);
        assert!(content[0]["text"].as_str().unwrap().contains("cleared"));
        assert_eq!(content[1], said);
    }

    #[test]
    fn clearing_stops_once_there_is_room_enough() {
        let (mut body, mut rounds) = three_rounds();
        rounds.begin();
        rounds.begin();
        let before = guess_request(&body);
        // the first result cleared is enough
        let cleared = rounds.clear(&mut body, 0, |body| guess_request(body) < before);
        assert_eq!(cleared, 1);
        assert_eq!(body["messages"][4]["content"], "x".repeat(300));
        // the places count from where the turn's own messages begin
        let mut moved = json!({"messages": [{"role": "system", "content": "S"}]});
        moved["messages"]
            .as_array_mut()
            .unwrap()
            .extend(body["messages"].as_array().unwrap().iter().cloned());
        assert_eq!(rounds.clear(&mut moved, 1, |_| false), 2);
        assert_ne!(moved["messages"][5]["content"], "x".repeat(300));
        assert_ne!(moved["messages"][7]["content"], "x".repeat(300));
    }
}
