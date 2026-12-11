//! The Models section's llama.cpp routes, for the page only:
//!
//! - `GET /llama/models`: the registered models, with whether their files are there and whether
//!   the router has them (listed, loaded), and the router's own models Nektar didn't register
//! - `GET /llama/files?dir=`: a folder's GGUF files, with what each looks like, and its folders
//! - `POST /llama/models/add {"id", "name", "model", "projector", "draft"}`: registers files on
//!   this computer where they are
//! - `POST /llama/models/remove {"id"}`: forgets a model, after freeing it from memory
//! - `POST /llama/models/options {"id", "context", "kv_cache", "device", "speculative",
//!   "extra_args"}`: sets a model's run options, while no reply uses it
//! - `GET /llama/hf?repo=`: a Hugging Face repository's GGUF files at its latest commit, grouped
//!   into quantizations, projectors and drafts, with the memory and disk space there are
//! - `POST /llama/pull {"repo", "revision", "id", "name", "model", "projector", "draft"}`:
//!   downloads the files picked and registers them; `GET /llama/pull` is the last download,
//!   `GET /llama/pull?id=` follows one as server-sent events, `DELETE /llama/pull?id=` stops it
//!
//! After a change to the models the router reads their presets again; one nektar runs that
//! doesn't answer is started again. The Settings card's routes are here too:
//!
//! - `GET /llama/serve`: llama-server's settings, whether it runs, and who started it
//! - `POST /llama/serve/settings {"start", "models_dir", "idle_minutes", "extra_args",
//!   "url"}`: saves them, and starts the router nektar runs again to apply them. The command,
//!   and extra arguments that could run a program or name a place to write, are the config
//!   file's alone (`config_only.rs`)
//! - `POST /llama/serve/restart`: reads the config file again, and starts the router again, or
//!   starts it

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::Arc;

use axum::body::Bytes;
use axum::extract::State;
use axum::http::{HeaderMap, Method, StatusCode, Uri};
use axum::response::{IntoResponse, Response};
use serde::Deserialize;
use serde_json::{Value, json};

use crate::App;
use crate::config_only;
use crate::guards::{has_page_header, not_from_page};
use crate::hf::{self, PullRequest};
use crate::json::{error, reply};
use crate::llama_models::{self, Device, KvCache, LocalModel, RunOptions};
use crate::llama_serve;
use crate::serve_settings::LlamaSettings;
use crate::supervisor::StartError;
use crate::system;

/// The largest request body these routes read: paths and names.
const MAX_PAYLOAD: usize = 16 << 10;

fn query(uri: &Uri) -> HashMap<String, String> {
    uri.query()
        .map(|q| {
            url::form_urlencoded::parse(q.as_bytes())
                .into_owned()
                .collect()
        })
        .unwrap_or_default()
}

/// `GET /llama/models`.
pub async fn models(State(app): State<Arc<App>>) -> Response {
    let configured = app.runners.llama().is_some();
    let (router, router_error) = if configured {
        app.llama_serve.wait_ready().await;
        match app.runners.list_llama().await {
            Ok(list) => (list, None),
            Err(why) => (Vec::new(), Some(app.llama_serve.trouble().unwrap_or(why))),
        }
    } else {
        (Vec::new(), None)
    };
    let in_router = |id: &str| router.iter().find(|m| m["id"] == id);

    let registered = app.llama_models.list();
    let mut models = llama_models::page_listing(&registered);
    for model in &mut models {
        let entry = model["id"].as_str().and_then(in_router);
        model["in_router"] = json!(entry.is_some());
        model["loaded"] = json!(entry.is_some_and(|m| m["loaded"] == true));
    }
    let ids: HashSet<&str> = registered.iter().map(|m| m.id.as_str()).collect();
    let router_models: Vec<Value> = router
        .iter()
        .filter(|m| m["id"].as_str().is_some_and(|id| !ids.contains(id)))
        .cloned()
        .collect();
    let gpu = app.config.gpu();
    reply(
        StatusCode::OK,
        json!({
            "configured": configured,
            "managed": app.llama_serve.is_managed(),
            "store": app.llama_models.store(),
            "presets": app.llama_models.presets(),
            "presets_current": app.llama_models.presets_current(),
            "models": models,
            "router_models": router_models,
            "router_error": router_error,
            "gpu_memory": gpu.as_ref().map(|gpu| gpu.mem_total_gb * system::GB),
            "gpu_own_memory": gpu.as_ref().map(|gpu| gpu.own_memory),
            "ram": system::meminfo().map(|(total, _)| total * system::GB),
            "pull": app.hf_pulls.snapshot(),
        }),
    )
}

