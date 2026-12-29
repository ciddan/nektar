//! The routes nektar answers itself, and the ones it passes on to the model runners.

use std::net::SocketAddr;
use std::sync::Arc;
use std::time::{Duration, Instant};

use axum::Router;
use axum::body::{Body, Bytes, to_bytes};
use axum::extract::{ConnectInfo, DefaultBodyLimit, Query, Request, State};
use axum::http::{HeaderMap, Method, StatusCode, Uri};
use axum::middleware;
use axum::response::{IntoResponse, Response};
use axum::routing::{any, get, post};
use futures_util::StreamExt;
use serde_json::{Value, json};
use tracing::Instrument;

use crate::chat::chat;
use crate::flm::{context_tokens, filter_models};
use crate::guards::{check_api_caller, own_auth, place, require_page, session_auth};
use crate::json::{self, reply};
use crate::llama;
use crate::responses::responses;
use crate::runner::{Runner, llama_context, mark_flm};
use crate::serve_settings::ServeSettings;
use crate::store::SearchChoices;
use crate::upstream::relay;
use crate::web::{DUCKDUCKGO, ReadLimits, SEARXNG_ENGINE, WebError};
use crate::{App, models, page, reasoning, system};

/// The largest request passed on to a runner.
const MAX_BODY: usize = 64 << 20;

pub fn router(app: Arc<App>) -> Router {
    Router::new()
        .route("/v1/chat/completions", post(chat).fallback(proxy))
        .route("/v1/models", get(models).fallback(proxy))
        // Kokoro's, not a text runner's: before the catch-all
        .route(
            "/v1/audio/speech",
            post(crate::speech::speak).layer(DefaultBodyLimit::max(crate::speech::MAX_BODY)),
        )
        .route("/v1/audio/speech/{id}", get(crate::speech::listen))
        .route("/v1/audio/voices", get(crate::speech::voices))
        .route("/v1/responses", post(responses).fallback(proxy))
        .route("/v1/{*rest}", any(proxy))
        .route("/api/ps", get(proxy)) // the model FLM has loaded
        .route("/health", get(health))
        .route("/server", get(server))
        .route("/profile", get(profile))
        .route("/gpu/free", post(free_gpu))
        .merge(page_only(app.clone()))
        .merge(crate::training::files::linked(app.clone()))
        .nest("/store", crate::store_routes::router(app.clone()))
        .nest("/turns", crate::turns::router(app.clone()))
        .nest("/jobs", crate::turns::jobs::router(app.clone()))
        .nest("/queue", crate::turns::queue::router(app.clone()))
        .nest("/apps", crate::apps::router(app.clone()))
        .fallback(static_page)
        .layer(middleware::from_fn_with_state(
            app.clone(),
            check_api_caller,
        ))
        // Each route sets its own limit.
        .layer(DefaultBodyLimit::disable())
        // around the rest: a request's span holds the guard's work too
        .layer(middleware::from_fn(crate::telemetry::http::trace_requests))
        .with_state(app)
}

