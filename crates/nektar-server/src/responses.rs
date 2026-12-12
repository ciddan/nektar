//! The Responses API (`POST /v1/responses`, the only one Codex speaks since it dropped
//! `wire_api = "chat"`) over FLM's chat completions: the request translated into a chat request,
//! the chat stream translated back into Responses events.
//!
//! Text, reasoning and function calls. Codex's freeform tools (type "custom", apply_patch's
//! grammar) go to the model as a function of one string argument, "input", and come back as
//! custom_tool_call items; hosted tools (web search, image generation) are left out. Reasoning
//! items Codex sends back are not part of a chat history and are dropped.
//!
//! As with the chat, when Codex goes away the server drops the reply, which drops FLM's, and FLM
//! stops.

use std::collections::{BTreeMap, HashSet};
use std::net::SocketAddr;
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

use axum::body::{Body, to_bytes};
use axum::extract::{ConnectInfo, Request, State};
use axum::http::{HeaderMap, HeaderValue, Method, StatusCode, header};
use axum::response::Response;
use bytes::Bytes;
use futures_util::{Stream, StreamExt};
use serde_json::{Map, Value, json};

use crate::guards::session_auth;
use crate::json::{is_truthy, reply};
use crate::upstream::describe;
use crate::{App, random_hex};

const MAX_BODY: usize = 32 << 20;

/// The finish reasons a chat stream may end a choice with.
const FINISH_REASONS: [&str; 5] = [
    "stop",
    "length",
    "tool_calls",
    "function_call",
    "content_filter",
];

/// A request's body as JSON, or the refusal of one that is missing, too large or not JSON.
async fn read_request(body: Body) -> Result<Value, Response> {
    let raw = match to_bytes(body, MAX_BODY).await {
        Ok(raw) if !raw.is_empty() => raw,
        Ok(_) => {
            return Err(error(
                StatusCode::BAD_REQUEST,
                "request body missing or too large",
            ));
        }
        Err(_) => {
            return Err(error(
                StatusCode::PAYLOAD_TOO_LARGE,
                "request body missing or too large",
            ));
        }
    };
    serde_json::from_slice(&raw).map_err(|e| {
        error(
            StatusCode::BAD_REQUEST,
            format!("not a Responses request: {e}"),
        )
    })
}

pub async fn responses(
    State(app): State<Arc<App>>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    request: Request,
) -> Response {
    let (parts, body) = request.into_parts();
    let body = match read_request(body).await {
        Ok(body) => body,
        Err(refusal) => return refusal,
    };
    let (chat, custom) = match to_chat(&body) {
        Ok(translated) => translated,
        Err(e) => {
            return error(
                StatusCode::BAD_REQUEST,
                format!("not a Responses request: {e}"),
            );
        }
    };
    let admitted = match app.removal.admit(chat["model"].as_str()) {
        Ok(admitted) => admitted,
        Err(refusal) => return error(refusal.status, refusal.message),
    };
    let runner = app.runner_for(chat["model"].as_str()).await;
    let mut chat = chat;
    let model = chat["model"].as_str().unwrap_or_default().to_owned();
    if let Value::Object(fields) = &mut chat {
        app.sampling.of(&model).fill(fields, runner);
    }
    // the reply's share of the GPU goes with the admission, as long as the reply
    let share = match app.prepare(runner, chat["model"].as_str()).await {
        Ok((_, share)) => share,
        Err(why) => return error(StatusCode::BAD_GATEWAY, why),
    };
    let admitted = (admitted, share);
    let upstream = app.upstream_for(runner);

    // Only the request's own key, or the page's: none of Codex's other headers.
    let mut headers = HeaderMap::new();
    headers.insert(
        header::CONTENT_TYPE,
        HeaderValue::from_static("application/json"),
    );
    if let Some(key) = parts.headers.get(header::AUTHORIZATION) {
        headers.insert(header::AUTHORIZATION, key.clone());
    }
    let auth = session_auth(&app, &parts.headers, peer);
    let chat_body = Bytes::from(serde_json::to_vec(&chat).expect("JSON serializes"));
    let upstream = match upstream
        .send(
            Method::POST,
            "/v1/chat/completions",
            &headers,
            chat_body,
            auth,
        )
        .await
    {
        Ok(upstream) => upstream,
        Err(e) => {
            return error(
                StatusCode::BAD_GATEWAY,
                app.upstream_for(runner).unreachable_message(e),
            );
        }
    };
    if upstream.status() != StatusCode::OK {
        let status = upstream.status();
        let text = upstream.text().await.unwrap_or_default();
        return error(status, text.chars().take(2000).collect::<String>());
    }

    let model = match body.get("model") {
        Some(model) if is_truthy(model) => model.clone(),
        _ => json!("nektar"),
    };
    let translation = Translation::new(Events::new(model, custom));
    if is_truthy(body.get("stream").unwrap_or(&Value::Null)) {
        // The admission lasts as long as the stream.
        let stream = translate_stream(upstream.bytes_stream(), translation, admitted);
        let mut response = Response::new(Body::from_stream(stream));
        let headers = response.headers_mut();
        headers.insert(
            header::CONTENT_TYPE,
            HeaderValue::from_static("text/event-stream"),
        );
        headers.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
        response
    } else {
        let mut translation = translation;
        let mut pieces = Box::pin(upstream.bytes_stream());
        let mut ignored = String::new();
        let outcome = loop {
            match pieces.next().await {
                Some(Ok(piece)) => match translation.feed(&piece, &mut ignored) {
                    Ok(()) if translation.done => break None,
                    Ok(()) => {}
                    Err(e) => break Some(e),
                },
                Some(Err(e)) => break Some(describe(&e)),
                None => break None,
            }
        };
        translation.end(outcome);
        reply(StatusCode::OK, translation.events.response("completed"))
    }
}

