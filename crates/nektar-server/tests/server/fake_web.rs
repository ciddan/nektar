//! Stand-ins for the web: a search engine, a server of pages and files, and the services the map
//! tool asks.

use super::*;

/// A stand-in SearXNG: healthy, with one answer, a duplicate result and a non-web link. Its
/// general engines are bing and brave. It keeps the query strings of the searches it is sent.
/// Searched for pictures (`engines=bing+images`), it finds three, with their thumbnails at
/// `pics.test`, which it serves itself: a PNG, one too large to keep, and a page. For "gallery"
/// it finds eight, of which the first and the fourth have no thumbnail. Yahoo, asked alone,
/// doesn't answer.
pub(super) async fn fake_searx() -> (
    String,
    Served,
    std::sync::Arc<std::sync::Mutex<Vec<String>>>,
) {
    use axum::routing::get;
    let searches = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
    let seen = searches.clone();
    let app = axum::Router::new()
        .route("/healthz", get(|| async { "OK" }))
        .route(
            "/config",
            get(|| async {
                axum::Json(json!({"engines": [
                    {"name": "brave", "categories": ["general", "web"], "enabled": true},
                    {"name": "bing", "categories": ["general", "web"], "enabled": true},
                    {"name": "bing images", "categories": ["images"], "enabled": true},
                    {"name": "yahoo", "categories": ["general"], "enabled": false},
                ]}))
            }),
        )
        .route(
            "/thumb/{name}",
            get(|axum::extract::Path(name): axum::extract::Path<String>| async move {
                use axum::http::header::CONTENT_TYPE;
                match name.as_str() {
                    "castle.png" => ([(CONTENT_TYPE, "image/png")], png_picture()),
                    // a picture each, by its number
                    name if name.starts_with("gallery") => {
                        let mut picture = png_picture();
                        picture.extend(name.as_bytes());
                        ([(CONTENT_TYPE, "image/png")], picture)
                    }
                    "huge.jpg" => ([(CONTENT_TYPE, "image/jpeg")], vec![0xff; 2 << 20]),
                    _ => ([(CONTENT_TYPE, "text/html")], b"<html>not a picture</html>".to_vec()),
                }
            }),
        )
        .route(
            "/search",
            get(move |uri: axum::http::Uri, headers: axum::http::HeaderMap| async move {
                let query = uri.query().unwrap_or("").to_owned();
                seen.lock().unwrap().push(query.clone());
                if query.contains("engines=bing+images") {
                    let port = headers
                        .get(axum::http::header::HOST)
                        .and_then(|h| h.to_str().ok())
                        .and_then(|h| h.rsplit(':').next())
                        .unwrap_or_default()
                        .to_owned();
                    let thumb = |name: &str| format!("http://pics.test:{port}/thumb/{name}");
                    if query.contains("q=gallery") {
                        let picture = |n: usize| {
                            let name = if n == 1 || n == 4 { "page.html".to_owned() } else { format!("gallery{n}.png") };
                            json!({"title": format!("Picture {n}"), "url": "https://example.com/gallery",
                                   "img_src": format!("https://example.com/{n}.png"),
                                   "thumbnail_src": thumb(&name), "engine": "bing images"})
                        };
                        return axum::Json(json!({
                            "results": (1..=8).map(picture).collect::<Vec<_>>(),
                            "unresponsive_engines": [],
                        }));
                    }
                    return axum::Json(json!({
                        "results": [
                            {"title": "Kalmar  slott", "url": "https://example.com/kalmar",
                             "img_src": "https://example.com/kalmar.jpg", "thumbnail_src": thumb("castle.png"),
                             "resolution": "1600 x 1067", "img_format": "jpeg", "engine": "bing images"},
                            {"title": "Too large", "url": "https://example.com/huge",
                             "img_src": "https://example.com/huge.jpg", "thumbnail_src": thumb("huge.jpg"),
                             "engine": "bing images"},
                            {"title": "A page", "url": "https://example.com/page",
                             "img_src": "https://example.com/page.jpg", "thumbnail_src": thumb("page.html"),
                             "engine": "bing images"},
                        ],
                        "unresponsive_engines": [],
                    }));
                }
                // more results than one page of Nektar's: 1 to 8, then 7 to 14, then no more
                if query.contains("q=many") {
                    let numbers = match query.split("pageno=").nth(1) {
                        None => 1..=8,
                        Some("2") => 7..=14,
                        Some(_) => return axum::Json(json!({"results": [], "unresponsive_engines": []})),
                    };
                    let result = |n| json!({"title": format!("Result {n}"), "content": "",
                                            "url": format!("https://example.com/{n}"), "engine": "brave"});
                    return axum::Json(json!({
                        "results": numbers.map(result).collect::<Vec<_>>(),
                        "answers": ["42"],
                        "unresponsive_engines": [],
                    }));
                }
                if query.ends_with("engines=yahoo") {
                    return axum::Json(json!({
                        "results": [],
                        "unresponsive_engines": [["yahoo", "too many requests"]],
                    }));
                }
                axum::Json(json!({
                    "results": [
                        {"title": "First  <b>result</b>", "url": "https://example.com/a",
                         "content": "About   a", "engine": "brave", "publishedDate": "2026-11-30T08:00:00"},
                        {"title": "Again", "url": "https://example.com/a", "content": "", "engine": "bing"},
                        {"title": "Mail", "url": "mailto:someone@example.com", "content": "", "engine": "bing"},
                        {"title": "Second", "url": "https://example.org/b", "content": "About b", "engine": "bing"},
                    ],
                    "answers": ["42", {"answer": "forty-two"}, "more"],
                    "unresponsive_engines": [["duckduckgo", "CAPTCHA"]],
                }))
            }),
        );
    let served = serve(0, app).await.unwrap();
    (served.url(), served, searches)
}