/// The routes only the page may use, besides the store's and the turns': each is behind
/// [`require_page`], so one added here is closed to everything else.
fn page_only(app: Arc<App>) -> Router<Arc<App>> {
    Router::new()
        .route(
            "/web/providers",
            get(web_providers).post(save_web_providers),
        )
        .route("/web/{*rest}", get(web_search))
        .route("/sandbox", get(sandbox_status))
        .route("/telemetry", get(telemetry_status))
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
        .route("/runpod", get(crate::runpod::status))
        .route("/runpod/account", get(crate::runpod::account))
        .route("/runpod/settings", post(crate::runpod::save))
        .route(
            "/runpod/pods",
            get(crate::runpod::pods).post(crate::runpod::rent),
        )
        .route("/runpod/pods/{id}/end", post(crate::runpod::end))
        .route("/runpod/pods/{id}/fetch", post(crate::runpod::fetch_again))
        .route("/runpod/pods/{id}/cap", post(crate::runpod::raise_cap))
        .route(
            "/trainings",
            get(crate::training::trainings).post(crate::training::ask),
        )
        .route("/trainings/paces", get(crate::training::paces))
        .route("/trainings/notes", get(crate::training::notes))
        .route("/trainings/comfyui", get(crate::training::comfy::places))
        .route(
            "/trainings/{id}/comfyui",
            post(crate::training::comfy::save_one),
        )
        .route(
            "/trainings/{id}/comfyui/preview",
            post(crate::training::comfy::change_preview),
        )
        .route("/trainings/{id}/stop", post(crate::training::stop))
        .route("/trainings/{id}/files", get(crate::training::files::files))
        .route(
            "/trainings/{id}/files/delete",
            post(crate::training::files::delete),
        )
        .route(
            "/trainings/asks/{id}/approve",
            post(crate::training::approve),
        )
        .route("/trainings/asks/{id}/reject", post(crate::training::reject))
        .route("/kokoro/serve", get(crate::speech::serve_status))
        .route(
            "/kokoro/serve/settings",
            post(crate::speech::save_serve_settings),
        )
        .route("/kokoro/serve/restart", post(crate::speech::restart_serve))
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
        .route_layer(middleware::from_fn_with_state(app, require_page))
}

type Caller = ConnectInfo<SocketAddr>;

/// `GET /telemetry`: telemetry as the server started with it, and whether the config file says
/// otherwise now.
async fn telemetry_status() -> Response {
    reply(StatusCode::OK, json!(crate::telemetry::status()))
}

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
///
/// The extension names the prompt it runs in `X-Nektar-Prompt`, for the request's span, and
/// sends the prompt's `traceparent` when Nektar gave it one.
async fn free_gpu(State(app): State<Arc<App>>, headers: HeaderMap) -> Response {
    if app.hands_over_to().is_none() {
        return reply(StatusCode::OK, json!({"freed": false}));
    }
    let prompt = headers.get("x-nektar-prompt").and_then(|v| v.to_str().ok());
    let prompt = prompt.filter(|p| p.len() <= 64).unwrap_or_default();
    let span = tracing::info_span!("gpu handover", comfy.prompt_id = prompt);
    let handover = async {
        let started = Instant::now();
        let all = app
            .gpu
            .take()
            .instrument(tracing::info_span!("wait for replies"))
            .await;
        let waited = started.elapsed();
        let keep_cache = app.llama_serve.settings().keep_cache;
        let freed = app.runners.free_llama(keep_cache);
        let freed = freed.instrument(tracing::info_span!("free model")).await;
        crate::telemetry::metrics::gpu_handover(waited, started.elapsed());
        drop(all);
        freed
    };
    match handover.instrument(span).await {
        Ok(()) => reply(StatusCode::OK, json!({"freed": true})),
        Err(why) => json::error(StatusCode::BAD_GATEWAY, why),
    }
}

/// The models `/v1/models` lists, as nektar's own turns read them: each with its
/// `input_modalities`. None when no runner answers.
pub async fn listed_models(app: &App) -> Vec<Value> {
    model_list(app, own_auth(app))
        .await
        .ok()
        .and_then(|list| list.get("data")?.as_array().cloned())
        .unwrap_or_default()
}

/// `/health` as nektar's own turns read it; none when no runner answers.
pub async fn health_now(app: &App) -> Option<Health> {
    health_report(app, own_auth(app)).await.ok()
}

/// `/v1/models`.
async fn models(
    State(app): State<Arc<App>>,
    ConnectInfo(peer): Caller,
    headers: HeaderMap,
) -> Response {
    match model_list(&app, session_auth(&app, &headers, peer)).await {
        Ok(list) => reply(StatusCode::OK, list),
        Err(refusal) => refusal,
    }
}