/// `GET /llama/files?dir=`: by default `~/models`, else the home folder. It lists this
/// computer's folders, so it wants the page's own header, which another site can't send.
pub async fn files(uri: Uri, headers: HeaderMap) -> Response {
    if !has_page_header(&headers) {
        return not_from_page();
    }
    let dir = match query(&uri).remove("dir").filter(|d| !d.trim().is_empty()) {
        Some(dir) => PathBuf::from(dir.trim()),
        None => default_folder(),
    };
    let listed = tokio::task::spawn_blocking(move || llama_models::browse(&dir)).await;
    match listed {
        Ok(Ok(folder)) => {
            let ids: Vec<String> = folder
                .files
                .iter()
                .map(llama_models::suggested_id)
                .collect();
            let mut folder = serde_json::to_value(folder).expect("a folder serializes");
            let files = folder["files"].as_array_mut().into_iter().flatten();
            for (file, id) in files.zip(ids) {
                file["suggested_id"] = json!(id);
            }
            reply(StatusCode::OK, folder)
        }
        Ok(Err(why)) => error(StatusCode::BAD_REQUEST, why),
        Err(_) => error(
            StatusCode::INTERNAL_SERVER_ERROR,
            "the folder's listing failed",
        ),
    }
}

fn default_folder() -> PathBuf {
    let home = std::env::var_os("HOME").map_or_else(|| PathBuf::from("/"), PathBuf::from);
    let models = home.join("models");
    if models.is_dir() { models } else { home }
}

/// `POST /llama/models/add`.
pub async fn add(State(app): State<Arc<App>>, body: Bytes) -> Response {
    if body.len() > MAX_PAYLOAD {
        return error(StatusCode::PAYLOAD_TOO_LARGE, "request too large");
    }
    let Ok(request) = serde_json::from_slice::<LocalModel>(&body) else {
        return error(
            StatusCode::BAD_REQUEST,
            "Expected a JSON body with an id and a model file.",
        );
    };
    let adding = app.clone();
    let added = tokio::task::spawn_blocking(move || {
        let flm_models = adding.catalog.entries();
        adding
            .llama_models
            .add_local(&request, |id| flm_models.contains_key(id))
    })
    .await;
    match added {
        Ok(Ok(model)) => {
            if let Err(why) = apply_presets(&app).await {
                eprintln!("nektar: {why}");
            }
            reply(StatusCode::OK, json!({"model": model}))
        }
        Ok(Err(why)) => error(StatusCode::BAD_REQUEST, why),
        Err(_) => error(StatusCode::INTERNAL_SERVER_ERROR, "adding the model failed"),
    }
}

/// `POST /llama/models/remove`.
pub async fn remove(State(app): State<Arc<App>>, body: Bytes) -> Response {
    let id = serde_json::from_slice::<Value>(&body)
        .ok()
        .and_then(|b| b["id"].as_str().map(str::to_owned));
    let Some(id) = id.filter(|_| body.len() <= MAX_PAYLOAD) else {
        return error(StatusCode::BAD_REQUEST, "Expected a JSON body with an id.");
    };
    if app.llama_models.get(&id).is_none() {
        return error(
            StatusCode::NOT_FOUND,
            format!("There is no llama.cpp model called {id}."),
        );
    }
    // no new replies from it while it goes, and none in flight
    let _reservation = match app.removal.reserve(&HashSet::from([id.clone()])) {
        Ok(reservation) => reservation,
        Err(refused) => return refused.into_response(),
    };
    if app.runners.llama().is_some()
        && let Err(why) = app.runners.free_llama_model(&id).await
    {
        return error(
            StatusCode::BAD_GATEWAY,
            format!("Couldn't free {id} from memory: {why}"),
        );
    }
    match app.llama_models.remove(&id) {
        Ok(model) => {
            drop(_reservation);
            if let Err(why) = apply_presets(&app).await {
                eprintln!("nektar: {why}");
            }
            reply(StatusCode::OK, json!({"model": model}))
        }
        Err(why) => error(StatusCode::INTERNAL_SERVER_ERROR, why),
    }
}

