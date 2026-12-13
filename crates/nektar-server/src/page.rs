//! The page: the Svelte app built from `web/`.
//!
//! Vite names built assets after their content, so `assets/` is cached for good; `index.html`
//! never is, so a new build shows on the next load.

use std::net::SocketAddr;
use std::path::{Path, PathBuf};

use axum::body::{Body, Bytes};
use axum::http::{HeaderMap, HeaderValue, StatusCode, header};
use axum::response::{IntoResponse, Response};
use percent_encoding::percent_decode_str;
// The dependency is used only when the page is compiled into the binary.
#[cfg(debug_assertions)]
use rust_embed as _;
#[cfg(not(debug_assertions))]
use rust_embed::RustEmbed;

use crate::guards::{Place, SESSION_COOKIE, gets_session_cookie, place};
use crate::{App, system};

const CONTENT_TYPES: [(&str, &str); 14] = [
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
    ("webmanifest", "application/manifest+json"),
];

/// What the page may never do, whatever gets into it: be shown in another site's frame (which
/// could trick clicks onto it), load plugins, or have its relative addresses re-pointed. The
/// page needs none of them. Scripts aren't restricted here: the reply preview's frame takes this
/// policy over, and the pages models write carry their scripts inline.
const PAGE_POLICY: &str = "frame-ancestors 'none'; object-src 'none'; base-uri 'none'";

#[cfg(not(debug_assertions))]
#[derive(RustEmbed)]
#[folder = "../../web/dist/"]
struct BuiltPage;

/// A file of the built page, by its URL path.
pub async fn serve(app: &App, path: &str, headers: &HeaderMap, peer: SocketAddr) -> Response {
    let Ok(path) = percent_decode_str(path).decode_utf8() else {
        return StatusCode::NOT_FOUND.into_response();
    };
    let relative = match path.trim_start_matches('/') {
        "" => "index.html",
        relative => relative,
    };
    let asset = match app.config.static_dir.as_deref() {
        Some(root) => from_disk(root, relative).await,
        None => built_asset(relative).await,
    };
    let (mut body, file) = match asset {
        Ok(asset) => asset,
        Err(StatusCode::SERVICE_UNAVAILABLE) => return not_built(),
        Err(status) => return status.into_response(),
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

    if relative == "index.html"
        && let Ok(html) = std::str::from_utf8(&body)
        && let Ok(settings) = app.store.run(crate::store::Store::settings).await
        && settings.get("theme").and_then(serde_json::Value::as_str) == Some("light")
    {
        body = Bytes::from(html.replacen("data-theme=\"dark\"", "data-theme=\"light\"", 1));
    }
    if matches!(relative, "index.html" | "manifest.webmanifest")
        && place(&app.config.allowed_hosts, headers) == Place::Remote
        && let Ok(text) = std::str::from_utf8(&body)
    {
        body = Bytes::from(for_remote(text, system::hostname()));
    }

    let mut response = Response::new(Body::from(body));
    let response_headers = response.headers_mut();
    response_headers.insert(header::CONTENT_TYPE, HeaderValue::from_static(content_type));
    response_headers.insert(header::CACHE_CONTROL, HeaderValue::from_static(caching));
    response_headers.insert(
        header::X_CONTENT_TYPE_OPTIONS,
        HeaderValue::from_static("nosniff"),
    );
    if extension == "html" {
        response_headers.insert(
            header::CONTENT_SECURITY_POLICY,
            HeaderValue::from_static(PAGE_POLICY),
        );
        response_headers.insert(
            header::REFERRER_POLICY,
            HeaderValue::from_static("no-referrer"),
        );
    }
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

/// The page (or its manifest) as another machine gets it, through a reverse proxy here: marked
/// remote, so the hummingbird is blue (web/src/lib/mascot/palette.ts); titled with this
/// machine's name, which the desktop app's window takes; with the blue bird's icons.
fn for_remote(text: &str, hostname: Option<&str>) -> String {
    let mut marks = String::from("<html data-place=\"remote\"");
    let mut text = text.replace("\"/icon-", "\"/icon-remote-");
    if let Some(name) = hostname {
        let name = escape_html(name);
        marks += &format!(" data-hostname=\"{name}\"");
        text = text.replacen(
            "<title>Nektar</title>",
            &format!("<title>Nektar \u{2014} {name}</title>"),
            1,
        );
    }
    text.replacen("<html", &marks, 1)
}

fn escape_html(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

#[cfg(debug_assertions)]
async fn built_asset(relative: &str) -> Result<(Bytes, PathBuf), StatusCode> {
    let root = Path::new(concat!(env!("CARGO_MANIFEST_DIR"), "/../../web/dist"));
    from_disk(root, relative).await
}

#[cfg(not(debug_assertions))]
async fn built_asset(relative: &str) -> Result<(Bytes, PathBuf), StatusCode> {
    let asset = BuiltPage::get(relative).ok_or(StatusCode::NOT_FOUND)?;
    let data = match asset.data {
        std::borrow::Cow::Borrowed(bytes) => Bytes::from_static(bytes),
        std::borrow::Cow::Owned(bytes) => Bytes::from(bytes),
    };
    Ok((data, PathBuf::from(relative)))
}

async fn from_disk(root: &Path, relative: &str) -> Result<(Bytes, PathBuf), StatusCode> {
    if !root.join("index.html").is_file() {
        return Err(StatusCode::SERVICE_UNAVAILABLE);
    }
    let file = resolve(root, relative).ok_or(StatusCode::NOT_FOUND)?;
    let data = tokio::fs::read(&file)
        .await
        .map_err(|_| StatusCode::NOT_FOUND)?;
    Ok((Bytes::from(data), file))
}

/// The file a URL path names, if it is inside `root`.
fn resolve(root: &Path, relative: &str) -> Option<PathBuf> {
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_page_served_elsewhere_is_marked_named_and_given_the_blue_icons() {
        let page = "<!doctype html>\n<html lang=\"en\" data-theme=\"dark\"><head>\
                    <link rel=\"icon\" href=\"/icon-192.png\" /><title>Nektar</title></head></html>";
        assert_eq!(
            for_remote(page, Some("tower")),
            "<!doctype html>\n<html data-place=\"remote\" data-hostname=\"tower\" lang=\"en\" \
             data-theme=\"dark\"><head><link rel=\"icon\" href=\"/icon-remote-192.png\" />\
             <title>Nektar \u{2014} tower</title></head></html>"
        );
        let unnamed = for_remote(page, None);
        assert!(unnamed.contains("<html data-place=\"remote\" lang"));
        assert!(unnamed.contains("<title>Nektar</title>"));
        assert!(for_remote(page, Some("a\"<b")).contains("data-hostname=\"a&quot;&lt;b\""));

        let manifest =
            r#"{"icons": [{"src": "/icon-512.png"}, {"src": "/icon-maskable-192.png"}]}"#;
        assert_eq!(
            for_remote(manifest, Some("tower")),
            r#"{"icons": [{"src": "/icon-remote-512.png"}, {"src": "/icon-remote-maskable-192.png"}]}"#
        );
    }
}
