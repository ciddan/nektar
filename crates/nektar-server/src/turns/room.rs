//! Room in the context between a turn's rounds. Each round of tool calls makes the next request
//! larger, so before every round the turn checks how much room is left (run.rs does it). Room is
//! made once less than an eighth of the context is left: a model works worse in a context nearly
//! full, and the round may need to think, or to write a long call. When much of the context is the
//! turn's own work, the model writes a note of it to go on from (progress.rs): what it found is
//! kept, where clearing results made models read them again. Otherwise, or when the notes are used
//! up, older tool results are cleared, with what the model thought in those rounds. When the latest
//! results alone don't fit, they lose their middle: one call may print more than is left. Once the
//! reply no longer has its reserve, the messages before the question are summarized too, and what
//! the model thought in the latest rounds goes last. When none is possible, or Settings'
//! Auto-compaction is off, the turn goes on until that reserve is gone, and then ends cleanly
//! instead of sending a round the runner would refuse.

use serde_json::{Value, json};

use super::context::{IMAGE_TOKENS, guess_tokens};
use super::request::SKILL_TOOL;
use crate::num::{count, grouped};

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

/// The share of the context the latest round's results may take when they don't fit whole.
const LATEST_SHARE: u64 = 4;

/// Shortens the results of the latest round in `body`, whose turn's own messages begin at `start`,
/// when they are what doesn't fit in a context of `size`: one call may print more than all that is
/// left of it. The longest lose their middle, until the prompt is down to `low` or they take no
/// more than a quarter of the context together. Answers how many were shortened.
pub(super) fn shorten_latest(
    body: &mut Value,
    start: usize,
    (size, low): (u64, u64),
    measure: Measure,
) -> usize {
    let used = measure.of(body);
    let messages = body["messages"].as_array_mut();
    let Some(own) = messages.and_then(|messages| messages.get_mut(start..)) else {
        return 0;
    };
    let latest = own.iter().rposition(|m| m["tool_calls"].is_array());
    let results: Vec<(&mut Value, u64)> = own[latest.unwrap_or(0)..]
        .iter_mut()
        .filter(|m| m["role"] == "tool" && m["name"] != SKILL_TOOL && m["content"].is_string())
        .map(|m| {
            let takes = measure.scaled(guess_sent(m));
            (m, takes)
        })
        .collect();
    let take: u64 = results.iter().map(|(_, takes)| takes).sum();
    let most = (size / LATEST_SHARE).max(low.saturating_sub(used.saturating_sub(take)));
    if take <= most {
        return 0;
    }
    let each = fair_share(results.iter().map(|&(_, takes)| takes).collect(), most);
    let mut shortened = 0;
    for (result, takes) in results {
        if takes > each
            && let Some(text) = result["content"].as_str()
        {
            let chars = text.chars().count() as u64;
            let keep = usize::try_from(chars * each / takes).unwrap_or(usize::MAX);
            result["content"] = json!(without_middle(text, keep));
            shortened += 1;
        }
    }
    shortened
}

/// The most each of `takes` may have for them to take `most` together, the small ones whole.
fn fair_share(mut takes: Vec<u64>, most: u64) -> u64 {
    takes.sort_unstable();
    let mut left = most;
    for (i, &take) in takes.iter().enumerate() {
        let share = left / (takes.len() - i) as u64;
        if take > share {
            return share;
        }
        left -= take;
    }
    left
}

/// `text` with about `keep` of its characters: its beginning and, half as long, its end.
fn without_middle(text: &str, keep: usize) -> String {
    let chars = text.chars().count();
    let head = keep * 2 / 3;
    let tail = keep - head;
    let place = |n: usize| text.char_indices().nth(n).map_or(text.len(), |(at, _)| at);
    format!(
        "{}\n\n(From Nektar: {} characters are left out here, as the whole result doesn't fit in \
         the context. If you need them, get them in smaller parts.)\n\n{}",
        &text[..place(head)],
        grouped((chars - keep) as u64),
        &text[place(chars - tail)..],
    )
}

/// How full the context is when the model is told so, in hundredths: at each only the first time
/// it is passed, as a model reminded all the time may wrap up early.
const TOLD_AT: [u64; 3] = [50, 70, 85];

/// How much of the context the model was told is full.
#[derive(Default)]
pub(super) struct Level {
    /// how many of [`TOLD_AT`] were passed
    passed: usize,
}

impl Level {
    /// Tells the model how full the context is, in the newest of its results, when `used` tokens
    /// of `size` are more than it was last told of: `body` begins the turn's own messages at
    /// `start`. Older results stay as they were sent, so the runner's cached prompt still
    /// matches. A point the context falls back under, once room is made, counts again. With
    /// `auto`, room is made when it fills up.
    pub(super) fn tell(
        &mut self,
        body: &mut Value,
        start: usize,
        (used, size): (u64, u64),
        auto: bool,
    ) {
        let full = used * 100 / size.max(1);
        let passed = TOLD_AT.iter().filter(|&&point| full >= point).count();
        let before = std::mem::replace(&mut self.passed, passed);
        if passed <= before {
            return;
        }
        let own = body["messages"].as_array_mut().into_iter().flatten();
        if let Some(result) = own.skip(start).filter(|m| m["role"] == "tool").last()
            && let Some(said) = result["content"].as_str()
        {
            let line = level_line(full, size.saturating_sub(used), auto);
            result["content"] = json!(format!("{said}\n\n{line}"));
        }
    }
}

