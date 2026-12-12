//! The routes nektar answers itself, and the ones it passes on to the model runners.

use std::collections::HashMap;
use std::net::SocketAddr;
use std::sync::Arc;
use std::time::Duration;

use axum::Router;
use axum::body::{Body, Bytes, to_bytes};
use axum::extract::{ConnectInfo, DefaultBodyLimit, Request, State};
use axum::http::{HeaderMap, Method, StatusCode, Uri};
use axum::middleware;
use axum::response::{IntoResponse, Response};
use axum::routing::{any, get, post};
use futures_util::StreamExt;
use serde_json::{Value, json};

use crate::chat::chat;
use crate::flm::{context_tokens, filter_models};
use crate::guards::{check_api_caller, is_from_page, is_page_change, not_from_page, session_auth};
use crate::json::{self, reply};
use crate::llama;
use crate::responses::responses;
use crate::runner::{Runner, llama_context, mark_flm};
use crate::serve_settings::ServeSettings;
use crate::store::SearchChoices;
use crate::supervisor::StartError;
use crate::upstream::relay;
use crate::web::{DUCKDUCKGO, SEARXNG_ENGINE, WebError};
use crate::{App, models, page, system};

/// The largest request passed on to a runner.
const MAX_BODY: usize = 64 << 20;

pub fn router(app: Arc<App>) -> Router {
    Router::new()
        .route("/v1/chat/completions", post(chat).fallback(proxy))
        .route("/v1/models", get(models).fallback(proxy))
        .route("/v1/responses", post(responses).fallback(proxy))
        .route("/v1/{*rest}", any(proxy))
        .route("/api/ps", get(proxy)) // the model FLM has loaded
        .route("/health", get(health))
        .route("/profile", get(profile))
        .route("/gpu/free", post(free_gpu))
        .route(
            "/web/providers",
            get(web_providers).post(save_web_providers),
        )
        .route("/web/{*rest}", get(web_search))
        .route("/sandbox", get(sandbox_status))
        .route("/sandbox/build", post(build_sandbox))
        .route("/flm/models", get(models::library))
        .route(
            "/flm/pull",
            get(models::pull).post(models::pull).delete(models::pull),
        )
        .route("/flm/remove", get(models::remove).post(models::remove))
        .route("/flm/serve", get(serve_status))
        .route("/flm/serve/settings", post(save_serve_settings))
        .route("/flm/serve/restart", post(restart_flm_serve))
        .route(
            "/models/sampling",
            get(crate::sampling::list).post(crate::sampling::save),
        )
        .route("/remote", get(crate::remote::status))
        .route("/remote/settings", post(crate::remote::save))
        .route("/llama/serve", get(llama::serve_status))
        .route("/llama/serve/settings", post(llama::save_serve_settings))
        .route("/llama/serve/restart", post(llama::restart_serve))
        .route("/llama/models", get(llama::models))
        .route("/llama/files", get(llama::files))
        .route("/llama/models/add", post(llama::add))
        .route("/llama/models/remove", post(llama::remove))
        .route("/llama/models/options", post(llama::options))
        .route("/llama/hf", get(llama::hf_lookup))
        .route(
            "/llama/pull",
            get(llama::pull).post(llama::pull).delete(llama::pull),
        )
        .nest("/store", crate::store_routes::router(app.clone()))
        .nest("/turns", crate::turns::router(app.clone()))
        .nest("/jobs", crate::turns::jobs::router(app.clone()))
        .fallback(static_page)
        .layer(middleware::from_fn_with_state(
            app.clone(),
            check_api_caller,
        ))
        // Each route sets its own limit.
        .layer(DefaultBodyLimit::disable())
        .with_state(app)
}

type Caller = ConnectInfo<SocketAddr>;

