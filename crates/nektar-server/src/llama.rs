//! The Models section's llama.cpp routes, for the page only:
//!
//! - `GET /llama/models`: the registered models, with whether their files are there and whether
//!   the router has them (listed, loaded), and the router's own models Nektar didn't register
//! - `GET /llama/files?dir=`: a folder's GGUF files, with what each looks like, and its folders
//! - `POST /llama/models/add {"id", "name", "model", "projector", "draft"}`: registers files on
//!   this computer where they are
//! - `POST /llama/models/remove {"id"}`: forgets a model, after freeing it from memory

use std::collections::{HashMap, HashSet};
use std::net::SocketAddr;
use std::path::PathBuf;
use std::sync::Arc;

use axum::body::Bytes;
use axum::extract::{ConnectInfo, State};
use axum::http::{HeaderMap, StatusCode, Uri};
use axum::response::{IntoResponse, Response};
use serde_json::{Value, json};

use crate::App;
use crate::guards::{has_page_header, is_from_page, is_page_change, not_from_page};
use crate::json::{error, reply};
use crate::llama_models::{self, LocalModel};

/// The largest request body these routes read: paths and names.
const MAX_PAYLOAD: usize = 16 << 10;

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

/// `GET /llama/models`.
pub async fn models(
    State(app): State<Arc<App>>,
    ConnectInfo(peer): Caller,
    headers: HeaderMap,
) -> Response {
    if !is_from_page(&app, &headers, peer) {
        return not_from_page();
    }
    let configured = app.runners.llama().is_some();
    let (router, router_error) = if configured {
        match app.runners.list_llama().await {
            Ok(list) => (list, None),
            Err(why) => (Vec::new(), Some(why)),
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
    reply(
        StatusCode::OK,
        json!({
            "configured": configured,
            "store": app.llama_models.store(),
            "presets": app.llama_models.presets(),
            "presets_current": app.llama_models.presets_current(),
            "models": models,
            "router_models": router_models,
            "router_error": router_error,
        }),
    )
}

/// `GET /llama/files?dir=`: by default `~/models`, else the home folder. It lists this
/// computer's folders, so it wants the page's own header, which another site can't send.
pub async fn files(
    State(app): State<Arc<App>>,
    ConnectInfo(peer): Caller,
    uri: Uri,
    headers: HeaderMap,
) -> Response {
    if !is_from_page(&app, &headers, peer) || !has_page_header(&headers) {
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
pub async fn add(
    State(app): State<Arc<App>>,
    ConnectInfo(peer): Caller,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    if !is_from_page(&app, &headers, peer) || !is_page_change(&headers) {
        return not_from_page();
    }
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
        Ok(Ok(model)) => reply(StatusCode::OK, json!({"model": model})),
        Ok(Err(why)) => error(StatusCode::BAD_REQUEST, why),
        Err(_) => error(StatusCode::INTERNAL_SERVER_ERROR, "adding the model failed"),
    }
}

/// `POST /llama/models/remove`.
pub async fn remove(
    State(app): State<Arc<App>>,
    ConnectInfo(peer): Caller,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    if !is_from_page(&app, &headers, peer) || !is_page_change(&headers) {
        return not_from_page();
    }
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
        Ok(model) => reply(StatusCode::OK, json!({"model": model})),
        Err(why) => error(StatusCode::INTERNAL_SERVER_ERROR, why),
    }
}
