//! Messages written while Nektar answers, sent one at a time as the runner is free: each waits
//! in its branch's queue in the store (store/queue.rs), and the server sends the next when a
//! turn ends (`watch_turn`), as it posts a picture's note, whether or not a page is open.
//!
//! - `POST /queue` queues a message, `{conversation, message}`: the conversation as the page has
//!   it (saved first if it is new), and the message with `after`, what it follows, and the
//!   settings it is written with; an edit names in `edits` the question it is a new version of.
//!   Sent at once when nothing runs.
//! - `GET /queue?conversation=`: a conversation's queued messages, every branch's.
//! - `DELETE /queue/{id}` takes one out, and answers it.
//! - `POST /queue/{id}/steer`, `{steer}`: whether it steers the reply being written, taken up
//!   between its tool calls, or waits for it to end. `POST /queue` takes `steer` in the message.
//! - `POST /queue/{id}/send` sends one now, ahead of every other, held or not. When it follows the
//!   reply being written, and its turn can take it up, the turn leaves what it is doing and does
//!   (steer.rs). Otherwise that reply is stopped, and its queue held, and this one goes next.
//! - `POST /queue/resume` and `POST /queue/clear`, `{conversation, after}`: a held queue goes on,
//!   or is emptied.
//!
//! A reply stopped by the user, or cut short by an error, holds the queue that follows it.
//!
//! A message that steers is taken up by the turn itself (steer.rs), when the reply it follows
//! calls tools; it is sent from here when the reply ended first, or the turn couldn't take it.

use std::sync::Arc;

use axum::Router;
use axum::extract::{Path, Query, Request, State};
use axum::http::StatusCode;
use axum::middleware;
use axum::response::{IntoResponse, Response};
use axum::routing::{delete, get, post};
use serde::Deserialize;
use serde::de::DeserializeOwned;
use serde_json::{Value, json};

use super::finish::Finish;
use super::{
    Chat, Kind, Turn, TurnSettings, empty_reply, reply_setup, run, stored_from, watch_turn,
};
use crate::App;
use crate::json::reply;
use crate::store::{Conversation, Error, Message, Queued};
use crate::store_routes::{check_page, failure, json_body, parse};
use crate::telemetry::{metrics, queued};

pub fn router(app: Arc<App>) -> Router<Arc<App>> {
    Router::new()
        .route("/", get(listed).post(enqueue))
        .route("/{id}", delete(remove))
        .route("/{id}/send", post(send_now))
        .route("/{id}/steer", post(set_steer))
        .route("/resume", post(resume))
        .route("/clear", post(clear))
        .layer(middleware::from_fn_with_state(app, check_page))
}

/// A queued message sent: the turn that writes its reply, and the two as saved.
pub struct Next {
    pub turn: String,
    pub conversation: String,
    pub question: Message,
    pub reply: Message,
}

/// Why a queued message wasn't sent.
#[derive(Debug, PartialEq)]
enum NotSent {
    /// it can't be: its settings, or what it follows, are wrong or gone
    Never(String),
    /// it couldn't be this time: the store failed, as a database that is busy does
    NotNow(String),
}

impl From<Error> for NotSent {
    fn from(error: Error) -> Self {
        let why = error.to_string();
        match error {
            Error::Invalid(_) | Error::Missing(_) => Self::Never(why),
            Error::Conflict(_) | Error::Internal(_) => Self::NotNow(why),
        }
    }
}

/// Sends the next queued message, if the runner is free and one waits. One that can't be sent
/// (its settings or its conversation gone wrong) is dropped, and the next is tried. One the
/// store failed to start is kept, what the user wrote: its queue is held for them to resume,
/// and no other is tried while the store fails.
pub async fn start_next(app: &Arc<App>) -> Option<Next> {
    loop {
        let item = match app.store.run(|store| store.next_queued()).await {
            Ok(Some(item)) => item,
            Ok(None) => return None,
            Err(error) => {
                tracing::warn!("reading the queued messages: {error}");
                return None;
            }
        };
        let reply_id = crate::random_hex(32);
        let Ok(turn) = app.turns.begin(Kind::Send, &item.conversation, &reply_id) else {
            return None;
        };
        let (id, after) = (item.id.clone(), item.after.clone());
        let chat = turn.conversation.clone();
        match send(app, &turn, item).await {
            Ok(next) => return Some(next),
            Err(NotSent::Never(why)) => {
                tracing::warn!("sending a queued message: {why}");
                app.turns.forget(&turn);
                // a message that can't be sent is dropped, but one in a binned chat waits there
                let _ = app
                    .store
                    .run(move |store| {
                        store.not_in_bin(&chat)?;
                        store.remove_queued(&id)
                    })
                    .await;
            }
            Err(NotSent::NotNow(why)) => {
                tracing::warn!("sending a queued message, which is kept: {why}");
                app.turns.forget(&turn);
                let held = app
                    .store
                    .run(move |store| store.hold_queue(&chat, after.as_deref(), true))
                    .await;
                if let Err(error) = held {
                    tracing::warn!("holding a queue: {error}");
                }
                return None;
            }
        }
    }
}