/// What `POST /llama/models/options` asks for.
#[derive(Deserialize)]
struct OptionsRequest {
    id: String,
    context: u64,
    kv_cache: KvCache,
    device: Device,
    speculative: bool,
    #[serde(default)]
    extra_args: String,
}

/// `POST /llama/models/options`. The router reads the new preset at once, unloading the model
/// if it has it, so it's refused while a reply uses the model. Options the router refuses are
/// put back.
pub async fn options(State(app): State<Arc<App>>, body: Bytes) -> Response {
    let request = serde_json::from_slice::<OptionsRequest>(&body)
        .ok()
        .filter(|_| body.len() <= MAX_PAYLOAD);
    let Some(request) = request else {
        return error(
            StatusCode::BAD_REQUEST,
            "Expected a JSON body with an id, a context, a KV cache (f16, q8_0 or q4_0), a \
             device (gpu or cpu), whether to draft, and extra arguments.",
        );
    };
    let Some(model) = app.llama_models.get(&request.id) else {
        return error(
            StatusCode::NOT_FOUND,
            format!("There is no llama.cpp model called {}.", request.id),
        );
    };
    let extra = if request.extra_args.trim().is_empty() {
        Vec::new()
    } else {
        match app.llama_serve.options().await {
            Ok(known) => {
                let extra = known.extra(&request.extra_args).and_then(|extra| {
                    // a model has no place in the config file: what only the file may set is
                    // the router's to have, for every model
                    let config_file = app.config.config_file.as_deref();
                    let saved = &model.options.extra;
                    config_only::check(&extra, saved, Some(&known), ROUTER_ARGS, config_file)?;
                    Ok(extra)
                });
                match extra {
                    Ok(extra) => extra,
                    Err(why) => return error(StatusCode::BAD_REQUEST, why),
                }
            }
            Err(why) => {
                return error(
                    StatusCode::BAD_REQUEST,
                    format!(
                        "Nektar checks extra arguments against llama-server's own, and \
                         couldn't read them: {why}"
                    ),
                );
            }
        }
    };
    let options = RunOptions {
        context: request.context,
        kv_cache: request.kv_cache,
        device: request.device,
        speculative: request.speculative,
        extra,
    };
    if let Err(why) = llama_models::check_options(&model, &options) {
        return error(StatusCode::BAD_REQUEST, why);
    }
    if options == model.options {
        return reply(StatusCode::OK, json!({"model": listed(&app, &request.id)}));
    }

    // no reply from it while the router unloads it, and none in flight
    let _reservation = match app.removal.reserve(&HashSet::from([request.id.clone()])) {
        Ok(reservation) => reservation,
        Err(refused) => return refused.into_response(),
    };
    // a prompt cache kept for it was made with the options it had
    app.runners.forget_slot(Some(&request.id));
    let old = match app.llama_models.set_options(&request.id, options) {
        Ok(old) => old,
        Err(why) => return error(StatusCode::BAD_REQUEST, why),
    };
    if let Err(why) = apply_presets(&app).await {
        // back to what it had, which the router read before
        if app
            .llama_models
            .set_options(&request.id, old.options)
            .is_ok()
        {
            let _ = apply_presets(&app).await;
        }
        return error(StatusCode::BAD_GATEWAY, why);
    }
    reply(StatusCode::OK, json!({"model": listed(&app, &request.id)}))
}

/// A registered model as `GET /llama/models` lists it, without the router's part.
fn listed(app: &App, id: &str) -> Option<Value> {
    let model = app.llama_models.get(id)?;
    llama_models::page_listing(std::slice::from_ref(&model)).pop()
}

