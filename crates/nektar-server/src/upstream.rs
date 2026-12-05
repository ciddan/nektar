//! FastFlowLM's `flm serve`, where the API calls go.

use std::error::Error;
use std::fmt::Display;
use std::time::Duration;

use axum::body::Body;
use axum::http::{HeaderMap, HeaderValue, Method, StatusCode, header};
use axum::response::Response;
use bytes::Bytes;
use reqwest::Url;
use serde_json::Value;

use crate::json;

/// Headers that belong to one connection, not to the request or reply passed on.
const HOP_BY_HOP: [&str; 10] = [
    "connection",
    "keep-alive",
    "transfer-encoding",
    "te",
    "trailer",
    "upgrade",
    "proxy-authorization",
    "proxy-authenticate",
    "host",
    "content-length",
];

pub struct Upstream {
    client: reqwest::Client,
    /// `scheme://host:port`, the paths are appended to
    origin: String,
    /// `host:port`, for messages
    authority: String,
    is_loopback: bool,
}

impl Upstream {
    pub fn new(address: &str) -> Result<Self, String> {
        let url = Url::parse(address).map_err(|e| format!("{address:?} is not a URL: {e}"))?;
        if !matches!(url.scheme(), "http" | "https") {
            return Err(format!("{address:?} is not an http:// or https:// address"));
        }
        let host = url
            .host_str()
            .ok_or_else(|| format!("{address:?} names no host"))?;
        let authority = match url.port() {
            Some(port) => format!("{host}:{port}"),
            None => host.to_owned(),
        };
        let is_loopback = matches!(host, "localhost" | "127.0.0.1" | "[::1]");
        let client = reqwest::Client::builder()
            .build()
            .map_err(|e| e.to_string())?;
        Ok(Self {
            client,
            origin: format!("{}://{authority}", url.scheme()),
            authority,
            is_loopback,
        })
    }

    /// FLM runs on this machine, so its model files are the ones nektar can see.
    pub fn is_loopback(&self) -> bool {
        self.is_loopback
    }

    /// The 502 for an FLM that didn't answer.
    pub fn unreachable(&self, error: impl Display) -> Response {
        json::error(StatusCode::BAD_GATEWAY, self.unreachable_message(error))
    }

    pub fn unreachable_message(&self, error: impl Display) -> String {
        format!("flm serve not reachable on {}: {error}", self.authority)
    }

    /// Passes a request on to FLM: its own headers, less those of the connection and the
    /// page's Origin and cookies; `auth` adds FLM's API key.
    pub async fn send(
        &self,
        method: Method,
        path_and_query: &str,
        headers: &HeaderMap,
        body: Bytes,
        auth: Option<String>,
    ) -> Result<reqwest::Response, String> {
        let mut outgoing = HeaderMap::new();
        for (name, value) in headers {
            let name_str = name.as_str();
            if !HOP_BY_HOP.contains(&name_str) && name_str != "origin" && name_str != "cookie" {
                outgoing.append(name.clone(), value.clone());
            }
        }
        if let Some(auth) = auth.and_then(|a| HeaderValue::from_str(&a).ok()) {
            outgoing.insert(header::AUTHORIZATION, auth);
        }
        let url = format!("{}{path_and_query}", self.origin);
        let request = self.client.request(method, url).headers(outgoing);
        let request = if body.is_empty() {
            request
        } else {
            request.body(body)
        };
        request.send().await.map_err(|e| describe(&e))
    }

    /// GETs a path from FLM: its status and its JSON (null for an empty body).
    pub async fn get_json(
        &self,
        path: &str,
        timeout: Duration,
        auth: Option<String>,
    ) -> Result<(StatusCode, Value), String> {
        let mut request = self
            .client
            .get(format!("{}{path}", self.origin))
            .timeout(timeout);
        if let Some(auth) = auth {
            request = request.header(header::AUTHORIZATION, auth);
        }
        let response = request.send().await.map_err(|e| describe(&e))?;
        let status = response.status();
        let body = response.bytes().await.map_err(|e| describe(&e))?;
        if body.is_empty() {
            return Ok((status, Value::Null));
        }
        let value = serde_json::from_slice(&body).map_err(|e| format!("not JSON: {e}"))?;
        Ok((status, value))
    }
}

/// FLM's reply passed back: its status and headers (less those of the connection, and never
/// cached), with `body`.
pub fn relay(status: StatusCode, upstream_headers: &HeaderMap, body: Body) -> Response {
    let mut response = Response::new(body);
    *response.status_mut() = status;
    let headers = response.headers_mut();
    for (name, value) in upstream_headers {
        if !HOP_BY_HOP.contains(&name.as_str()) {
            headers.append(name.clone(), value.clone());
        }
    }
    headers.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    response
}

/// An error and its causes, for a message: reqwest's own says only which request failed.
pub fn describe(error: &dyn Error) -> String {
    let mut message = error.to_string();
    let mut source = error.source();
    while let Some(cause) = source {
        let cause_text = cause.to_string();
        if !message.contains(&cause_text) {
            message += &format!(": {cause_text}");
        }
        source = cause.source();
    }
    message
}
