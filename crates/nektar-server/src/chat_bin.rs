//! The bin's routes, and its emptying as time passes (store/bin.rs keeps the chats in it).
//!
//! A chat deleted from the list goes to the bin, where it keeps everything; deleted for good,
//! from the bin or once it has been there the days Settings give (`binDays`), it goes with its
//! files, and the scratch folder, repositories and packages its code had are forgotten.
//!
//! The chat goes from the store first and its folders after: a store that fails then leaves a
//! chat with all it had, not one without its folders. A server that stops between the two
//! leaves the folders, so each sweep also looks for those of chats that are gone
//! ([`forget_left_behind`]).

use std::sync::Arc;
use std::sync::atomic::{AtomicI64, Ordering};
use std::time::Duration;

use axum::extract::{Path, Request, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};

use crate::App;
use crate::num::millis;
use crate::page_limits::BinLimits;
use crate::store::now_ms;
use serde::Deserialize;

use crate::store_routes::{failure, json_body, parse, result, saved};

/// How often the bin is looked at for chats whose days are up.
const SWEEP_EVERY: Duration = Duration::from_secs(60 * 60);

/// The time, as the bin reads it: the system's, which a test moves on
/// ([`crate::Running::pass_time`]) rather than wait days.
#[derive(Default)]
pub struct Clock {
    ahead_ms: AtomicI64,
}

impl Clock {
    pub fn now_ms(&self) -> i64 {
        now_ms().saturating_add(self.ahead_ms.load(Ordering::Relaxed))
    }

    pub fn pass(&self, time: Duration) {
        self.ahead_ms.fetch_add(millis(time), Ordering::Relaxed);
    }
}

/// Forgets what the code of chats deleted for good had: their cloned repositories, installed
/// packages and scratch folders.
pub async fn forget(app: &Arc<App>, chats: Vec<String>) {
    if chats.is_empty() {
        return;
    }
    let gone = app.clone();
    let _ = tokio::task::spawn_blocking(move || {
        for chat in &chats {
            gone.repos.forget(chat);
            gone.packages.forget(chat);
            gone.scratch.forget(chat);
        }
    })
    .await;
}

/// Deletes for good the chats that have been in the bin longer than Settings' days, and the
/// memories removed as long ago.
pub async fn sweep(app: &Arc<App>) {
    let now = app.clock.now_ms();
    let busy = app.clone();
    let swept = app
        .store
        .run(move |store| {
            let wait = BinLimits::from_settings(&store.settings()?);
            let before = now.saturating_sub(wait.millis());
            store.purge_memories(before)?;
            store.purge_bin(before, |chat| busy.turns.running_in(chat))
        })
        .await;
    match swept {
        Ok(chats) => forget(app, chats).await,
        Err(error) => tracing::warn!("emptying the bin: {error}"),
    }
}

/// Forgets the folders of chats the store has no more: those a server that stopped left, after
/// it had deleted a chat for good and before it had removed what the chat's code had.
pub async fn forget_left_behind(app: &Arc<App>) {
    let stores = app.clone();
    // The folders are listed before the store is asked: a chat is saved before it has any, so
    // one that begins meanwhile isn't taken for one that is gone.
    let listed = tokio::task::spawn_blocking(move || {
        let mut chats = stores.repos.conversations();
        chats.extend(stores.packages.conversations());
        chats.extend(stores.scratch.conversations());
        chats.sort_unstable();
        chats.dedup();
        chats
    });
    let Ok(chats) = listed.await else {
        return;
    };
    if chats.is_empty() {
        return;
    }
    match app.store.run(move |store| store.gone_chats(chats)).await {
        Ok(gone) => forget(app, gone).await,
        Err(error) => tracing::warn!("the folders of chats that are gone: {error}"),
    }
}

/// Sweeps the bin at launch and now and then, as long as the server runs.
pub fn watch(app: &Arc<App>) {
    let app = app.clone();
    tokio::spawn(async move {
        let mut every = tokio::time::interval(SWEEP_EVERY);
        loop {
            every.tick().await;
            sweep(&app).await;
            forget_left_behind(&app).await;
        }
    });
}

/// `GET /store/bin`: the chats in the bin, the latest binned first, once those whose days are
/// up have gone.
pub async fn listed(State(app): State<Arc<App>>) -> Response {
    sweep(&app).await;
    result(app.store.run(|store| store.bin()).await)
}

/// `POST /store/conversations/{id}/bin`: puts a chat in the bin, unless a reply is being written
/// in it (a 409).
pub async fn bin_chat(State(app): State<Arc<App>>, Path(id): Path<String>) -> Response {
    let now = app.clock.now_ms();
    let busy = app.clone();
    saved(
        app.store
            .run(move |store| store.bin_conversation(&id, now, |chat| busy.turns.running_in(chat)))
            .await,
    )
}

/// `POST /store/conversations/{id}/restore`: takes a chat out of the bin, back into its project
/// when that is still there.
pub async fn restore(State(app): State<Arc<App>>, Path(id): Path<String>) -> Response {
    saved(
        app.store
            .run(move |store| store.restore_conversation(&id))
            .await,
    )
}

#[derive(Deserialize)]
struct Emptied {
    ids: Vec<String>,
}

/// `POST /store/bin/empty`: deletes for good the chats `{"ids": [..]}` the user saw in the bin
/// and agreed to lose; one binned since stays.
pub async fn empty(State(app): State<Arc<App>>, request: Request) -> Response {
    let bytes = match json_body(request).await {
        Ok(bytes) => bytes,
        Err(response) => return response,
    };
    let busy = app.clone();
    match app
        .store
        .run(move |store| {
            let Emptied { ids } = parse(&bytes)?;
            store.empty_bin(&ids, |chat| busy.turns.running_in(chat))
        })
        .await
    {
        Ok(chats) => {
            forget(&app, chats).await;
            StatusCode::NO_CONTENT.into_response()
        }
        Err(error) => failure(error),
    }
}
