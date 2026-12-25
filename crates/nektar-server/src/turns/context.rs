//! How full a conversation leaves the model's context, and where to cut it when it gets too full.
//! The page's context meter shows these numbers (`GET /turns/context`, [`Use`]), so it agrees
//! with what the server compacts at.
//!
//! A conversation is compacted by having the model summarize its older messages. The messages
//! stay; the summary is kept on the first message after the cut, and from then on the model is
//! sent the summary in place of the messages before it.

use serde::Serialize;
use serde_json::Value;
use ts_rs::TS;

use super::replay::calls_text;
use super::request::{UsedSkill, field_text, message_text, sent_from};
use crate::store::{Message, Role};

/// A turn compacts the conversation first when sending it would fill more than this share of the
/// context, which leaves the rest for the reply.
pub const COMPACT_AT: f64 = 0.7;
/// A compaction keeps the latest messages that fit in this share of the context.
const KEEP: f64 = 0.25;
/// About this many characters to a token, where the model hasn't counted.
const CHARS_PER_TOKEN: usize = 3;
/// About what a picture takes, where the model hasn't counted.
pub(super) const IMAGE_TOKENS: u64 = 768;

/// How full a conversation leaves a model's context, for the page's meter.
#[derive(Debug, PartialEq, Serialize, TS)]
#[ts(rename = "ContextUse")]
pub struct Use {
    /// about how many tokens sending the conversation takes
    pub used: u64,
    /// the model's context, in tokens; null when its runner doesn't say
    pub size: Option<u64>,
    /// there is something before the last question that "Summarize now" would summarize
    pub can_compact: bool,
}

impl Use {
    /// That of a conversation's shown branch, sent with the system prompt `system` to a model
    /// with `size` tokens of context, which reads pictures or not.
    pub fn of(branch: &[Message], system: &str, size: Option<u64>, pictures: bool) -> Self {
        let end = branch.len();
        Self {
            used: tokens_used(branch, end, system, pictures),
            size,
            can_compact: size
                .is_some_and(|size| cut_for(branch, end, size, true, pictures).is_some()),
        }
    }
}

/// A guess at a text's tokens, from its length in characters.
pub fn guess_tokens(text: &str) -> u64 {
    text.chars().count().div_ceil(CHARS_PER_TOKEN) as u64
}

/// A guess at the tokens a message takes when it is sent; `pictures`: the model reads them. An
/// answer's reasoning isn't sent again (see `api_messages`), so it isn't counted.
fn guess_message(m: &Message, pictures: bool) -> u64 {
    let images = m
        .body
        .get("images")
        .and_then(Value::as_array)
        .map_or(0, Vec::len) as u64;
    let images = if pictures { images * IMAGE_TOKENS } else { 0 };
    // the skills it loaded go with it
    let skills: String = m
        .body
        .get("skills")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(UsedSkill::from_record)
        .map(|s| {
            let files: String = s
                .files
                .iter()
                .map(|f| f.name.clone() + &f.description + &f.what)
                .collect();
            s.name + &s.text + &files
        })
        .collect();
    // and what it did
    let calls = calls_text(m);
    guess_tokens(&(message_text(m) + &skills + &calls)) + images
}

/// A guess at the tokens messages take when they are sent.
pub fn guess_messages(messages: &[Message], pictures: bool) -> u64 {
    messages.iter().map(|m| guess_message(m, pictures)).sum()
}

/// The model's own count of the conversation as it was sent for the reply whose `stats` these are,
/// before the reply's own work, when that is known. A reply with `rounds` of tool calls was sent
/// its own work again in each, whole, and later turns are sent far less of it: the count of its
/// last round isn't the conversation's.
fn counted_before(stats: &Value, rounds: bool) -> Option<u64> {
    let count = match stats.get("first") {
        Some(first) => first.as_u64(),
        // saved before the first round's count was kept, or gone on with (Continue)
        None if !rounds => stats["prompt"].as_u64(),
        None => None,
    };
    count.filter(|&count| count > 0)
}