/// Passes the request as it is to the runner of the model its body names (FLM's, when it names
/// none), and its reply back.
async fn proxy(
    State(app): State<Arc<App>>,
    ConnectInfo(peer): Caller,
    request: Request,
) -> Response {
    let (parts, body) = request.into_parts();
    let Ok(body) = to_bytes(body, MAX_BODY).await else {
        return json::error(StatusCode::PAYLOAD_TOO_LARGE, "request too large");
    };
    let model = serde_json::from_slice::<Value>(&body)
        .ok()
        .and_then(|request| request.get("model")?.as_str().map(str::to_owned))
        .filter(|model| !model.is_empty());
    let (runner, share) = match &model {
        Some(model) => {
            let runner = app.runner_for(Some(model)).await;
            match app.prepare(runner, Some(model)).await {
                Ok((_, share)) => (runner, share),
                Err(why) => return json::error(StatusCode::BAD_GATEWAY, why),
            }
        }
        None => (Runner::Flm, None),
    };
    let upstream = app.upstream_for(runner);
    let auth = session_auth(&app, &parts.headers, peer);
    let path = parts.uri.path_and_query().map_or("/", |p| p.as_str());
    match upstream
        .send(parts.method, path, &parts.headers, body, auth)
        .await
    {
        Ok(reply) => {
            let status = reply.status();
            let headers = reply.headers().clone();
            // the reply's share of the GPU goes with it, until it ends
            let stream = reply.bytes_stream().map(move |piece| {
                let _held = &share;
                piece
            });
            relay(status, &headers, Body::from_stream(stream))
        }
        Err(error) => upstream.unreachable(error),
    }
}

/// `POST /gpu/free`: the whole GPU for ComfyUI, which asks before it runs a workflow. When the
/// settings say to hand it over, waits for the replies from llama.cpp in flight to end, then
/// frees its model; a chat that comes later waits for ComfyUI's work to finish (see
/// [`crate::gpu`]). Side by side, it frees nothing.
async fn free_gpu(State(app): State<Arc<App>>) -> Response {
    if app.hands_over_to().is_none() {
        return reply(StatusCode::OK, json!({"freed": false}));
    }
    let _all = app.gpu.take().await;
    let keep_cache = app.llama_serve.settings().keep_cache;
    match app.runners.free_llama(keep_cache).await {
        Ok(()) => reply(StatusCode::OK, json!({"freed": true})),
        Err(why) => json::error(StatusCode::BAD_GATEWAY, why),
    }
}

/// `/v1/models`: FLM's list, only the installed models (unless `--all-models`), then
/// llama.cpp's, then the remote API's. Each says its runner. The runners that answer make the
/// list; when none does, FLM's answer is the reply.
/// The models `/v1/models` lists, as the page reads them: each with its `input_modalities`.
pub async fn listed_models(app: &Arc<App>) -> Vec<Value> {
    let headers = crate::chat::page_headers(app);
    let peer = crate::chat::own_address(app);
    let answer = models(State(app.clone()), ConnectInfo(peer), headers).await;
    let Ok(body) = to_bytes(answer.into_body(), MAX_BODY).await else {
        return Vec::new();
    };
    serde_json::from_slice::<Value>(&body)
        .ok()
        .and_then(|list| list.get("data")?.as_array().cloned())
        .unwrap_or_default()
}

/// `/health` as the page reads it.
pub async fn health_now(app: &Arc<App>) -> Value {
    let headers = crate::chat::page_headers(app);
    let peer = crate::chat::own_address(app);
    let answer = health(State(app.clone()), ConnectInfo(peer), headers).await;
    let Ok(body) = to_bytes(answer.into_body(), MAX_BODY).await else {
        return Value::Null;
    };
    serde_json::from_slice(&body).unwrap_or(Value::Null)
}

async fn models(
    State(app): State<Arc<App>>,
    ConnectInfo(peer): Caller,
    headers: HeaderMap,
) -> Response {
    let remote = async {
        let remote = app.runners.remote()?;
        Some(remote.list().await)
    };
    let (flm, llama, remote) = tokio::join!(
        flm_models(&app, &headers, peer),
        async {
            app.runners.llama()?;
            app.llama_serve.wait_ready().await;
            let mut listed = app.runners.list_llama().await;
            if let Ok(models) = &mut listed {
                // the name it was registered under
                let registered = app.llama_models.list();
                for model in models {
                    let name = registered.iter().find(|r| model["id"] == r.id.as_str());
                    if let Some(registration) = name {
                        model["name"] = json!(registration.name);
                    }
                }
            }
            Some(listed)
        },
        remote
    );
    let others: Vec<Vec<Value>> = [llama, remote]
        .into_iter()
        .filter_map(|listed| listed?.ok())
        .collect();
    match flm {
        Ok(mut list) => {
            if let Some(models) = list.get_mut("data").and_then(Value::as_array_mut) {
                mark_flm(models);
                models.extend(others.into_iter().flatten());
            }
            reply(StatusCode::OK, list)
        }
        Err(_) if !others.is_empty() => {
            let models: Vec<Value> = others.into_iter().flatten().collect();
            reply(StatusCode::OK, json!({"object": "list", "data": models}))
        }
        Err(refusal) => refusal,
    }
}