/// `{"error": {"message", "type"}}`, as OpenAI's API answers.
fn error(status: StatusCode, message: impl Into<String>) -> Response {
    let kind = if status.is_server_error() {
        "server_error"
    } else {
        "invalid_request_error"
    };
    reply(
        status,
        json!({"error": {"message": message.into(), "type": kind}}),
    )
}

/// FLM's chat stream as Responses events, sent as they come.
fn translate_stream<A: Send + 'static>(
    upstream: impl Stream<Item = reqwest::Result<Bytes>> + Send + 'static,
    mut translation: Translation,
    admitted: A,
) -> impl Stream<Item = std::io::Result<Bytes>> + Send + 'static {
    let start = translation.events.start();
    let state = Some((Box::pin(upstream), translation, admitted));
    let rest = futures_util::stream::unfold(state, |state| async move {
        let (mut upstream, mut translation, admitted) = state?;
        let mut out = String::new();
        loop {
            let ended = match upstream.next().await {
                Some(Ok(piece)) => match translation.feed(&piece, &mut out) {
                    Ok(()) if translation.done => Some(None),
                    Ok(()) => None,
                    Err(e) => Some(Some(e)),
                },
                Some(Err(e)) => Some(Some(describe(&e))),
                None => Some(None),
            };
            if let Some(failure) = ended {
                out += &translation.end(failure);
                return Some((Ok(Bytes::from(out)), None));
            }
            if !out.is_empty() {
                return Some((
                    Ok(Bytes::from(out)),
                    Some((upstream, translation, admitted)),
                ));
            }
        }
    });
    futures_util::stream::once(async move { Ok(Bytes::from(start)) }).chain(rest)
}

// ------------------------------------------------------------------ the request

/// The text of a message's content: a string, or the text parts of a list.
fn text_of(content: &Value) -> String {
    const TEXT_PARTS: [&str; 5] = [
        "input_text",
        "output_text",
        "text",
        "summary_text",
        "reasoning_text",
    ];
    match content {
        Value::String(text) => text.clone(),
        Value::Array(parts) => parts
            .iter()
            .filter_map(|part| match part {
                Value::String(text) => Some(text.as_str()),
                Value::Object(part) if TEXT_PARTS.contains(&part.get("type")?.as_str()?) => {
                    Some(part.get("text").and_then(Value::as_str).unwrap_or(""))
                }
                _ => None,
            })
            .collect(),
        Value::Null => String::new(),
        other => other.to_string(),
    }
}

/// A user message's content: its text, or text and image parts when it has pictures.
fn user_content(content: &Value) -> Value {
    if let Value::String(text) = content {
        return json!(text);
    }
    let mut parts = Vec::new();
    let mut has_image = false;
    for part in content.as_array().into_iter().flatten() {
        match part["type"].as_str() {
            Some("input_text" | "output_text" | "text") => {
                parts.push(json!({"type": "text", "text": part["text"].as_str().unwrap_or("")}));
            }
            Some("input_image") => {
                let url = match &part["image_url"] {
                    Value::String(url) => Some(url.as_str()),
                    other => other["url"].as_str(),
                };
                if let Some(url) = url.filter(|u| !u.is_empty()) {
                    parts.push(json!({"type": "image_url", "image_url": {"url": url}}));
                    has_image = true;
                }
            }
            _ => {}
        }
    }
    if has_image {
        Value::Array(parts)
    } else {
        json!(
            parts
                .iter()
                .filter_map(|p| p["text"].as_str())
                .collect::<String>()
        )
    }
}