/// Has the router read the models' presets as they are now. One that answers reads them
/// again; one nektar runs that doesn't answer is started again, if it runs or should, and reads
/// them as it starts. Why it couldn't start shows on the Settings card, and as the Models
/// page's router error.
pub async fn apply_presets(app: &App) -> Result<(), String> {
    if app.runners.llama().is_none() {
        return Ok(());
    }
    app.llama_serve.wait_ready().await;
    if app.runners.reload_llama_presets().await? {
        return Ok(());
    }
    match llama_serve::reload(app, false).await {
        Err(StartError::Failed(why)) => Err(why),
        _ => Ok(()),
    }
}

/// `GET /llama/serve`.
pub async fn serve_status(State(app): State<Arc<App>>) -> Response {
    reply(StatusCode::OK, json!(app.llama_serve.status().await))
}

/// Where the config file keeps the router's extra arguments.
const ROUTER_ARGS: &str = "extra_args under [llama_server]";

/// Checks that settings saved over HTTP leave alone what only the config file may set
/// ([`config_only`]): the command that is run, and the arguments that could make it start
/// programs or reach for files. Those can stay as they are, or go.
async fn config_file_s_are_kept(
    app: &App,
    settings: &mut LlamaSettings,
    names_command: bool,
) -> Result<(), String> {
    // as the file has them now: an edit there since nektar started isn't undone by this save
    app.llama_serve.read_again();
    let saved = app.llama_serve.settings();
    let config_file = app.config.config_file.as_deref();
    // the command stays the file's; a body may name it, as the page does, when it's the same
    if names_command && settings.command != saved.command {
        return Err(format!(
            "The llama-server command can't be set here: whoever sets it chooses a program for \
             Nektar to run. Set it in {}.",
            config_only::place("command under [llama_server]", config_file)
        ));
    }
    settings.command.clone_from(&saved.command);
    if settings.extra_args == saved.extra_args {
        return Ok(());
    }
    // llama-server's own list of its options, when there is one to ask
    let known = app.llama_serve.options().await.ok();
    let known = known.as_deref();
    config_only::check(
        &config_only::arguments(&settings.extra(), known),
        &config_only::arguments(&saved.extra(), known),
        known,
        ROUTER_ARGS,
        config_file,
    )
}

/// `POST /llama/serve/settings`: saves them in the config file. A change to how llama-server
/// runs starts the router nektar runs again, once no reply is in flight; a new models folder
/// lists the models there.
pub async fn save_serve_settings(State(app): State<Arc<App>>, body: Bytes) -> Response {
    let settings = serde_json::from_slice::<Value>(&body)
        .map_err(|_| "Expected the settings as JSON.".to_owned())
        .and_then(|json| {
            Ok((
                LlamaSettings::from_json(&json)?,
                json.get("command").is_some(),
            ))
        });
    let (mut settings, names_command) = match settings {
        Ok(settings) => settings,
        Err(why) => return error(StatusCode::BAD_REQUEST, why),
    };
    if let Err(why) = config_file_s_are_kept(&app, &mut settings, names_command).await {
        return error(StatusCode::BAD_REQUEST, why);
    }
    // a cache kept for after ComfyUI goes when it's no longer to be kept
    if !(settings.hand_over && settings.keep_cache) {
        app.runners.forget_slot(None);
    }
    let changed = match app.llama_serve.save(settings) {
        Ok(changed) => changed,
        Err(why) => return error(StatusCode::INTERNAL_SERVER_ERROR, why),
    };
    follow_models_dir(&app);
    // the router's own options are read only at start; why it couldn't start shows in the
    // status
    if changed && let Err(StartError::Failed(why)) = llama_serve::reload(&app, false).await {
        eprintln!("nektar: {why}");
    }
    reply(StatusCode::OK, json!(app.llama_serve.status().await))
}

/// Lists the models of the settings' models folder, when it's another than before.
fn follow_models_dir(app: &App) {
    let models_dir = app.llama_serve.models_dir();
    if models_dir != app.llama_models.store() {
        app.llama_models.set_store(models_dir);
        if let Err(why) = app.llama_models.write_presets() {
            eprintln!("nektar: {why}");
        }
    }
}

