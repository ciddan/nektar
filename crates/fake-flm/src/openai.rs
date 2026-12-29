//! A stand-in for an OpenAI-compatible API elsewhere, for tests and for working on the page
//! without an account. Like OpenRouter's, its routes are under `/api/v1`:
//!
//! - `GET /api/v1/models`: [`OPENAI_MODELS`], in the shapes OpenAI's and OpenRouter's lists give
//! - `POST /api/v1/chat/completions`: streamed content, a finish chunk, and usage when
//!   `stream_options.include_usage` asks for it; or one JSON reply when `stream` is false
//!
//! Every request needs `Authorization: Bearer` [`OPENAI_KEY`], or it is refused as OpenAI
//! refuses one. "reasoner-fake" refuses `temperature`, as OpenAI's reasoning models do, and
//! "gpt-fake" the sampling fields OpenAI doesn't have (`top_k`, `min_p`, `repetition_penalty`),
//! as OpenAI does. Each chat request is kept, with its headers.

use axum::Router;
use axum::body::Body;
use axum::http::{HeaderMap, StatusCode, header};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use bytes::Bytes;
use serde_json::{Map, Value, json};

use crate::serve::{Record, Served, serve};

/// The key it takes.
pub const OPENAI_KEY: &str = "sk-fake-key";

/// The models it lists: gpt-fake as OpenAI lists a model (no context, nothing about pictures),
/// vision-fake as OpenRouter does (a context, and pictures among its inputs), reasoner-fake,
/// which refuses `temperature`, and an embedding model, which can't chat.
pub const OPENAI_MODELS: [&str; 4] = [
    "gpt-fake",
    "vision-fake",
    "reasoner-fake",
    "text-embedding-fake",
];

/// The reply's words.
pub const OPENAI_REPLY: [&str; 3] = ["Hello", " from", " far away"];

/// Where it is asked for replies.
const CHAT: &str = "/api/v1/chat/completions";

/// The stand-in, answering in the background until dropped.
pub struct FakeOpenAi {
    requests: Record,
    served: Served,
}

impl FakeOpenAi {
    /// Starts on `port` (0: a free one).
    pub async fn start(port: u16) -> std::io::Result<Self> {
        let requests = Record::default();
        let app = Router::new()
            .route("/api/v1/models", get(list))
            .route(CHAT, post(chat))
            .fallback(|| async {
                let error =
                    json!({"error": {"message": "Not found", "type": "invalid_request_error"}});
                (StatusCode::NOT_FOUND, axum::Json(error))
            });
        let served = serve(port, requests.of(app)).await?;
        Ok(Self { requests, served })
    }

    /// Its address, as its documentation would give it.
    pub fn url(&self) -> String {
        format!("{}/api/v1", self.served.url())
    }

    /// The chat requests received, in order.
    pub fn requests(&self) -> Vec<Value> {
        self.requests.posted(CHAT, |_, body| body.clone())
    }

    /// The headers of the chat requests received, by name, in order.
    pub fn headers(&self) -> Vec<Map<String, Value>> {
        self.requests.posted(CHAT, |asked, _| {
            let named = asked.headers.iter();
            named
                .map(|(name, value)| (name.to_string(), json!(value.to_str().unwrap_or_default())))
                .collect()
        })
    }
}

fn error(status: StatusCode, message: &str, param: Option<&str>, code: &str) -> Response {
    let error = json!({"error": {"message": message, "type": "invalid_request_error",
                                 "param": param, "code": code}});
    (status, axum::Json(error)).into_response()
}

/// The 401 for a request without the key, as OpenAI words it.
fn without_key(headers: &HeaderMap) -> Option<Response> {
    let given = headers
        .get(header::AUTHORIZATION)
        .and_then(|v| v.to_str().ok())
        .unwrap_or_default();
    (given != format!("Bearer {OPENAI_KEY}")).then(|| {
        error(
            StatusCode::UNAUTHORIZED,
            "Incorrect API key provided.",
            None,
            "invalid_api_key",
        )
    })
}

