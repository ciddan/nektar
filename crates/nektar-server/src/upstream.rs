//! A model runner's server, where the API calls go: FastFlowLM's `flm serve`, llama.cpp's
//! `llama-server`, or an OpenAI-compatible API elsewhere.
//!
//! An API elsewhere has its routes under its address's path, which stands for the `/v1` the routes
//! begin with: `https://openrouter.ai/api/v1` has `/api/v1/chat/completions`, and Gemini's
//! `https://generativelanguage.googleapis.com/v1beta/openai` has `/v1beta/openai/chat/completions`.
//! An address without a path has them under `/v1`.
//!
//! An API elsewhere is an outside service: it gets the request's body and its own key, and
//! nothing else of the caller's, neither their headers nor a key meant for this machine.

use std::fmt::Display;
use std::time::Duration;

use axum::body::Body;
use axum::http::{HeaderMap, HeaderValue, Method, StatusCode, header};
use axum::response::Response;
use bytes::Bytes;
use parking_lot::Mutex;
use reqwest::Url;
use serde_json::Value;

use crate::http::describe;
use crate::json;
use crate::telemetry::http::SendTraced;

/// The caller's headers an outside service gets.
const OUTSIDE_HEADERS: [&str; 2] = ["content-type", "accept"];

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
    /// the runner's server, for messages: `flm serve`, `llama-server`
    name: String,
    client: reqwest::Client,
    scheme: String,
    host: String,
    /// none: the scheme's own. A server nektar starts may move to another ([`Self::move_to`])
    port: Mutex<Option<u16>>,
    /// for an API elsewhere, the path its routes are under, in place of their `/v1`
    api: String,
    is_loopback: bool,
    /// an outside service, and its key: requests carry only that
    outside: Option<Option<String>>,
}

impl Upstream {
    pub fn new(address: &str, name: impl Into<String>) -> Result<Self, String> {
        let url = Url::parse(address).map_err(|e| format!("{address:?} is not a URL: {e}"))?;
        if !matches!(url.scheme(), "http" | "https") {
            return Err(format!("{address:?} is not an http:// or https:// address"));
        }
        let host = url
            .host_str()
            .ok_or_else(|| format!("{address:?} names no host"))?;
        let is_loopback = matches!(host, "localhost" | "127.0.0.1" | "[::1]");
        let client = reqwest::Client::builder()
            .build()
            .map_err(|e| e.to_string())?;
        let api = match url.path().trim_end_matches('/') {
            "" => "/v1".to_owned(),
            path => path.to_owned(),
        };
        Ok(Self {
            name: name.into(),
            client,
            scheme: url.scheme().to_owned(),
            host: host.to_owned(),
            port: Mutex::new(url.port()),
            api,
            is_loopback,
            outside: None,
        })
    }

    /// An outside service at `address`: it gets requests' bodies, with `key` as their only
    /// credential.
    pub fn outside(
        address: &str,
        name: impl Into<String>,
        key: Option<String>,
    ) -> Result<Self, String> {
        Ok(Self {
            outside: Some(key),
            ..Self::new(address, name)?
        })
    }

    /// Has the requests after this go to `port`, where the server is started now.
    pub fn move_to(&self, port: u16) {
        *self.port.lock() = Some(port);
    }

    /// `host:port`, for messages.
    fn authority(&self) -> String {
        match *self.port.lock() {
            Some(port) => format!("{}:{port}", self.host),
            None => self.host.clone(),
        }
    }

    /// The address of a route, `/v1/...`.
    fn url(&self, path: &str) -> String {
        let origin = format!("{}://{}", self.scheme, self.authority());
        match (&self.outside, path.strip_prefix("/v1")) {
            (Some(_), Some(route)) => format!("{origin}{}{route}", self.api),
            _ => format!("{origin}{path}"),
        }
    }

    /// The credential a request carries: an outside service's own key, else `auth`.
    fn credential(&self, auth: Option<String>) -> Option<String> {
        match &self.outside {
            Some(key) => key.as_ref().map(|key| format!("Bearer {key}")),
            None => auth,
        }
    }

    /// The runner runs on this machine, so its model files are the ones nektar can see.
    pub fn is_loopback(&self) -> bool {
        self.is_loopback
    }

    /// The 502 for a runner that didn't answer.
    pub fn unreachable(&self, error: impl Display) -> Response {
        json::error(StatusCode::BAD_GATEWAY, self.unreachable_message(error))
    }

    pub fn unreachable_message(&self, error: impl Display) -> String {
        format!(
            "{} not reachable on {}: {error}",
            self.name,
            self.authority()
        )
    }

