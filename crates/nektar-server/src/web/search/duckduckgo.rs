//! DuckDuckGo's plain pages, asked when SearXNG doesn't answer, and its bot check.

use std::collections::BTreeMap;
use std::time::{Duration, Instant};

use reqwest::StatusCode;
use scraper::{Html, Selector};
use serde_json::{Value, json};
use url::Url;

use super::clean;
use crate::http::read_capped;
use crate::telemetry::http::SendTraced;
use crate::web::{WebError, WebSearch, is_web_address};

/// DuckDuckGo's two plain pages, the second for when the first answers with its bot check:
/// from some addresses html.duckduckgo.com returns 202 and a challenge page instead of results.
pub const DUCKDUCKGO_PAGES: [&str; 2] = [
    "https://html.duckduckgo.com/html/",
    "https://lite.duckduckgo.com/lite/",
];

/// How Settings names DuckDuckGo, asked directly when SearXNG doesn't answer.
pub const DUCKDUCKGO: &str = "duckduckgo";

/// How long DuckDuckGo is left alone after it answers with its bot check.
const BOT_CHECK_PAUSE: Duration = Duration::from_secs(5 * 60);

/// The most of a DuckDuckGo results page read.
const RESULTS_MAX_BYTES: usize = 2 << 20;

impl WebSearch {
    pub(super) async fn duckduckgo(&self, query: &str) -> Result<Vec<Value>, WebError> {
        if let Some(left) = self.pause_left() {
            return Err(paused(left));
        }
        let mut rows = None;
        for page in &self.duckduckgo {
            rows = self.duckduckgo_page(page, query).await?;
            if rows.as_ref().is_some_and(|r| !r.is_empty()) {
                break;
            }
        }
        let Some(rows) = rows else {
            *self.paused_until.lock() = Some(Instant::now() + BOT_CHECK_PAUSE);
            let why = json!({"name": DUCKDUCKGO, "reason": "bot check"});
            self.remember(DUCKDUCKGO, BTreeMap::new(), vec![why]);
            return Err(paused(BOT_CHECK_PAUSE));
        };

        let mut results = Vec::new();
        for row in rows {
            let url = duckduckgo_target(&row.url);
            if !is_web_address(&url) {
                continue;
            }
            // its ads go through its own links
            let host = Url::parse(&url)
                .ok()
                .and_then(|u| u.host_str().map(str::to_owned));
            if host.is_some_and(|h| h.ends_with("duckduckgo.com")) {
                continue;
            }
            results.push(json!({
                "title": clean(&row.title, 160), "url": url, "snippet": clean(&row.snippet, 320),
                "engine": "duckduckgo", "date": null,
            }));
        }
        self.remember(
            DUCKDUCKGO,
            BTreeMap::from([(DUCKDUCKGO.to_owned(), results.len())]),
            Vec::new(),
        );
        Ok(results)
    }

    /// How long DuckDuckGo is still left alone after its bot check, if it is.
    pub(super) fn pause_left(&self) -> Option<Duration> {
        let until = (*self.paused_until.lock())?;
        until
            .checked_duration_since(Instant::now())
            .filter(|left| !left.is_zero())
    }

    /// The rows of one DuckDuckGo page; None when it answered with its bot check.
    async fn duckduckgo_page(
        &self,
        page: &str,
        query: &str,
    ) -> Result<Option<Vec<ResultRow>>, WebError> {
        let form = url::form_urlencoded::Serializer::new(String::new())
            .append_pair("q", query)
            .finish();
        let response = self
            .client
            .post(page)
            .header("Content-Type", "application/x-www-form-urlencoded")
            .body(form)
            .timeout(Duration::from_secs(15))
            .send_traced()
            .await
            .map_err(WebError::failed)?;
        let status = response.status();
        let body = read_capped(response, RESULTS_MAX_BYTES)
            .await
            .map_err(WebError::failed)?;
        let html = String::from_utf8_lossy(&body);
        let bot_check = status == StatusCode::ACCEPTED
            || html.contains("anomaly-modal")
            || html.contains("Unfortunately, bots use DuckDuckGo too");
        Ok((!bot_check).then(|| duckduckgo_rows(&html)))
    }
}

/// DuckDuckGo's bot check, for the chat and the model: search is off for a while.
fn paused(left: Duration) -> WebError {
    let minutes = left.as_secs().div_ceil(60);
    let minutes = if minutes == 1 {
        "1 minute".to_owned()
    } else {
        format!("{minutes} minutes")
    };
    WebError::Failed(format!(
        "DuckDuckGo answered with its bot check, so web search is off for {minutes}. For search \
         that keeps working, give the chat a SearXNG instance (NEKTAR_SEARX=URL, or --searx URL)"
    ))
}

struct ResultRow {
    title: String,
    url: String,
    snippet: String,
}

/// The result links and snippets of DuckDuckGo's HTML page (`result__a`, `result__snippet`) or
/// of its lite page (`result-link`, `result-snippet`).
fn duckduckgo_rows(html: &str) -> Vec<ResultRow> {
    let document = Html::parse_document(html);
    let marks = Selector::parse("a.result__a, a.result-link, .result__snippet, .result-snippet")
        .expect("a valid selector");
    let mut rows: Vec<ResultRow> = Vec::new();
    for element in document.select(&marks) {
        let text: String = element.text().collect();
        let is_link = element.value().name() == "a"
            && element
                .value()
                .classes()
                .any(|c| c == "result__a" || c == "result-link");
        if is_link {
            let url = element.value().attr("href").unwrap_or("").to_owned();
            rows.push(ResultRow {
                title: text,
                url,
                snippet: String::new(),
            });
        } else if let Some(row) = rows.last_mut() {
            row.snippet += &text;
        }
    }
    rows
}

/// DuckDuckGo's redirect links (`//duckduckgo.com/l/?uddg=...`) to the address they name.
fn duckduckgo_target(link: &str) -> String {
    let link = if link.starts_with("//") {
        format!("https:{link}")
    } else {
        link.to_owned()
    };
    let Ok(url) = Url::parse(&link) else {
        return link;
    };
    let is_redirect = url
        .host_str()
        .is_some_and(|h| h.ends_with("duckduckgo.com"))
        && url.path().starts_with("/l/");
    if is_redirect && let Some((_, target)) = url.query_pairs().find(|(key, _)| key == "uddg") {
        return target.into_owned();
    }
    link
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn duckduckgo_results_and_redirects() {
        let html = r##"<div class="result">
            <a class="result__a" href="//duckduckgo.com/l/?uddg=https%3A%2F%2Fexample.com%2Fa&amp;rut=x">Example &amp; Co</a>
            <a class="result__snippet" href="#">The <b>first</b> result</a>
          </div>
          <table><tr><td><a class="result-link" href="https://example.org/">Lite</a></td></tr>
          <tr><td class="result-snippet">From the lite page</td></tr></table>"##;
        let rows = duckduckgo_rows(html);
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0].title, "Example & Co");
        assert_eq!(rows[0].snippet, "The first result");
        assert_eq!(duckduckgo_target(&rows[0].url), "https://example.com/a");
        assert_eq!(rows[1].snippet, "From the lite page");
    }
}
