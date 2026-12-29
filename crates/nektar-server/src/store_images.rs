//! Replaces page attachment addresses with data URLs before asking a model to read them.

use std::collections::HashMap;

use axum::http::StatusCode;
use base64::{Engine as _, engine::general_purpose::STANDARD};
use serde_json::{Map, Value};

use crate::App;
use crate::downloads::ModelError;
use crate::store::Error;

const PREFIX: &str = "/store/attachments/";

fn image_urls(messages: &mut [Value]) -> impl Iterator<Item = &mut Value> {
    messages
        .iter_mut()
        .filter_map(|message| message.get_mut("content")?.as_array_mut())
        .flatten()
        .filter(|part| part["type"] == "image_url")
        .filter_map(|part| part.get_mut("image_url")?.get_mut("url"))
}

/// Whether a request names pictures by their address in the store.
pub fn names_stored(request: &Map<String, Value>) -> bool {
    request
        .get("messages")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|message| message.get("content")?.as_array())
        .flatten()
        .filter(|part| part["type"] == "image_url")
        .any(|part| {
            part["image_url"]["url"]
                .as_str()
                .is_some_and(|url| url.starts_with(PREFIX))
        })
}

/// The request with the store's pictures in it, each as its data, `budget` bytes of them at
/// most. Who may name them is for the caller to check: this reads what it's asked.
pub async fn expand(
    app: &App,
    request: Map<String, Value>,
    budget: usize,
) -> Result<Map<String, Value>, ModelError> {
    if !names_stored(&request) {
        return Ok(request);
    }
    let mut request = request;
    app.store
        .run(move |store| {
            let messages = request["messages"]
                .as_array_mut()
                .expect("messages is an array");
            let mut data = HashMap::<String, String>::new();
            let mut budget = budget;
            for url in image_urls(messages) {
                let Some(hash) = url.as_str().and_then(|url| url.strip_prefix(PREFIX)) else {
                    continue;
                };
                if !data.contains_key(hash) {
                    // the preview: a model reads a picture at about a thousand pixels, and
                    // ComfyUI's are megabytes, sent again with each later message
                    let (mime, bytes) = store.preview(hash)?;
                    data.insert(
                        hash.to_owned(),
                        format!("data:{mime};base64,{}", STANDARD.encode(bytes)),
                    );
                }
                let image = &data[hash];
                budget = budget
                    .checked_sub(image.len())
                    .ok_or(Error::Invalid("Chat pictures are too large."))?;
                *url = Value::String(image.clone());
            }
            Ok(request)
        })
        .await
        .map_err(|error| {
            let status = match error {
                Error::Internal(_) => StatusCode::INTERNAL_SERVER_ERROR,
                _ => StatusCode::BAD_REQUEST,
            };
            let message = if status == StatusCode::INTERNAL_SERVER_ERROR {
                tracing::warn!("reading chat pictures: {error}");
                "The data store could not read the chat pictures.".to_owned()
            } else {
                error.to_string()
            };
            ModelError::new(status, message)
        })
}