/// About how many tokens sending the first `end` messages takes, with the system prompt `system`.
/// The model's own count for the latest reply sent the same way stands in for everything before
/// that reply, and for the reply itself when it only wrote an answer; the rest is guessed.
pub fn tokens_used(messages: &[Message], end: usize, system: &str, pictures: bool) -> u64 {
    let shown = &messages[..end.min(messages.len())];
    let from = sent_from(shown);
    for k in (from + 1..shown.len()).rev() {
        let m = &shown[k];
        let stats = m.body.get("stats");
        let rounds = m
            .body
            .get("rounds")
            .and_then(Value::as_array)
            .is_some_and(|rounds| !rounds.is_empty());
        let prompt = stats.and_then(|s| counted_before(s, rounds));
        let sent_from = stats
            .and_then(|s| s.get("from"))
            .and_then(Value::as_u64)
            .unwrap_or(0);
        let Some(prompt) = prompt.filter(|_| m.role == Role::Assistant && sent_from == from as u64)
        else {
            continue;
        };
        // the model's count of what it wrote includes its reasoning, which isn't sent again,
        // and its tool calls, which are sent shorter
        let out = stats
            .and_then(|s| s.get("out"))
            .and_then(Value::as_u64)
            .filter(|_| !rounds && field_text(m, "reasoning").trim().is_empty())
            .unwrap_or_else(|| guess_message(m, pictures));
        return prompt + out + guess_messages(&shown[k + 1..], pictures);
    }
    guessed(shown, system, pictures)
}

/// A guess at the tokens sending `messages` takes, with the system prompt `system`, from their
/// text alone: the model's own counts aren't used.
pub fn guessed(messages: &[Message], system: &str, pictures: bool) -> u64 {
    let from = sent_from(messages);
    let summary = messages.get(from).map_or("", |m| field_text(m, "summary"));
    guess_tokens(&format!("{system}{summary}")) + guess_messages(&messages[from..], pictures)
}

/// The last question before `end`: a turn's own, which is always kept.
fn last_question(messages: &[Message], end: usize) -> Option<usize> {
    (0..end).rev().find(|&i| messages[i].role == Role::User)
}