async fn list(headers: HeaderMap) -> Response {
    if let Some(refusal) = without_key(&headers) {
        return refusal;
    }
    let models: Vec<Value> = OPENAI_MODELS
        .iter()
        .map(|id| match *id {
            "vision-fake" => json!({
                "id": id, "name": "Vision Fake", "context_length": 200000,
                "architecture": {"input_modalities": ["text", "image"], "output_modalities": ["text"]},
            }),
            _ => json!({"id": id, "object": "model", "created": 1786000000, "owned_by": "system"}),
        })
        .collect();
    axum::Json(json!({"object": "list", "data": models})).into_response()
}

async fn chat(headers: HeaderMap, body: Bytes) -> Response {
    let Ok(request) = serde_json::from_slice::<Value>(&body) else {
        return error(
            StatusCode::BAD_REQUEST,
            "We could not parse the JSON body.",
            None,
            "bad_json",
        );
    };
    if let Some(refusal) = without_key(&headers) {
        return refusal;
    }
    let model = request["model"].as_str().unwrap_or_default().to_owned();
    if !OPENAI_MODELS.contains(&model.as_str()) || model.contains("embedding") {
        let message =
            format!("The model `{model}` does not exist or you do not have access to it.");
        return error(StatusCode::NOT_FOUND, &message, None, "model_not_found");
    }
    if model == "reasoner-fake" && request.get("temperature").is_some() {
        return error(
            StatusCode::BAD_REQUEST,
            "Unsupported value: 'temperature' does not support 0.7 with this model. Only the default (1) value is supported.",
            Some("temperature"),
            "unsupported_value",
        );
    }
    if model == "reasoner-fake" && request["reasoning_effort"] == "none" {
        return error(
            StatusCode::BAD_REQUEST,
            "Unsupported value: 'reasoning_effort' does not support 'none' with this model. Supported values are: 'low', 'medium', and 'high'.",
            Some("reasoning_effort"),
            "unsupported_value",
        );
    }
    if model == "gpt-fake"
        && let Some(field) = ["top_k", "min_p", "repetition_penalty", "reasoning_effort"]
            .into_iter()
            .find(|field| request.get(field).is_some())
    {
        return error(
            StatusCode::BAD_REQUEST,
            &format!("Unrecognized request argument supplied: {field}"),
            None,
            "invalid_request_error",
        );
    }
    let usage = json!({"prompt_tokens": 20, "completion_tokens": 3, "total_tokens": 23});
    if request["stream"] != true {
        return axum::Json(json!({
            "id": "chatcmpl-far", "object": "chat.completion", "model": model,
            "choices": [{"index": 0, "finish_reason": "stop",
                         "message": {"role": "assistant", "content": OPENAI_REPLY.concat()}}],
            "usage": usage,
        }))
        .into_response();
    }
    let chunk = |delta: Value, finish: Value| {
        json!({"id": "chatcmpl-far", "object": "chat.completion.chunk", "model": model,
               "choices": [{"index": 0, "delta": delta, "finish_reason": finish}]})
    };
    let mut data = vec![chunk(
        json!({"role": "assistant", "content": ""}),
        Value::Null,
    )];
    for word in OPENAI_REPLY {
        data.push(chunk(json!({"content": word}), Value::Null));
    }
    data.push(chunk(json!({}), json!("stop")));
    if request.pointer("/stream_options/include_usage") == Some(&json!(true)) {
        data.push(
            json!({"id": "chatcmpl-far", "object": "chat.completion.chunk", "model": model,
                         "choices": [], "usage": usage}),
        );
    }
    let mut events: Vec<String> = data.iter().map(|d| format!("data: {d}\n\n")).collect();
    events.push("data: [DONE]\n\n".to_owned());
    let stream = futures_util::stream::iter(
        events
            .into_iter()
            .map(|e| Ok::<_, std::convert::Infallible>(Bytes::from(e))),
    );
    (
        [(header::CONTENT_TYPE, "text/event-stream")],
        Body::from_stream(stream),
    )
        .into_response()
}