/// A Responses request as a chat request, and the names of its freeform tools.
pub fn to_chat(body: &Value) -> Result<(Value, HashSet<String>), String> {
    let body = body.as_object().ok_or("the body is not a JSON object")?;
    let field = |name: &str| body.get(name).unwrap_or(&Value::Null);
    let (tools, custom) = chat_tools(field("tools"));
    let mut messages: Vec<Value> = Vec::new();
    if is_truthy(field("instructions")) {
        messages.push(json!({"role": "system", "content": field("instructions")}));
    }
    messages.extend(input_messages(field("input")));
    let chat_messages = with_one_system_message(messages);

    let mut chat = json!({
        "model": field("model"), "messages": chat_messages, "stream": true,
        "stream_options": {"include_usage": true},
    });
    if !tools.is_empty() {
        chat["tools"] = Value::Array(tools);
    }
    match field("tool_choice") {
        Value::String(choice) if matches!(choice.as_str(), "auto" | "none" | "required") => {
            chat["tool_choice"] = json!(choice);
        }
        choice @ Value::Object(_)
            if matches!(choice["type"].as_str(), Some("function" | "custom"))
                && is_truthy(&choice["name"]) =>
        {
            chat["tool_choice"] = json!({"type": "function", "function": {"name": choice["name"]}});
        }
        _ => {}
    }
    if !field("parallel_tool_calls").is_null() {
        chat["parallel_tool_calls"] = json!(is_truthy(field("parallel_tool_calls")));
    }
    let effort = &field("reasoning")["effort"];
    if !effort.is_null() {
        chat["reasoning_effort"] = effort.clone();
    }
    let format = &field("text")["format"];
    if format.get("type").and_then(Value::as_str) == Some("json_schema") {
        let schema: Map<String, Value> = format
            .as_object()
            .into_iter()
            .flatten()
            .filter(|(k, _)| *k != "type")
            .map(|(k, v)| (k.clone(), v.clone()))
            .collect();
        chat["response_format"] = json!({"type": "json_schema", "json_schema": schema});
    } else if !format.is_null() {
        chat["response_format"] = format.clone();
    }
    for (from, to) in [
        ("max_output_tokens", "max_tokens"),
        ("temperature", "temperature"),
        ("top_p", "top_p"),
    ] {
        if !field(from).is_null() {
            chat[to] = field(from).clone();
        }
    }
    Ok((chat, custom))
}

/// A request's tools as chat tools, and the names of the freeform ones: a freeform tool becomes
/// a function that takes its whole input as one string, with its grammar in the description.
fn chat_tools(given: &Value) -> (Vec<Value>, HashSet<String>) {
    let mut tools = Vec::new();
    let mut custom = HashSet::new();
    for tool in given.as_array().into_iter().flatten() {
        let Some(name) = tool["name"].as_str().filter(|n| !n.is_empty()) else {
            continue;
        };
        let description = tool["description"].as_str().unwrap_or("");
        match tool["type"].as_str() {
            Some("function") => {
                let parameters = match &tool["parameters"] {
                    p if is_truthy(p) => p.clone(),
                    _ => json!({"type": "object", "properties": {}}),
                };
                tools.push(json!({"type": "function", "function": {
                    "name": name, "description": description, "parameters": parameters,
                }}));
            }
            Some("custom") => {
                custom.insert(name.to_owned());
                let mut description = description.to_owned();
                let format = &tool["format"];
                if format["type"] == "grammar" && is_truthy(&format["definition"]) {
                    let syntax = format["syntax"]
                        .as_str()
                        .filter(|s| !s.is_empty())
                        .unwrap_or("lark");
                    let definition = match &format["definition"] {
                        Value::String(text) => text.clone(),
                        other => other.to_string(),
                    };
                    description +=
                        &format!("\n\nThe input follows this grammar ({syntax}):\n{definition}");
                }
                tools.push(json!({"type": "function", "function": {
                    "name": name, "description": description, "parameters": {
                        "type": "object",
                        "properties": {"input": {"type": "string", "description": "the tool's whole input, as the grammar says"}},
                        "required": ["input"],
                    },
                }}));
            }
            _ => {}
        }
    }
    (tools, custom)
}

/// A request's input as chat messages: its messages, and its tool calls and their outputs,
/// consecutive calls joined into one assistant message.
fn input_messages(input: &Value) -> Vec<Value> {
    let mut messages: Vec<Value> = Vec::new();
    let input = match input {
        Value::String(text) => vec![json!({"type": "message", "role": "user", "content": text})],
        Value::Array(items) => items.clone(),
        _ => Vec::new(),
    };
    // The assistant message that consecutive calls join, by its index in `messages`.
    let mut assistant: Option<usize> = None;
    for item in &input {
        let Some(item) = item.as_object() else {
            continue;
        };
        let get = |name: &str| item.get(name).unwrap_or(&Value::Null);
        let kind = match get("type").as_str() {
            Some(kind) if !kind.is_empty() => kind,
            _ if item.contains_key("role") => "message",
            _ => "",
        };
        match kind {
            "message" => {
                let role = match get("role").as_str() {
                    Some("developer") => "system",
                    Some(role) if !role.is_empty() => role,
                    _ => "user",
                };
                let content = if role == "user" {
                    user_content(get("content"))
                } else {
                    json!(text_of(get("content")))
                };
                assistant = (role == "assistant").then_some(messages.len());
                messages.push(json!({"role": role, "content": content}));
            }
            "function_call" | "custom_tool_call" => {
                let arguments = if kind == "function_call" {
                    match get("arguments") {
                        Value::String(text) if !text.is_empty() => text.clone(),
                        Value::String(_) | Value::Null => "{}".to_owned(),
                        other => other.to_string(),
                    }
                } else {
                    let input = match get("input") {
                        Value::String(text) => text.as_str(),
                        _ => "",
                    };
                    json!({"input": input}).to_string()
                };
                let id = [get("call_id"), get("id")]
                    .into_iter()
                    .find_map(|id| id.as_str().filter(|id| !id.is_empty()).map(str::to_owned))
                    .unwrap_or_else(|| format!("call_{}", random_hex(12)));
                let index = *assistant.get_or_insert_with(|| {
                    messages.push(json!({"role": "assistant", "content": null}));
                    messages.len() - 1
                });
                let call = json!({"id": id, "type": "function", "function": {
                    "name": get("name").as_str().unwrap_or(""), "arguments": arguments,
                }});
                let message = messages[index].as_object_mut().expect("a message");
                match message.entry("tool_calls").or_insert_with(|| json!([])) {
                    Value::Array(calls) => calls.push(call),
                    _ => unreachable!("tool_calls is always a list"),
                }
            }
            "function_call_output" | "custom_tool_call_output" => {
                assistant = None;
                let output = match get("output") {
                    Value::String(text) => text.clone(),
                    other => text_of(other),
                };
                messages.push(json!({"role": "tool", "tool_call_id": get("call_id").as_str().unwrap_or(""), "content": output}));
            }
            _ => {}
        }
    }
    messages
}