/// `POST /llama/serve/restart`: starts the router nektar runs again with the settings as the
/// config file now has them, once no reply is in flight, or starts it. It answers once it has
/// started, before it answers on its port.
pub async fn restart_serve(State(app): State<Arc<App>>) -> Response {
    if !app.llama_serve.is_managed() {
        let why = match app.llama_serve.status().await.reason.as_deref() {
            Some(why) => why.to_owned(),
            None => "This llama-server was started outside Nektar, so Nektar leaves it alone."
                .to_owned(),
        };
        return error(StatusCode::CONFLICT, why);
    }
    app.llama_serve.read_again();
    follow_models_dir(&app);
    let (status, why) = match llama_serve::reload(&app, true).await {
        Ok(()) => return reply(StatusCode::OK, json!(app.llama_serve.status().await)),
        Err(StartError::Unavailable(why)) => (StatusCode::CONFLICT, why),
        Err(StartError::Running) => (
            StatusCode::CONFLICT,
            "Something else answers on llama-server's port, so Nektar can't start it there. \
             Restart Nektar to pick another."
                .to_owned(),
        ),
        Err(StartError::Failed(why)) => (StatusCode::INTERNAL_SERVER_ERROR, why),
    };
    error(status, why)
}

/// `GET /llama/hf?repo=`: a repository's GGUF files, grouped, with an id to suggest, and the
/// memory the model could use and the disk it would go on.
pub async fn hf_lookup(State(app): State<Arc<App>>, uri: Uri) -> Response {
    let given = query(&uri).remove("repo").unwrap_or_default();
    let repo = match hf::repo_name(&given) {
        Ok(repo) => repo,
        Err(why) => return error(StatusCode::BAD_REQUEST, why),
    };
    let found = match app.hf_pulls.hub.repo(&repo).await {
        Ok(found) => found,
        Err(why) => return error(StatusCode::BAD_GATEWAY, why),
    };
    let grouped = hf::group(&found.entries);
    if grouped.quantizations.is_empty() {
        return error(
            StatusCode::NOT_FOUND,
            format!("{repo} has no GGUF models for llama.cpp."),
        );
    }
    let ram = system::meminfo().map(|(total, _)| total * system::GB);
    let gpu = app.config.gpu();
    let mut answer = serde_json::to_value(&grouped).expect("a grouping serializes");
    answer["repo"] = json!(found.name);
    answer["revision"] = json!(found.revision);
    answer["suggested_id"] = json!(hf::suggested_id_base(&found.name));
    answer["ram"] = json!(ram);
    answer["gpu_memory"] = json!(gpu.as_ref().map(|gpu| gpu.mem_total_gb * system::GB));
    answer["gpu_own_memory"] = json!(gpu.as_ref().map(|gpu| gpu.own_memory));
    answer["disk_free"] = json!(hf::disk_free(&app.llama_models.store()));
    reply(StatusCode::OK, answer)
}

/// `/llama/pull`.
pub async fn pull(State(app): State<Arc<App>>, method: Method, uri: Uri, body: Bytes) -> Response {
    let id = query(&uri).remove("id").unwrap_or_default();
    let result = match method {
        Method::POST => {
            let request = serde_json::from_slice::<PullRequest>(&body)
                .ok()
                .filter(|_| body.len() <= MAX_PAYLOAD);
            let Some(request) = request else {
                return error(
                    StatusCode::BAD_REQUEST,
                    "Expected a JSON body with a repository, its commit, an id and the model's \
                     files.",
                );
            };
            app.hf_pulls.start(&app, request).await
        }
        Method::DELETE => app.hf_pulls.stop(&id),
        _ if id.is_empty() => return reply(StatusCode::OK, app.hf_pulls.snapshot()),
        _ => match app.hf_pulls.subscribe(&id) {
            Ok(snapshots) => return crate::models::follow(snapshots),
            Err(refused) => Err(refused),
        },
    };
    match result {
        Ok(snapshot) => reply(StatusCode::ACCEPTED, snapshot),
        Err(refused) => refused.into_response(),
    }
}
