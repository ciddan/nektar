//! Reply suggestions: when the conversation's system prompt asks for them, the model suggests
//! what the user could send next, after each reply it finishes. They are kept on the reply
//! (`suggestions`), and the page shows them under the latest one.
//!
//! The request is the turn's last, with the reply and the ask after it, so the runner's cache of
//! that prompt spares reading the conversation again. A message waiting in the queue goes first:
//! then there are none. A turn that starts meanwhile stops them, as it does a title being named.

use std::sync::Arc;

use serde_json::{Map, Value, json};
use tokio::sync::watch;

use super::answer::answer_text;
use super::{Turn, TurnEvent};
use crate::App;
use crate::store::Prompt;

/// What steers the suggestions when the prompt doesn't say.
pub const STEERING: &str = "Suggest 3 to 5 short messages the user could send you next: \
    follow-up questions, requests, or things for you to do. Write each as the user would, in \
    the conversation's language.";

/// How the suggestions are to be written, whatever steers them: plain lines are read where a
/// small model's JSON may not be.
const FORMAT: &str = "Reply with the suggestions alone, each on a line of its own, without \
    numbering, quotes or anything else.";

/// The most the suggestions may be written in, reasoning included where the model can't turn it
/// off: a safety bound, as the steering says how many and how long.
const MAX_TOKENS: u64 = 1024;

/// What steers the suggestions of a conversation with system prompt `prompt`: none when it
/// doesn't ask for them.
pub(super) fn steering(prompt: &Prompt) -> Option<String> {
    if !prompt.suggest {
        return None;
    }
    let own = prompt.suggest_prompt.trim();
    Some(if own.is_empty() { STEERING } else { own }.to_owned())
}

/// A finished reply and what it was written from.
pub(super) struct Suggesting<'a> {
    pub(super) conversation: &'a str,
    pub(super) reply: &'a str,
    /// the turn's last request
    pub(super) request: &'a Value,
    /// the text the reply's last round wrote, which the request doesn't have
    pub(super) answer: &'a str,
    /// what steers them
    pub(super) steering: &'a str,
}

/// Has the model suggest what the user could send next, keeps the suggestions on the reply and
/// tells the pages following. Nothing when a queued message waits, or none are written.
pub(super) async fn suggest_replies(
    app: &Arc<App>,
    turn: &Turn,
    stop: &mut watch::Receiver<bool>,
    suggesting: Suggesting<'_>,
) {
    let waiting = app.store.run(|store| store.next_queued()).await;
    if !matches!(waiting, Ok(None)) {
        return;
    }
    let body = request(suggesting.request, suggesting.answer, suggesting.steering);
    let Ok(text) = answer_text(app, &body, true, None, stop).await else {
        return;
    };
    let suggestions = read_suggestions(&text);
    if suggestions.is_empty() || *stop.borrow() {
        return;
    }
    let (conversation, reply) = (
        suggesting.conversation.to_owned(),
        suggesting.reply.to_owned(),
    );
    let kept = json!(suggestions);
    let saved = app
        .store
        .run(move |store| {
            store.update_reply(&conversation, &reply, |message| {
                message.body.insert("suggestions".into(), kept);
                true
            })
        })
        .await;
    match saved {
        Ok(Some(_)) => {
            let mut fields = Map::new();
            fields.insert("suggestions".into(), json!(suggestions));
            turn.emit(TurnEvent::Reply { fields });
        }
        Ok(None) => {}
        Err(error) => eprintln!("nektar: saving the reply suggestions: {error}"),
    }
}

