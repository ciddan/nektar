//! Page-only access to the data shared by the browser and the desktop app.

use std::collections::HashMap;
use std::io;
use std::net::SocketAddr;
use std::sync::{Arc, Weak};

use axum::Router;
use axum::body::{Body, to_bytes};
use axum::extract::{ConnectInfo, Path, Query, Request, State};
use axum::http::{HeaderName, HeaderValue, Method, StatusCode, header};
use axum::middleware::{self, Next};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post, put};
use bytes::BytesMut;
use parking_lot::Mutex;
use percent_encoding::{NON_ALPHANUMERIC, utf8_percent_encode};
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use tokio::io::AsyncReadExt;
use tracing::Instrument;

use crate::guards::{has_page_header, is_from_page, not_from_page, require_page_link};
use crate::json::reply;
use crate::page_limits::DocumentLimits;
use crate::store::{
    Conversation, DocumentEdit, DocumentFile, Draft, Error, ExportFormat, FileQuery,
    MOST_ZIP_BYTES, Message, Prompt, Skill, Store, plain_mime,
};
use crate::{App, chat_bin};

const MAX_JSON: usize = 64 << 20;
/// a skill's export: its files, at most 32 MB, and skill.json
const MAX_SKILL_ZIP: usize = 64 << 20;
const MAX_PICTURE: usize = 16 << 20;
/// an original kept beside what the model is sent (store/attachments.rs, `Original`)
const MAX_FILE: usize = MAX_FILE_MB << 20;
pub(crate) const MAX_FILE_MB: usize = 100;
/// what the page uploads as pictures, and what is served to show as one
const PICTURE_TYPES: [&str; 5] = [
    "image/jpeg",
    "image/png",
    "image/webp",
    "image/gif",
    "image/avif",
];

pub fn router(app: Arc<App>) -> Router<Arc<App>> {
    // what the browser fetches itself, a picture shown or a file saved from a link, which can't
    // send the page's header
    let linked = Router::new()
        .route("/attachments/{hash}", get(attachment))
        .route("/attachments/{hash}/preview", get(preview))
        .route("/attachments/{hash}/thumb", get(thumbnail))
        .route("/attachments/{hash}/download", get(download))
        .route("/conversations/{id}/export", get(export_conversation))
        .route("/skills/{id}/export", get(export_skill))
        .route("/document-types/{type}/export", get(export_documents))
        .layer(middleware::from_fn_with_state(
            app.clone(),
            require_page_link,
        ));
    Router::new()
        .route("/conversations", get(conversations))
        .route(
            "/conversations/{id}",
            get(conversation)
                .put(save_conversation)
                .delete(delete_conversation),
        )
        .route("/conversations/{id}/fork", post(fork))
        .route("/conversations/{id}/project", put(move_conversation))
        .route("/conversations/{id}/read", post(mark_read))
        .route("/conversations/{id}/bin", post(chat_bin::bin_chat))
        .route("/conversations/{id}/restore", post(chat_bin::restore))
        .route("/bin", get(chat_bin::listed))
        .route("/bin/empty", post(chat_bin::empty))
        .route(
            "/conversations/{id}/messages/{message}",
            put(save_message)
                .patch(save_reasoning_open)
                .delete(delete_message),
        )
        .route("/attachments", post(upload))
        .route("/attachments/{hash}/recognized", get(recognized))
        .route("/files", get(files).post(upload_file))
        .route("/files/delete", post(delete_files))
        .route(
            "/drafts/{id}",
            get(draft).put(save_draft).delete(delete_draft),
        )
        .route("/projects", get(projects))
        .route("/projects/order", put(order_projects))
        .route("/projects/{id}", put(save_project).delete(delete_project))
        .route("/projects/{id}/parent", put(move_project))
        .route("/prompts", get(prompts))
        .route("/prompts/{id}", put(save_prompt).delete(delete_prompt))
        .route("/skills", get(skills).post(import_skill))
        .route("/skills/{id}", put(save_skill).delete(delete_skill))
        .route("/skills/{id}/apps", put(save_skill_apps))
        .route("/aliases", get(aliases))
        .route("/apps", get(client_apps).post(add_client_app))
        .route(
            "/apps/{id}",
            put(rename_client_app).delete(delete_client_app),
        )
        .route("/apps/{id}/key", post(renew_client_key))
        .route("/aliases/{target}", put(save_alias))
        .route("/documents", get(documents).post(import_documents))
        .route(
            "/documents/{id}",
            get(document).put(save_document).delete(delete_document),
        )
        .route("/documents/{id}/versions", get(document_versions))
        .route("/documents/{id}/restore", post(restore_document))
        .route("/proposals", get(proposals))
        .route("/proposals/{id}", get(proposal))
        .route("/proposals/{id}/approve", post(approve_proposal))
        .route("/proposals/{id}/reject", post(reject_proposal))
        .merge(crate::memory_routes::router())
        .route(
            "/settings",
            get(settings).put(save_settings).patch(merge_settings),
        )
        .route("/disk-use", get(disk_use))
        .layer(middleware::from_fn_with_state(
            InOrder::default(),
            change_in_order,
        ))
        .layer(middleware::from_fn_with_state(app, check_page))
        .merge(linked)
}

