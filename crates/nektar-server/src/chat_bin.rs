//! The bin's routes, and its emptying as time passes (store/bin.rs keeps the chats in it).
//!
//! A chat deleted from the list goes to the bin, where it keeps everything; deleted for good,
//! from the bin or once it has been there the days Settings give (`binDays`), it goes with its
//! files, and the scratch folder, repositories and packages its code had are forgotten.

use std::sync::Arc;
use std::sync::atomic::{AtomicI64, Ordering};
use std::time::Duration;

use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};

use crate::App;
use crate::num::millis;
use crate::store::{BinDays, now_ms};
use crate::store_routes::{answering, failure, result, saved};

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

/// Deletes for good the chats that have been in the bin longer than Settings' days.
pub async fn sweep(app: &Arc<App>) {
    let now = app.clock.now_ms();
    let busy = app.clone();
    let swept = app
        .store
        .run(move |store| {
            let days = BinDays::from_settings(&store.settings()?);
            let before = now.saturating_sub(BinDays::millis(days));
            store.purge_bin(before, |chat| busy.turns.running_in(chat))
        })
        .await;
    match swept {
        Ok(chats) => forget(app, chats).await,
        Err(error) => eprintln!("nektar: emptying the bin: {error}"),
    }
}

/// Sweeps the bin now and then, as long as the server runs.
pub fn watch(app: &Arc<App>) {
    let app = app.clone();
    tokio::spawn(async move {
        let mut every = tokio::time::interval(SWEEP_EVERY);
        loop {
            every.tick().await;
            sweep(&app).await;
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
/// in it.
pub async fn bin_chat(State(app): State<Arc<App>>, Path(id): Path<String>) -> Response {
    if let Some(conflict) = answering(&app, &id) {
        return conflict;
    }
    let now = app.clock.now_ms();
    saved(
        app.store
            .run(move |store| store.bin_conversation(&id, now))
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

/// `DELETE /store/bin`: deletes every chat in the bin for good.
pub async fn empty(State(app): State<Arc<App>>) -> Response {
    let busy = app.clone();
    match app
        .store
        .run(move |store| store.purge_bin(i64::MAX, |chat| busy.turns.running_in(chat)))
        .await
    {
        Ok(chats) => {
            forget(&app, chats).await;
            StatusCode::NO_CONTENT.into_response()
        }
        Err(error) => failure(error),
    }
}
