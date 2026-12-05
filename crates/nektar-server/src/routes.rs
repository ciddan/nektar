//! The routes nektar answers itself, and the ones it passes on to FLM.

use std::collections::HashSet;
use std::net::SocketAddr;
use std::sync::Arc;
use std::time::Duration;

use axum::Router;
use axum::body::{Body, to_bytes};
use axum::extract::{ConnectInfo, DefaultBodyLimit, Request, State};
use axum::http::{HeaderMap, Method, StatusCode, Uri};
use axum::middleware;
use axum::response::{IntoResponse, Response};
use axum::routing::{any, get, post};
use serde_json::json;

use crate::chat::chat;
use crate::flm::{context_tokens, filter_models};
use crate::guards::{check_api_caller, session_auth};
use crate::json::{self, reply};
use crate::upstream::relay;
use crate::{App, page, system};

/// The largest request passed on to FLM.
const MAX_BODY: usize = 64 << 20;

pub fn router(app: Arc<App>) -> Router {
    Router::new()
        .route("/v1/chat/completions", post(chat).fallback(proxy))
        .route("/v1/models", get(models).fallback(proxy))
        .route("/v1/{*rest}", any(proxy))
        .route("/api/ps", get(proxy)) // the model FLM has loaded
        .route("/health", get(health))
        .route("/profile", get(profile))
        .fallback(static_page)
        .layer(middleware::from_fn(check_api_caller))
        // Each route sets its own limit.
        .layer(DefaultBodyLimit::disable())
        .with_state(app)
}

type Caller = ConnectInfo<SocketAddr>;

/// Passes the request to FLM as it is, and its reply back.
async fn proxy(
    State(app): State<Arc<App>>,
    ConnectInfo(peer): Caller,
    request: Request,
) -> Response {
    let (parts, body) = request.into_parts();
    let Ok(body) = to_bytes(body, MAX_BODY).await else {
        return json::error(StatusCode::PAYLOAD_TOO_LARGE, "request too large");
    };
    let auth = session_auth(&app, &parts.headers, peer);
    let path = parts.uri.path_and_query().map_or("/", |p| p.as_str());
    match app
        .upstream
        .send(parts.method, path, &parts.headers, body, auth)
        .await
    {
        Ok(reply) => {
            let status = reply.status();
            let headers = reply.headers().clone();
            relay(status, &headers, Body::from_stream(reply.bytes_stream()))
        }
        Err(error) => app.upstream.unreachable(error),
    }
}

/// `/v1/models`: FLM's list, only the installed models (unless `--all-models`).
async fn models(
    State(app): State<Arc<App>>,
    ConnectInfo(peer): Caller,
    headers: HeaderMap,
) -> Response {
    let auth = session_auth(&app, &headers, peer);
    let (status, data) = match app
        .upstream
        .get_json("/v1/models", Duration::from_secs(30), auth)
        .await
    {
        Ok(answer) => answer,
        Err(error) => return app.upstream.unreachable(error),
    };
    if status != StatusCode::OK {
        return reply(status, data);
    }
    // The `flm` command here can only speak for an FLM on this machine.
    let all_models = app.config.all_models;
    let ready = if !all_models && app.upstream.is_loopback() {
        app.library.ready_models().await
    } else {
        None
    };
    // TODO: leave out the models being downloaded, once the Models section's downloads are here.
    let downloading = HashSet::new();
    reply(
        StatusCode::OK,
        filter_models(data, ready.as_ref(), &downloading, all_models, &app.catalog),
    )
}

/// `/health`: FLM has none. Answered here once FLM answers `/v1/version`.
async fn health(
    State(app): State<Arc<App>>,
    ConnectInfo(peer): Caller,
    headers: HeaderMap,
) -> Response {
    let auth = session_auth(&app, &headers, peer);
    match app
        .upstream
        .get_json("/v1/version", Duration::from_secs(5), auth)
        .await
    {
        Ok((status, _)) if status.is_server_error() => {
            return app.upstream.unreachable(format!("HTTP {status}"));
        }
        Ok(_) => {}
        Err(error) => return app.upstream.unreachable(error),
    }

    let model = app.activity.model();
    let context = context_tokens(app.config.ctx, model.as_deref(), &app.catalog.entries());
    let mut health = json!({
        "status": "ok", "arch": "FastFlowLM", "model": model, "context_tokens": context,
        "kv_slots": 1, "context_compaction": false, "scheduler": app.activity.scheduler(),
    });
    if let Some((total_gb, available_gb)) = system::meminfo() {
        let (rss_gb, cpu) = app.flm_usage.sample();
        let cores = std::thread::available_parallelism().map_or(1, |n| n.get());
        health["system"] = json!({
            "ram_total_gb": total_gb, "ram_avail_gb": available_gb, "engine_rss_gb": rss_gb, "cores": cores,
        });
        if let Some(cpu) = cpu {
            health["system"]["engine_cpu_pct"] = json!(cpu);
        }
    }
    reply(StatusCode::OK, health)
}

/// `/profile`: the finished turns, with FLM's timings.
async fn profile(State(app): State<Arc<App>>) -> Response {
    reply(StatusCode::OK, json!({"turns": app.activity.turns()}))
}

/// Anything else: a file of the page.
async fn static_page(
    State(app): State<Arc<App>>,
    ConnectInfo(peer): Caller,
    method: Method,
    uri: Uri,
    headers: HeaderMap,
) -> Response {
    if method != Method::GET {
        return StatusCode::METHOD_NOT_ALLOWED.into_response();
    }
    page::serve(&app, uri.path(), &headers, peer).await
}