/// The entries being changed now, by path, each with the lock its changes take in turn.
type InOrder = Arc<Mutex<HashMap<String, Weak<tokio::sync::Mutex<()>>>>>;

/// Makes the changes to one entry in the order they came: a page that is left sends what it has
/// still to save at once, and the older of two saves mustn't end last. A change begun ends, and
/// the next one waits for it, though the page that sent it is gone.
async fn change_in_order(
    State(changing): State<InOrder>,
    request: Request,
    next: Next,
) -> Response {
    if !matches!(
        *request.method(),
        Method::PUT | Method::PATCH | Method::DELETE
    ) {
        return next.run(request).await;
    }
    let turn = turn_for(&changing, request.uri().path());
    let change = async move {
        let _turn = turn.lock().await;
        next.run(request).await
    };
    match tokio::spawn(change.in_current_span()).await {
        Ok(response) => response,
        Err(error) => {
            tracing::warn!("a change to the store ended early: {error}");
            StatusCode::INTERNAL_SERVER_ERROR.into_response()
        }
    }
}

/// The lock for changes to the entry at `path`; those no change holds any more are dropped.
fn turn_for(changing: &InOrder, path: &str) -> Arc<tokio::sync::Mutex<()>> {
    let mut changing = changing.lock();
    if let Some(turn) = changing.get(path).and_then(Weak::upgrade) {
        return turn;
    }
    changing.retain(|_, turn| turn.strong_count() > 0);
    let turn = Arc::default();
    changing.insert(path.to_owned(), Arc::downgrade(&turn));
    turn
}

pub async fn check_page(
    State(app): State<Arc<App>>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    request: Request,
    next: Next,
) -> Response {
    if !is_from_page(&app, request.headers(), peer) || !has_page_header(request.headers()) {
        return not_from_page();
    }
    next.run(request).await
}

pub fn failure(error: Error) -> Response {
    let (status, message) = match error {
        Error::Invalid(message) => (StatusCode::BAD_REQUEST, message),
        Error::Missing(message) => (StatusCode::NOT_FOUND, message),
        Error::Conflict(message) => return reply(StatusCode::CONFLICT, json!({"error": message})),
        Error::Internal(error) => {
            tracing::warn!("store: {error}");
            (
                StatusCode::INTERNAL_SERVER_ERROR,
                "The data store could not complete the request.",
            )
        }
    };
    reply(status, json!({"error": message}))
}

/// The 409 for a change to a conversation a reply is being written in: the turn moves its shown
/// branch, and the messages it is made of stay as they are until it ends.
fn answering(app: &App, conversation: &str) -> Option<Response> {
    app.turns.running_in(conversation).then(|| {
        reply(
            StatusCode::CONFLICT,
            json!({"error": "Nektar is answering in this conversation."}),
        )
    })
}

pub fn result<T: Serialize>(value: Result<T, Error>) -> Response {
    match value {
        Ok(value) => reply(StatusCode::OK, json!(value)),
        Err(error) => failure(error),
    }
}

pub fn saved(value: Result<(), Error>) -> Response {
    match value {
        Ok(()) => StatusCode::NO_CONTENT.into_response(),
        Err(error) => failure(error),
    }
}

async fn write<T: DeserializeOwned + Send + 'static>(
    app: &App,
    request: Request,
    save: impl FnOnce(&Store, T) -> Result<(), Error> + Send + 'static,
) -> Response {
    match json_body(request).await {
        Ok(bytes) => saved(
            app.store
                .run(move |store| save(store, parse(&bytes)?))
                .await,
        ),
        Err(response) => response,
    }
}

pub(crate) fn parse<T: DeserializeOwned>(bytes: &[u8]) -> Result<T, Error> {
    serde_json::from_slice(bytes).map_err(|_| Error::Invalid("Invalid JSON body."))
}

