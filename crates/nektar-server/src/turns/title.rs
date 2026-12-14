//! A conversation's title, which the model gives it after its first reply.

use std::sync::Arc;

use serde_json::json;
use tokio::sync::watch;

use super::answer::answer_text;
use super::request::{InPaths, Sizes, api_message, system_text, with_system_prompt};
use crate::App;
use crate::store::Message;

/// Asks for a conversation's title, after its first reply.
const TITLE: &str = "Write a title for this conversation: two to six words, in its language. \
    Reply with the title alone, without quotes or a full stop.";

/// A conversation to name, and what it is named from.
pub(super) struct Naming<'a> {
    pub(super) conversation: &'a str,
    /// its title when the question was sent: a name the user gives meanwhile stays
    pub(super) given: &'a str,
    pub(super) model: &'a str,
    pub(super) question: &'a Message,
    pub(super) reply: &'a Message,
}

/// Has the model name a conversation from its first exchange, unless it has been renamed or has
/// more than that exchange. The request begins as the turn's did, so the runner's cache of that
/// prompt spares reading it again. Pictures stay out. Answers the title given.
pub(super) async fn name_conversation(
    app: &Arc<App>,
    stop: &mut watch::Receiver<bool>,
    naming: Naming<'_>,
) -> Option<String> {
    let Naming {
        conversation,
        given,
        model,
        question,
        reply,
    } = naming;
    let id = conversation.to_owned();
    let (count, prompt, named) = app
        .store
        .run(move |store| {
            let (entry, _) = store.conversation(&id)?;
            let prompt = match entry.prompt_id {
                Some(prompt) => store.prompts()?.into_iter().find(|p| p.id == prompt),
                None => None,
            };
            let named = entry.title;
            Ok::<_, crate::store::Error>((store.message_count(&id)?, prompt.map(|p| p.text), named))
        })
        .await
        .ok()?;
    if count != 2 || named != given {
        return None;
    }
    let messages = vec![
        api_message(question, false, &InPaths::new(), &Sizes::new(), false),
        api_message(reply, false, &InPaths::new(), &Sizes::new(), false),
        json!({"role": "user", "content": TITLE}),
    ];
    let system = system_text(
        &prompt.unwrap_or_default(),
        std::slice::from_ref(question),
        0,
    );
    let body = json!({
        "model": model,
        "messages": with_system_prompt(messages, &system),
        "temperature": 0.3,
        // the least the model reasons: off, or its lowest level when it can't stop
        "reasoning": "none",
        "stream": true,
        "max_completion_tokens": 24,
    });
    let text = answer_text(app, &body, true, None, stop).await.ok()?;
    let title = clean_title(&text);
    if title.is_empty() {
        return None;
    }
    let (id, given, named) = (conversation.to_owned(), given.to_owned(), title.clone());
    let renamed = app
        .store
        .run(move |store| store.rename_unless_renamed(&id, &given, &named))
        .await;
    renamed.ok().filter(|&renamed| renamed).map(|_| title)
}

/// A title as a model may write it, made plain: its first line, without a "Title:" label,
/// Markdown, quotes or a full stop, and not too long.
pub fn clean_title(text: &str) -> String {
    let mut line = text.trim().split('\n').next().unwrap_or("");
    if line
        .get(..5)
        .is_some_and(|head| head.eq_ignore_ascii_case("title"))
    {
        let rest = line[5..].trim_start();
        if let Some(rest) = rest.strip_prefix(':') {
            line = rest.trim_start();
        }
    }
    let plain: String = line.chars().filter(|c| !"*_#`".contains(*c)).collect();
    let quotes = |c: char| "\"'“”‘’«»".contains(c);
    let title = plain
        .trim()
        .trim_matches(quotes)
        .trim_end_matches(['.', '。'])
        .trim();
    let units: Vec<u16> = title.encode_utf16().collect();
    if units.len() > 60 {
        String::from_utf16_lossy(&units[..57]).trim_end().to_owned() + "…"
    } else {
        title.to_owned()
    }
}

#[cfg(test)]
mod tests {
    use super::clean_title;

    #[test]
    fn a_title_is_made_plain_as_the_page_made_it() {
        assert_eq!(
            clean_title("Title: **Garden plans.**\nmore"),
            "Garden plans"
        );
        assert_eq!(clean_title("  \"Fågelsång i maj。\" "), "Fågelsång i maj");
        assert_eq!(clean_title("«Ideas»"), "Ideas");
        assert_eq!(clean_title("titles of books"), "titles of books");
        let long = clean_title(&"word ".repeat(20));
        // 57 characters, then the ellipsis
        assert_eq!(long.encode_utf16().count(), 58);
        assert!(long.ends_with('…'));
    }
}
