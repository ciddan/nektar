//! The Models section's routes, for the page only:
//!
//! - `GET /flm/models[?refresh=1]`: the catalog, with what is installed, loaded and downloading
//! - `POST /flm/pull {"model"}`: starts a download; `GET /flm/pull?id=` follows it as a stream
//!   of snapshots, `GET /flm/pull` answers the last one; `DELETE /flm/pull?id=` stops it
//! - `GET /flm/remove?model=`: what removing a model takes; `POST /flm/remove {"model",
//!   "affected_models", "loaded"}` removes it

use std::collections::{HashMap, HashSet};
use std::convert::Infallible;
use std::net::SocketAddr;
use std::sync::Arc;
use std::time::Duration;

use axum::body::{Body, Bytes};
use axum::extract::{ConnectInfo, State};
use axum::http::{HeaderMap, HeaderValue, Method, StatusCode, Uri, header};
use axum::response::{IntoResponse, Response};
use serde_json::{Map, Value, json};
use tokio::sync::watch;

use crate::App;
use crate::guards::{has_page_header, is_from_page, not_from_page, session_auth};
use crate::json::reply;
use crate::pulls::{ModelError, is_active_snapshot, store_error};
use crate::removal::FlmStatus;

/// The largest request body these routes read.
const MAX_PAYLOAD: usize = 4096;
/// How often a quiet download stream sends something, so it isn't taken for dead.
const KEEPALIVE: Duration = Duration::from_secs(10);

type Caller = ConnectInfo<SocketAddr>;

fn query(uri: &Uri) -> HashMap<String, String> {
    uri.query()
        .map(|q| {
            url::form_urlencoded::parse(q.as_bytes())
                .into_owned()
                .collect()
        })
        .unwrap_or_default()
}