/// What the model is told of a context `full` hundredths full, with `left` tokens left: both only
/// about right.
fn level_line(full: u64, left: u64, auto: bool) -> String {
    let then = if auto {
        "older tool results are cleared: note what you still need from them, and keep output short"
    } else {
        "the answer ends there: keep output short"
    };
    format!(
        "(Context: about {}% full, {} tokens left. When it fills up, {then}.)",
        (full + 2) / 5 * 5,
        grouped(left / 500 * 500),
    )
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

    /// The runner's count of a round, its prompt and what it wrote (`usage`), for `body`, which
    /// ends with what was written. The guess at a long call may be far off by itself: a story is
    /// written in fewer tokens than Nektar guesses, and numbers in more.
    pub(super) fn counted_with_reply(&mut self, usage: Option<&Value>, body: &Value) {
        let tokens = |key: &str| usage.and_then(|usage| usage[key].as_u64());
        if let (Some(prompt), Some(written)) =
            (tokens("prompt_tokens"), tokens("completion_tokens"))
        {
            self.counted(prompt + written, guess_request(body));
        }
    }

    /// About how many tokens sending `body` takes.
    pub(super) fn of(&self, body: &Value) -> u64 {
        self.scaled(guess_request(body))
    }

    /// About how many tokens what Nektar guessed at `guessed` takes.
    pub(super) fn scaled(&self, guessed: u64) -> u64 {
        count((guessed as f64 * self.ratio).round())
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

    /// Only the latest round is left of them, which began at `from` in the turn's own messages
    /// and begins at `to` now (progress.rs).
    pub(super) fn keep_latest(&mut self, from: usize, to: usize) {
        let mut latest = self.rounds.pop().unwrap_or_default();
        latest.retain(|c| c.at >= from);
        for c in &mut latest {
            c.at = c.at - from + to;
        }
        *self = Rounds {
            rounds: vec![latest],
            cleared: 0,
        };
    }

    /// Begins a round: its clearables follow.
    pub(super) fn begin(&mut self) {
        self.rounds.push(Vec::new());
    }

    /// The result of the tool `name`, called with `arguments`, at `at` in the turn's own
    /// messages. A skill's instructions aren't for clearing: they hold for the rest of the turn,
    /// and loading it again gives none.
    pub(super) fn result(&mut self, at: usize, name: &str, arguments: &str) {
        if name == SKILL_TOOL {
            return;
        }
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
    /// stay, and each result is replaced by a note that the model may call the tool again. What
    /// the model thought in those rounds goes first: it can't be had again, but the results it
    /// led to can say more. Answers how many results it cleared.
    pub(super) fn clear(
        &mut self,
        body: &mut Value,
        start: usize,
        enough: impl Fn(&Value) -> bool,
    ) -> usize {
        if !enough(body) {
            forget_thoughts(body, start, KEEP_ROUNDS);
        }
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

/// Takes off what the model thought in all but the latest `keep` rounds of a turn whose own
/// messages begin at `start`.
pub(super) fn forget_thoughts(body: &mut Value, start: usize, keep: usize) {
    let messages = body["messages"].as_array_mut();
    let own = messages.and_then(|messages| messages.get_mut(start..));
    let mut rounds = 0;
    for message in own.into_iter().flatten().rev() {
        // (an answer that goes on is after them, and makes no call)
        let calls = message["tool_calls"].is_array();
        if rounds >= keep
            && let Some(message) = message.as_object_mut()
        {
            message.remove("reasoning_content");
        }
        rounds += usize::from(calls);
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
    fn what_the_model_thought_in_older_rounds_is_cleared_with_their_results() {
        let round = |n: usize| {
            json!([{"role": "assistant", "content": "", "reasoning_content": format!("think {n}"),
                    "tool_calls": [{"id": format!("c{n}"), "function":
                        {"name": "run", "arguments": "{}"}}]},
                   {"role": "tool", "tool_call_id": format!("c{n}"), "content": "found"}])
        };
        let mut messages = vec![
            json!({"role": "assistant", "content": "Hi", "reasoning_content": "earlier"}),
            json!({"role": "user", "content": "Go"}),
        ];
        for n in 0..4 {
            messages.extend(round(n).as_array().unwrap().clone());
        }
        let mut body = json!({ "messages": messages });
        let mut rounds = Rounds::of(&messages[2..]);
        // with room enough, nothing goes
        assert_eq!(rounds.clear(&mut body, 2, |_| true), 0);
        assert_eq!(body["messages"], json!(messages));
        assert_eq!(rounds.clear(&mut body, 2, |_| false), 2);
        let thoughts: Vec<&str> = body["messages"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(|m| m["reasoning_content"].as_str())
            .collect();
        assert_eq!(thoughts, ["earlier", "think 2", "think 3"]);
        // and all of the turn's own, when nothing else is left to clear, with that of an answer
        // that goes on
        let answer =
            json!({"role": "assistant", "content": "So", "reasoning_content": "think of it"});
        body["messages"].as_array_mut().unwrap().push(answer);
        forget_thoughts(&mut body, 2, KEEP_ROUNDS);
        assert!(body.to_string().contains("think of it"));
        forget_thoughts(&mut body, 2, 0);
        let left = body.to_string();
        assert!(left.contains("earlier") && !left.contains("think "));
    }

    #[test]
    fn what_a_round_wrote_is_measured_by_the_runner_s_count_of_it() {
        let mut body = json!({"messages": [{"role": "user", "content": "x".repeat(3000)}]});
        let mut measure = Measure::new();
        measure.counted(1000, guess_request(&body));
        let story = json!({"role": "assistant", "content": "y".repeat(36_000)});
        body["messages"].as_array_mut().unwrap().push(story);
        assert!(measure.of(&body) > 12_500);
        let usage = json!({"prompt_tokens": 1000, "completion_tokens": 8000});
        measure.counted_with_reply(Some(&usage), &body);
        assert_eq!(measure.of(&body), 9000);
        // a runner that doesn't count leaves it as it was
        measure.counted_with_reply(None, &body);
        assert_eq!(measure.of(&body), 9000);
    }

    #[test]
    fn the_latest_results_lose_their_middle_when_they_alone_don_t_fit() {
        let call = json!({"role": "assistant", "content": "", "tool_calls": [{}]});
        let result = |text: String| json!({"role": "tool", "name": "run", "content": text});
        let long = format!("BEGIN{}END", "é".repeat(30_000));
        let mut body = json!({"messages": [
            {"role": "user", "content": "Go"},
            call, result("x".repeat(3000)),
            call, result(long.clone()), result("short".into()),
        ]});
        let before = body.clone();
        let measure = Measure::new();
        // they fit in a larger context, at its low mark
        assert_eq!(shorten_latest(&mut body, 1, (40_000, 20_000), measure), 0);
        assert_eq!(body, before);
        assert_eq!(shorten_latest(&mut body, 1, (8192, 5000), measure), 1);
        let left = measure.of(&body);
        assert!((4900..=5100).contains(&left), "{left}");
        let text = body["messages"][4]["content"].as_str().unwrap();
        assert!(text.starts_with("BEGINé") && text.ends_with("éEND"));
        assert!(text.contains(" characters are left out here"), "{text}");
        // the other results, and earlier rounds, are as they were
        for at in [0, 1, 2, 3, 5] {
            assert_eq!(body["messages"][at], before["messages"][at]);
        }
        assert_eq!(fair_share(vec![10, 500, 300], 610), 300);
        assert_eq!(fair_share(vec![10, 500, 500], 610), 300);
    }

    #[test]
    fn the_model_is_told_how_full_the_context_is_once_at_each_point() {
        let mut body = json!({"messages": [
            {"role": "user", "content": "Go"},
            {"role": "tool", "content": "one"},
            {"role": "tool", "content": "two"},
        ]});
        let mut level = Level::default();
        let mut told = |body: &mut Value, used: u64, auto: bool| {
            level.tell(body, 1, (used, 160_000), auto);
            let last = body["messages"].as_array().unwrap().last().unwrap();
            last["content"].as_str().unwrap().to_owned()
        };
        assert_eq!(told(&mut body, 79_000, true), "two");
        let line = "two\n\n(Context: about 70% full, 46,000 tokens left. When it fills up, older \
                    tool results are cleared: note what you still need from them, and keep output \
                    short.)";
        assert_eq!(told(&mut body, 114_000, true), line);
        assert_eq!(body["messages"][1]["content"], "one");
        // not again before the next point, and what was said stays as it is
        assert_eq!(told(&mut body, 120_000, true), line);
        let next = json!({"role": "tool", "content": "three"});
        body["messages"].as_array_mut().unwrap().push(next);
        assert_eq!(told(&mut body, 130_000, true), "three");
        // room was made: the points it fell under count again
        assert_eq!(told(&mut body, 60_000, true), "three");
        let last = told(&mut body, 81_000, false);
        assert!(
            last.ends_with("the answer ends there: keep output short.)"),
            "{last}"
        );
        // no result of the turn's own yet: nothing to say it in
        let mut fresh = json!({"messages": [{"role": "user", "content": "Go"}]});
        Level::default().tell(&mut fresh, 1, (150_000, 160_000), true);
        assert_eq!(fresh["messages"][0]["content"], "Go");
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
