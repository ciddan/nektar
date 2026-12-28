//! The memories' routes, under `/store` (store/memories.rs and store/memory_changes.rs keep
//! them): the user's view of what the model keeps between chats, and what the user does to it.
//!
//! - `GET /memories`: those in use, those removed, what waits for the user, and which of them
//!   the budget leaves out where
//! - `POST /memories {line, details, project_id}` adds one; `PUT /memories/{id}` edits one;
//!   `DELETE /memories/{id}` puts it among those removed
//! - `POST /memories/{id}/restore` brings one back; `DELETE /memories/{id}/removed` deletes it
//!   for good
//! - `GET /memory-changes/{id}`: what the model did, or asked to; `POST` to its `/undo`,
//!   `/approve` (`{"memory"}`, as the user edited it, or `{}`) and `/discard`

use std::collections::BTreeMap;
use std::sync::Arc;

use axum::Router;
use axum::extract::{Path, Request, State};
use axum::response::Response;
use axum::routing::{delete, get, post, put};
use serde::{Deserialize, Serialize};

use crate::App;
use crate::page_limits::MemoryLimits;
use crate::store::{Error, Memory, MemoryChange, MemoryText, Store};
use crate::store_routes::{json_body, parse, result, saved};
use crate::turns::memories::lines;

pub fn router() -> Router<Arc<App>> {
    Router::new()
        .route("/memories", get(listed).post(add))
        .route("/memories/{id}", put(edit).delete(remove))
        .route("/memories/{id}/restore", post(restore))
        .route("/memories/{id}/removed", delete(delete_for_good))
        .route("/memory-changes/{id}", get(change))
        .route("/memory-changes/{id}/undo", post(undo))
        .route("/memory-changes/{id}/approve", post(approve))
        .route("/memory-changes/{id}/discard", post(discard))
}

/// All the page shows of memories.
#[derive(Serialize, ts_rs::TS)]
pub struct MemoryList {
    /// those in use, by number
    pub memories: Vec<Memory>,
    /// those removed, the latest first
    pub removed: Vec<Memory>,
    /// what waits for the user, the oldest first
    pub waiting: Vec<MemoryChange>,
    /// the memories a chat isn't given at its start, as they don't fit in Settings' budget, by
    /// the project it is in; under "" for a chat in none. Only where there are any
    pub left_out: BTreeMap<String, Vec<i64>>,
}

fn limits(store: &Store) -> Result<MemoryLimits, Error> {
    Ok(MemoryLimits::from_settings(&store.settings()?))
}

async fn listed(State(app): State<Arc<App>>) -> Response {
    // those whose days are up go first
    crate::chat_bin::sweep(&app).await;
    let read = app.store.run(|store| {
        let (memories, removed) = store.memories()?;
        let tokens = limits(store)?.tokens;
        let mut left_out = BTreeMap::new();
        let projects = store
            .projects()?
            .into_iter()
            .map(|project| Some(project.id));
        for project in projects.chain([None]) {
            let out = lines(&store.memories_in(project.as_deref())?, tokens).left_out;
            if !out.is_empty() {
                left_out.insert(project.unwrap_or_default(), out);
            }
        }
        Ok(MemoryList {
            memories,
            removed,
            waiting: store.waiting_memories()?,
            left_out,
        })
    });
    result(read.await)
}

/// Runs `work` with the request's JSON body, and answers what it gives.
async fn with_body<B, T>(
    app: &App,
    request: Request,
    work: impl FnOnce(&Store, B) -> Result<T, Error> + Send + 'static,
) -> Response
where
    B: serde::de::DeserializeOwned,
    T: Serialize + Send + 'static,
{
    match json_body(request).await {
        Ok(bytes) => result(
            app.store
                .run(move |store| work(store, parse(&bytes)?))
                .await,
        ),
        Err(response) => response,
    }
}

async fn add(State(app): State<Arc<App>>, request: Request) -> Response {
    with_body(&app, request, |store, text: MemoryText| {
        store.add_memory(text, limits(store)?)
    })
    .await
}

async fn edit(State(app): State<Arc<App>>, Path(id): Path<i64>, request: Request) -> Response {
    with_body(&app, request, move |store, text: MemoryText| {
        store.edit_memory(id, text, limits(store)?)
    })
    .await
}

async fn remove(State(app): State<Arc<App>>, Path(id): Path<i64>) -> Response {
    let now = app.clock.now_ms();
    saved(
        app.store
            .run(move |store| store.remove_memory(id, now))
            .await,
    )
}

async fn restore(State(app): State<Arc<App>>, Path(id): Path<i64>) -> Response {
    result(app.store.run(move |store| store.restore_memory(id)).await)
}

async fn delete_for_good(State(app): State<Arc<App>>, Path(id): Path<i64>) -> Response {
    saved(app.store.run(move |store| store.delete_memory(id)).await)
}

async fn change(State(app): State<Arc<App>>, Path(id): Path<String>) -> Response {
    result(app.store.run(move |store| store.memory_change(&id)).await)
}

async fn undo(State(app): State<Arc<App>>, Path(id): Path<String>) -> Response {
    let now = app.clock.now_ms();
    result(
        app.store
            .run(move |store| store.undo_memory_change(&id, now))
            .await,
    )
}

/// What the user approves: the change as it is, or the memory as they edited it.
#[derive(Deserialize)]
struct Approval {
    #[serde(default)]
    memory: Option<MemoryText>,
}

async fn approve(
    State(app): State<Arc<App>>,
    Path(id): Path<String>,
    request: Request,
) -> Response {
    with_body(&app, request, move |store, approval: Approval| {
        store.approve_memory_change(&id, approval.memory, limits(store)?)
    })
    .await
}

async fn discard(State(app): State<Arc<App>>, Path(id): Path<String>) -> Response {
    result(
        app.store
            .run(move |store| store.discard_memory_change(&id))
            .await,
    )
}