/// Where to cut the first `end` messages so that what is kept fits in KEEP of the context (`size`
/// tokens): at a question, keeping at least the last one. With `all`, everything before the last
/// question is summarized. None when there is nothing new to summarize.
pub fn cut_for(
    messages: &[Message],
    end: usize,
    size: u64,
    all: bool,
    pictures: bool,
) -> Option<usize> {
    let from = sent_from(&messages[..end]);
    let question = last_question(messages, end).filter(|&q| q > from)?;
    if all {
        return Some(question);
    }
    let mut cut = question;
    let mut kept = guess_messages(&messages[question..end], pictures);
    for i in (from + 1..question).rev() {
        kept += guess_message(&messages[i], pictures);
        if kept as f64 > KEEP * size as f64 {
            break;
        }
        if messages[i].role == Role::User {
            cut = i;
        }
    }
    Some(cut)
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn message(value: Value) -> Message {
        serde_json::from_value(value).unwrap()
    }

    fn line(n: usize, size: usize) -> Vec<Message> {
        (0..n)
            .map(|i| {
                let role = if i % 2 == 0 { "user" } else { "assistant" };
                message(json!({"id": format!("m{i}"), "role": role, "content": "x".repeat(size)}))
            })
            .collect()
    }

    #[test]
    fn a_guess_counts_characters() {
        assert_eq!(guess_tokens(""), 0);
        assert_eq!(guess_tokens("abcd"), 2);
        // characters, not bytes
        assert_eq!(guess_tokens("åäö"), 1);
        assert_eq!(guess_tokens("🐦🐦🐦"), 1);
        let m = message(
            json!({"id": "a", "role": "assistant", "content": "abc", "reasoning": "def",
            "images": ["h1"], "skills": [{"name": "N", "text": "TT", "files": [
                {"name": "a.json", "hash": "h", "description": "ab"}]}]}),
        );
        // abc, N, TT, a.json and ab: 14 characters; the reasoning isn't sent again
        assert_eq!(guess_message(&m, false), 5);
        assert_eq!(guess_message(&m, true), 5 + IMAGE_TOKENS);
    }

    #[test]
    fn the_model_s_count_stands_in_for_what_it_was_sent() {
        let mut messages = line(4, 30);
        messages[1]
            .body
            .insert("stats".into(), json!({"prompt": 500, "out": 40, "from": 0}));
        // 500 + 40, then the last two guessed at 10 each
        assert_eq!(tokens_used(&messages, 4, "system", false), 560);
        // a count from a request that began elsewhere is not used
        messages[1]
            .body
            .insert("stats".into(), json!({"prompt": 500, "out": 40, "from": 2}));
        assert_eq!(tokens_used(&messages, 4, "sys", false), 1 + 40);

        // a reply that reasoned: its count of what it wrote includes the reasoning, which isn't
        // sent again, so the reply is guessed from its text
        messages[1].body.insert(
            "stats".into(),
            json!({"prompt": 500, "out": 4000, "from": 0}),
        );
        messages[1]
            .body
            .insert("reasoning".into(), json!("x".repeat(12_000)));
        assert_eq!(tokens_used(&messages, 4, "system", false), 500 + 10 + 20);
    }

    #[test]
    fn a_reply_that_called_tools_counts_as_later_turns_send_it() {
        let mut messages = line(4, 30);
        let mut used = |stats: Value, rounds: bool| {
            let body = &mut messages[1].body;
            body.insert("stats".into(), stats);
            body.insert(
                "rounds".into(),
                if rounds { json!([{}]) } else { json!([]) },
            );
            tokens_used(&messages, 4, "system", false)
        };
        // what its first round was sent, the reply guessed at 10, and the last two at 10 each
        let stats = json!({"prompt": 90_000, "first": 500, "out": 7_000, "from": 0});
        assert_eq!(used(stats, true), 500 + 10 + 20);
        // one without rounds: the model's count of what it wrote too
        let stats = json!({"prompt": 500, "first": 500, "out": 40, "from": 0});
        assert_eq!(used(stats, false), 500 + 40 + 20);
        // not known, as after a message that steered the reply, or saved before it was kept: all
        // guessed from the text
        let guess = 2 + 40;
        let stats = json!({"prompt": 90_000, "first": null, "out": 40, "from": 0});
        assert_eq!(used(stats.clone(), true), guess);
        assert_eq!(used(stats, false), guess);
        let stats = json!({"prompt": 90_000, "out": 40, "from": 0});
        assert_eq!(used(stats, true), guess);
    }

    #[test]
    fn a_cut_keeps_the_latest_exchanges_that_fit_and_always_the_question() {
        let messages = line(9, 300); // 100 tokens each
        // the question, then 100 more each: KEEP of 2000 is 500, which ends at a question
        assert_eq!(cut_for(&messages, 9, 2000, false, false), Some(4));
        // KEEP of 1000 is 250: the question and the reply before it, which is not a place to cut
        assert_eq!(cut_for(&messages, 9, 1000, false, false), Some(8));
        assert_eq!(cut_for(&messages, 9, 100, false, false), Some(8));
        assert_eq!(cut_for(&messages, 9, 1000, true, false), Some(8));
        // nothing before the question since the latest summary
        let mut summarized = messages.clone();
        summarized[8].body.insert("summary".into(), json!("S"));
        assert_eq!(cut_for(&summarized, 9, 1000, false, false), None);
        assert_eq!(cut_for(&messages[..1], 1, 1000, true, false), None);
    }

    #[test]
    fn the_meter_is_told_what_a_turn_would_count() {
        let messages = line(4, 30);
        // "system" and four messages of 10 tokens; the first exchange could be summarized
        let told = Use::of(&messages, "system", Some(1000), false);
        assert_eq!(
            told,
            Use {
                used: 42,
                size: Some(1000),
                can_compact: true
            }
        );
        assert_eq!(
            serde_json::to_value(&told).unwrap(),
            json!({"used": 42, "size": 1000, "can_compact": true})
        );
        // a model whose context isn't known is never compacted for
        let unknown = Use::of(&messages, "system", None, false);
        assert_eq!((unknown.size, unknown.can_compact), (None, false));
        // one question alone has nothing before it; nor has no conversation at all
        assert!(!Use::of(&messages[..1], "", Some(1000), false).can_compact);
        assert_eq!(Use::of(&[], "system", Some(1000), false).used, 2);
    }
}