/// A request's JSON body, or the answer that it has none.
pub(crate) async fn json_body(request: Request) -> Result<axum::body::Bytes, Response> {
    let is_json = request
        .headers()
        .get(header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .is_some_and(|v| v.split(';').next() == Some("application/json"));
    if !is_json {
        return Err(reply(
            StatusCode::UNSUPPORTED_MEDIA_TYPE,
            json!({"error": "Expected JSON."}),
        ));
    }
    to_bytes(request.into_body(), MAX_JSON).await.map_err(|_| {
        reply(
            StatusCode::PAYLOAD_TOO_LARGE,
            json!({"error": "Request too large."}),
        )
    })
}

#[derive(Deserialize)]
struct Search {
    q: Option<String>,
}

async fn conversations(State(app): State<Arc<App>>, Query(search): Query<Search>) -> Response {
    result(
        app.store
            .run(move |store| store.conversations(search.q.as_deref()))
            .await,
    )
}

/// A conversation with all its messages, every branch's.
#[derive(Serialize)]
struct Detail {
    #[serde(flatten)]
    conversation: Conversation,
    messages: Vec<Message>,
}

impl From<(Conversation, Vec<Message>)> for Detail {
    fn from((conversation, messages): (Conversation, Vec<Message>)) -> Self {
        Self {
            conversation,
            messages,
        }
    }
}

/// A page of the files in the chats, newest first: those `q` finds under `filter`, from after
/// `after`, `limit` at most (store/files.rs).
async fn files(State(app): State<Arc<App>>, Query(query): Query<FileQuery>) -> Response {
    result(app.store.run(move |store| store.files_page(&query)).await)
}

#[derive(Deserialize)]
struct Hashes {
    hashes: Vec<String>,
}

/// Deletes files from every chat they're in, and then their bytes: `{"hashes": [..]}`.
async fn delete_files(State(app): State<Arc<App>>, request: Request) -> Response {
    let answering = app.clone();
    write(&app, request, move |store, Hashes { hashes }| {
        store.delete_files(&hashes, |chat| answering.turns.running_in(chat))
    })
    .await
}

/// A conversation, every branch's messages; one in the bin is a 404, as it isn't listed.
async fn conversation(State(app): State<Arc<App>>, Path(id): Path<String>) -> Response {
    result(
        app.store
            .run(move |store| {
                store.not_in_bin(&id)?;
                store.conversation(&id).map(Detail::from)
            })
            .await,
    )
}

/// Copies part of a conversation's shown branch into a new one, and answers it as GET would.
/// The git repositories cloned for its code and the packages installed for it go with it, so
/// the replies copied find what they cloned and installed.
async fn fork(State(app): State<Arc<App>>, Path(id): Path<String>, request: Request) -> Response {
    if let Some(conflict) = answering(&app, &id) {
        return conflict;
    }
    let bytes = match json_body(request).await {
        Ok(bytes) => bytes,
        Err(response) => return response,
    };
    let from = id.clone();
    let forked = app
        .store
        .run(move |store| store.fork(&from, parse(&bytes)?))
        .await;
    if let Ok((copy, _)) = &forked {
        let (repos, from, to) = (app.clone(), id.clone(), copy.id.clone());
        let copied = tokio::task::spawn_blocking(move || repos.repos.copy(&from, &to)).await;
        if let Ok(Err(error)) = copied {
            // the fork's replies are told to clone them again
            tracing::warn!("could not give the fork its repositories: {error}");
        }
        let (packages, from, to) = (app.clone(), id.clone(), copy.id.clone());
        let copied = tokio::task::spawn_blocking(move || packages.packages.copy(&from, &to)).await;
        if let Ok(Err(error)) = copied {
            // and to install them again
            tracing::warn!("could not give the fork its packages: {error}");
        }
        let (scratch, from, to) = (app.clone(), id.clone(), copy.id.clone());
        let copied = tokio::task::spawn_blocking(move || scratch.scratch.copy(&from, &to)).await;
        if let Ok(Err(error)) = copied {
            tracing::warn!("could not give the fork its scratch folder: {error}");
        }
    }
    result(forked.map(Detail::from))
}

async fn save_conversation(
    State(app): State<Arc<App>>,
    Path(id): Path<String>,
    request: Request,
) -> Response {
    let bytes = match json_body(request).await {
        Ok(bytes) => bytes,
        Err(response) => return response,
    };
    // the shown branch changes only when the page names it: a rename leaves it
    let names_leaf = serde_json::from_slice::<serde_json::Value>(&bytes)
        .is_ok_and(|body| body.get("leaf").is_some());
    if names_leaf && let Some(conflict) = answering(&app, &id) {
        return conflict;
    }
    saved(
        app.store
            .run(move |store| {
                let mut conversation: Conversation = parse(&bytes)?;
                conversation.id = id;
                store.save_conversation(conversation, names_leaf)
            })
            .await,
    )
}

/// Deletes a conversation for good, from the bin or the list, with what its code had.
async fn delete_conversation(State(app): State<Arc<App>>, Path(id): Path<String>) -> Response {
    if let Some(conflict) = answering(&app, &id) {
        return conflict;
    }
    let deleted = {
        let id = id.clone();
        app.store
            .run(move |store| store.delete_conversation(&id))
            .await
    };
    if deleted.is_ok() {
        chat_bin::forget(&app, vec![id]).await;
    }
    saved(deleted)
}

/// Where the page puts a conversation: a project, or with null none.
#[derive(Deserialize)]
struct Placed {
    project: Option<String>,
}

async fn move_conversation(
    State(app): State<Arc<App>>,
    Path(id): Path<String>,
    request: Request,
) -> Response {
    write(&app, request, move |store, placed: Placed| {
        store.move_conversation(&id, placed.project.as_deref())
    })
    .await
}

async fn projects(State(app): State<Arc<App>>) -> Response {
    result(app.store.run(Store::projects).await)
}

#[derive(Deserialize)]
struct Named {
    name: String,
    /// for a new project: the one it is made inside
    #[serde(default)]
    parent: Option<String>,
}

async fn save_project(
    State(app): State<Arc<App>>,
    Path(id): Path<String>,
    request: Request,
) -> Response {
    write(&app, request, move |store, named: Named| {
        store.save_project(&id, &named.name, named.parent.as_deref())
    })
    .await
}

/// Where the page puts a project: inside another, or with null at the top.
#[derive(Deserialize)]
struct Parent {
    parent: Option<String>,
}

async fn move_project(
    State(app): State<Arc<App>>,
    Path(id): Path<String>,
    request: Request,
) -> Response {
    write(&app, request, move |store, placed: Parent| {
        store.move_project(&id, placed.parent.as_deref())
    })
    .await
}

#[derive(Deserialize)]
struct Order {
    ids: Vec<String>,
}

async fn order_projects(State(app): State<Arc<App>>, request: Request) -> Response {
    write(&app, request, move |store, order: Order| {
        store.order_projects(&order.ids)
    })
    .await
}

/// Deletes a project and the projects inside it, and puts all their conversations in the bin,
/// unless a reply is being written in one of them.
async fn delete_project(State(app): State<Arc<App>>, Path(id): Path<String>) -> Response {
    let now = app.clock.now_ms();
    let busy = app.clone();
    match app
        .store
        .run(move |store| store.delete_project(&id, now, |chat| busy.turns.running_in(chat)))
        .await
    {
        Ok(_) => StatusCode::NO_CONTENT.into_response(),
        Err(error) => failure(error),
    }
}

async fn save_message(
    State(app): State<Arc<App>>,
    Path((id, message_id)): Path<(String, String)>,
    request: Request,
) -> Response {
    if let Some(conflict) = answering(&app, &id) {
        return conflict;
    }
    write(&app, request, move |store, mut message: Message| {
        message.id = message_id;
        store.save_message(&id, message)
    })
    .await
}

async fn delete_message(
    State(app): State<Arc<App>>,
    Path((id, message)): Path<(String, String)>,
) -> Response {
    if let Some(conflict) = answering(&app, &id) {
        return conflict;
    }
    saved(
        app.store
            .run(move |store| store.delete_message(&id, &message))
            .await,
    )
}

async fn save_reasoning_open(
    State(app): State<Arc<App>>,
    Path((id, message)): Path<(String, String)>,
    request: Request,
) -> Response {
    #[derive(Deserialize)]
    #[serde(rename_all = "camelCase")]
    struct Preference {
        think_open: bool,
    }

    write(&app, request, move |store, value: Preference| {
        store.save_reasoning_open(&id, &message, value.think_open)
    })
    .await
}

/// A page has shown the conversation: what happened in it meanwhile is read.
async fn mark_read(State(app): State<Arc<App>>, Path(id): Path<String>) -> Response {
    match app
        .store
        .run(move |store| store.set_unread(&id, false))
        .await
    {
        Ok(()) => StatusCode::NO_CONTENT.into_response(),
        Err(error) => failure(error),
    }
}

async fn upload(State(app): State<Arc<App>>, request: Request) -> Response {
    let mime = request
        .headers()
        .get(header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok());
    let Some(mime) = mime
        .filter(|mime| PICTURE_TYPES.contains(mime))
        .map(str::to_owned)
    else {
        return reply(
            StatusCode::UNSUPPORTED_MEDIA_TYPE,
            json!({"error": "Expected picture bytes."}),
        );
    };
    let Ok(bytes) = to_bytes(request.into_body(), MAX_PICTURE).await else {
        return reply(
            StatusCode::PAYLOAD_TOO_LARGE,
            json!({"error": "Picture too large."}),
        );
    };
    if bytes.is_empty() {
        return failure(Error::Invalid("The picture is empty."));
    }
    result(
        app.store
            .run(move |store| {
                let hash = store.upload(&mime, &bytes)?;
                Ok(json!({"hash": hash}))
            })
            .await,
    )
}

/// The original of a file attached, of any type: kept as pictures are, for the sandbox to read
/// and the user to download.
async fn upload_file(State(app): State<Arc<App>>, request: Request) -> Response {
    let mime = request
        .headers()
        .get(header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .map(|mime| mime.split(';').next().unwrap_or_default().trim())
        .filter(|mime| plain_mime(mime))
        .unwrap_or("application/octet-stream")
        .to_ascii_lowercase();
    let Ok(bytes) = to_bytes(request.into_body(), MAX_FILE).await else {
        return reply(
            StatusCode::PAYLOAD_TOO_LARGE,
            json!({"error": format!("File too large (at most {} MB).", MAX_FILE_MB)}),
        );
    };
    if bytes.is_empty() {
        return failure(Error::Invalid("The file is empty."));
    }
    result(
        app.store
            .run(move |store| {
                let hash = store.upload(&mime, &bytes)?;
                Ok(json!({"hash": hash}))
            })
            .await,
    )
}

async fn attachment(State(app): State<Arc<App>>, Path(hash): Path<String>) -> Response {
    match app.store.run(move |store| store.attachment(&hash)).await {
        Ok((mime, bytes)) => stored_file(mime, bytes),
        Err(error) => failure(error),
    }
}

/// A picture as the page shows it in a reply: a preview a browser keeps in its cache, made once
/// (`Store::preview`), or the file itself when it is small or not a picture Nektar resizes.
async fn preview(State(app): State<Arc<App>>, Path(hash): Path<String>) -> Response {
    match app.store.run(move |store| store.preview(&hash)).await {
        Ok((mime, bytes)) => stored_file(mime, bytes),
        Err(error) => failure(error),
    }
}

/// A picture as the Files page shows it on a tile or a row: a thumbnail made once
/// (`Store::thumbnail`), or the preview or the file itself when that is as small.
async fn thumbnail(State(app): State<Arc<App>>, Path(hash): Path<String>) -> Response {
    match app.store.run(move |store| store.thumbnail(&hash)).await {
        Ok((mime, bytes)) => stored_file(mime, bytes),
        Err(error) => failure(error),
    }
}

/// A stored file's bytes, shown when it is a picture, else only to save. They never change, as
/// the address is their hash; the browser keeps them a week, not for good, as a file can be
/// deleted here. Another site's page can't show them, or tell whether they are there.
pub(crate) fn stored_file(mime: String, bytes: Vec<u8>) -> Response {
    let picture = PICTURE_TYPES.contains(&mime.as_str());
    let Ok(mime) = HeaderValue::from_str(&mime) else {
        return reply(
            StatusCode::INTERNAL_SERVER_ERROR,
            json!({"error": "Invalid picture type."}),
        );
    };
    let mut response = (
        [
            (header::CONTENT_TYPE, mime),
            (
                header::CACHE_CONTROL,
                HeaderValue::from_static("private, max-age=604800, immutable"),
            ),
            (
                header::X_CONTENT_TYPE_OPTIONS,
                HeaderValue::from_static("nosniff"),
            ),
            (
                HeaderName::from_static("cross-origin-resource-policy"),
                HeaderValue::from_static("same-origin"),
            ),
        ],
        bytes,
    )
        .into_response();
    if !picture {
        // any other original is for saving, never to show: an HTML or SVG file can't run as a page
        let headers = response.headers_mut();
        headers.insert(
            header::CONTENT_DISPOSITION,
            HeaderValue::from_static("attachment"),
        );
        headers.insert(
            header::CONTENT_SECURITY_POLICY,
            HeaderValue::from_static("sandbox"),
        );
    }
    response
}

/// The name a file is saved under, as the message that has it names it.
#[derive(Deserialize)]
struct SaveAs {
    #[serde(default)]
    name: String,
}

/// How much of a file is read at a time as it is sent.
const PIECE: usize = 64 << 10;

/// A stored file for the browser to save, a picture too, sent as it is read from the disk.
async fn download(
    State(app): State<Arc<App>>,
    Path(hash): Path<String>,
    Query(SaveAs { name }): Query<SaveAs>,
) -> Response {
    let opened = app
        .store
        .run(move |store| {
            let (mime, file) = store.open_attachment(&hash)?;
            let size = file.metadata()?.len();
            Ok((mime, file, size))
        })
        .await;
    let (mime, file, size) = match opened {
        Ok(opened) => opened,
        Err(error) => return failure(error),
    };
    save_file(&name, &mime, file, size)
}

/// A file of `size` bytes, for the browser to save as `name`, read as it is sent.
pub(crate) fn save_file(name: &str, mime: &str, file: std::fs::File, size: u64) -> Response {
    let pieces = futures_util::stream::try_unfold(
        tokio::fs::File::from_std(file),
        async |mut file| -> io::Result<_> {
            let mut piece = BytesMut::with_capacity(PIECE);
            let read = file.read_buf(&mut piece).await?;
            Ok((read > 0).then(|| (piece.freeze(), file)))
        },
    );
    let ascii: String = name
        .chars()
        .map(|c| match c {
            c if c.is_ascii_alphanumeric() || " .-_()".contains(c) => c,
            _ => '_',
        })
        .collect();
    let mut response = file_to_save(name, &ascii, mime, Body::from_stream(pieces));
    response
        .headers_mut()
        .insert(header::CONTENT_LENGTH, HeaderValue::from(size));
    response
}

/// What a conversation is exported as: `?as=markdown` or `?as=json`.
#[derive(Deserialize)]
struct ExportAs {
    #[serde(rename = "as")]
    format: ExportFormat,
}

/// A conversation's shown branch as one file to save (store/conversation_export.rs).
async fn export_conversation(
    State(app): State<Arc<App>>,
    Path(id): Path<String>,
    Query(ExportAs { format }): Query<ExportAs>,
) -> Response {
    let export = app
        .store
        .run(move |store| store.export_conversation(&id, format))
        .await;
    match export {
        Ok(export) => {
            let ascii = export.file_name.replace(|c: char| !c.is_ascii(), "_");
            file_to_save(&export.file_name, &ascii, format.mime(), export.text)
        }
        Err(error) => failure(error),
    }
}

/// What Nektar recognizes in a stored file, for the skill editor: `{"recognized": text}`, `{"warning":
/// text}` for a file meant as something it can't use, or `{}`. Only a ComfyUI workflow, so far.
async fn recognized(State(app): State<Arc<App>>, Path(hash): Path<String>) -> Response {
    let bytes = match app.store.run(move |store| store.attachment(&hash)).await {
        Ok((_, bytes)) => bytes,
        Err(error) => return failure(error),
    };
    let info = match app.comfy_address() {
        Some(base) => app
            .comfy
            .object_info(&base)
            .await
            .map_err(|_| "ComfyUI didn't answer"),
        None => Err("ComfyUI's address isn't set in Settings"),
    };
    let answer = match crate::comfy::recognize(&bytes, info.as_deref().map_err(|why| *why)) {
        None => json!({}),
        Some(Ok(slots)) => json!({"recognized": format!("ComfyUI workflow: {slots}")}),
        Some(Err(why)) => json!({"warning": why}),
    };
    reply(StatusCode::OK, answer)
}

async fn draft(State(app): State<Arc<App>>, Path(id): Path<String>) -> Response {
    result(app.store.run(move |store| store.draft(&id)).await)
}

/// No 409 while a reply is written: the user can go on writing the next message meanwhile.
async fn save_draft(
    State(app): State<Arc<App>>,
    Path(id): Path<String>,
    request: Request,
) -> Response {
    write(&app, request, move |store, draft: Draft| {
        store.save_draft(&id, draft)
    })
    .await
}

async fn delete_draft(State(app): State<Arc<App>>, Path(id): Path<String>) -> Response {
    saved(app.store.run(move |store| store.delete_draft(&id)).await)
}

async fn prompts(State(app): State<Arc<App>>) -> Response {
    result(app.store.run(Store::prompts).await)
}

async fn save_prompt(
    State(app): State<Arc<App>>,
    Path(id): Path<String>,
    request: Request,
) -> Response {
    write(&app, request, move |store, mut prompt: Prompt| {
        prompt.id = id;
        store.save_prompt(prompt)
    })
    .await
}

async fn delete_prompt(State(app): State<Arc<App>>, Path(id): Path<String>) -> Response {
    saved(app.store.run(move |store| store.delete_prompt(&id)).await)
}

async fn skills(State(app): State<Arc<App>>) -> Response {
    result(app.store.run(Store::all_skills).await)
}

async fn save_skill(
    State(app): State<Arc<App>>,
    Path(id): Path<String>,
    request: Request,
) -> Response {
    write(&app, request, move |store, mut skill: Skill| {
        skill.id = id;
        store.save_skill(skill)
    })
    .await
}

async fn delete_skill(State(app): State<Arc<App>>, Path(id): Path<String>) -> Response {
    saved(app.store.run(move |store| store.delete_skill(&id)).await)
}

async fn aliases(State(app): State<Arc<App>>) -> Response {
    result(app.store.run(Store::aliases).await)
}

/// A shortcut for a skill or a + menu item, as `{"alias": "web"}`; `null` or `""` clears it.
#[derive(Deserialize)]
struct AliasBody {
    alias: Option<String>,
}

async fn save_alias(
    State(app): State<Arc<App>>,
    Path(target): Path<String>,
    request: Request,
) -> Response {
    write(&app, request, move |store, body: AliasBody| {
        store.set_alias(&target, body.alias.as_deref())
    })
    .await
}

/// The apps a skill is offered to, by id, as `{"apps": [...]}`: these and no others.
#[derive(Deserialize)]
struct SkillAppsBody {
    apps: Vec<String>,
}

async fn save_skill_apps(
    State(app): State<Arc<App>>,
    Path(id): Path<String>,
    request: Request,
) -> Response {
    write(&app, request, move |store, body: SkillAppsBody| {
        store.set_skill_apps(&id, &body.apps)
    })
    .await
}

async fn client_apps(State(app): State<Arc<App>>) -> Response {
    result(app.store.run(Store::apps).await)
}

/// An app's name, as `{"name": "Loom"}`.
#[derive(Deserialize)]
struct AppNameBody {
    name: String,
}

/// An app with its key, the one time the key is sent: `{"app": {...}, "key": "nk_..."}`.
fn with_key(made: Result<(crate::store::ClientApp, String), Error>) -> Response {
    result(made.map(|(app, key)| json!({"app": app, "key": key})))
}

async fn add_client_app(State(app): State<Arc<App>>, request: Request) -> Response {
    let bytes = match json_body(request).await {
        Ok(bytes) => bytes,
        Err(response) => return response,
    };
    with_key(
        app.store
            .run(move |store| store.add_app(&parse::<AppNameBody>(&bytes)?.name))
            .await,
    )
}

async fn rename_client_app(
    State(app): State<Arc<App>>,
    Path(id): Path<String>,
    request: Request,
) -> Response {
    write(&app, request, move |store, body: AppNameBody| {
        store.rename_app(&id, &body.name)
    })
    .await
}

/// A new key for an app; the old one stops working.
async fn renew_client_key(State(app): State<Arc<App>>, Path(id): Path<String>) -> Response {
    with_key(app.store.run(move |store| store.renew_app_key(&id)).await)
}

async fn delete_client_app(State(app): State<Arc<App>>, Path(id): Path<String>) -> Response {
    saved(app.store.run(move |store| store.delete_app(&id)).await)
}

/// A skill and its files as one zip file to save (store/skill_export.rs).
async fn export_skill(State(app): State<Arc<App>>, Path(id): Path<String>) -> Response {
    let export = match app.store.run(move |store| store.export_skill(&id)).await {
        Ok(export) => export,
        Err(error) => return failure(error),
    };
    zip_file(&export.file_name, &export.ascii_file_name, export.bytes)
}

/// A zip file to save, under a name.
fn zip_file(file_name: &str, ascii_file_name: &str, bytes: Vec<u8>) -> Response {
    file_to_save(file_name, ascii_file_name, "application/zip", bytes)
}

/// A file to save, under a name (`ascii_file_name` for a client that can't take the other; no
/// name leaves it to the browser). It is never shown: an HTML or SVG file can't run as a page,
/// nor can another site's page show it or tell whether it is there.
fn file_to_save(
    file_name: &str,
    ascii_file_name: &str,
    mime: &str,
    body: impl Into<Body>,
) -> Response {
    let name = utf8_percent_encode(file_name, NON_ALPHANUMERIC);
    let disposition = if file_name.is_empty() {
        "attachment".to_owned()
    } else {
        format!("attachment; filename=\"{ascii_file_name}\"; filename*=UTF-8''{name}")
    };
    // printable ASCII without quotes: always a header's value
    let disposition = HeaderValue::from_str(&disposition)
        .unwrap_or_else(|_| HeaderValue::from_static("attachment"));
    let mime = HeaderValue::from_str(mime)
        .unwrap_or_else(|_| HeaderValue::from_static("application/octet-stream"));
    (
        StatusCode::OK,
        [
            (header::CONTENT_TYPE, mime),
            (header::CONTENT_DISPOSITION, disposition),
            (header::CACHE_CONTROL, HeaderValue::from_static("no-store")),
            (
                header::X_CONTENT_TYPE_OPTIONS,
                HeaderValue::from_static("nosniff"),
            ),
            (
                header::CONTENT_SECURITY_POLICY,
                HeaderValue::from_static("sandbox"),
            ),
            (
                HeaderName::from_static("cross-origin-resource-policy"),
                HeaderValue::from_static("same-origin"),
            ),
        ],
        body.into(),
    )
        .into_response()
}

/// A skill from a zip file an export made, saved as a new skill: the skill as saved.
async fn import_skill(State(app): State<Arc<App>>, request: Request) -> Response {
    let zip = match zip_body(request, MAX_SKILL_ZIP, "a skill").await {
        Ok(zip) => zip,
        Err(refused) => return refused,
    };
    result(app.store.run(move |store| store.import_skill(&zip)).await)
}

/// A request's zip file, or the answer that it has none or it is larger than `most` bytes.
async fn zip_body(
    request: Request,
    most: usize,
    what: &str,
) -> Result<axum::body::Bytes, Response> {
    let is_zip = request
        .headers()
        .get(header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .is_some_and(|v| v.split(';').next() == Some("application/zip"));
    if !is_zip {
        return Err(reply(
            StatusCode::UNSUPPORTED_MEDIA_TYPE,
            json!({"error": "Expected a zip file."}),
        ));
    }
    to_bytes(request.into_body(), most).await.map_err(|_| {
        reply(
            StatusCode::PAYLOAD_TOO_LARGE,
            json!({"error": format!("The zip file is too large for {what}.")}),
        )
    })
}

/// Settings' limits on documents, as the store has them now.
fn document_limits(store: &Store) -> Result<DocumentLimits, Error> {
    Ok(DocumentLimits::from_settings(&store.settings()?))
}

async fn documents(State(app): State<Arc<App>>) -> Response {
    result(app.store.run(Store::documents).await)
}

async fn document(State(app): State<Arc<App>>, Path(id): Path<String>) -> Response {
    result(app.store.run(move |store| store.document(&id)).await)
}

/// Saves a document, new or edited: the document as saved.
async fn save_document(
    State(app): State<Arc<App>>,
    Path(id): Path<String>,
    request: Request,
) -> Response {
    let bytes = match json_body(request).await {
        Ok(bytes) => bytes,
        Err(response) => return response,
    };
    result(
        app.store
            .run(move |store| {
                let edit: DocumentEdit = parse(&bytes)?;
                store.save_document(&id, edit, document_limits(store)?)
            })
            .await,
    )
}

async fn delete_document(State(app): State<Arc<App>>, Path(id): Path<String>) -> Response {
    saved(app.store.run(move |store| store.delete_document(&id)).await)
}

async fn document_versions(State(app): State<Arc<App>>, Path(id): Path<String>) -> Response {
    result(
        app.store
            .run(move |store| store.document_versions(&id))
            .await,
    )
}

#[derive(Deserialize)]
struct Restore {
    version: i64,
}

/// Brings back an earlier version of a document as its newest: the document as it is then.
async fn restore_document(
    State(app): State<Arc<App>>,
    Path(id): Path<String>,
    request: Request,
) -> Response {
    let bytes = match json_body(request).await {
        Ok(bytes) => bytes,
        Err(response) => return response,
    };
    result(
        app.store
            .run(move |store| {
                let Restore { version } = parse(&bytes)?;
                store.restore_document(&id, version)
            })
            .await,
    )
}

/// The proposals of the model's that wait for the user, oldest first (store/proposals.rs).
async fn proposals(State(app): State<Arc<App>>) -> Response {
    result(app.store.run(|store| store.proposals(true)).await)
}

/// A proposal, with the version it was made from and the version in use now.
async fn proposal(State(app): State<Arc<App>>, Path(id): Path<String>) -> Response {
    result(app.store.run(move |store| store.proposal(&id)).await)
}

/// What the user approves: the proposal as it is, or as they edited it.
#[derive(Deserialize, Default)]
struct Approval {
    document: Option<Value>,
    #[serde(default)]
    files: Vec<DocumentFile>,
}

/// Approves a proposal, as it is or as the user edited it: the proposal as settled, and the
/// document as saved.
async fn approve_proposal(
    State(app): State<Arc<App>>,
    Path(id): Path<String>,
    request: Request,
) -> Response {
    let bytes = match json_body(request).await {
        Ok(bytes) => bytes,
        Err(response) => return response,
    };
    result(
        app.store
            .run(move |store| {
                let approval: Approval = if bytes.is_empty() {
                    Approval::default()
                } else {
                    parse(&bytes)?
                };
                let edited = approval.document.map(|document| (document, approval.files));
                let (proposal, document) =
                    store.approve_proposal(&id, edited, document_limits(store)?)?;
                Ok(json!({"proposal": proposal, "document": document}))
            })
            .await,
    )
}

/// Rejects a proposal: the proposal as settled.
async fn reject_proposal(State(app): State<Arc<App>>, Path(id): Path<String>) -> Response {
    result(app.store.run(move |store| store.reject_proposal(&id)).await)
}

/// A type's documents and their files as one zip file to save (store/document_export.rs).
async fn export_documents(
    State(app): State<Arc<App>>,
    Path(document_type): Path<String>,
) -> Response {
    let export = app
        .store
        .run(move |store| store.export_documents(&document_type))
        .await;
    match export {
        // a type's name is ASCII already
        Ok(export) => zip_file(&export.file_name, &export.file_name, export.bytes),
        Err(error) => failure(error),
    }
}

/// The documents of a zip file an export made: what was added, and what updated.
async fn import_documents(State(app): State<Arc<App>>, request: Request) -> Response {
    let zip = match zip_body(request, MOST_ZIP_BYTES, "Nektar's documents").await {
        Ok(zip) => zip,
        Err(refused) => return refused,
    };
    result(
        app.store
            .run(move |store| store.import_documents(&zip, document_limits(store)?))
            .await,
    )
}

/// `?again=true`: measures the folders anew, else they're as last measured, unless that's
/// longer ago than [`crate::disk_use::FRESH_FOR`].
#[derive(Deserialize)]
struct DiskUseQuery {
    #[serde(default)]
    again: bool,
}

/// Settings' "Disk use": how much Nektar keeps, by kind, and each chat.
async fn disk_use(State(app): State<Arc<App>>, Query(query): Query<DiskUseQuery>) -> Response {
    let data = app.config.data_dir.clone();
    let (measured, folders) = app
        .disk_use
        .folders(
            data.clone(),
            app.config.llama_store.clone(),
            crate::store::now_ms(),
            query.again,
        )
        .await;
    result(
        app.store
            .run(Store::chats_stored)
            .await
            .map(|stored| crate::disk_use::disk_use(&data, measured, &folders, stored)),
    )
}

async fn settings(State(app): State<Arc<App>>) -> Response {
    result(app.store.run(Store::settings).await)
}

async fn save_settings(State(app): State<Arc<App>>, request: Request) -> Response {
    write(&app, request, Store::save_settings).await
}

/// The settings a page changed, each with its whole new value; the others stay as they are stored.
async fn merge_settings(State(app): State<Arc<App>>, request: Request) -> Response {
    write(&app, request, Store::merge_settings).await
}
