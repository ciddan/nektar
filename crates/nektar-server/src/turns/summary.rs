//! Summaries of a conversation's older messages, which make room in the context: before a
//! reply when it is too full, on "Summarize now", and for a fork.

use std::sync::Arc;

use serde_json::{Value, json};

use super::again::{self, Tries};
use super::answer::{Stop, Stopped, answer_text};
use super::context::{guess_messages, guess_tokens};
use super::memories::Remembered;
use super::request::{
    InPaths, Sizes, api_messages, field_text, sent_again, sent_from, system_text,
    with_system_prompt,
};
use super::{End, Phase, Turn, TurnEvent};
use crate::App;
use crate::num::count;
use crate::store::{Message, Role};

/// A context size to plan a summary with, when the model's isn't known.
const SOME_CONTEXT: u64 = 8192;

const SUMMARIZE: &str = "Summarize the conversation so far, so that it can go on without it. \
    Keep what matters for going on: what the user wants and asked for, what was decided, and the \
    facts, names, numbers, code, commands and file names involved, and what is still open. Write \
    it as short notes in the conversation's language, with no introduction or comment.";
/// Added when the conversation was summarized before.
const SUMMARIZE_AGAIN: &str = " Include what the earlier summary says that still matters.";

/// What a summary is written with.
pub struct Summarize {
    /// the conversation's system prompt
    pub prompt: String,
    /// the memories the conversation is given
    pub memories: Remembered,
    pub model: String,
    /// the model's context, in tokens, where known
    pub size: Option<u64>,
    /// the model reads pictures
    pub pictures: bool,
    /// Settings' Auto-compaction is on
    pub auto: bool,
}

impl Summarize {
    /// What the system message begins with whatever was said: the prompt and the memories.
    pub(super) fn system(&self) -> String {
        format!("{}{}", self.prompt, self.memories.text)
    }
}

/// "Summarize now", or a summary for a fork: the messages of `branch` before `cut` summarized,
/// and with `keep` the summary kept on the message at `cut`.
pub async fn summary_turn(
    app: Arc<App>,
    turn: Arc<Turn>,
    conversation: String,
    mut branch: Vec<Message>,
    cut: usize,
    keep: bool,
    summarize: Summarize,
) {
    let mut stop = turn.stopping();
    let size = summarize.size.unwrap_or(SOME_CONTEXT);
    match write_summary(&app, &turn, &mut stop, &branch, cut, &summarize, size).await {
        Ok(summary) => {
            if keep {
                keep_summary(&app, &turn, &conversation, &mut branch[cut], &summary).await;
            }
            turn.finish(End::summary(&summary));
        }
        Err(Stopped::ByUser | Stopped::ToSteer) => turn.finish(End::stopped()),
        Err(Stopped::Failed(why) | Stopped::Unavailable { why, .. }) => {
            turn.finish(End::failed(&why));
        }
    }
}

/// Has the model summarize the messages of `branch` before `cut`, with the summary already made
/// of those before them. The request begins as the conversation's last one did, so the runner's
/// cache of that prompt spares reading it again.
pub(super) async fn write_summary(
    app: &Arc<App>,
    turn: &Turn,
    stop: &mut Stop,
    branch: &[Message],
    cut: usize,
    summarize: &Summarize,
    size: u64,
) -> Result<String, Stopped> {
    let span = tracing::info_span!("summarize", nektar.messages = cut);
    let summary = summarized(app, turn, stop, branch, cut, summarize, size);
    tracing::Instrument::instrument(summary, span).await
}

async fn summarized(
    app: &Arc<App>,
    turn: &Turn,
    stop: &mut Stop,
    branch: &[Message],
    cut: usize,
    summarize: &Summarize,
    size: u64,
) -> Result<String, Stopped> {
    let from = sent_from(&branch[..cut]);
    let system = system_text(&summarize.prompt, &summarize.memories.text, branch, from);
    let longest = (size as f64 / 10.0).round().min(2000.0);
    // what doesn't fit in the context is left out, oldest first, so the rest can still be read
    let room = size as f64 * 0.9 - longest - guess_tokens(&format!("{system}{SUMMARIZE}")) as f64;
    let mut older: Vec<Message> = branch[from..cut]
        .iter()
        .filter(|m| sent_again(m))
        .cloned()
        .collect();
    // a summary is of what was said and done, not of what the model thought on the way
    for m in &mut older {
        m.body.remove("reasoning");
    }
    let mut start = 0;
    while older.len() - start > 1
        && guess_messages(&older[start..], summarize.pictures) as f64 > room
    {
        start += 1;
        while older.get(start).is_some_and(|m| m.role == Role::Assistant) {
            start += 1;
        }
    }
    let again = if field_text(&branch[from], "summary").is_empty() {
        ""
    } else {
        SUMMARIZE_AGAIN
    };
    let mut messages = api_messages(
        &older[start..],
        0,
        summarize.pictures,
        &InPaths::new(),
        &Sizes::new(),
    );
    messages.push(json!({"role": "user", "content": format!("{SUMMARIZE}{again}")}));
    let body = json!({
        "model": summarize.model,
        "messages": with_system_prompt(messages, &system),
        "temperature": 0.2,
        // the least the model reasons: off, or its lowest level when it can't stop
        "reasoning": "none",
        "stream": true,
        "max_completion_tokens": count(longest),
    });
    written(app, turn, stop, &body).await
}

/// What the model writes to `body`, to go on from in place of what it stands for: a summary, or a
/// note of its work (progress.rs). Asked again when the call fails for now.
pub(super) async fn written(
    app: &Arc<App>,
    turn: &Turn,
    stop: &mut Stop,
    body: &Value,
) -> Result<String, Stopped> {
    turn.phase(Phase::Summarizing);
    let phases = Some((turn, Phase::Summarizing));
    let mut tries = Tries::default();
    let text = loop {
        match answer_text(app, body, false, phases, stop).await {
            Ok(text) => break text,
            Err(failed) => {
                let wait = tries.next(failed, &app.config.retry_waits)?;
                again::wait(turn, wait, stop).await?;
                turn.phase(Phase::Summarizing);
            }
        }
    };
    let text = text.trim();
    if text.is_empty() {
        return Err(Stopped::Failed("the model wrote nothing".into()));
    }
    Ok(text.to_owned())
}

/// Keeps a summary on its message, saved, and tells the pages following.
pub(super) async fn keep_summary(
    app: &Arc<App>,
    turn: &Turn,
    conversation: &str,
    message: &mut Message,
    summary: &str,
) {
    message.body.insert("summary".into(), json!(summary));
    let (conversation, id, text) = (
        conversation.to_owned(),
        message.id.clone(),
        summary.to_owned(),
    );
    let saved = app
        .store
        .run(move |store| store.save_summary(&conversation, &id, &text))
        .await;
    if let Err(error) = saved {
        tracing::warn!("saving a summary: {error}");
    }
    turn.emit(TurnEvent::Summary {
        message: &message.id,
        summary,
    });
}
