//! Replaces page attachment addresses with data URLs before asking a model to read them.

use std::collections::HashMap;
use std::net::SocketAddr;

use axum::http::{HeaderMap, StatusCode};
use axum::response::Response;
use base64::{Engine as _, engine::general_purpose::STANDARD};
use serde_json::{Map, Value};

use crate::App;
use crate::guards::{has_page_header, is_from_page, not_from_page};
use crate::json;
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

pub async fn expand(
    app: &App,
    headers: &HeaderMap,
    peer: SocketAddr,
    mut request: Map<String, Value>,
    budget: usize,
) -> Result<Map<String, Value>, Box<Response>> {
    let Some(messages) = request.get_mut("messages").and_then(Value::as_array_mut) else {
        return Ok(request);
    };
    if !image_urls(messages).any(|url| url.as_str().is_some_and(|url| url.starts_with(PREFIX))) {
        return Ok(request);
    }
    if !is_from_page(app, headers, peer) || !has_page_header(headers) {
        return Err(Box::new(not_from_page()));
    }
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
                eprintln!("nektar: reading chat pictures: {error}");
                "The data store could not read the chat pictures.".to_owned()
            } else {
                error.to_string()
            };
            Box::new(json::error(status, message))
        })
}