/// FLM's `/v1/models`, narrowed to the installed models; or the answer to give when FLM
/// didn't list them.
async fn flm_models(app: &App, headers: &HeaderMap, peer: SocketAddr) -> Result<Value, Response> {
    let auth = session_auth(app, headers, peer);
    let (status, data) = match app
        .upstream
        .get_json("/v1/models", Duration::from_secs(30), auth)
        .await
    {
        Ok(answer) => answer,
        Err(error) => return Err(app.upstream.unreachable(error)),
    };
    if status != StatusCode::OK {
        return Err(reply(status, data));
    }
    // The `flm` command here can only speak for an FLM on this machine.
    let all_models = app.config.all_models;
    let ready = if !all_models && app.upstream.is_loopback() {
        app.library.ready_models().await
    } else {
        None
    };
    // Without the command's word, a download that may not have worked stays out too.
    let pending = app.pulls.pending_tags(ready.is_none());
    Ok(filter_models(
        data,
        ready.as_ref(),
        &pending,
        all_models,
        &app.catalog,
    ))
}

/// `/health`: FLM has none. Answered here once FLM answers `/v1/version`, llama.cpp its
/// `/health`, or the remote API its model list (as listed a moment ago).
async fn health(
    State(app): State<Arc<App>>,
    ConnectInfo(peer): Caller,
    headers: HeaderMap,
) -> Response {
    let auth = session_auth(&app, &headers, peer);
    let remote = app.runners.remote();
    let (flm, llama, remote_ok) = tokio::join!(
        app.upstream
            .get_json("/v1/version", Duration::from_secs(5), auth),
        async {
            match app.runners.llama() {
                Some(llama) => Some(
                    llama
                        .get_json("/health", Duration::from_secs(5), None)
                        .await
                        .is_ok_and(|(status, _)| status == StatusCode::OK),
                ),
                None => None,
            }
        },
        async {
            match &remote {
                Some(remote) => Some(remote.list().await.is_ok()),
                None => None,
            }
        }
    );
    let flm = match flm {
        Ok((status, _)) if status.is_server_error() => Err(format!("HTTP {status}")),
        Ok(_) => Ok(()),
        Err(error) => Err(error),
    };
    if let Err(error) = &flm
        && llama != Some(true)
        && remote_ok != Some(true)
    {
        return app.upstream.unreachable(error);
    }

    let model = app.activity.model();
    let runner = app.activity.runner();
    let context = match runner {
        Runner::Flm => {
            let ctx = app.flm_serve.ctx_len().map_or(app.config.ctx, u64::from);
            context_tokens(ctx, model.as_deref(), &app.catalog.entries())
        }
        Runner::Llama => model
            .as_deref()
            .and_then(|model| app.runners.llama_model(model))
            .and_then(|model| llama_context(&model))
            .unwrap_or(32768),
        Runner::Remote => model
            .as_deref()
            .zip(remote.as_ref())
            .and_then(|(model, remote)| remote.model(model))
            .and_then(|model| model["context_length"].as_u64())
            .unwrap_or(32768),
    };
    let mut health = json!({
        "status": "ok", "arch": runner.engine(), "runner": runner.id(), "model": model,
        "context_tokens": context, "kv_slots": 1, "context_compaction": false,
        "scheduler": app.activity.scheduler(),
        "runners": {"flm": flm.is_ok(), "llama.cpp": llama, "remote": remote_ok},
    });
    if let Some(remote) = &remote {
        health["remote_name"] = json!(remote.name());
    }
    if let Some((total_gb, available_gb)) = system::meminfo() {
        let (rss_gb, cpu) = runner
            .process()
            .map_or((0.0, None), |process| app.flm_usage.sample(process));
        let cores = std::thread::available_parallelism().map_or(1, |n| n.get());
        health["system"] = json!({
            "ram_total_gb": total_gb, "ram_avail_gb": available_gb, "engine_rss_gb": rss_gb, "cores": cores,
        });
        if let Some(cpu) = cpu {
            health["system"]["engine_cpu_pct"] = json!(cpu);
        }
        if let Some(gpu) = app.config.gpu() {
            health["system"]["gpu_busy_pct"] = json!(gpu.busy_pct);
            health["system"]["gpu_mem_gb"] = json!(gpu.mem_gb);
            health["system"]["gpu_mem_total_gb"] = json!(gpu.mem_total_gb);
            health["system"]["gpu_own_memory"] = json!(gpu.own_memory);
        }
    }
    reply(StatusCode::OK, health)
}