    /// Passes a request on: its own headers, less those of the connection, the page's Origin
    /// and cookies, and the guard's mark of an app; `auth` adds the API key. An outside service gets only the body's type and
    /// its own key.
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
            let passed = match self.outside {
                Some(_) => OUTSIDE_HEADERS.contains(&name_str),
                None => {
                    !HOP_BY_HOP.contains(&name_str)
                        && name_str != "origin"
                        && name_str != "cookie"
                        && name_str != crate::guards::APP_MARK
                }
            };
            if passed {
                outgoing.append(name.clone(), value.clone());
            }
        }
        let credential = self.credential(auth);
        if let Some(auth) = credential.and_then(|a| HeaderValue::from_str(&a).ok()) {
            outgoing.insert(header::AUTHORIZATION, auth);
        }
        let url = self.url(path_and_query);
        let request = self.client.request(method, url).headers(outgoing);
        let request = if body.is_empty() {
            request
        } else {
            request.body(body)
        };
        request.send_traced().await.map_err(|e| describe(&e))
    }

    /// GETs a path: its status and its JSON (null for an empty body).
    pub async fn get_json(
        &self,
        path: &str,
        timeout: Duration,
        auth: Option<String>,
    ) -> Result<(StatusCode, Value), String> {
        let request = self.client.get(self.url(path)).timeout(timeout);
        Self::json_of(request, self.credential(auth)).await
    }

    /// POSTs JSON to a path: the status and the JSON answered.
    pub async fn post_json(
        &self,
        path: &str,
        body: &Value,
        timeout: Duration,
        auth: Option<String>,
    ) -> Result<(StatusCode, Value), String> {
        let request = self
            .client
            .post(self.url(path))
            .header(header::CONTENT_TYPE, "application/json")
            .body(serde_json::to_vec(body).expect("JSON serializes"))
            .timeout(timeout);
        Self::json_of(request, self.credential(auth)).await
    }

    async fn json_of(
        mut request: reqwest::RequestBuilder,
        auth: Option<String>,
    ) -> Result<(StatusCode, Value), String> {
        if let Some(auth) = auth {
            request = request.header(header::AUTHORIZATION, auth);
        }
        let response = request.send_traced().await.map_err(|e| describe(&e))?;
        let status = response.status();
        let body = response.bytes().await.map_err(|e| describe(&e))?;
        if body.is_empty() {
            return Ok((status, Value::Null));
        }
        let value = serde_json::from_slice(&body).map_err(|e| format!("not JSON: {e}"))?;
        Ok((status, value))
    }
}

/// The runner's reply passed back: its status and headers (less those of the connection, and never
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

#[cfg(test)]
mod address_tests {
    use super::*;

    #[test]
    fn an_api_elsewhere_has_its_routes_under_its_address_s_path() {
        let url = |address: &str, route: &str| {
            Upstream::outside(address, "api", None).unwrap().url(route)
        };
        assert_eq!(
            url("https://api.openai.com/v1", "/v1/chat/completions"),
            "https://api.openai.com/v1/chat/completions"
        );
        assert_eq!(
            url("https://openrouter.ai/api/v1/", "/v1/models"),
            "https://openrouter.ai/api/v1/models"
        );
        assert_eq!(
            url(
                "https://generativelanguage.googleapis.com/v1beta/openai",
                "/v1/chat/completions"
            ),
            "https://generativelanguage.googleapis.com/v1beta/openai/chat/completions"
        );
        assert_eq!(
            url("http://gpu-box:8000", "/v1/models"),
            "http://gpu-box:8000/v1/models"
        );
        // a runner on this machine is asked as it always was
        let local = Upstream::new("http://127.0.0.1:52625", "flm serve").unwrap();
        assert_eq!(local.url("/v1/models"), "http://127.0.0.1:52625/v1/models");
        local.move_to(9);
        assert_eq!(local.url("/v1/models"), "http://127.0.0.1:9/v1/models");
    }

    #[test]
    fn an_api_elsewhere_gets_its_own_key_and_no_other() {
        let api =
            Upstream::outside("https://api.example.com/v1", "api", Some("sk-1".into())).unwrap();
        assert_eq!(
            api.credential(Some("Bearer local".into())).as_deref(),
            Some("Bearer sk-1")
        );
        let keyless = Upstream::outside("http://gpu-box:8000/v1", "api", None).unwrap();
        assert_eq!(keyless.credential(Some("Bearer local".into())), None);
        let local = Upstream::new("http://127.0.0.1:52625", "flm serve").unwrap();
        assert_eq!(
            local.credential(Some("Bearer local".into())).as_deref(),
            Some("Bearer local")
        );
    }
}
