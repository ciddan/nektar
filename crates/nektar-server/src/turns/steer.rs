//! Steering: what the user writes while a reply is written, taken up by its turn between its tool
//! calls, with all the turn has done still in its request.
//!
//! Before each tool call the turn looks for a message that steers it ([`waits`]). When one
//! waits, the round's other calls are answered with [`NOT_RUN`], and the round ends. Then the
//! reply is split there ([`steer`]): the reply so far ends as `steered`, the messages follow it,
//! and a new reply follows them, which the turn goes on writing. Saved, they are messages like
//! any others; the request goes on as it was, with the messages after the round's results.
//!
//! A reply that calls no more tools isn't steered: the message is sent once it ends (queue.rs).

use std::sync::Arc;

use serde_json::{Value, json};
use tracing_opentelemetry::OpenTelemetrySpanExt;

use super::reply::Reply;
use super::request::{api_messages, parts as content_parts};
use super::run::{Request, Room, Written, picture_sizes, push_message, tell_settled};
use super::{TurnEvent, empty_reply, originals_in, queue};
use crate::App;
use crate::store::{Message, Steered, Steering};
use crate::telemetry::queued;

/// The result of a tool call left out as the user wrote something first.
pub(super) const NOT_RUN: &str = "Not run: the user sent a message first. Call it again if it is \
                                  still needed.";

/// Before the user's words, in a message that begins with the pictures the round made: that one
/// says it is from Nektar.
const FROM_THE_USER: &str = "The rest of this message is from the user, who wrote it while you \
                             worked:";

/// What the turn is written with, that a message taken up in it must share.
pub(super) struct SteeredWith {
    pub(super) model: String,
    pub(super) web: bool,
}

impl SteeredWith {
    fn of(&self, reply: &Reply) -> Steering {
        Steering {
            conversation: reply.conversation.clone(),
            reply: reply.message.id.clone(),
            model: self.model.clone(),
            web: self.web,
        }
    }
}

/// How often a turn was steered, and the tool calls left out for it, for telemetry.
#[derive(Default)]
pub(super) struct Steers {
    pub(super) taken: usize,
    pub(super) skipped: usize,
}

impl Steers {
    /// Tells the turn's span, the current one.
    pub(super) fn record(&self) {
        if self.taken + self.skipped > 0 {
            let span = tracing::Span::current();
            span.record("nektar.steers", self.taken);
            span.record("nektar.skipped", self.skipped);
        }
    }
}

/// Whether a message waits that the turn writing `reply` can take up now.
pub(super) async fn waits(app: &Arc<App>, reply: &Reply, with: &SteeredWith) -> bool {
    let turn = with.of(reply);
    match app.store.run(move |store| store.steer_waits(&turn)).await {
        Ok(waits) => waits,
        Err(error) => {
            tracing::warn!("looking for a message that steers the reply: {error}");
            false
        }
    }
}

/// Takes up the messages that steer `reply`, if any wait: the reply is saved as ended, and
/// `reply` is the one that goes on after them, its stats begun again. Answers whether any were
/// taken; when they couldn't be, the reply goes on, and they wait for its end.
pub(super) async fn steer(
    app: &Arc<App>,
    request: &mut Request,
    reply: &mut Reply,
    room: &mut Room<'_>,
    written: &mut Written,
    with: &SteeredWith,
) -> bool {
    let turn = with.of(reply);
    let mut ended = reply.message.clone();
    ended.body.insert("finish".into(), json!("steered"));
    ended
        .body
        .insert("stats".into(), written.stats(request.from));
    // the steps shown as the reply goes on, as at its start; and the sources, which the model
    // cites by the numbers it was given
    let kept: Vec<(&str, Value)> = [
        ended.body.get("steps").map(|_| ("steps", json!([]))),
        ended
            .body
            .get("sources")
            .map(|sources| ("sources", sources.clone())),
    ]
    .into_iter()
    .flatten()
    .collect();
    app.jobs.merge_into(&mut ended);
    let (jobs, id) = (app.clone(), crate::random_hex(32));
    let taken = {
        let ended = ended.clone();
        app.store
            .run(move |store| {
                let answer = |question: &Message| {
                    let mut answer = empty_reply(id, &question.id, question.created + 1);
                    for (field, value) in kept {
                        answer.body.insert(field.into(), value);
                    }
                    answer
                };
                let merge = |ended: &mut Message| jobs.jobs.merge_into(ended);
                let taken = store.steer_reply(&turn, &ended, merge, answer)?;
                Ok(taken.map(|taken| {
                    let attached = originals_in(store, &taken.messages);
                    (taken, attached)
                }))
            })
            .await
    };
    let (Steered { messages, answer }, attached) = match taken {
        Ok(Some(taken)) => taken,
        Ok(None) => return false,
        Err(error) => {
            tracing::warn!("steering the reply: {error}");
            return false;
        }
    };
    for message in &messages {
        if let Some(link) = queued::take(&message.id) {
            tracing::Span::current().add_link(link);
        }
    }
    request.tools.steered(&ended, &messages, attached);
    let said = said(app, request, &ended, &messages).await;
    add_to_request(request, room, said);

    reply.turn.goes_on_in(&answer.id);
    reply.turn.emit(TurnEvent::Steer {
        ended: &ended,
        messages: &messages,
        reply: &answer,
    });
    reply.goes_on_as(answer, i64::try_from(messages.len()).unwrap_or(0));
    *written = Written::starting_now();
    queue::count_queued(app).await;
    true
}

/// What the user wrote, as one message of the request's: chat templates expect the roles to
/// take turns.
async fn said(
    app: &Arc<App>,
    request: &Request,
    ended: &Message,
    messages: &[Message],
) -> Option<Value> {
    // with the reply so far, whose proposals the user may have settled meanwhile
    let mut told: Vec<Message> = std::iter::once(ended).chain(messages).cloned().collect();
    tell_settled(app, &mut told).await;
    let sizes = picture_sizes(app, messages).await;
    let in_paths = request.tools.in_paths();
    api_messages(&told[1..], 0, request.pictures, &in_paths, &sizes).pop()
}

/// Adds what the user wrote to the request: after the round's results, or in the message that
/// shows the model the round's pictures, when there is one.
fn add_to_request(request: &mut Request, room: &mut Room<'_>, said: Option<Value>) {
    let Some(said) = said else {
        return;
    };
    let last = request.body["messages"]
        .as_array_mut()
        .and_then(|messages| Some((messages.len() - 1, messages.last_mut()?)))
        .filter(|(_, last)| last["role"] == "user");
    match last {
        Some((at, shown)) => {
            let mut parts = content_parts(&shown["content"]);
            room.rounds.said_after(at - request.start, parts.len());
            parts.push(json!({"type": "text", "text": FROM_THE_USER}));
            parts.extend(content_parts(&said["content"]));
            shown["content"] = json!(parts);
        }
        None => {
            push_message(&mut request.body, said);
        }
    }
}