/// The chat templates take one system message, first: the instructions and the developer
/// messages ahead of the conversation joined into it, a later one as the user's.
fn with_one_system_message(messages: Vec<Value>) -> Vec<Value> {
    let mut head = Vec::new();
    let mut rest = Vec::new();
    let mut started = false;
    for mut message in messages {
        if message["role"] == "system" && !started {
            head.push(match &message["content"] {
                Value::String(text) => text.clone(),
                other => text_of(other),
            });
        } else if message["role"] == "system" {
            message["role"] = json!("user");
            rest.push(message);
        } else {
            started = true;
            rest.push(message);
        }
    }
    let mut chat_messages = Vec::new();
    if !head.is_empty() {
        let joined: Vec<&str> = head
            .iter()
            .map(String::as_str)
            .filter(|t| !t.is_empty())
            .collect();
        chat_messages.push(json!({"role": "system", "content": joined.join("\n\n")}));
    }
    chat_messages.extend(rest);
    chat_messages
}

// ------------------------------------------------------------------ the reply

/// Reads a chat stream's pieces, as they come, into Responses events.
struct Translation {
    events: Events,
    lines: SseLines,
    /// FLM sent `[DONE]`
    done: bool,
    /// a choice ended with a finish reason
    finished: bool,
}

impl Translation {
    fn new(events: Events) -> Self {
        Self {
            events,
            lines: SseLines::default(),
            done: false,
            finished: false,
        }
    }

    /// Adds a piece of FLM's reply, and the events it makes to `out`. An error ends the response
    /// as failed.
    fn feed(&mut self, piece: &[u8], out: &mut String) -> Result<(), String> {
        for data in self.lines.feed(piece) {
            if data.trim_ascii() == b"[DONE]" {
                self.done = true;
                return Ok(());
            }
            let chunk: Value = serde_json::from_slice(&data).map_err(|e| e.to_string())?;
            self.finished |= check_chunk(&chunk)?;
            *out += &self.events.chunk(&chunk);
        }
        Ok(())
    }

    /// The last events: the open items closed, and the response completed, or failed with
    /// `failure`, or failed because the stream stopped short.
    fn end(&mut self, failure: Option<String>) -> String {
        let failure = failure.or_else(|| {
            (!self.done || !self.finished)
                .then(|| "upstream stream ended before completion".to_owned())
        });
        if let Some(message) = failure {
            self.events.error = Some(json!({"code": "server_error", "message": message}));
        }
        self.events.finish()
    }
}

/// Whether a chat chunk is one a chat stream sends; Ok(true) when it ends a choice.
fn check_chunk(chunk: &Value) -> Result<bool, String> {
    let chunk = chunk.as_object().ok_or("invalid upstream chat chunk")?;
    if let Some(error) = chunk.get("error") {
        let message = error["message"].as_str().unwrap_or("request failed");
        return Err(format!("upstream error: {message}"));
    }
    let mut finished = false;
    match chunk.get("choices") {
        None | Some(Value::Null) => {}
        Some(Value::Array(choices)) => {
            for choice in choices {
                let choice = choice.as_object().ok_or("invalid upstream choice")?;
                match choice.get("finish_reason") {
                    None | Some(Value::Null) => {}
                    Some(Value::String(reason)) if FINISH_REASONS.contains(&reason.as_str()) => {
                        finished = true
                    }
                    Some(_) => return Err("invalid upstream finish reason".into()),
                }
            }
        }
        Some(choices) if !is_truthy(choices) => {}
        Some(_) => return Err("invalid upstream choices".into()),
    }
    match chunk.get("usage") {
        None | Some(Value::Null) => {}
        Some(Value::Object(usage)) => {
            for field in ["prompt_tokens", "completion_tokens"] {
                match usage.get(field) {
                    None | Some(Value::Null) => {}
                    Some(count) if count.as_u64().is_some() => {}
                    Some(_) => return Err(format!("invalid upstream {field}")),
                }
            }
        }
        Some(_) => return Err("invalid upstream usage".into()),
    }
    Ok(finished)
}

/// The data of complete server-sent events, from pieces split anywhere.
#[derive(Default)]
pub struct SseLines {
    buffer: Vec<u8>,
    data: Vec<Vec<u8>>,
}

