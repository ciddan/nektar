//! Who may use nektar's API: callers on this machine, under this machine's own names.
//!
//! nektar listens on loopback only, but any web page open in a browser here can still send it
//! requests. Two checks keep those out of the API paths:
//!
//! - The Host header must be a loopback name. A page on another site that re-points its own
//!   name at 127.0.0.1 (DNS rebinding) sends its own name, and is refused.
//! - A request that changes something and names an Origin must come from a loopback origin.
//!   Another site can send a POST without a CORS preflight; its Origin gives it away.
//!
//! When FLM needs an API key (`NEKTAR_API_KEY`), the page never sees it: the page gets a session
//! cookie, and requests carrying it get the key added on their way to FLM.

use std::net::{IpAddr, SocketAddr};

use axum::extract::Request;
use axum::http::{HeaderMap, Method, StatusCode, header};
use axum::middleware::Next;
use axum::response::{IntoResponse, Response};
use serde_json::json;

use crate::App;
use crate::json::reply;

pub const LOOPBACK: [&str; 3] = ["127.0.0.1", "localhost", "::1"];
pub const SESSION_COOKIE: &str = "nektar_session";

/// Paths answered here or by FLM: the API, behind the Host and Origin checks.
const API_PATHS: [&str; 4] = ["/v1/", "/health", "/profile", "/api/ps"];

/// The name in a Host header (or an origin's authority), lower case: `name`, `name:port`,
/// `ipv4:port` or `[ipv6]:port`.
pub fn host_name(value: &str) -> String {
    let value = value.trim().to_ascii_lowercase();
    if let Some(bracketed) = value.strip_prefix('[') {
        return bracketed.split(']').next().unwrap_or("").to_owned();
    }
    if value.matches(':').count() == 1 {
        return value.split(':').next().unwrap_or("").to_owned();
    }
    value
}

fn header_str(headers: &HeaderMap, name: header::HeaderName) -> Option<&str> {
    headers.get(name).and_then(|v| v.to_str().ok())
}

fn is_loopback_name(name: &str) -> bool {
    LOOPBACK.contains(&name)
}

/// The caller is on this machine: by its address, which a client can't choose, not by a header.
pub fn peer_is_local(peer: SocketAddr) -> bool {
    match peer.ip() {
        IpAddr::V4(ip) => ip.is_loopback(),
        IpAddr::V6(ip) => ip
            .to_ipv4_mapped()
            .map_or(ip.is_loopback(), |v4| v4.is_loopback()),
    }
}

/// The request's Host is one of this machine's names.
pub fn host_is_loopback(headers: &HeaderMap) -> bool {
    is_loopback_name(&host_name(header_str(headers, header::HOST).unwrap_or("")))
}

/// The authority of an origin (`http://host:port`), as written.
fn origin_authority(origin: &str) -> &str {
    let rest = origin.split_once("://").map_or("", |(_, rest)| rest);
    rest.split(['/', '?', '#']).next().unwrap_or("")
}

/// No Origin, or a loopback one: not a page on another site.
fn origin_is_local(headers: &HeaderMap) -> bool {
    match header_str(headers, header::ORIGIN) {
        None => true,
        Some(origin) => {
            let name = host_name(origin_authority(origin));
            !name.is_empty() && is_loopback_name(&name)
        }
    }
}

/// Answers a preflight, and refuses API requests from other names or other sites.
pub async fn check_api_caller(request: Request, next: Next) -> Response {
    if request.method() == Method::OPTIONS {
        return (StatusCode::NO_CONTENT, [(header::CONTENT_LENGTH, "0")]).into_response();
    }
    let path = request.uri().path();
    let is_api = API_PATHS.iter().any(|p| path.starts_with(p)) || path == "/v1/responses";
    if is_api {
        let headers = request.headers();
        if !host_is_loopback(headers) {
            let name = host_name(header_str(headers, header::HOST).unwrap_or(""));
            let message = format!(
                "Host header {name:?} not allowed: nektar answers only to this machine's own names \
                 (127.0.0.1, localhost, [::1])"
            );
            return reply(StatusCode::FORBIDDEN, json!({"error": message}));
        }
        let changes_something = !matches!(*request.method(), Method::GET | Method::HEAD);
        if changes_something && !origin_is_local(headers) {
            let origin = header_str(headers, header::ORIGIN).unwrap_or("");
            let message =
                format!("Origin {origin:?} not allowed: only nektar's own page may call it");
            return reply(StatusCode::FORBIDDEN, json!({"error": message}));
        }
    }
    next.run(request).await
}