/// What `/v1/models` lists: FLM's list, only the installed models (unless `--all-models`),
/// then llama.cpp's, then the remote API's. Each says its runner. The runners that answer make
/// the list; when none does, FLM's answer is the reply. `auth`: FLM's key, for a caller that
/// may use it.
async fn model_list(app: &App, auth: Option<String>) -> Result<Value, Response> {
    let remote = async {
        let remote = app.runners.remote()?;
        Some(remote.list().await)
    };
    let (flm, llama, remote) = tokio::join!(
        flm_models(app, auth),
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
                reasoning::add_caps(app, models).await;
            }
            Ok(list)
        }
        Err(_) if !others.is_empty() => {
            let mut models: Vec<Value> = others.into_iter().flatten().collect();
            reasoning::add_caps(app, &mut models).await;
            Ok(json!({"object": "list", "data": models}))
        }
        Err(refusal) => Err(refusal),
    }
}

/// FLM's `/v1/models`, narrowed to the installed models; or the answer to give when FLM
/// didn't list them.
async fn flm_models(app: &App, auth: Option<String>) -> Result<Value, Response> {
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
    let pending = crate::pulls::pending_tags(&app.downloads, ready.is_none());
    Ok(filter_models(
        data,
        ready.as_ref(),
        &pending,
        all_models,
        &app.catalog,
    ))
}

/// `/server`: whether the caller is on this machine or another (by the name it reached the
/// server under, see [`place`]), and this machine's name. The desktop app asks it of a server
/// elsewhere before it opens a window on it.
async fn server(State(app): State<Arc<App>>, headers: HeaderMap) -> Response {
    let place = place(&app.config.allowed_hosts, &headers);
    reply(
        StatusCode::OK,
        json!({"place": place, "hostname": system::hostname()}),
    )
}

/// `/health`.
async fn health(
    State(app): State<Arc<App>>,
    ConnectInfo(peer): Caller,
    headers: HeaderMap,
) -> Response {
    match health_report(&app, session_auth(&app, &headers, peer)).await {
        Ok(health) => reply(StatusCode::OK, json!(health)),
        Err(refusal) => refusal,
    }
}

/// What `/health` answers: FLM has none. Answered here once FLM answers `/v1/version`,
/// llama.cpp its `/health`, or the remote API its model list (as listed a moment ago); when
/// none does, with FLM's failure. `auth`: FLM's key, for a caller that may use it.
async fn health_report(app: &App, auth: Option<String>) -> Result<Health, Response> {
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
        return Err(app.upstream.unreachable(error));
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
    let system = system::meminfo().map(|(total_gb, available_gb)| {
        let (rss_gb, cpu) = runner
            .process()
            .map_or((0.0, None), |process| app.flm_usage.sample(process));
        let gpu = app.config.gpu();
        SystemUse {
            ram_total_gb: total_gb,
            ram_avail_gb: available_gb,
            engine_rss_gb: rss_gb,
            engine_cpu_pct: cpu,
            cores: std::thread::available_parallelism().map_or(1, |n| n.get()),
            gpu_busy_pct: gpu.as_ref().map(|gpu| gpu.busy_pct),
            gpu_mem_gb: gpu.as_ref().map(|gpu| gpu.mem_gb),
            gpu_mem_total_gb: gpu.as_ref().map(|gpu| gpu.mem_total_gb),
            gpu_own_memory: gpu.as_ref().map(|gpu| gpu.own_memory),
        }
    });
    Ok(Health {
        status: "ok",
        arch: runner.engine(),
        runner,
        model,
        context_tokens: context,
        kv_slots: 1,
        context_compaction: false,
        scheduler: app.activity.scheduler(),
        runners: Answering {
            flm: flm.is_ok(),
            llama,
            remote: remote_ok,
        },
        remote_name: remote.as_ref().map(|remote| remote.name().to_owned()),
        system,
    })
}

/// What `/health` answers: the runner of the last model asked for, which runners answer, and
/// what the machine has to spare.
#[derive(serde::Serialize, ts_rs::TS)]
pub struct Health {
    status: &'static str,
    /// the engine of the last model asked for
    arch: &'static str,
    /// and its runner
    runner: Runner,
    /// the last model asked for
    pub model: Option<String>,
    /// its context, in tokens
    pub context_tokens: u64,
    kv_slots: u32,
    context_compaction: bool,
    scheduler: crate::flm::Scheduler,
    runners: Answering,
    /// what the settings call the remote API
    #[serde(skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    remote_name: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    system: Option<SystemUse>,
}

