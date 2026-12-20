//! Pictures from the web kept in the store for a step to show: a map card's, and an image
//! search's thumbnails. They're named by the reply's steps (`step_pictures_of` in the store), so
//! they go with the chat.

use std::sync::Arc;
use std::time::Duration;

use super::download::file_type;
use crate::App;

/// Fetches a picture through the web client's public-address check and keeps it in the store:
/// its hash. None when it can't be fetched in `time`, is larger than `most_bytes`, or isn't one
/// of `types`. `what` names it in the log.
pub(super) async fn keep_picture(
    app: &Arc<App>,
    url: &str,
    (most_bytes, time): (u64, Duration),
    types: &[&str],
    what: &str,
) -> Option<String> {
    let folder = app.store.incoming().to_owned();
    let downloaded = app
        .web
        .download(url, &folder, most_bytes, time)
        .await
        .inspect_err(
            |error| tracing::warn!(target: crate::telemetry::LOCAL, "{what}, {url}: {error:?}"),
        )
        .ok()?;
    let mime = file_type(&downloaded.content_type, "", &downloaded.head);
    if !types.contains(&mime) {
        return None;
    }
    let hash = downloaded.hash.clone();
    let (file, size) = (downloaded.file, downloaded.size);
    let kept = {
        let hash = hash.clone();
        app.store
            .run(move |store| store.keep_file(mime, file, &hash, size))
            .await
    };
    match kept {
        Ok(()) => Some(hash),
        Err(error) => {
            tracing::warn!(target: crate::telemetry::LOCAL, "keeping {what}, {url}: {error}");
            None
        }
    }
}