/// Sends queued message `item` as turn `turn`, which has the runner.
async fn send(app: &Arc<App>, turn: &Arc<Turn>, item: Queued) -> Result<Next, NotSent> {
    let settings = item.settings;
    settings.check().map_err(|why| NotSent::Never(why.into()))?;
    let link = queued::take(&item.id);
    let (id, reply_id, skill) = (item.id, turn.reply(), item.skill);
    let stored = app
        .store
        .run(move |store| {
            let started =
                store.start_queued(&id, |q| empty_reply(reply_id, &q.id, q.created + 1))?;
            // the conversation as it is now: a level chosen since the message was queued counts
            let chat = Chat::of(&started.conversation);
            let stored = stored_from(
                store,
                started.branch,
                Some(started.answer.clone()),
                &chat,
                skill,
            )?;
            Ok((
                started.conversation.title,
                stored,
                started.question,
                started.answer,
            ))
        })
        .await;
    let (given, stored, question, answer) = stored?;
    let setup = reply_setup(app, turn, given, stored, answer.clone(), settings).await;
    let work = tokio::spawn(run::run(app.clone(), turn.clone(), setup, Some(link)));
    count_queued(app).await;
    tokio::spawn(watch_turn(app.clone(), turn.clone(), work));
    Ok(Next {
        turn: turn.id.clone(),
        conversation: turn.conversation.clone(),
        question,
        reply: answer,
    })
}

/// Tells telemetry how many messages wait in the queues now.
pub(super) async fn count_queued(app: &Arc<App>) {
    if !crate::telemetry::is_on() {
        return;
    }
    match app.store.run(|store| store.queue_length()).await {
        Ok(length) => metrics::turn_queue(length),
        Err(error) => tracing::warn!("counting the queued messages: {error}"),
    }
}

/// Holds the queue that follows a reply the user stopped, or that ended in an error or early:
/// what was queued after it isn't sent without the user.
pub async fn hold_if_cut_short(app: &Arc<App>, turn: &Turn) {
    if turn.reply().is_empty() || matches!(turn.kind, Kind::Compact | Kind::Summary) {
        return;
    }
    let (conversation, id) = (turn.conversation.clone(), turn.reply());
    let held = app
        .store
        .run(move |store| {
            let (_, messages) = store.conversation(&conversation)?;
            let finish = messages
                .iter()
                .find(|m| m.id == id)
                .and_then(|m| Finish::of(&m.body));
            let cut_short = !matches!(finish, Some(Finish::Stop | Finish::Length));
            if cut_short {
                store.hold_queue(&conversation, Some(&id), true)?;
            }
            Ok(())
        })
        .await;
    if let Err(error) = held {
        tracing::warn!("holding a queue: {error}");
    }
}

/// Sends the next queued message, unless a turn runs or is ending: that one's end does.
fn go_on(app: &Arc<App>) {
    if app.turns.idle() {
        let app = app.clone();
        tokio::spawn(async move { start_next(&app).await });
    }
}

#[derive(Deserialize)]
struct Enqueue {
    conversation: Conversation,
    message: Queued,
}

/// A request's JSON body, read, or the answer that it isn't one.
async fn body<T: DeserializeOwned>(request: Request) -> Result<T, Response> {
    let bytes = json_body(request).await?;
    parse(&bytes).map_err(failure)
}

/// Whether what is wrong with a message to queue, which couldn't be read, is its settings.
fn has_odd_settings(asked: &[u8]) -> bool {
    let asked: Value = serde_json::from_slice(asked).unwrap_or_default();
    let settings = asked["message"].get("settings");
    settings.is_some_and(|settings| TurnSettings::deserialize(settings).is_err())
}

async fn enqueue(State(app): State<Arc<App>>, request: Request) -> Response {
    let bytes = match json_body(request).await {
        Ok(bytes) => bytes,
        Err(response) => return response,
    };
    let Enqueue {
        conversation,
        message,
    } = match parse(&bytes) {
        Ok(asked) => asked,
        Err(_) if has_odd_settings(&bytes) => {
            return reply(
                StatusCode::BAD_REQUEST,
                json!({"error": "Invalid settings."}),
            );
        }
        Err(error) => return failure(error),
    };
    if let Err(why) = message.settings.check() {
        return reply(StatusCode::BAD_REQUEST, json!({"error": why}));
    }
    let saved = app
        .store
        .run(move |store| store.enqueue(&conversation, message))
        .await;
    match saved {
        Ok(saved) => {
            queued::remember(&saved.id);
            count_queued(&app).await;
            go_on(&app);
            reply(StatusCode::OK, json!(saved))
        }
        Err(error) => failure(error),
    }
}