/// Which runners answer: llama.cpp's and the remote API's are null when there is none.
#[derive(serde::Serialize, ts_rs::TS)]
#[ts(rename = "HealthRunners")]
pub(crate) struct Answering {
    flm: bool,
    #[serde(rename = "llama.cpp")]
    llama: Option<bool>,
    remote: Option<bool>,
}

/// The machine's memory and processors, and what the engine takes of them.
#[derive(serde::Serialize, ts_rs::TS)]
#[ts(rename = "HealthSystem")]
pub(crate) struct SystemUse {
    ram_total_gb: f64,
    ram_avail_gb: f64,
    engine_rss_gb: f64,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    engine_cpu_pct: Option<f64>,
    cores: usize,
    /// the GPU, when the driver says how busy it is: busy %, and the memory it holds in GB
    #[serde(skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    gpu_busy_pct: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    gpu_mem_gb: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    gpu_mem_total_gb: Option<f64>,
    /// whether that memory is the GPU's own (a card's), not the system's it maps
    #[serde(skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    gpu_own_memory: Option<bool>,
}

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
async fn serve_status(State(app): State<Arc<App>>) -> Response {
    let mut status = app.flm_serve.status().await;
    if status.available {
        let mut models: Vec<String> = app
            .library
            .ready_models()
            .await
            .into_iter()
            .flatten()
            .collect();
        models.sort();
        status.models = Some(models);
    }
    reply(StatusCode::OK, json!(status))
}

/// `POST /flm/serve/settings {"start", "model", "ctx_len", "power_mode", "extra_args"}`: saves
/// them in the config file. They apply the next time nektar starts flm serve.
async fn save_serve_settings(State(app): State<Arc<App>>, body: Bytes) -> Response {
    let settings = serde_json::from_slice::<Value>(&body)
        .map_err(|_| "Expected the settings as JSON.".to_owned())
        .and_then(|json| ServeSettings::from_json(&json))
        .and_then(|settings| {
            // what only the config file may set stays as it is, or goes (config_only.rs)
            app.flm_serve.read_again();
            let saved = app.flm_serve.settings();
            crate::config_only::check(
                &crate::config_only::arguments(&settings.extra(), None),
                &crate::config_only::arguments(&saved.extra(), None),
                None,
                "extra_args under [flm_serve]",
                app.config.config_file.as_deref(),
            )?;
            Ok(settings)
        });
    let settings = match settings {
        Ok(settings) => settings,
        Err(why) => return reply(StatusCode::BAD_REQUEST, json!({"error": why})),
    };
    if let Err(why) = app.flm_serve.save(settings) {
        return reply(StatusCode::INTERNAL_SERVER_ERROR, json!({"error": why}));
    }
    reply(StatusCode::OK, json!(app.flm_serve.status().await))
}

/// `POST /flm/serve/restart`: starts flm serve again with the saved settings, if nektar started
/// it, or starts it if nothing runs. It answers once it has started, before it answers on its
/// port.
async fn restart_flm_serve(State(app): State<Arc<App>>) -> Response {
    // what only the config file may set is applied here (config_only.rs)
    app.flm_serve.read_again();
    if let Err(error) = app.flm_serve.restart(&app.library).await {
        let (status, why) = error.explain(
            "flm serve was started outside Nektar, so Nektar leaves it alone. Stop it there, \
             and Nektar can start it with these settings.",
        );
        return reply(status, json!({"error": why}));
    }
    reply(StatusCode::OK, json!(app.flm_serve.status().await))
}

/// `GET /sandbox`: whether code can run, for Settings (sandbox.rs): Podman, the image, its
/// build and what it has.
async fn sandbox_status(State(app): State<Arc<App>>) -> Response {
    reply(StatusCode::OK, json!(app.sandbox.status().await))
}