impl SseLines {
    pub fn feed(&mut self, piece: &[u8]) -> Vec<Vec<u8>> {
        self.buffer.extend_from_slice(piece);
        let mut events = Vec::new();
        while let Some(end) = self.buffer.iter().position(|&b| b == b'\n') {
            let mut line: Vec<u8> = self.buffer.drain(..=end).collect();
            line.pop();
            if line.last() == Some(&b'\r') {
                line.pop();
            }
            if line.is_empty() {
                if !self.data.is_empty() {
                    events.push(std::mem::take(&mut self.data).join(&b'\n'));
                }
                continue;
            }
            let (field, value) = match line.iter().position(|&b| b == b':') {
                Some(colon) => (&line[..colon], &line[colon + 1..]),
                None => (&line[..], &[][..]),
            };
            if field == b"data" {
                self.data
                    .push(value.strip_prefix(b" ").unwrap_or(value).to_vec());
            }
        }
        events
    }
}

/// An output item being streamed: a message or a reasoning summary.
struct OpenItem {
    id: String,
    index: usize,
    text: String,
}

/// A function call, as its pieces come.
#[derive(Default)]
struct Call {
    id: Option<String>,
    name: String,
    arguments: String,
}

/// Chat stream chunks in, Responses events (server-sent event text) out.
struct Events {
    id: String,
    model: Value,
    custom: HashSet<String>,
    sequence: u64,
    items: Vec<Value>,
    next_index: usize,
    message: Option<OpenItem>,
    reasoning: Option<OpenItem>,
    calls: BTreeMap<i64, Call>,
    usage: Option<Value>,
    incomplete_reason: Option<String>,
    error: Option<Value>,
}

impl Events {
    fn new(model: Value, custom: HashSet<String>) -> Self {
        Self {
            id: format!("resp_{}", random_hex(32)),
            model,
            custom,
            sequence: 0,
            items: Vec::new(),
            next_index: 0,
            message: None,
            reasoning: None,
            calls: BTreeMap::new(),
            usage: None,
            incomplete_reason: None,
            error: None,
        }
    }

    fn event(&mut self, kind: &str, fields: Value) -> String {
        let mut data = json!({"type": kind, "sequence_number": self.sequence});
        for (key, value) in fields.as_object().into_iter().flatten() {
            data[key] = value.clone();
        }
        self.sequence += 1;
        format!("event: {kind}\ndata: {data}\n\n")
    }

    fn open_item(&mut self, prefix: &str) -> OpenItem {
        let item = OpenItem {
            id: format!("{prefix}_{}", random_hex(32)),
            index: self.next_index,
            text: String::new(),
        };
        self.next_index += 1;
        item
    }

    fn is_cut_short(&self) -> bool {
        self.incomplete_reason.is_some() || self.error.is_some()
    }