/// The turn's last request `last`, with the reply's last text `answer` and the ask for
/// suggestions after it: written without reasoning or tools, and short.
fn request(last: &Value, answer: &str, steering: &str) -> Value {
    let mut body = last.clone();
    if let Some(messages) = body["messages"].as_array_mut() {
        messages.push(json!({"role": "assistant", "content": answer}));
        messages.push(json!({"role": "user", "content": format!("{steering}\n\n{FORMAT}")}));
    }
    if let Some(body) = body.as_object_mut() {
        body.remove("reasoning_room");
        body.remove("stream_options");
        // the tools stay, as the runner's cached prompt has them, but aren't called
        if body.contains_key("tools") {
            body.insert("tool_choice".into(), json!("none"));
        }
        body.insert("reasoning".into(), json!("none"));
        body.insert("max_completion_tokens".into(), json!(MAX_TOKENS));
    }
    body
}

/// The suggestions in the model's answer, one a line: without list marks, quotes or Markdown
/// emphasis, a heading such as "Suggestions:" left out, and each once.
pub fn read_suggestions(text: &str) -> Vec<String> {
    let mut suggestions: Vec<String> = Vec::new();
    for line in text.lines() {
        let line = line.trim();
        let line = line.trim_start_matches(['-', '*', '•', '·']).trim_start();
        let digits = line.len() - line.trim_start_matches(|c: char| c.is_ascii_digit()).len();
        let line = match line[digits..].strip_prefix(['.', ')']) {
            Some(rest) if digits > 0 => rest.trim_start(),
            _ => line,
        };
        let plain = line.replace("**", "").replace('`', "");
        let quotes = |c: char| "\"'“”‘’«»".contains(c);
        let suggestion = plain.trim().trim_matches(quotes).trim();
        if suggestion.is_empty() || suggestion.ends_with(':') {
            continue;
        }
        if !suggestions.iter().any(|s| s == suggestion) {
            suggestions.push(suggestion.to_owned());
        }
    }
    suggestions
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::{read_suggestions, request, steering};
    use crate::store::Prompt;

    #[test]
    fn suggestions_are_read_one_a_line_as_plain_text() {
        let text = "Suggestions:\n1. **Show me an example**\n- \"What about Rust?\"\n\n\
            * `Run the tests`\n2) Show me an example\nWhy 42?";
        assert_eq!(
            read_suggestions(text),
            [
                "Show me an example",
                "What about Rust?",
                "Run the tests",
                "Why 42?"
            ]
        );
        assert!(read_suggestions("  \n").is_empty());
    }

    #[test]
    fn the_ask_follows_the_turns_last_request_without_reasoning_or_tool_calls() {
        let last = json!({
            "model": "m",
            "messages": [{"role": "user", "content": "Hi"}],
            "reasoning": "high",
            "reasoning_room": {"room": 1, "reserve": 1},
            "stream": true,
            "stream_options": {"include_usage": true},
            "tools": [{"type": "function"}],
            "tool_choice": "auto",
        });
        let body = request(&last, "Hello!", "Two, please.");
        let messages = body["messages"].as_array().unwrap();
        assert_eq!(messages.len(), 3);
        assert_eq!(
            messages[1],
            json!({"role": "assistant", "content": "Hello!"})
        );
        assert!(
            messages[2]["content"]
                .as_str()
                .unwrap()
                .starts_with("Two, please.\n\n")
        );
        assert_eq!(body["reasoning"], "none");
        assert_eq!(body["tool_choice"], "none");
        assert_eq!(body["tools"], last["tools"]);
        assert!(body.get("reasoning_room").is_none());
        assert!(body.get("stream_options").is_none());
    }

    #[test]
    fn a_prompt_without_its_own_steering_has_nektars() {
        let mut prompt = Prompt {
            id: "p".into(),
            name: "P".into(),
            text: String::new(),
            updated: 0,
            suggest: false,
            suggest_prompt: "Two, please.".into(),
        };
        assert_eq!(steering(&prompt), None);
        prompt.suggest = true;
        assert_eq!(steering(&prompt).as_deref(), Some("Two, please."));
        prompt.suggest_prompt = "  ".into();
        assert_eq!(steering(&prompt).as_deref(), Some(super::STEERING));
    }
}