#[derive(Deserialize)]
struct Which {
    conversation: String,
}

async fn listed(State(app): State<Arc<App>>, Query(which): Query<Which>) -> Response {
    match app
        .store
        .run(move |store| store.queued(&which.conversation))
        .await
    {
        Ok(items) => reply(StatusCode::OK, json!(items)),
        Err(error) => failure(error),
    }
}

async fn remove(State(app): State<Arc<App>>, Path(id): Path<String>) -> Response {
    queued::take(&id);
    match app.store.run(move |store| store.remove_queued(&id)).await {
        Ok(item) => {
            count_queued(&app).await;
            reply(StatusCode::OK, json!(item))
        }
        Err(error) => failure(error),
    }
}

#[derive(Deserialize)]
struct Steer {
    steer: bool,
}

async fn set_steer(
    State(app): State<Arc<App>>,
    Path(id): Path<String>,
    request: Request,
) -> Response {
    let Steer { steer } = match body(request).await {
        Ok(asked) => asked,
        Err(response) => return response,
    };
    match app
        .store
        .run(move |store| store.set_steer(&id, steer))
        .await
    {
        Ok(item) => reply(StatusCode::OK, json!(item)),
        Err(error) => failure(error),
    }
}

async fn send_now(State(app): State<Arc<App>>, Path(id): Path<String>) -> Response {
    let turn = app.turns.running();
    // the turn takes nothing up in the meantime, so what is found of it holds until it is told
    let _steering = match &turn {
        Some(turn) => Some(turn.steering.lock().await),
        None => None,
    };
    let steering = turn.as_ref().and_then(|turn| turn.steering_now());
    let sent = app
        .store
        .run(move |store| store.send_queued_now(&id, steering.as_ref()))
        .await;
    let steers = match sent {
        Ok(steers) => steers,
        Err(error) => return failure(error),
    };
    match app.turns.running() {
        Some(running) if steers => running.steer_now(),
        // its end sends this one
        Some(running) => running.stop(),
        // a conversation being named meanwhile gives way
        None => {
            let app = app.clone();
            tokio::spawn(async move { start_next(&app).await });
        }
    }
    StatusCode::NO_CONTENT.into_response()
}

#[derive(Deserialize)]
struct Branch {
    conversation: String,
    /// the message the queue follows; none for a chat's first message
    after: Option<String>,
}

async fn resume(State(app): State<Arc<App>>, request: Request) -> Response {
    let branch: Branch = match body(request).await {
        Ok(branch) => branch,
        Err(response) => return response,
    };
    let Branch {
        conversation,
        after,
    } = branch;
    let resumed = app
        .store
        .run(move |store| store.hold_queue(&conversation, after.as_deref(), false))
        .await;
    match resumed {
        Ok(_) => {
            go_on(&app);
            StatusCode::NO_CONTENT.into_response()
        }
        Err(error) => failure(error),
    }
}

async fn clear(State(app): State<Arc<App>>, request: Request) -> Response {
    let branch: Branch = match body(request).await {
        Ok(branch) => branch,
        Err(response) => return response,
    };
    let Branch {
        conversation,
        after,
    } = branch;
    let cleared = app
        .store
        .run(move |store| store.clear_queue(&conversation, after.as_deref()))
        .await;
    match cleared {
        Ok(_) => {
            count_queued(&app).await;
            StatusCode::NO_CONTENT.into_response()
        }
        Err(error) => failure(error),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_message_is_dropped_only_when_it_can_never_be_sent() {
        // what it follows is gone, or it is asked for wrongly: sending it again changes nothing
        for gone in [Error::Missing("No such"), Error::Invalid("Not so")] {
            assert!(matches!(NotSent::from(gone), NotSent::Never(_)));
        }
        // the database was busy, or the disk failed: what the user wrote is kept
        let busy = Error::from(rusqlite::Error::SqliteFailure(
            rusqlite::ffi::Error::new(rusqlite::ffi::SQLITE_BUSY),
            None,
        ));
        assert!(matches!(NotSent::from(busy), NotSent::NotNow(_)));
        let clash = Error::Conflict("Nektar is answering in this conversation.".to_owned());
        assert_eq!(
            NotSent::from(clash),
            NotSent::NotNow("Nektar is answering in this conversation.".to_owned()),
        );
    }
}