/// A stand-in SearXNG whose thumbnails are at `pics.test`, and Nektar asking it: its address
/// and the searches it was sent.
pub(super) async fn searching_pictures() -> (
    Nektar,
    Served,
    std::sync::Arc<std::sync::Mutex<Vec<String>>>,
) {
    let (searx, task, searches) = fake_searx().await;
    let address: std::net::SocketAddr = searx.trim_start_matches("http://").parse().unwrap();
    let nektar = nektar_with(Options {
        searx: Some(searx),
        web_resolve: vec![("pics.test".to_owned(), address)],
        ..Options::default()
    })
    .await;
    (nektar, task, searches)
}

/// A PNG's first bytes, which is all the stand-in web server's map has.
const MAP_PNG: &[u8] = b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR a map";

/// A stand-in web server for files, its address: a CSV file, a picture at a link without an
/// extension that redirects, a file of 2 MB, and a link that redirects to this machine.
pub(super) async fn fake_files() -> (std::net::SocketAddr, Served) {
    use axum::http::header;
    use axum::response::Redirect;
    use axum::routing::get;
    let app = axum::Router::new()
        .route(
            "/data/towns.csv",
            get(|| async {
                (
                    [(header::CONTENT_TYPE, "text/csv; charset=utf-8")],
                    "name,people\nKalmar,41000\n",
                )
            }),
        )
        // two files of one name, a year apart
        .route(
            "/2023/towns.csv",
            get(|| async { ([(header::CONTENT_TYPE, "text/csv")], "Kalmar,40000\n") }),
        )
        .route(
            "/2024/towns.csv",
            get(|| async { ([(header::CONTENT_TYPE, "text/csv")], "Kalmar,41000\n") }),
        )
        // a name longer, in bytes, than a file system takes
        .route(
            "/long",
            get(|| async {
                let name: String = "中".repeat(100);
                let encoded: String = format!("{name}.csv")
                    .bytes()
                    .map(|b| format!("%{b:02X}"))
                    .collect();
                (
                    [
                        (header::CONTENT_TYPE, "text/csv".to_owned()),
                        (
                            header::CONTENT_DISPOSITION,
                            format!("attachment; filename*=UTF-8''{encoded}"),
                        ),
                    ],
                    "long,name\n",
                )
            }),
        )
        // like Overpass: no file for anything that claims to be a browser
        .route(
            "/picky",
            get(|headers: header::HeaderMap| async move {
                let agent = headers
                    .get(header::USER_AGENT)
                    .and_then(|v| v.to_str().ok())
                    .unwrap_or_default()
                    .to_owned();
                if agent.starts_with("Mozilla/") {
                    return (axum::http::StatusCode::NOT_ACCEPTABLE, String::new());
                }
                (axum::http::StatusCode::OK, format!("agent\n{agent}\n"))
            }),
        )
        // a page that links to its data, and the data
        .route(
            "/stats/kalmar",
            get(|| async {
                (
                    [(header::CONTENT_TYPE, "text/html; charset=utf-8")],
                    r#"<html><head><title>Kalmar in numbers</title></head><body>
                    <nav><a href="/">Home</a></nav>
                    <main><h1>Kalmar</h1><p>About 41,000 people live in Kalmar, as the
                    <a href="../data/towns.csv">table of towns</a> shows; all of it is in
                    <a href="/stats/all.zip">one archive</a>. See also
                    <a href="/stats/about.html">how it was counted</a>.</p></main>
                    </body></html>"#,
                )
            }),
        )
        .route(
            "/stats/all.zip",
            get(|| async {
                (
                    [(header::CONTENT_TYPE, "application/zip")],
                    b"PK\x03\x04\x14\0\0\0\x08\0rest of the archive".to_vec(),
                )
            }),
        )
        .route(
            "/stats/towns.json",
            get(|| async {
                (
                    [(header::CONTENT_TYPE, "application/json")],
                    r#"{"Kalmar": 41000, "Växjö": 97000}"#,
                )
            }),
        )
        .route(
            "/stats/report.pdf",
            get(|| async {
                (
                    [(header::CONTENT_TYPE, "application/pdf")],
                    b"%PDF-1.7\n1 0 obj << /Type /Catalog >> endobj\n".to_vec(),
                )
            }),
        )
        // a table longer than the 8 kB its type is told by, its columns apart by tabs
        .route(
            "/stats/long.tsv",
            get(|| async {
                (
                    [(header::CONTENT_TYPE, "text/tab-separated-values")],
                    long_table(),
                )
            }),
        )
        // a page nested deeper than any page is
        .route(
            "/stats/deep",
            get(|| async {
                let depth = 100_000;
                (
                    [(header::CONTENT_TYPE, "text/html")],
                    format!(
                        "<html><body>{}deep{}</body></html>",
                        "<div>".repeat(depth),
                        "</div>".repeat(depth)
                    ),
                )
            }),
        )
        // the page about Kalmar, moved: its links are relative to where it is now
        .route(
            "/a/b/c/kalmar",
            get(|| async { Redirect::to("/stats/kalmar") }),
        )
        .route(
            "/stats/gone",
            get(|| async { (axum::http::StatusCode::NOT_FOUND, "Not here") }),
        )
        .route("/export", get(|| async { Redirect::to("/tiles/export") }))
        .route(
            "/tiles/export",
            get(|| async { ([(header::CONTENT_TYPE, "image/png")], MAP_PNG) }),
        )
        .route(
            "/big",
            get(|| async {
                (
                    [(header::CONTENT_TYPE, "application/octet-stream")],
                    vec![7u8; 2 << 20],
                )
            }),
        )
        .route(
            "/away",
            get(|| async { Redirect::to("http://127.0.0.1:9/secret") }),
        )
        // no length said: a stream that never ends
        .route(
            "/endless",
            get(|| async {
                let piece = bytes::Bytes::from(vec![7u8; 64 << 10]);
                let pieces =
                    futures_util::StreamExt::map(futures_util::stream::repeat(piece), |piece| {
                        Ok::<_, std::io::Error>(piece)
                    });
                axum::body::Body::from_stream(pieces)
            }),
        );
    let served = serve(0, app).await.unwrap();
    (served.addr, served)
}