/// `/profile`: the finished turns, with FLM's timings.
/// `GET /profile`: the turns recorded. The latest's prompt is counted by its llama.cpp model's
/// tokenizer the first time it's asked for (see [`crate::prompt_parts::count`]).
async fn profile(State(app): State<Arc<App>>) -> Response {
    if let Some(turn) = app.activity.take_uncounted()
        && let Some(fields) = crate::prompt_parts::count(&app, &turn).await
    {
        app.activity.counted(turn.id, fields);
    }
    reply(StatusCode::OK, json!({"turns": app.activity.turns()}))
}

/// `GET /flm/serve`: the settings flm serve starts with, whether it runs, and who started it;
/// and the installed models, to load one at start.
async fn serve_status(
    State(app): State<Arc<App>>,
    ConnectInfo(peer): Caller,
    headers: HeaderMap,
) -> Response {
    if !is_from_page(&app, &headers, peer) {
        return not_from_page();
    }
    let mut status = app.flm_serve.status().await;
    if status["available"] == true {
        let mut models: Vec<String> = app
            .library
            .ready_models()
            .await
            .into_iter()
            .flatten()
            .collect();
        models.sort();
        status["models"] = json!(models);
    }
    reply(StatusCode::OK, status)
}

/// `POST /flm/serve/settings {"start", "model", "ctx_len", "power_mode", "extra_args"}`: saves
/// them in the config file. They apply the next time nektar starts flm serve.
async fn save_serve_settings(
    State(app): State<Arc<App>>,
    ConnectInfo(peer): Caller,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    if !is_from_page(&app, &headers, peer) || !is_page_change(&headers) {
        return not_from_page();
    }
    let settings = serde_json::from_slice::<Value>(&body)
        .map_err(|_| "Expected the settings as JSON.".to_owned())
        .and_then(|json| ServeSettings::from_json(&json));
    let settings = match settings {
        Ok(settings) => settings,
        Err(why) => return reply(StatusCode::BAD_REQUEST, json!({"error": why})),
    };
    if let Err(why) = app.flm_serve.save(settings) {
        return reply(StatusCode::INTERNAL_SERVER_ERROR, json!({"error": why}));
    }
    reply(StatusCode::OK, app.flm_serve.status().await)
}

/// `POST /flm/serve/restart`: starts flm serve again with the saved settings, if nektar started
/// it, or starts it if nothing runs. It answers once it has started, before it answers on its
/// port.
async fn restart_flm_serve(
    State(app): State<Arc<App>>,
    ConnectInfo(peer): Caller,
    headers: HeaderMap,
) -> Response {
    if !is_from_page(&app, &headers, peer) || !is_page_change(&headers) {
        return not_from_page();
    }
    let (status, why) = match app.flm_serve.restart(&app.library).await {
        Ok(()) => return reply(StatusCode::OK, app.flm_serve.status().await),
        Err(StartError::Unavailable(why)) => (StatusCode::CONFLICT, why),
        Err(StartError::Running) => (
            StatusCode::CONFLICT,
            "flm serve was started outside Nektar, so Nektar leaves it alone. Stop it there, \
             and Nektar can start it with these settings."
                .to_owned(),
        ),
        Err(StartError::Failed(why)) => (StatusCode::INTERNAL_SERVER_ERROR, why),
    };
    reply(status, json!({"error": why}))
}

/// `GET /sandbox`: whether code can run, for Settings (sandbox.rs): Podman, the image, its
/// build and what it has.
async fn sandbox_status(
    State(app): State<Arc<App>>,
    ConnectInfo(peer): Caller,
    headers: HeaderMap,
) -> Response {
    if !is_from_page(&app, &headers, peer) {
        return not_from_page();
    }
    reply(StatusCode::OK, json!(app.sandbox.status().await))
}