/// `POST /sandbox/build`: builds the sandbox's image, which downloads its base and packages.
/// Answers at once; `GET /sandbox` follows the build.
async fn build_sandbox(State(app): State<Arc<App>>) -> Response {
    match app.sandbox.build() {
        Ok(()) => reply(StatusCode::ACCEPTED, json!(app.sandbox.status().await)),
        Err(error) => reply(StatusCode::CONFLICT, json!({"error": error})),
    }
}

/// `GET /web/providers`: the search providers, for Settings (web/mod.rs).
async fn web_providers(State(app): State<Arc<App>>) -> Response {
    reply(StatusCode::OK, app.web.providers().await)
}

/// `POST /web/providers` `{"off": [...], "on": [...], "named": [...]}`: turns off DuckDuckGo and SearXNG's
/// engines named in `off`, and on SearXNG's engines in `on`, even those it has off itself; the
/// others are as SearXNG has them. Those in `named`, when on, are asked only by a search that
/// names them. Answers as `GET`.
async fn save_web_providers(State(app): State<Arc<App>>, body: Bytes) -> Response {
    let choices: Option<SearchChoices> = serde_json::from_slice::<Value>(&body)
        .ok()
        .filter(|body| body["off"].is_array())
        .and_then(|body| serde_json::from_value(body).ok());
    let engine = |name: &String| {
        name.strip_prefix(SEARXNG_ENGINE)
            .is_some_and(|engine| (1..=100).contains(&engine.len()))
    };
    let valid = |choices: &SearchChoices| {
        choices.off.len() + choices.on.len() + choices.named.len() <= 500
            && choices
                .off
                .iter()
                .all(|name| name == DUCKDUCKGO || engine(name))
            && choices.on.iter().chain(&choices.named).all(engine)
    };
    let Some(choices) = choices.filter(valid) else {
        let why = "Expected {\"off\": [...], \"on\": [...], \"named\": [...]}, naming duckduckgo (off only) or \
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

/// What the web search's routes take in an address's query. The numbers are read as text, so
/// one that is none is refused in the routes' own words.
#[derive(serde::Deserialize, Default)]
#[serde(default)]
struct WebAsked {
    /// `/web/search`: what to search for, and how many results
    q: String,
    n: Option<String>,
    /// `/web/page`: the page, and the most of its text to answer, in characters
    url: String,
    max: Option<String>,
}

/// The chat's web search: `/web/status`, `/web/search?q=&n=`, `/web/page?url=&max=`.
async fn web_search(
    State(app): State<Arc<App>>,
    uri: Uri,
    Query(asked): Query<WebAsked>,
) -> Response {
    let number = |key: &str, given: &Option<String>, default: i64| match given {
        None => Ok(default),
        Some(value) => value
            .trim()
            .parse::<i64>()
            .map_err(|_| WebError::BadRequest(format!("{key} is not a number: {value:?}"))),
    };
    let result = match uri.path() {
        "/web/status" => Ok(app.web.status().await),
        "/web/search" => match number("n", &asked.n, 6) {
            // (fewer than none count as none, and the search gives one at least)
            Ok(n) => {
                let n = usize::try_from(n).unwrap_or(0);
                app.web.search(&asked.q, n, None, 1).await
            }
            Err(error) => Err(error),
        },
        "/web/page" => match number("max", &asked.max, 5000) {
            Ok(max) => {
                let max = max.clamp(200, 20_000) as usize;
                let limits = ReadLimits {
                    page: max,
                    text: max,
                };
                app.web
                    .page(&asked.url, limits)
                    .await
                    .map(|page| page.to_json())
            }
            Err(error) => Err(error),
        },
        _ => return reply(StatusCode::NOT_FOUND, json!({"error": "no such route"})),
    };
    match result {
        Ok(answer) => reply(StatusCode::OK, answer),
        Err(WebError::BadRequest(message)) => {
            reply(StatusCode::BAD_REQUEST, json!({"error": message}))
        }
        Err(WebError::Missing(message)) => reply(StatusCode::NOT_FOUND, json!({"error": message})),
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
