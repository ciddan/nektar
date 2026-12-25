//! Who may use nektar's API: callers on this machine, under this machine's own names, or under
//! a name the config allows (`--allow-host`), which a reverse proxy here forwards from.
//!
//! nektar listens on loopback only, but any web page open in a browser here can still send it
//! requests. Two checks keep those out of the API paths:
//!
//! - The Host header must be a loopback name or an allowed one. A page on another site that
//!   re-points its own name at 127.0.0.1 (DNS rebinding) sends its own name, and is refused.
//! - A request that changes something and names an Origin must come from one of those names.
//!   Another site can send a POST without a CORS preflight; its Origin gives it away.
//!
//! Callers from elsewhere (another machine, or a proxy here forwarding from one under an
//! `--allow-host` name), and every caller of `/apps`, bring an app's key (store/apps.rs) as
//! `Authorization: Bearer nk_...`. The page is the exception: it needs none. A key goes no
//! further than this check.
//!
//! When FLM needs an API key (`NEKTAR_API_KEY`), the page never sees it: the page gets a session
//! cookie, and requests carrying it get the key added on their way to FLM. So do the requests
//! of an app whose key was taken.

use std::net::{IpAddr, SocketAddr};
use std::sync::Arc;

use axum::extract::{ConnectInfo, Request, State};
use axum::http::{HeaderMap, Method, StatusCode, header};
use axum::middleware::Next;
use axum::response::{IntoResponse, Response};
use serde_json::json;

use crate::App;
use crate::json::reply;

pub const LOOPBACK: [&str; 3] = ["127.0.0.1", "localhost", "::1"];
pub const SESSION_COOKIE: &str = "nektar_session";

/// Marks a request whose app key this guard took, for [`session_auth`]. Removed from every request
/// that comes in, so only the guard sets it; never passed on (upstream.rs).
pub const APP_MARK: &str = "x-nektar-app";

/// The app whose key a request brought, as a request extension, for the routes under `/apps`.
#[derive(Clone, Debug)]
pub struct CallerApp {
    pub id: String,
    pub name: String,
}

/// Paths answered here or by FLM: the API, behind the Host and Origin checks.
const API_PATHS: [&str; 7] = [
    "/v1/", "/health", "/server", "/profile", "/api/ps", "/gpu/", "/apps",
];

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

/// One of the names nektar answers to: this machine's own, or one of `allowed`, the names the
/// config allows (`--allow-host`).
fn is_own_name(allowed: &[String], name: &str) -> bool {
    is_loopback_name(name) || is_allowed_name(allowed, name)
}

fn is_allowed_name(allowed: &[String], name: &str) -> bool {
    !name.is_empty() && allowed.iter().any(|a| a == name)
}

/// Where the caller is, as the page shows it: on this machine, or on another one that reaches
/// this server through a reverse proxy here.
#[derive(Clone, Copy, PartialEq, Eq, Debug, serde::Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Place {
    Local,
    Remote,
}

/// Decided by the name the request is under: a name the config allows (`--allow-host`), which
/// only a reverse proxy forwarding from elsewhere sends, is remote; this machine's own names,
/// and any other, are local. (The API refuses other names; the page itself doesn't need them.)
pub fn place(allowed: &[String], headers: &HeaderMap) -> Place {
    let name = host_name(header_str(headers, header::HOST).unwrap_or(""));
    if !is_loopback_name(&name) && is_allowed_name(allowed, &name) {
        Place::Remote
    } else {
        Place::Local
    }
}

/// The request's Host is one of the names nektar answers to.
fn host_is_own(allowed: &[String], headers: &HeaderMap) -> bool {
    is_own_name(
        allowed,
        &host_name(header_str(headers, header::HOST).unwrap_or("")),
    )
}

/// The authority of an origin (`http://host:port`), as written.
fn origin_authority(origin: &str) -> &str {
    let rest = origin.split_once("://").map_or("", |(_, rest)| rest);
    rest.split(['/', '?', '#']).next().unwrap_or("")
}

/// No Origin, or one under a name nektar answers to: not a page on another site.
fn origin_is_own(allowed: &[String], headers: &HeaderMap) -> bool {
    match header_str(headers, header::ORIGIN) {
        None => true,
        Some(origin) => {
            let name = host_name(origin_authority(origin));
            !name.is_empty() && is_own_name(allowed, &name)
        }
    }
}

