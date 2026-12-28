//! SearXNG answering a search with something other than results: the search says which status
//! it answered with, not that its answer couldn't be read.

use super::*;

/// A stand-in SearXNG that is up, and answers a search for "busy" with 429 and one for "broken"
/// with 500, each with a page of its own in place of results.
async fn refusing_searx() -> (String, tokio::task::JoinHandle<()>) {
    use axum::http::StatusCode;
    use axum::response::{Html, IntoResponse};
    use axum::routing::get;
    let app = axum::Router::new()
        .route("/healthz", get(|| async { "OK" }))
        .route(
            "/search",
            get(|uri: axum::http::Uri| async move {
                let query = uri.query().unwrap_or_default();
                if query.contains("q=busy") {
                    let page = Html("<h1>Too Many Requests</h1>");
                    return (StatusCode::TOO_MANY_REQUESTS, page).into_response();
                }
                if query.contains("q=broken") {
                    let page = Html("<h1>Internal Server Error</h1>");
                    return (StatusCode::INTERNAL_SERVER_ERROR, page).into_response();
                }
                axum::Json(json!({
                    "results": [{"title": "A result", "url": "https://example.com/a",
                                 "content": "About a", "engine": "brave"}],
                    "unresponsive_engines": [],
                }))
                .into_response()
            }),
        );
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    let task = tokio::spawn(async move {
        axum::serve(listener, app).await.unwrap();
    });
    (url, task)
}

#[tokio::test]
async fn a_search_searxng_refuses_says_the_status_it_answered_with() {
    let (searx, _task) = refusing_searx().await;
    let nektar = nektar_with(Options {
        searx: Some(searx),
        ..Options::default()
    })
    .await;

    let busy = call(&nektar, "GET", "/web/search?q=busy&n=5", None, &PAGE).await;
    assert_eq!(busy.status, 502, "{}", busy.text());
    assert_eq!(
        busy.json()["error"],
        "SearXNG answered 429 Too Many Requests: it or one of its search engines limits how \
         often it is asked"
    );
    let broken = call(&nektar, "GET", "/web/search?q=broken&n=5", None, &PAGE).await;
    assert_eq!(broken.status, 502, "{}", broken.text());
    assert_eq!(
        broken.json()["error"],
        "SearXNG answered 500 Internal Server Error"
    );

    // a search it answers is read as before
    let found = call(&nektar, "GET", "/web/search?q=fine&n=5", None, &PAGE).await;
    assert_eq!(found.status, 200, "{}", found.text());
    assert_eq!(found.json()["results"][0]["url"], "https://example.com/a");
}