/// A table of 1,200 lines, more than 8 kB: each line's number, two tabs, and the number again.
pub(super) fn long_table() -> String {
    (1..=1200).map(|n| format!("line {n}\t\t{n}\n")).collect()
}

/// Nektar with web search and running code, its pages and files fetched from `fake_files`.
pub(super) async fn fetching(dir: &Path) -> (Nektar, u16, Served) {
    let (address, files) = fake_files().await;
    let nektar = nektar_with(Options {
        podman: Some(fake_podman(dir)),
        web_resolve: vec![("files.test".to_owned(), address)],
        ..Options::default()
    })
    .await;
    fs::write(dir.join("podman/image"), "").unwrap();
    let settings = json!({"advancedTools": true, "webRounds": FETCHING_ROUNDS});
    let saved = call(&nektar, "PUT", "/store/settings", Some(settings), &PAGE).await;
    assert_eq!(saved.status, 204, "{}", saved.text());
    (nektar, address.port(), files)
}

/// The rounds of searches and pages an answer has in the tests with [`fetching`]'s Nektar.
const FETCHING_ROUNDS: u64 = 3;

/// A stand-in for the services the map tool asks, at `places.test`: Nominatim (which fails for
/// Öland), Photon, and Wikipedia in English and Swedish, with a picture. It keeps the
/// User-Agent and query of each request to the geocoders.
pub(super) async fn fake_places() -> (
    std::net::SocketAddr,
    std::sync::Arc<std::sync::Mutex<Vec<(String, String)>>>,
    Served,
) {
    use axum::extract::{Path as UrlPath, Query};
    use axum::http::{HeaderMap, StatusCode, header};
    use axum::response::IntoResponse;
    use axum::routing::get;
    use std::collections::HashMap;
    use std::sync::{Arc, Mutex};

    let asked: Arc<Mutex<Vec<(String, String)>>> = Arc::default();
    let agent = |headers: &HeaderMap| {
        headers
            .get(header::USER_AGENT)
            .and_then(|v| v.to_str().ok())
            .unwrap_or_default()
            .to_owned()
    };
    let nominatim = {
        let asked = asked.clone();
        move |headers: HeaderMap, Query(q): Query<HashMap<String, String>>| async move {
            let query = q.get("q").cloned().unwrap_or_default();
            asked.lock().unwrap().push((agent(&headers), query.clone()));
            let found = match query.as_str() {
                "Kalmar" => json!([{
                    "osm_type": "relation", "osm_id": 935_485, "lat": "56.6634", "lon": "16.3567",
                    "type": "administrative", "addresstype": "city", "name": "Kalmar",
                    "address": {"county": "Kalmar County", "country": "Sweden"},
                    "extratags": {"wikipedia": "sv:Kalmar"},
                    "boundingbox": ["56.62", "56.71", "16.25", "16.42"],
                }]),
                "Kalmar slott" => json!([{
                    "osm_type": "way", "osm_id": 2_486_771, "lat": "56.6589", "lon": "16.3540",
                    "type": "castle", "addresstype": "historic", "name": "Kalmar slott",
                    "address": {"county": "Kalmar County", "country": "Sweden"},
                    "extratags": {"wikipedia": "sv:Kalmar slott"},
                }]),
                "Öland" => return StatusCode::SERVICE_UNAVAILABLE.into_response(),
                _ => json!([]),
            };
            axum::Json(found).into_response()
        }
    };
    let photon = {
        let asked = asked.clone();
        move |headers: HeaderMap, Query(q): Query<HashMap<String, String>>| async move {
            let query = q.get("q").cloned().unwrap_or_default();
            asked
                .lock()
                .unwrap()
                .push((agent(&headers), format!("photon {query}")));
            let features = if query == "Öland" {
                json!([{
                    "geometry": {"type": "Point", "coordinates": [16.65, 56.75]},
                    "properties": {"osm_type": "R", "osm_id": 1_430_587, "osm_value": "island",
                                   "name": "Öland", "state": "Kalmar County", "country": "Sweden"},
                }])
            } else {
                json!([])
            };
            axum::Json(json!({"type": "FeatureCollection", "features": features}))
        }
    };
    let langlinks = |UrlPath(lang): UrlPath<String>, Query(q): Query<HashMap<String, String>>| async move {
        let title = q.get("titles").cloned().unwrap_or_default();
        let links = if lang == "sv"
            && title == "Kalmar"
            && q.get("lllang").map(String::as_str) == Some("en")
        {
            json!([{"lang": "en", "title": "Kalmar"}])
        } else {
            json!([])
        };
        axum::Json(json!({"query": {"pages": [{"title": title, "langlinks": links}]}}))
    };
    let summary = |headers: HeaderMap, UrlPath((lang, title)): UrlPath<(String, String)>| async move {
        let host = headers
            .get(header::HOST)
            .and_then(|v| v.to_str().ok())
            .unwrap_or_default()
            .to_owned();
        match (lang.as_str(), title.as_str()) {
            ("en", "Kalmar") => axum::Json(json!({
                "type": "standard", "title": "Kalmar",
                "extract": "Kalmar is a city in the southeast of Sweden. It has a castle.",
                "content_urls": {"desktop": {"page": "https://en.wikipedia.org/wiki/Kalmar"}},
                "thumbnail": {"source": format!("http://{host}/thumb/kalmar.png")},
            }))
            .into_response(),
            ("sv", "Kalmar_slott") => axum::Json(json!({
                "type": "standard", "title": "Kalmar slott",
                "extract": "Kalmar slott är ett slott i Kalmar.",
                "content_urls": {"desktop": {"page": "https://sv.wikipedia.org/wiki/Kalmar_slott"}},
            }))
            .into_response(),
            _ => StatusCode::NOT_FOUND.into_response(),
        }
    };
    let app = axum::Router::new()
        .route("/nominatim/search", get(nominatim))
        .route("/photon/api", get(photon))
        .route("/wiki/{lang}/w/api.php", get(langlinks))
        .route(
            "/wiki/{lang}/api/rest_v1/page/summary/{title}",
            get(summary),
        )
        .route(
            "/thumb/kalmar.png",
            get(|| async { ([(header::CONTENT_TYPE, "image/png")], MAP_PNG) }),
        );
    let served = serve(0, app).await.unwrap();
    (served.addr, asked, served)
}