/// Answers a preflight, and refuses API requests from other names or other sites, and those
/// without the app's key that must bring one.
pub async fn check_api_caller(
    State(app): State<Arc<App>>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    mut request: Request,
    next: Next,
) -> Response {
    if request.method() == Method::OPTIONS {
        return (StatusCode::NO_CONTENT, [(header::CONTENT_LENGTH, "0")]).into_response();
    }
    request.headers_mut().remove(APP_MARK);
    let path = request.uri().path().to_owned();
    let path = path.as_str();
    let is_api = API_PATHS.iter().any(|p| path.starts_with(p)) || path == "/v1/responses";
    if is_api {
        let headers = request.headers();
        let allowed = &app.config.allowed_hosts;
        if !host_is_own(allowed, headers) {
            let name = host_name(header_str(headers, header::HOST).unwrap_or(""));
            let message = format!(
                "Host header {name:?} not allowed: nektar answers only to this machine's own names \
                 (127.0.0.1, localhost, [::1]) and those --allow-host names"
            );
            return reply(StatusCode::FORBIDDEN, json!({"error": message}));
        }
        let changes_something = !matches!(*request.method(), Method::GET | Method::HEAD);
        if changes_something && !origin_is_own(allowed, headers) {
            let origin = header_str(headers, header::ORIGIN).unwrap_or("");
            let message =
                format!("Origin {origin:?} not allowed: only nektar's own page may call it");
            return reply(StatusCode::FORBIDDEN, json!({"error": message}));
        }
        if let Err(refusal) = check_app_key(&app, peer, path, &mut request).await {
            return refusal;
        }
    }
    let caller = request
        .extensions()
        .get::<CallerApp>()
        .map(|app| app.name.clone());
    let mut response = next.run(request).await;
    // for the request's span and its metrics
    if let Some(name) = caller {
        response
            .extensions_mut()
            .insert(crate::telemetry::http::AppName(name));
    }
    response
}

/// Whether a request to `path` must bring an app's key: any under `/apps`, and from elsewhere
/// any but the page's.
fn needs_app_key(app: &App, peer: SocketAddr, path: &str, headers: &HeaderMap) -> bool {
    if path.starts_with("/apps") {
        return true;
    }
    let from_here =
        peer_is_local(peer) && place(&app.config.allowed_hosts, headers) == Place::Local;
    let from_page = has_page_header(headers) && is_from_page(app, headers, peer);
    !from_here && !from_page
}

/// The app key a request brings: `Authorization: Bearer nk_...`, or `X-Api-Key: nk_...`.
fn brought_key(headers: &HeaderMap) -> Option<&str> {
    let bearer = header_str(headers, header::AUTHORIZATION)
        .and_then(|value| value.trim().strip_prefix("Bearer "))
        .map(str::trim);
    bearer
        .or_else(|| headers.get("x-api-key").and_then(|v| v.to_str().ok()))
        .filter(|key| key.starts_with(crate::store::KEY_PREFIX))
}

/// Takes the app key a request brings: refuses one no app has, and a request that must bring one
/// and doesn't. A key taken goes no further: [`APP_MARK`] stands for it, and the app rides on
/// the request as a [`CallerApp`].
async fn check_app_key(
    app: &Arc<App>,
    peer: SocketAddr,
    path: &str,
    request: &mut Request,
) -> Result<(), Response> {
    let needed = needs_app_key(app, peer, path, request.headers());
    let Some(key) = brought_key(request.headers()).map(str::to_owned) else {
        if !needed {
            return Ok(());
        }
        let none_yet = app
            .store
            .run(|store| store.apps().map(|apps| apps.is_empty()))
            .await
            .unwrap_or(false);
        let message = if none_yet {
            "Nektar asks for an app's key here, and has no apps yet: make one in Nektar's \
             Settings → Apps, and send its key as Authorization: Bearer nk_..."
        } else {
            "Nektar asks for an app's key here: send it as Authorization: Bearer nk_... \
             (Nektar's Settings → Apps makes one)."
        };
        return Err(unauthorized(message));
    };
    let found = app.store.run(move |store| store.app_of_key(&key)).await;
    let Ok(Some(found)) = found else {
        return Err(unauthorized(
            "That key is no app's in Nektar: it may have been made anew. See Nektar's \
             Settings → Apps.",
        ));
    };
    let headers = request.headers_mut();
    headers.remove(header::AUTHORIZATION);
    headers.remove("x-api-key");
    if let Ok(mark) = found.id.parse() {
        headers.insert(APP_MARK, mark);
    }
    request.extensions_mut().insert(CallerApp {
        id: found.id,
        name: found.name,
    });
    Ok(())
}