/// `POST /sandbox/build`: builds the sandbox's image, which downloads its base and packages.
/// Answers at once; `GET /sandbox` follows the build.
async fn build_sandbox(
    State(app): State<Arc<App>>,
    ConnectInfo(peer): Caller,
    headers: HeaderMap,
) -> Response {
    if !is_from_page(&app, &headers, peer) || !is_page_change(&headers) {
        return not_from_page();
    }
    match app.sandbox.build() {
        Ok(()) => reply(StatusCode::ACCEPTED, json!(app.sandbox.status().await)),
        Err(error) => reply(StatusCode::CONFLICT, json!({"error": error})),
    }
}

/// `GET /web/providers`: the search providers, for Settings (web.rs).
async fn web_providers(
    State(app): State<Arc<App>>,
    ConnectInfo(peer): Caller,
    headers: HeaderMap,
) -> Response {
    if !is_from_page(&app, &headers, peer) {
        return not_from_page();
    }
    reply(StatusCode::OK, app.web.providers().await)
}

/// `POST /web/providers` `{"off": [...], "on": [...]}`: turns off DuckDuckGo and SearXNG's
/// engines named in `off`, and on SearXNG's engines in `on`, even those it has off itself; the
/// others are as SearXNG has them. Answers as `GET`.
async fn save_web_providers(
    State(app): State<Arc<App>>,
    ConnectInfo(peer): Caller,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    if !is_from_page(&app, &headers, peer) || !is_page_change(&headers) {
        return not_from_page();
    }
    let choices: Option<SearchChoices> = serde_json::from_slice::<Value>(&body)
        .ok()
        .filter(|body| body["off"].is_array())
        .and_then(|body| serde_json::from_value(body).ok());
    let engine = |name: &String| {
        name.strip_prefix(SEARXNG_ENGINE)
            .is_some_and(|engine| (1..=100).contains(&engine.len()))
    };
    let valid = |choices: &SearchChoices| {
        choices.off.len() + choices.on.len() <= 500
            && choices
                .off
                .iter()
                .all(|name| name == DUCKDUCKGO || engine(name))
            && choices.on.iter().all(engine)
    };
    let Some(choices) = choices.filter(valid) else {
        let why = "Expected {\"off\": [...], \"on\": [...]}, naming duckduckgo (off only) or \
                   searxng/<engine>.";
        return reply(StatusCode::BAD_REQUEST, json!({"error": why}));
    };
    let saved = choices.clone();
    if let Err(error) = app
        .store
        .run(move |store| store.save_search_choices(&saved))
        .await
    {
        return crate::store_routes::failure(error);
    }
    app.web.set_choices(choices);
    reply(StatusCode::OK, app.web.providers().await)
}

/// The chat's web search: `/web/status`, `/web/search?q=&n=`, `/web/page?url=&max=`.
async fn web_search(
    State(app): State<Arc<App>>,
    ConnectInfo(peer): Caller,
    uri: Uri,
    headers: HeaderMap,
) -> Response {
    if !is_from_page(&app, &headers, peer) {
        return not_from_page();
    }
    let query: HashMap<String, String> = uri
        .query()
        .map(|q| {
            url::form_urlencoded::parse(q.as_bytes())
                .into_owned()
                .collect()
        })
        .unwrap_or_default();
    let text = |key: &str| query.get(key).map_or("", String::as_str);
    let number = |key: &str, default: i64| match query.get(key) {
        None => Ok(default),
        Some(value) => value
            .trim()
            .parse::<i64>()
            .map_err(|_| WebError::BadRequest(format!("{key} is not a number: {value:?}"))),
    };
    let result = match uri.path() {
        "/web/status" => Ok(app.web.status().await),
        "/web/search" => match number("n", 6) {
            Ok(n) => app.web.search(text("q"), n).await,
            Err(error) => Err(error),
        },
        "/web/page" => match number("max", 5000) {
            Ok(max) => app.web.page(text("url"), max).await,
            Err(error) => Err(error),
        },
        _ => return reply(StatusCode::NOT_FOUND, json!({"error": "no such route"})),
    };
    match result {
        Ok(answer) => reply(StatusCode::OK, answer),
        Err(WebError::BadRequest(message)) => {
            reply(StatusCode::BAD_REQUEST, json!({"error": message}))
        }
        Err(WebError::Failed(message)) => reply(StatusCode::BAD_GATEWAY, json!({"error": message})),
    }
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
