//! The page: the Svelte app built from `web/`.
//!
//! Vite names built assets after their content, so `assets/` is cached for good; `index.html`
//! never is, so a new build shows on the next load.

use std::net::SocketAddr;
use std::path::{Path, PathBuf};

use axum::body::Body;
use axum::http::{HeaderMap, HeaderValue, StatusCode, header};
use axum::response::{IntoResponse, Response};
use percent_encoding::percent_decode_str;

use crate::App;
use crate::guards::{SESSION_COOKIE, gets_session_cookie};

const CONTENT_TYPES: [(&str, &str); 13] = [
    ("html", "text/html; charset=utf-8"),
    ("js", "text/javascript; charset=utf-8"),
    ("mjs", "text/javascript; charset=utf-8"),
    ("wasm", "application/wasm"),
    ("css", "text/css; charset=utf-8"),
    ("svg", "image/svg+xml"),
    ("png", "image/png"),
    ("ico", "image/x-icon"),
    ("json", "application/json"),
    ("ttf", "font/ttf"),
    ("woff", "font/woff"),
    ("woff2", "font/woff2"),
    ("map", "application/json"),
];

/// A file of the built page, by its URL path.
pub async fn serve(app: &App, path: &str, headers: &HeaderMap, peer: SocketAddr) -> Response {
    let root = &app.config.static_dir;
    if !root.join("index.html").is_file() {
        return not_built();
    }
    let Some(file) = resolve(root, path) else {
        return StatusCode::NOT_FOUND.into_response();
    };
    let Ok(body) = tokio::fs::read(&file).await else {
        return StatusCode::NOT_FOUND.into_response();
    };

    let extension = file
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    let content_type = CONTENT_TYPES
        .iter()
        .find(|(ext, _)| *ext == extension)
        .map_or("application/octet-stream", |(_, kind)| kind);
    let in_assets = file
        .parent()
        .and_then(Path::file_name)
        .is_some_and(|dir| dir == "assets");
    let caching = if in_assets {
        "public, max-age=31536000, immutable"
    } else {
        "no-store"
    };

    let mut response = Response::new(Body::from(body));
    let response_headers = response.headers_mut();
    response_headers.insert(header::CONTENT_TYPE, HeaderValue::from_static(content_type));
    response_headers.insert(header::CACHE_CONTROL, HeaderValue::from_static(caching));
    if extension == "html" && gets_session_cookie(app, headers, peer) {
        let cookie = format!(
            "{SESSION_COOKIE}={}; HttpOnly; SameSite=Strict; Path=/",
            app.session_token
        );
        if let Ok(cookie) = HeaderValue::from_str(&cookie) {
            response_headers.insert(header::SET_COOKIE, cookie);
        }
    }
    response
}

/// The file a URL path names, if it is inside `root`.
fn resolve(root: &Path, path: &str) -> Option<PathBuf> {
    let path = percent_decode_str(path).decode_utf8().ok()?;
    let relative = match path.trim_start_matches('/') {
        "" => "index.html",
        relative => relative,
    };
    let root = root.canonicalize().ok()?;
    let file = root.join(relative).canonicalize().ok()?;
    (file.starts_with(&root) && file.is_file()).then_some(file)
}

/// No page to serve yet: how to build it.
fn not_built() -> Response {
    let body = concat!(
        "<!DOCTYPE html><html><head><meta charset=\"utf-8\"><title>nektar</title></head>",
        "<body style=\"font-family:sans-serif;max-width:40em;margin:3em auto\">",
        "<h1>The page isn't built yet</h1><p>nektar serves the app built from <code>web/</code>:</p>",
        "<pre>pnpm --dir web install\npnpm --dir web build</pre>",
        "<p>then reload this page. The API is up meanwhile.</p></body></html>",
    );
    let headers = [
        (header::CONTENT_TYPE, "text/html; charset=utf-8"),
        (header::CACHE_CONTROL, "no-store"),
    ];
    (StatusCode::SERVICE_UNAVAILABLE, headers, body).into_response()
}