/// A request from nektar's own page on this machine: the caller is local, and it names this
/// server exactly as the page does, in its Host and in its Origin when it sends one. For the
/// routes that fetch web pages and manage FLM's models, which only the page may use.
pub fn is_from_page(app: &App, headers: &HeaderMap, peer: SocketAddr) -> bool {
    if !peer_is_local(peer) {
        return false;
    }
    let hosts = [
        format!("127.0.0.1:{}", app.port),
        format!("localhost:{}", app.port),
    ];
    let Some(host) = header_str(headers, header::HOST) else {
        return false;
    };
    if !hosts.iter().any(|h| h == host) {
        return false;
    }
    match header_str(headers, header::ORIGIN) {
        None => true,
        Some(origin) => hosts.iter().any(|h| origin == format!("http://{h}")),
    }
}

/// The header only nektar's page sends. A page elsewhere can't send it without a CORS preflight,
/// which this server never grants.
pub fn has_page_header(headers: &HeaderMap) -> bool {
    headers.get("x-nektar-ui").is_some_and(|v| v == "1")
}

/// A change from the page: its own header, with a JSON body.
pub fn is_page_change(headers: &HeaderMap) -> bool {
    let json = headers
        .get(header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .is_some_and(|v| v.starts_with("application/json"));
    has_page_header(headers) && json
}

/// The 403 for a request that isn't from the page.
pub fn not_from_page() -> Response {
    reply(
        StatusCode::FORBIDDEN,
        json!({"error": "only for the nektar page on this machine"}),
    )
}

/// The Authorization header for FLM, from the page's session cookie: only for a caller on this
/// machine, under a loopback name, from a loopback origin that matches its Host. A request that
/// brings its own credentials keeps them.
pub fn session_auth(app: &App, headers: &HeaderMap, peer: SocketAddr) -> Option<String> {
    if app.config.api_key.is_empty()
        || headers.contains_key(header::AUTHORIZATION)
        || headers.contains_key("x-api-key")
    {
        return None;
    }
    if !peer_is_local(peer) || !host_is_loopback(headers) {
        return None;
    }
    if let Some(origin) = header_str(headers, header::ORIGIN) {
        let authority = origin_authority(origin);
        let host = header_str(headers, header::HOST).unwrap_or("").trim();
        if !is_loopback_name(&host_name(authority)) || !authority.eq_ignore_ascii_case(host) {
            return None;
        }
    }
    let cookie = cookie_value(headers, SESSION_COOKIE)?;
    constant_time_eq(cookie.as_bytes(), app.session_token.as_bytes())
        .then(|| format!("Bearer {}", app.config.api_key))
}

/// Whether the page served to this caller gets the session cookie.
pub fn gets_session_cookie(app: &App, headers: &HeaderMap, peer: SocketAddr) -> bool {
    !app.config.api_key.is_empty() && peer_is_local(peer) && host_is_loopback(headers)
}

fn cookie_value<'a>(headers: &'a HeaderMap, name: &str) -> Option<&'a str> {
    headers
        .get_all(header::COOKIE)
        .iter()
        .filter_map(|v| v.to_str().ok())
        .flat_map(|cookies| cookies.split(';'))
        .find_map(|part| {
            let (key, value) = part.trim().split_once('=')?;
            (key.trim() == name).then(|| value.trim())
        })
        .filter(|value| !value.is_empty())
}

fn constant_time_eq(a: &[u8], b: &[u8]) -> bool {
    a.len() == b.len() && a.iter().zip(b).fold(0u8, |diff, (x, y)| diff | (x ^ y)) == 0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn host_names() {
        assert_eq!(host_name("LocalHost:8790"), "localhost");
        assert_eq!(host_name("[::1]:8790"), "::1");
        assert_eq!(host_name("127.0.0.1"), "127.0.0.1");
        assert_eq!(host_name("evil.example:80"), "evil.example");
    }

    #[test]
    fn origins() {
        let with_origin = |origin: &str| {
            let mut headers = HeaderMap::new();
            headers.insert(header::ORIGIN, origin.parse().unwrap());
            origin_is_local(&headers)
        };
        assert!(origin_is_local(&HeaderMap::new()));
        assert!(with_origin("http://127.0.0.1:8790"));
        assert!(with_origin("http://[::1]:5173"));
        assert!(!with_origin("http://evil.example"));
        assert!(!with_origin("null"));
    }
}