    fn response(&self, status: &str) -> Value {
        let status = match status {
            "completed" if self.error.is_some() => "failed",
            "completed" if self.incomplete_reason.is_some() => "incomplete",
            other => other,
        };
        let created = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |d| d.as_secs());
        let mut response = json!({
            "id": self.id, "object": "response", "created_at": created, "status": status,
            "model": self.model, "output": self.items,
        });
        if status == "failed" {
            response["error"] = self.error.clone().unwrap_or(Value::Null);
        }
        if status == "incomplete" {
            response["incomplete_details"] = json!({"reason": self.incomplete_reason});
        }
        if matches!(status, "completed" | "incomplete") {
            let usage = self.usage.as_ref().unwrap_or(&Value::Null);
            let input = usage["prompt_tokens"].as_u64().unwrap_or(0);
            let output = usage["completion_tokens"].as_u64().unwrap_or(0);
            response["usage"] = json!({
                "input_tokens": input, "input_tokens_details": {"cached_tokens": 0},
                "output_tokens": output, "output_tokens_details": {"reasoning_tokens": 0},
                "total_tokens": input + output,
            });
        }
        response
    }

    fn start(&mut self) -> String {
        let response = self.response("in_progress");
        self.event("response.created", json!({"response": response}))
            + &self.event("response.in_progress", json!({"response": response}))
    }

    fn close_reasoning(&mut self) -> String {
        let Some(r) = self.reasoning.take() else {
            return String::new();
        };
        let item = json!({"type": "reasoning", "id": r.id, "summary": [{"type": "summary_text", "text": r.text}]});
        self.items.push(item.clone());
        self.event(
            "response.reasoning_summary_text.done",
            json!({"item_id": r.id, "output_index": r.index, "summary_index": 0, "text": r.text}),
        ) + &self.event(
            "response.output_item.done",
            json!({"output_index": r.index, "item": item}),
        )
    }

    fn close_message(&mut self) -> String {
        let Some(m) = self.message.take() else {
            return String::new();
        };
        let part = json!({"type": "output_text", "text": m.text, "annotations": []});
        let status = if self.is_cut_short() {
            "incomplete"
        } else {
            "completed"
        };
        let item = json!({"type": "message", "id": m.id, "role": "assistant", "status": status, "content": [part]});
        self.items.push(item.clone());
        self.event(
            "response.output_text.done",
            json!({"item_id": m.id, "output_index": m.index, "content_index": 0, "text": m.text}),
        ) + &self.event(
            "response.content_part.done",
            json!({"item_id": m.id, "output_index": m.index, "content_index": 0, "part": part}),
        ) + &self.event(
            "response.output_item.done",
            json!({"output_index": m.index, "item": item}),
        )
    }

    fn chunk(&mut self, chunk: &Value) -> String {
        let mut out = String::new();
        if chunk["usage"].is_object() {
            self.usage = Some(chunk["usage"].clone());
        }
        for choice in chunk["choices"].as_array().into_iter().flatten() {
            match choice["finish_reason"].as_str() {
                Some("length") => self.incomplete_reason = Some("max_output_tokens".into()),
                Some("content_filter") => self.incomplete_reason = Some("content_filter".into()),
                _ => {}
            }
            let delta = &choice["delta"];
            let reasoning = [&delta["reasoning_content"], &delta["reasoning"]]
                .into_iter()
                .find(|r| is_truthy(r))
                .and_then(Value::as_str)
                .filter(|r| !r.is_empty());
            if let Some(text) = reasoning {
                if self.reasoning.is_none() {
                    out += &self.close_message();
                    let r = self.open_item("rs");
                    out += &self.event(
                        "response.output_item.added",
                        json!({"output_index": r.index, "item": {"type": "reasoning", "id": r.id, "summary": []}}),
                    );
                    out += &self.event(
                        "response.reasoning_summary_part.added",
                        json!({"item_id": r.id, "output_index": r.index, "summary_index": 0,
                               "part": {"type": "summary_text", "text": ""}}),
                    );
                    self.reasoning = Some(r);
                }
                let r = self.reasoning.as_mut().expect("just opened");
                r.text += text;
                let fields = json!({"item_id": r.id, "output_index": r.index, "summary_index": 0, "delta": text});
                out += &self.event("response.reasoning_summary_text.delta", fields);
            }
            if let Some(text) = delta["content"].as_str().filter(|c| !c.is_empty()) {
                out += &self.close_reasoning();
                if self.message.is_none() {
                    let m = self.open_item("msg");
                    out += &self.event(
                        "response.output_item.added",
                        json!({"output_index": m.index, "item": {"type": "message", "id": m.id,
                               "role": "assistant", "status": "in_progress", "content": []}}),
                    );
                    out += &self.event(
                        "response.content_part.added",
                        json!({"item_id": m.id, "output_index": m.index, "content_index": 0,
                               "part": {"type": "output_text", "text": "", "annotations": []}}),
                    );
                    self.message = Some(m);
                }
                let m = self.message.as_mut().expect("just opened");
                m.text += text;
                let fields = json!({"item_id": m.id, "output_index": m.index, "content_index": 0, "delta": text});
                out += &self.event("response.output_text.delta", fields);
            }
            for piece in delta["tool_calls"].as_array().into_iter().flatten() {
                let call = self
                    .calls
                    .entry(piece["index"].as_i64().unwrap_or(0))
                    .or_default();
                if let Some(id) = piece["id"].as_str().filter(|id| !id.is_empty()) {
                    call.id = Some(id.to_owned());
                }
                let function = &piece["function"];
                if let Some(name) = function["name"].as_str().filter(|n| !n.is_empty())
                    && call.name.is_empty()
                {
                    call.name = name.to_owned();
                }
                call.arguments += function["arguments"].as_str().unwrap_or("");
            }
        }
        out
    }

    fn finish(&mut self) -> String {
        let mut out = self.close_reasoning() + &self.close_message();
        let calls = std::mem::take(&mut self.calls);
        for call in calls.into_values() {
            let call_id = call
                .id
                .unwrap_or_else(|| format!("call_{}", random_hex(12)));
            let item_id = format!("fc_{}", random_hex(32));
            let index = self.next_index;
            self.next_index += 1;
            let item = if self.custom.contains(&call.name) {
                let parsed = serde_json::from_str::<Value>(if call.arguments.is_empty() {
                    "{}"
                } else {
                    &call.arguments
                });
                let input = match parsed {
                    Ok(Value::Object(arguments)) => match arguments.get("input") {
                        None => String::new(),
                        Some(Value::String(text)) => text.clone(),
                        Some(other) => other.to_string(),
                    },
                    _ => call.arguments.clone(),
                };
                let item = json!({"type": "custom_tool_call", "id": item_id, "call_id": call_id,
                                  "name": call.name, "input": input});
                let mut added = item.clone();
                added["input"] = json!("");
                out += &self.event(
                    "response.output_item.added",
                    json!({"output_index": index, "item": added}),
                );
                out += &self.event(
                    "response.custom_tool_call_input.delta",
                    json!({"item_id": item_id, "output_index": index, "delta": input}),
                );
                out += &self.event(
                    "response.custom_tool_call_input.done",
                    json!({"item_id": item_id, "output_index": index, "input": input}),
                );
                item
            } else {
                let arguments = if call.arguments.is_empty() {
                    "{}".to_owned()
                } else {
                    call.arguments
                };
                let status = if self.is_cut_short() {
                    "incomplete"
                } else {
                    "completed"
                };
                let item = json!({"type": "function_call", "id": item_id, "call_id": call_id, "name": call.name,
                                  "arguments": arguments, "status": status});
                let mut added = item.clone();
                added["arguments"] = json!("");
                added["status"] = json!("in_progress");
                out += &self.event(
                    "response.output_item.added",
                    json!({"output_index": index, "item": added}),
                );
                out += &self.event(
                    "response.function_call_arguments.delta",
                    json!({"item_id": item_id, "output_index": index, "delta": arguments}),
                );
                out += &self.event(
                    "response.function_call_arguments.done",
                    json!({"item_id": item_id, "output_index": index, "arguments": arguments}),
                );
                item
            };
            self.items.push(item.clone());
            out += &self.event(
                "response.output_item.done",
                json!({"output_index": index, "item": item}),
            );
        }
        let response = self.response("completed");
        let kind = format!(
            "response.{}",
            response["status"].as_str().unwrap_or("completed")
        );
        out + &self.event(&kind, json!({"response": response}))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn instructions_and_developer_messages_join_the_system_message() {
        let body = json!({
            "model": "qwen3:0.6b", "instructions": "Be brief.",
            "input": [
                {"role": "developer", "content": [{"type": "input_text", "text": "Use tools."}]},
                {"type": "message", "role": "user", "content": [{"type": "input_text", "text": "hi"}]},
                {"role": "developer", "content": "Later."},
                {"type": "reasoning", "summary": []},
            ],
            "max_output_tokens": 100, "reasoning": {"effort": "low"}, "tool_choice": "auto",
        });
        let (chat, custom) = to_chat(&body).unwrap();
        assert!(custom.is_empty());
        assert_eq!(
            chat["messages"],
            json!([
                {"role": "system", "content": "Be brief.\n\nUse tools."},
                {"role": "user", "content": "hi"},
                {"role": "user", "content": "Later."},
            ])
        );
        assert_eq!(chat["max_tokens"], 100);
        assert_eq!(chat["reasoning_effort"], "low");
        assert_eq!(chat["tool_choice"], "auto");
        assert_eq!(chat["stream"], true);
    }

    #[test]
    fn calls_join_one_assistant_message_and_custom_tools_take_one_string() {
        let body = json!({
            "input": [
                {"type": "message", "role": "assistant", "content": [{"type": "output_text", "text": "Let me look."}]},
                {"type": "function_call", "call_id": "c1", "name": "shell", "arguments": "{\"cmd\":\"ls\"}"},
                {"type": "custom_tool_call", "call_id": "c2", "name": "apply_patch", "input": "*** Begin Patch"},
                {"type": "function_call_output", "call_id": "c1", "output": "a.txt"},
                {"type": "custom_tool_call_output", "call_id": "c2", "output": [{"type": "input_text", "text": "done"}]},
            ],
            "tools": [
                {"type": "function", "name": "shell", "parameters": {"type": "object"}},
                {"type": "custom", "name": "apply_patch", "description": "Patch files.",
                 "format": {"type": "grammar", "syntax": "lark", "definition": "start: x"}},
                {"type": "web_search"},
            ],
        });
        let (chat, custom) = to_chat(&body).unwrap();
        assert_eq!(custom, HashSet::from(["apply_patch".to_owned()]));
        let messages = chat["messages"].as_array().unwrap();
        assert_eq!(messages.len(), 3);
        assert_eq!(messages[0]["content"], "Let me look.");
        let calls = messages[0]["tool_calls"].as_array().unwrap();
        assert_eq!(calls[0]["function"]["arguments"], "{\"cmd\":\"ls\"}");
        assert_eq!(calls[1]["id"], "c2");
        assert_eq!(
            calls[1]["function"]["arguments"],
            "{\"input\":\"*** Begin Patch\"}"
        );
        assert_eq!(
            messages[2],
            json!({"role": "tool", "tool_call_id": "c2", "content": "done"})
        );
        let tools = chat["tools"].as_array().unwrap();
        assert_eq!(tools.len(), 2);
        let description = tools[1]["function"]["description"].as_str().unwrap();
        assert!(
            description.ends_with("grammar (lark):\nstart: x"),
            "{description}"
        );
        assert_eq!(
            tools[1]["function"]["parameters"]["required"],
            json!(["input"])
        );
    }

    #[test]
    fn pictures_stay_parts_and_text_alone_is_a_string() {
        let with_picture = json!([
            {"type": "input_text", "text": "what is this"},
            {"type": "input_image", "image_url": "data:image/png;base64,AAAA"},
        ]);
        assert_eq!(
            user_content(&with_picture)[1],
            json!({"type": "image_url", "image_url": {"url": "data:image/png;base64,AAAA"}})
        );
        assert_eq!(
            user_content(
                &json!([{"type": "input_text", "text": "a"}, {"type": "text", "text": "b"}])
            ),
            "ab"
        );
    }

    #[test]
    fn a_json_schema_format_becomes_a_response_format() {
        let body = json!({"input": "x", "text": {"format": {"type": "json_schema", "name": "n", "schema": {}}}});
        let (chat, _) = to_chat(&body).unwrap();
        assert_eq!(
            chat["response_format"],
            json!({"type": "json_schema", "json_schema": {"name": "n", "schema": {}}})
        );
        assert!(to_chat(&json!([1])).is_err());
    }

    fn events_of(sse: &str) -> Vec<Value> {
        sse.lines()
            .filter_map(|line| line.strip_prefix("data: "))
            .map(|data| serde_json::from_str(data).unwrap())
            .collect()
    }

    fn stream_of(chunks: &[Value]) -> String {
        chunks
            .iter()
            .map(|c| format!("data: {c}\n\n"))
            .collect::<String>()
            + "data: [DONE]\n\n"
    }

    #[test]
    fn reasoning_text_and_calls_become_items_in_order() {
        let custom = HashSet::from(["apply_patch".to_owned()]);
        let mut translation = Translation::new(Events::new(json!("m"), custom));
        let stream = stream_of(&[
            json!({"choices": [{"delta": {"reasoning_content": "Think"}}]}),
            json!({"choices": [{"delta": {"content": "Hel"}}]}),
            json!({"choices": [{"delta": {"content": "lo"}}]}),
            json!({"choices": [{"delta": {"tool_calls": [{"index": 0, "id": "c1", "function": {"name": "shell", "arguments": "{\"cmd\""}}]}}]}),
            json!({"choices": [{"delta": {"tool_calls": [{"index": 0, "function": {"arguments": ":\"ls\"}"}}]}}]}),
            json!({"choices": [{"delta": {"tool_calls": [{"index": 1, "function": {"name": "apply_patch", "arguments": "{\"input\":\"P\"}"}}]}}]}),
            json!({"choices": [{"delta": {}, "finish_reason": "tool_calls"}]}),
            json!({"choices": [], "usage": {"prompt_tokens": 7, "completion_tokens": 3}}),
        ]);
        let mut out = translation.events.start();
        // Split anywhere, even inside a line.
        for piece in stream.as_bytes().chunks(5) {
            translation.feed(piece, &mut out).unwrap();
        }
        assert!(translation.done);
        out += &translation.end(None);

        let events = events_of(&out);
        let sequence: Vec<u64> = events
            .iter()
            .map(|e| e["sequence_number"].as_u64().unwrap())
            .collect();
        assert_eq!(sequence, (0..events.len() as u64).collect::<Vec<_>>());
        let last = events.last().unwrap();
        assert_eq!(last["type"], "response.completed");
        let response = &last["response"];
        assert_eq!(response["usage"]["total_tokens"], 10);
        let output = response["output"].as_array().unwrap();
        let kinds: Vec<&str> = output.iter().map(|i| i["type"].as_str().unwrap()).collect();
        assert_eq!(
            kinds,
            ["reasoning", "message", "function_call", "custom_tool_call"]
        );
        assert_eq!(output[0]["summary"][0]["text"], "Think");
        assert_eq!(output[1]["content"][0]["text"], "Hello");
        assert_eq!(output[2]["arguments"], "{\"cmd\":\"ls\"}");
        assert_eq!(output[2]["call_id"], "c1");
        assert_eq!(output[3]["input"], "P");
    }

    #[test]
    fn a_stream_that_stops_short_fails_and_a_long_one_is_incomplete() {
        let mut cut = Translation::new(Events::new(json!("m"), HashSet::new()));
        let mut out = String::new();
        cut.feed(
            b"data: {\"choices\": [{\"delta\": {\"content\": \"Hi\"}}]}\n\n",
            &mut out,
        )
        .unwrap();
        let end = events_of(&cut.end(None));
        let last = end.last().unwrap();
        assert_eq!(last["type"], "response.failed");
        assert_eq!(
            last["response"]["error"]["message"],
            "upstream stream ended before completion"
        );
        assert_eq!(last["response"]["output"][0]["status"], "incomplete");

        let mut long = Translation::new(Events::new(json!("m"), HashSet::new()));
        let stream = stream_of(&[
            json!({"choices": [{"delta": {"content": "Hi"}, "finish_reason": "length"}]}),
        ]);
        long.feed(stream.as_bytes(), &mut out).unwrap();
        let end = events_of(&long.end(None));
        let response = &end.last().unwrap()["response"];
        assert_eq!(response["status"], "incomplete");
        assert_eq!(
            response["incomplete_details"]["reason"],
            "max_output_tokens"
        );
    }

    #[test]
    fn bad_chunks_are_refused() {
        assert!(check_chunk(&json!([])).is_err());
        assert_eq!(
            check_chunk(&json!({"error": {"message": "boom"}})),
            Err("upstream error: boom".into())
        );
        assert!(check_chunk(&json!({"choices": [{"finish_reason": "eh"}]})).is_err());
        assert!(check_chunk(&json!({"choices": {}})).is_ok());
        assert!(check_chunk(&json!({"choices": {"a": 1}})).is_err());
        assert!(check_chunk(&json!({"usage": {"prompt_tokens": -1}})).is_err());
        assert_eq!(
            check_chunk(&json!({"choices": [{"finish_reason": "stop"}]})),
            Ok(true)
        );
    }

    #[test]
    fn sse_lines_join_multiline_data() {
        let mut lines = SseLines::default();
        assert!(lines.feed(b"event: x\r\ndata: a\r\ndata:b").is_empty());
        assert_eq!(lines.feed(b"\r\n\r\n: comment\n\n"), vec![b"a\nb".to_vec()]);
    }
}