fn unauthorized(message: &str) -> Response {
    let mut response = crate::json::error(StatusCode::UNAUTHORIZED, message);
    response.headers_mut().insert(
        header::WWW_AUTHENTICATE,
        axum::http::HeaderValue::from_static("Bearer"),
    );
    response
}

/// A request from nektar's own page: the caller is on this machine (a browser here, or a
/// reverse proxy here forwarding from elsewhere), and it names this server exactly as the page
/// does, in its Host and in its Origin when it sends one. That name is `127.0.0.1` or
/// `localhost` with this server's port, over http; or a name the config allows, over http or
/// https, as the proxy serves it. For the routes only the page may use.
pub fn is_from_page(app: &App, headers: &HeaderMap, peer: SocketAddr) -> bool {
    if !peer_is_local(peer) {
        return false;
    }
    let Some(host) = header_str(headers, header::HOST).map(str::trim) else {
        return false;
    };
    let loopback = [
        format!("127.0.0.1:{}", app.port),
        format!("localhost:{}", app.port),
    ];
    let allowed = is_allowed_name(&app.config.allowed_hosts, &host_name(host));
    if !allowed && !loopback.iter().any(|h| h == host) {
        return false;
    }
    match header_str(headers, header::ORIGIN) {
        None => true,
        Some(origin) if allowed => ["http", "https"]
            .iter()
            .any(|scheme| origin.eq_ignore_ascii_case(&format!("{scheme}://{host}"))),
        Some(origin) => origin == format!("http://{host}"),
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

/// For the routes only the page may use: refuses a request that isn't from it. Every request
/// carries the page's header, a read too: another site can't read the answer to a plain `GET`
/// (an `<img src>`), but it would still make the server act, such as search the web. To send a
/// change, it carries a JSON body as well. A route in this layer is closed to everything else
/// without a line of its own.
pub async fn require_page(
    State(app): State<Arc<App>>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    request: Request,
    next: Next,
) -> Response {
    let headers = request.headers();
    let allowed = match *request.method() {
        Method::GET | Method::HEAD | Method::DELETE => has_page_header(headers),
        _ => is_page_change(headers),
    };
    if !allowed || !is_from_page(&app, headers, peer) {
        return not_from_page();
    }
    next.run(request).await
}

/// For the pictures the page shows and the files it has the browser save, which are reads that
/// change nothing: an `<img>`'s or a link's request can't carry the page's header, so what tells it from another site's is the browser's
/// own word, `Sec-Fetch-Site`, which no page can set. A browser leaves it out only under a name
/// served over plain http that isn't this machine's; then another site that knows a file's
/// address (a hash or a chat's id can't be guessed, a type of document's name can) could have the
/// browser fetch it, but still couldn't read it.
pub async fn require_page_link(
    State(app): State<Arc<App>>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    request: Request,
    next: Next,
) -> Response {
    let headers = request.headers();
    if !is_from_page(&app, headers, peer) || !is_same_site_link(headers) {
        return not_from_page();
    }
    next.run(request).await
}

/// The browser says the request comes from the page (`same-origin`) or the user (`none`: an
/// address typed, or a download tried again), or doesn't say.
fn is_same_site_link(headers: &HeaderMap) -> bool {
    headers
        .get("sec-fetch-site")
        .is_none_or(|site| site == "same-origin" || site == "none")
}

/// The 403 for a request that isn't from the page.
pub fn not_from_page() -> Response {
    reply(
        StatusCode::FORBIDDEN,
        json!({"error": "only for the nektar page on this machine"}),
    )
}

/// The Authorization header for FLM, for an app whose key the guard took, or from the page's
/// session cookie: only for a caller on this machine, under a name nektar answers to, from an origin under that name that matches its
/// Host. A request that brings its own credentials keeps them.
pub fn session_auth(app: &App, headers: &HeaderMap, peer: SocketAddr) -> Option<String> {
    // an app whose key the guard took
    if headers.contains_key(APP_MARK) {
        return own_auth(app);
    }
    if app.config.api_key.is_empty()
        || headers.contains_key(header::AUTHORIZATION)
        || headers.contains_key("x-api-key")
    {
        return None;
    }
    let allowed = &app.config.allowed_hosts;
    if !peer_is_local(peer) || !host_is_own(allowed, headers) {
        return None;
    }
    if let Some(origin) = header_str(headers, header::ORIGIN) {
        let authority = origin_authority(origin);
        let host = header_str(headers, header::HOST).unwrap_or("").trim();
        if !is_own_name(allowed, &host_name(authority)) || !authority.eq_ignore_ascii_case(host) {
            return None;
        }
    }
    let cookie = cookie_value(headers, SESSION_COOKIE)?;
    constant_time_eq(cookie.as_bytes(), app.session_token.as_bytes())
        .then(|| format!("Bearer {}", app.config.api_key))
}

/// The Authorization header for FLM on a request nektar makes itself, such as a turn's: the
/// key the page's session stands for.
pub fn own_auth(app: &App) -> Option<String> {
    (!app.config.api_key.is_empty()).then(|| format!("Bearer {}", app.config.api_key))
}

/// Whether the page served to this caller gets the session cookie.
pub fn gets_session_cookie(app: &App, headers: &HeaderMap, peer: SocketAddr) -> bool {
    !app.config.api_key.is_empty()
        && peer_is_local(peer)
        && host_is_own(&app.config.allowed_hosts, headers)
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
        let allowed = ["nektar.example.dev".to_owned()];
        let with_origin = |origin: &str, allowed: &[String]| {
            let mut headers = HeaderMap::new();
            headers.insert(header::ORIGIN, origin.parse().unwrap());
            origin_is_own(allowed, &headers)
        };
        assert!(origin_is_own(&[], &HeaderMap::new()));
        assert!(with_origin("http://127.0.0.1:8790", &[]));
        assert!(with_origin("http://[::1]:5173", &[]));
        assert!(!with_origin("http://evil.example", &[]));
        assert!(!with_origin("null", &[]));
        // a name the config allows, and only that one
        assert!(!with_origin("https://nektar.example.dev", &[]));
        assert!(with_origin("https://nektar.example.dev", &allowed));
        assert!(!with_origin(
            "https://nektar.example.dev.evil.example",
            &allowed
        ));
        assert!(!with_origin("https://evil.example", &allowed));
    }

    #[test]
    fn a_name_the_config_allows_is_remote_and_this_machine_s_own_are_local() {
        let allowed = ["nektar.example.dev".to_owned(), "localhost".to_owned()];
        let under = |host: &str| {
            let mut headers = HeaderMap::new();
            headers.insert(header::HOST, host.parse().unwrap());
            place(&allowed, &headers)
        };
        assert_eq!(under("nektar.example.dev"), Place::Remote);
        assert_eq!(under("Nektar.Example.Dev:443"), Place::Remote);
        assert_eq!(under("127.0.0.1:8790"), Place::Local);
        assert_eq!(under("[::1]:8790"), Place::Local);
        // allowed or not, this machine's own name is local
        assert_eq!(under("localhost:8790"), Place::Local);
        assert_eq!(under("nektar.example.dev.evil.example"), Place::Local);
        assert_eq!(place(&allowed, &HeaderMap::new()), Place::Local);
        assert_eq!(place(&[], &HeaderMap::new()), Place::Local);
    }

    #[test]
    fn allowed_names_are_compared_as_names() {
        assert_eq!(
            crate::allowed_hosts([
                " Nektar.Example.Dev ",
                "comfy.example.dev:443",
                "",
                "x.dev."
            ]),
            ["nektar.example.dev", "comfy.example.dev", "x.dev"]
        );
    }
}