/// A change from the page: its own header, with a JSON body.
fn is_page_change(headers: &HeaderMap) -> bool {
    let json = headers
        .get(header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .is_some_and(|v| v.starts_with("application/json"));
    has_page_header(headers) && json
}

/// The request's JSON object, which must name a model.
fn model_payload(body: &[u8]) -> Result<(String, Map<String, Value>), ModelError> {
    let refused = || {
        ModelError::new(
            StatusCode::BAD_REQUEST,
            "Expected a JSON body with a model tag.",
        )
    };
    if body.is_empty() || body.len() > MAX_PAYLOAD {
        return Err(refused());
    }
    let Ok(Value::Object(body)) = serde_json::from_slice(body) else {
        return Err(refused());
    };
    match body.get("model").and_then(Value::as_str) {
        Some(model) if !model.is_empty() => Ok((model.to_owned(), body)),
        _ => Err(refused()),
    }
}

/// `GET /flm/models`.
pub async fn library(
    State(app): State<Arc<App>>,
    ConnectInfo(peer): Caller,
    uri: Uri,
    headers: HeaderMap,
) -> Response {
    if !is_from_page(&app, &headers, peer) {
        return not_from_page();
    }
    if query(&uri).get("refresh").is_some_and(|r| r == "1") {
        app.library.invalidate().await;
    }
    let auth = session_auth(&app, &headers, peer);
    let loaded = loaded_models(&app, auth).await;
    let mut listing = app.library.listing(loaded.as_ref(), &app.catalog).await;
    listing["pull"] = app.pulls.snapshot();
    listing["pull_error"] = json!(store_error(&app));
    reply(StatusCode::OK, listing)
}

/// `/flm/pull`.
pub async fn pull(
    State(app): State<Arc<App>>,
    ConnectInfo(peer): Caller,
    method: Method,
    uri: Uri,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    let allowed = match method {
        Method::POST => is_page_change(&headers),
        Method::DELETE => has_page_header(&headers),
        _ => true,
    };
    if !is_from_page(&app, &headers, peer) || !allowed {
        return not_from_page();
    }
    let id = query(&uri).remove("id").unwrap_or_default();
    let result = match method {
        Method::POST => match model_payload(&body) {
            Ok((model, _)) => app.pulls.start(&app, &model).await,
            Err(error) => Err(error),
        },
        Method::DELETE => app.pulls.stop(&id),
        _ if id.is_empty() => return reply(StatusCode::OK, app.pulls.snapshot()),
        _ => match app.pulls.subscribe(&id) {
            Ok(snapshots) => return follow(snapshots),
            Err(error) => Err(error),
        },
    };
    match result {
        Ok(snapshot) => reply(StatusCode::ACCEPTED, snapshot),
        Err(error) => error.into_response(),
    }
}

/// A download's snapshots as server-sent events, until it ends.
fn follow(snapshots: watch::Receiver<Value>) -> Response {
    let stream = futures_util::stream::unfold(Some((snapshots, Value::Null)), |state| async move {
        let (mut snapshots, last) = state?;
        loop {
            let current = snapshots.borrow_and_update().clone();
            if current != last && !current.is_null() {
                let event = Bytes::from(format!("data: {current}\n\n"));
                let next = is_active_snapshot(&current).then_some((snapshots, current));
                return Some((Ok::<_, Infallible>(event), next));
            }
            match tokio::time::timeout(KEEPALIVE, snapshots.changed()).await {
                Ok(Ok(())) => {}
                Err(_) => {
                    let keepalive = Bytes::from_static(b": keepalive\n\n");
                    return Some((Ok(keepalive), Some((snapshots, last))));
                }
                // The download is gone, its last snapshot sent.
                Ok(Err(_)) => return None,
            }
        }
    });
    let mut response = Response::new(Body::from_stream(stream));
    let headers = response.headers_mut();
    headers.insert(
        header::CONTENT_TYPE,
        HeaderValue::from_static("text/event-stream"),
    );
    headers.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    response
}

/// `/flm/remove`.
pub async fn remove(
    State(app): State<Arc<App>>,
    ConnectInfo(peer): Caller,
    method: Method,
    uri: Uri,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    let post = method == Method::POST;
    if !is_from_page(&app, &headers, peer) || (post && !is_page_change(&headers)) {
        return not_from_page();
    }
    let auth = session_auth(&app, &headers, peer);
    let result = if post {
        remove_model(&app, &body, auth).await
    } else {
        let tag = query(&uri).remove("model").unwrap_or_default();
        app.removal
            .preview(&app, &tag, async || loaded_models(&app, auth).await)
            .await
    };
    match result {
        Ok(answer) => reply(StatusCode::OK, answer),
        Err(error) => error.into_response(),
    }
}

async fn remove_model(app: &App, body: &[u8], auth: Option<String>) -> Result<Value, ModelError> {
    let (model, body) = model_payload(body)?;
    let confirmed = match body.get("affected_models") {
        None => Some(HashSet::new()),
        Some(Value::Array(tags)) => tags.iter().map(|t| t.as_str().map(str::to_owned)).collect(),
        Some(_) => None,
    };
    let Some(confirmed) = confirmed else {
        return Err(ModelError::new(
            StatusCode::BAD_REQUEST,
            "Expected a list of confirmed affected models.",
        ));
    };
    let confirmed_loaded = body.get("loaded") == Some(&Value::Bool(true));
    let affected = app
        .removal
        .remove(app, &model, &confirmed, confirmed_loaded, async || {
            flm_status(app, auth).await
        })
        .await?;
    Ok(json!({"model": model, "affected": affected}))
}

/// The models FLM has loaded, or None when it doesn't say.
pub async fn loaded_models(app: &App, auth: Option<String>) -> Option<HashSet<String>> {
    let (status, data) = app
        .upstream
        .get_json("/api/ps", Duration::from_secs(2), auth)
        .await
        .ok()?;
    if status != StatusCode::OK {
        return None;
    }
    let rows = data["models"].as_array()?;
    let loaded = rows
        .iter()
        .filter_map(|row| {
            [&row["model"], &row["name"]]
                .into_iter()
                .find(|tag| crate::json::is_truthy(tag))
                .and_then(Value::as_str)
                .map(str::to_owned)
        })
        .collect();
    Some(loaded)
}

/// What FLM has loaded, and whether it is answering anything (the page's requests, or another
/// program's).
async fn flm_status(app: &App, auth: Option<String>) -> FlmStatus {
    let loaded = loaded_models(app, auth.clone()).await;
    let active = match app
        .upstream
        .get_json("/api/npu/status", Duration::from_secs(2), auth)
        .await
    {
        Ok((StatusCode::OK, data)) => data["active_requests"].as_u64().is_some_and(|n| n > 0),
        _ => false,
    };
    FlmStatus { loaded, active }
}
