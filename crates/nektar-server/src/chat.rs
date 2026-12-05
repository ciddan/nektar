//! `/v1/chat/completions`: the page's request in FLM's names, FLM's reply streamed back piece by
//! piece, and the turn recorded for `/profile` from the usage FLM ends it with.
//!
//! Stopping a reply needs nothing special: when the page goes away, the server drops the reply
//! it was sending, which drops FLM's reply, which closes FLM's connection, and FLM stops.

use std::io;
use std::net::SocketAddr;
use std::sync::Arc;
use std::time::Instant;

use axum::body::{Body, to_bytes};
use axum::extract::{ConnectInfo, Request, State};
use axum::http::{Method, StatusCode};
use axum::response::Response;
use bytes::Bytes;
use futures_util::{Stream, StreamExt};
use serde_json::Value;

use crate::flm::{Outcome, UsageSniffer, translate};
use crate::guards::session_auth;
use crate::removal::Admission;
use crate::upstream::relay;
use crate::{App, json};

/// A chat request with pictures and documents in it.
const MAX_CHAT_BODY: usize = 64 << 20;

pub async fn chat(
    State(app): State<Arc<App>>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    request: Request,
) -> Response {
    let (parts, body) = request.into_parts();
    let Ok(raw) = to_bytes(body, MAX_CHAT_BODY).await else {
        return json::error(StatusCode::PAYLOAD_TOO_LARGE, "request too large");
    };
    let raw = if raw.is_empty() {
        Bytes::from_static(b"{}")
    } else {
        raw
    };
    let Ok(Value::Object(request)) = serde_json::from_slice(&raw) else {
        return json::error(StatusCode::BAD_REQUEST, "the body is not a JSON object");
    };
    let request = translate(request);
    let model = request.get("model").cloned().unwrap_or(Value::Null);
    let admission = match app.removal.admit(model.as_str()) {
        Ok(admission) => admission,
        Err(refusal) => return refusal,
    };
    let body = Bytes::from(serde_json::to_vec(&request).expect("a JSON object serializes"));

    let auth = session_auth(&app, &parts.headers, peer);
    let path = parts
        .uri
        .path_and_query()
        .map_or("/v1/chat/completions", |p| p.as_str());
    let turn = Turn::begin(app.clone(), model, admission);
    match app
        .upstream
        .send(Method::POST, path, &parts.headers, body, auth)
        .await
    {
        Ok(reply) => {
            let status = reply.status();
            let headers = reply.headers().clone();
            let stream = record_turn(reply.bytes_stream(), turn, status == StatusCode::OK);
            relay(status, &headers, Body::from_stream(stream))
        }
        Err(error) => {
            turn.end(Outcome::Failed);
            app.upstream.unreachable(error)
        }
    }
}

/// One chat request in flight. Dropped before it ends, it ends as cancelled: the page went away.
struct Turn {
    app: Arc<App>,
    /// held while the reply is in flight, so a removal can't take its model away
    _admission: Admission,
    model: Value,
    started: Instant,
    usage: UsageSniffer,
    ended: bool,
}

impl Turn {
    fn begin(app: Arc<App>, model: Value, admission: Admission) -> Self {
        app.activity.begin(model.as_str());
        Self {
            app,
            _admission: admission,
            model,
            started: Instant::now(),
            usage: UsageSniffer::default(),
            ended: false,
        }
    }

    fn end(mut self, outcome: Outcome) {
        self.record(outcome);
    }

    fn record(&mut self, outcome: Outcome) {
        if std::mem::replace(&mut self.ended, true) {
            return;
        }
        let usage = self.usage.finish();
        let wall_s = self.started.elapsed().as_secs_f64();
        self.app
            .activity
            .end(outcome, usage.as_ref(), wall_s, &self.model);
    }
}

impl Drop for Turn {
    fn drop(&mut self) {
        self.record(Outcome::Cancelled);
    }
}

/// FLM's reply, passed on piece by piece and read for usage on the way. `completed`: FLM
/// answered 200, so the turn completes when its reply ends.
fn record_turn(
    reply: impl Stream<Item = reqwest::Result<Bytes>> + Send + 'static,
    turn: Turn,
    completed: bool,
) -> impl Stream<Item = io::Result<Bytes>> + Send + 'static {
    let reply = Box::pin(reply);
    futures_util::stream::unfold(Some((reply, turn)), move |state| async move {
        let (mut reply, mut turn) = state?;
        match reply.next().await {
            Some(Ok(piece)) => {
                turn.usage.feed(&piece);
                Some((Ok(piece), Some((reply, turn))))
            }
            Some(Err(error)) => {
                turn.end(Outcome::Failed);
                Some((Err(io::Error::other(error)), None))
            }
            None => {
                turn.end(if completed {
                    Outcome::Completed
                } else {
                    Outcome::Failed
                });
                None
            }
        }
    })
}
