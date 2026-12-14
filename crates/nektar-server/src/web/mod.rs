//! Web search for the chat: results for a query, then the readable text of the pages the model
//! chooses to open.
//!
//! The results come from a SearXNG instance when one is named (`--searx`), else from
//! DuckDuckGo's plain HTML page, which needs no key. What the model reads is short on purpose:
//! every character is prompt FLM has to read.
//!
//! DuckDuckGo answers searches that come too often with a bot check instead of results. Then
//! nektar leaves it alone for a while, and says so, rather than asking again with every search
//! the model tries.
//!
//! Settings can turn off DuckDuckGo, and each of SearXNG's engines, or turn on one SearXNG has
//! off itself: a search then names the engines to ask. Nektar remembers which engines answered
//! the last search, for Settings to show.
//!
//! The same search again within a few minutes, as when a reply is written again, gets the
//! results of the first: the engines see each query once, and are less likely to take the
//! searches for a bot's.
//!
//! A page is opened only at a public address: no loopback, private, link-local or reserved one,
//! and redirects are checked the same way. So a page the model asks for can't reach this
//! machine's own services or its network. The check happens in the resolver the connection
//! uses, so a name can't answer a public address to the check and this machine to the
//! connection (DNS rebinding).
//!
//! A file is downloaded for the sandbox's code the same way, past the same check
//! ([`WebSearch::download`]): the server fetches it, and the sandbox, which has no network, only
//! reads it.

mod guard;
mod page_text;

use std::collections::{BTreeMap, HashMap, HashSet};
use std::net::SocketAddr;
use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use futures_util::StreamExt;
use parking_lot::Mutex;
use reqwest::{StatusCode, redirect};
use scraper::{Html, Selector};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use tokio::io::AsyncWriteExt;
use url::Url;

use self::guard::{PublicResolver, check_literal_address, check_public_url};
use self::page_text::PageText;
use crate::store::SearchChoices;

const USER_AGENT: &str = "Mozilla/5.0 (nektar local search)";

/// DuckDuckGo's two plain pages, the second for when the first answers with its bot check:
/// from some addresses html.duckduckgo.com returns 202 and a challenge page instead of results.
pub const DUCKDUCKGO_PAGES: [&str; 2] = [
    "https://html.duckduckgo.com/html/",
    "https://lite.duckduckgo.com/lite/",
];

/// How Settings names DuckDuckGo, asked directly when SearXNG doesn't answer.
pub const DUCKDUCKGO: &str = "duckduckgo";

/// How Settings names one of SearXNG's engines: this, then the engine's name.
pub const SEARXNG_ENGINE: &str = "searxng/";

/// Where a search goes.
enum Provider {
    /// SearXNG, asking these engines; None: those it chooses itself
    Searx(Option<Vec<String>>),
    DuckDuckGo,
    /// nothing that answers is turned on
    Nothing,
}

/// A query as the cache knows it: the same words, whatever their case and spacing.
fn cache_key(query: &str) -> String {
    query
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .to_lowercase()
}

/// Whether SearXNG's engine `name` is asked: as Settings turned it, else as SearXNG has it.
fn is_on(choices: &SearchChoices, name: &str, default: bool) -> bool {
    let id = format!("{SEARXNG_ENGINE}{name}");
    if choices.off.contains(&id) {
        false
    } else if choices.on.contains(&id) {
        true
    } else {
        default
    }
}

/// How long a search's results are given again for the same query.
const CACHE_FOR: Duration = Duration::from_secs(10 * 60);

/// The most searches whose results are kept.
const CACHE_MOST: usize = 200;

/// How long DuckDuckGo is left alone after it answers with its bot check.
const BOT_CHECK_PAUSE: Duration = Duration::from_secs(5 * 60);

/// The most of a page read.
const PAGE_MAX_BYTES: usize = 3 << 20;

/// The most of a DuckDuckGo results page read.
const RESULTS_MAX_BYTES: usize = 2 << 20;

/// Why a search or a page failed: the request (400) or the network (502).
#[derive(Debug)]
pub enum WebError {
    BadRequest(String),
    Failed(String),
}

impl WebError {
    fn failed(error: impl std::fmt::Display) -> Self {
        Self::Failed(error.to_string())
    }
}

pub struct WebSearch {
    /// SearXNG's address; empty: DuckDuckGo
    searx: String,
    /// DuckDuckGo's result pages, tried in turn
    duckduckgo: Vec<String>,
    /// until when DuckDuckGo is left alone, after its bot check
    paused_until: Mutex<Option<Instant>>,
    /// what Settings turned off and on (store.rs)
    choices: Mutex<SearchChoices>,
    /// what the last search got: results by engine, and the engines that didn't answer
    last: Mutex<Value>,
    /// recent searches' results, by query (as `cache_key` has it) and number of results, with
    /// when they were found
    cache: Mutex<HashMap<(String, usize), (Instant, Value)>>,
    /// for the search engines
    client: reqwest::Client,
    /// for the pages the model opens and the files it downloads: public addresses only
    pages: reqwest::Client,
    /// the names `pages` reaches at an address of the tests' own, past the check
    resolved: HashSet<String>,
}

impl WebSearch {
    /// Search with SearXNG at `searx`, else DuckDuckGo's `duckduckgo` pages. `resolve` names
    /// the pages and files to fetch may be at past the public-address check, each at an address
    /// of its own: only the tests' stand-ins, never anything a user sets.
    pub fn new(searx: String, duckduckgo: Vec<String>, resolve: &[(String, SocketAddr)]) -> Self {
        let client = reqwest::Client::builder()
            .user_agent(USER_AGENT)
            .build()
            .expect("an HTTP client");
        let mut pages = reqwest::Client::builder();
        for (name, address) in resolve {
            pages = pages.resolve(name, *address);
        }
        let pages = pages
            .user_agent(USER_AGENT)
            .dns_resolver(Arc::new(PublicResolver))
            .redirect(redirect::Policy::custom(|attempt| {
                if attempt.previous().len() >= 10 {
                    return attempt.error("too many redirects");
                }
                match check_literal_address(attempt.url()) {
                    Ok(()) => attempt.follow(),
                    Err(message) => attempt.error(message),
                }
            }))
            // Through a proxy, the proxy would resolve the name, past the check.
            .no_proxy()
            .timeout(Duration::from_secs(10))
            .build()
            .expect("an HTTP client");
        Self {
            searx: searx.trim_end_matches('/').to_owned(),
            duckduckgo,
            paused_until: Mutex::new(None),
            choices: Mutex::default(),
            last: Mutex::new(Value::Null),
            cache: Mutex::default(),
            client,
            pages,
            resolved: resolve.iter().map(|(name, _)| name.clone()).collect(),
        }
    }

    /// Whether `url` may be fetched: a public address, or a name of the tests' own.
    async fn check(&self, url: &Url) -> Result<(), WebError> {
        match url.host_str() {
            Some(name) if self.resolved.contains(name) => Ok(()),
            _ => check_public_url(url).await,
        }
    }

    /// `{"search": true, "engine": ...}`: SearXNG when it answers, else DuckDuckGo; `search` is
    /// false when neither can be asked.
    pub async fn status(&self) -> Value {
        match self.provider().await {
            Provider::Searx(_) => json!({"search": true, "engine": "searxng"}),
            Provider::DuckDuckGo => json!({"search": true, "engine": DUCKDUCKGO}),
            Provider::Nothing => json!({"search": false, "engine": null}),
        }
    }

    /// Settings' choices; results found with the ones before aren't given again.
    pub fn set_choices(&self, choices: SearchChoices) {
        *self.choices.lock() = choices;
        self.cache.lock().clear();
    }

    /// Whether DuckDuckGo is asked when SearXNG doesn't answer.
    fn duckduckgo_on(&self) -> bool {
        !self
            .choices
            .lock()
            .off
            .iter()
            .any(|name| name == DUCKDUCKGO)
    }

    /// Whether Settings turned any of SearXNG's engines off or on: if not, SearXNG chooses.
    fn engines_changed(&self) -> bool {
        let choices = self.choices.lock();
        let mut named = choices.off.iter().chain(&choices.on);
        named.any(|name| name.starts_with(SEARXNG_ENGINE))
    }

    /// The engines a search asks, of SearXNG's (by name, with whether SearXNG has it on itself).
    fn engines_on(&self, engines: &[(String, bool)]) -> Vec<String> {
        let choices = self.choices.lock().clone();
        engines
            .iter()
            .filter(|(name, default)| is_on(&choices, name, *default))
            .map(|(name, _)| name.clone())
            .collect()
    }

    /// For Settings: SearXNG and its engines, DuckDuckGo, which is turned off, which a search
    /// goes to now, and what the last one got.
    pub async fn providers(&self) -> Value {
        let choices = self.choices.lock().clone();
        let searx = if self.searx.is_empty() {
            Value::Null
        } else {
            let engines = self.searx_engines().await;
            let listed: Vec<Value> = engines
                .iter()
                .flatten()
                .map(|(name, default)| {
                    let on = is_on(&choices, name, *default);
                    json!({"name": name, "on": on, "default": default})
                })
                .collect();
            json!({"address": self.searx, "answers": engines.is_some(), "engines": listed})
        };
        let using = match self.provider().await {
            Provider::Searx(_) => json!("searxng"),
            Provider::DuckDuckGo => json!(DUCKDUCKGO),
            Provider::Nothing => Value::Null,
        };
        json!({
            "searxng": searx,
            "duckduckgo": {
                "on": self.duckduckgo_on(),
                "paused": self.pause_left().map(|left| left.as_secs().max(1)),
            },
            "using": using,
            "off": choices.off,
            "on": choices.on,
            "last": self.last.lock().clone(),
        })
    }

    /// Where a search goes now: SearXNG when it answers and has an engine on, else DuckDuckGo
    /// unless it is turned off.
    async fn provider(&self) -> Provider {
        if self.searx_answers().await {
            if !self.engines_changed() {
                return Provider::Searx(None);
            }
            let engines = self.searx_engines().await.unwrap_or_default();
            let on = self.engines_on(&engines);
            if !on.is_empty() {
                return Provider::Searx(Some(on));
            }
        }
        if self.duckduckgo_on() {
            Provider::DuckDuckGo
        } else {
            Provider::Nothing
        }
    }

    /// SearXNG's engines for a general search, by name, each with whether SearXNG has it on
    /// itself; None when it doesn't answer. Engines it doesn't load (`inactive`) aren't listed.
    async fn searx_engines(&self) -> Option<Vec<(String, bool)>> {
        if self.searx.is_empty() {
            return None;
        }
        let body = self
            .client
            .get(format!("{}/config", self.searx))
            .timeout(Duration::from_secs(5))
            .send()
            .await
            .ok()?
            .error_for_status()
            .ok()?
            .bytes()
            .await
            .ok()?;
        let config: Value = serde_json::from_slice(&body).ok()?;
        let mut engines: Vec<(String, bool)> = config["engines"]
            .as_array()?
            .iter()
            .filter(|engine| {
                let categories = engine["categories"].as_array();
                categories.is_some_and(|c| c.iter().any(|c| c == "general"))
            })
            .filter_map(|engine| {
                let name = engine["name"].as_str()?.to_owned();
                Some((name, engine["enabled"] == true))
            })
            .collect();
        engines.sort();
        engines.dedup_by(|a, b| a.0 == b.0);
        Some(engines)
    }

    fn remember(&self, provider: &str, engines: BTreeMap<String, usize>, unresponsive: Vec<Value>) {
        let at = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |since| {
                u64::try_from(since.as_millis()).unwrap_or(u64::MAX)
            });
        *self.last.lock() = json!({
            "provider": provider, "at": at, "engines": engines, "unresponsive": unresponsive,
        });
    }

    async fn searx_answers(&self) -> bool {
        if self.searx.is_empty() {
            return false;
        }
        let health = self
            .client
            .get(format!("{}/healthz", self.searx))
            .timeout(Duration::from_secs(3))
            .send()
            .await;
        health.is_ok_and(|r| r.status() == StatusCode::OK)
    }

    /// Up to `n` (1 to 10) results for a query, and SearXNG's direct answers.
    pub async fn search(&self, query: &str, n: i64) -> Result<Value, WebError> {
        let query: String = query.trim().chars().take(400).collect();
        if query.is_empty() {
            return Err(WebError::BadRequest("an empty query".into()));
        }
        let n = n.clamp(1, 10) as usize;
        let key = (cache_key(&query), n);
        if let Some(found) = self.cached(&key) {
            return Ok(found);
        }
        let (results, answers) = match self.provider().await {
            Provider::Searx(engines) => self.searx(&query, n, engines.as_deref()).await?,
            Provider::DuckDuckGo => self.duckduckgo(&query, n).await?,
            Provider::Nothing => {
                return Err(WebError::Failed(
                    "no search engine that answers is turned on in Settings".into(),
                ));
            }
        };
        let found = json!({"q": query, "results": results, "answers": answers});
        // none found may be engines that didn't answer: they are asked again
        if !results.is_empty() {
            self.keep(key, found.clone());
        }
        Ok(found)
    }

    /// The results of the same search, found less than CACHE_FOR ago.
    fn cached(&self, key: &(String, usize)) -> Option<Value> {
        let cache = self.cache.lock();
        let (found_at, found) = cache.get(key)?;
        (found_at.elapsed() < CACHE_FOR).then(|| found.clone())
    }

    /// Keeps a search's results, dropping those too old, and the oldest past CACHE_MOST.
    fn keep(&self, key: (String, usize), found: Value) {
        let mut cache = self.cache.lock();
        cache.retain(|_, (found_at, _)| found_at.elapsed() < CACHE_FOR);
        if cache.len() >= CACHE_MOST {
            let oldest = cache
                .iter()
                .min_by_key(|(_, (found_at, _))| *found_at)
                .map(|(key, _)| key.clone());
            if let Some(oldest) = oldest {
                cache.remove(&oldest);
            }
        }
        cache.insert(key, (Instant::now(), found));
    }

    async fn searx(
        &self,
        query: &str,
        n: usize,
        engines: Option<&[String]>,
    ) -> Result<(Vec<Value>, Vec<Value>), WebError> {
        let mut url = Url::parse(&format!("{}/search", self.searx)).map_err(WebError::failed)?;
        url.query_pairs_mut()
            .append_pair("q", query)
            .append_pair("format", "json")
            .append_pair("language", "all");
        if let Some(engines) = engines {
            url.query_pairs_mut()
                .append_pair("engines", &engines.join(","));
        }
        let data: Value = self
            .client
            .get(url)
            .timeout(Duration::from_secs(15))
            .send()
            .await
            .map_err(WebError::failed)?
            .bytes()
            .await
            .map_err(WebError::failed)
            .and_then(|body| serde_json::from_slice(&body).map_err(WebError::failed))?;

        let mut by_engine = BTreeMap::new();
        for result in data["results"].as_array().into_iter().flatten() {
            let named = result["engines"].as_array().cloned();
            for engine in named.unwrap_or_else(|| vec![result["engine"].clone()]) {
                if let Some(engine) = engine.as_str() {
                    *by_engine.entry(engine.to_owned()).or_insert(0) += 1;
                }
            }
        }
        // each as [name, why]
        let unresponsive = data["unresponsive_engines"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|pair| {
                let name = pair[0].as_str()?;
                Some(json!({"name": name, "reason": pair[1].as_str().unwrap_or("")}))
            })
            .collect();
        self.remember("searxng", by_engine, unresponsive);

        let mut seen = HashSet::new();
        let mut results = Vec::new();
        for result in data["results"].as_array().into_iter().flatten() {
            let Some(url) = result["url"].as_str().filter(|u| is_web_address(u)) else {
                continue;
            };
            if !seen.insert(url.to_owned()) {
                continue;
            }
            let date: String = result["publishedDate"]
                .as_str()
                .unwrap_or("")
                .chars()
                .take(10)
                .collect();
            results.push(json!({
                "title": clean(result["title"].as_str().unwrap_or(""), 160),
                "url": url,
                "snippet": clean(result["content"].as_str().unwrap_or(""), 320),
                "engine": result["engine"],
                "date": if date.is_empty() { Value::Null } else { Value::String(date) },
            }));
            if results.len() >= n {
                break;
            }
        }
        let answers = data["answers"]
            .as_array()
            .into_iter()
            .flatten()
            .take(2)
            .map(|a| match a {
                Value::String(text) => json!(text),
                other => json!(other["answer"].as_str().unwrap_or("")),
            })
            .collect();
        Ok((results, answers))
    }

    async fn duckduckgo(
        &self,
        query: &str,
        n: usize,
    ) -> Result<(Vec<Value>, Vec<Value>), WebError> {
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

        let mut seen = HashSet::new();
        let mut results = Vec::new();
        for row in rows {
            let url = duckduckgo_target(&row.url);
            if !is_web_address(&url) || seen.contains(&url) {
                continue;
            }
            // its ads go through its own links
            let host = Url::parse(&url)
                .ok()
                .and_then(|u| u.host_str().map(str::to_owned));
            if host.is_some_and(|h| h.ends_with("duckduckgo.com")) {
                continue;
            }
            seen.insert(url.clone());
            results.push(json!({
                "title": clean(&row.title, 160), "url": url, "snippet": clean(&row.snippet, 320),
                "engine": "duckduckgo", "date": null,
            }));
            if results.len() >= n {
                break;
            }
        }
        self.remember(
            DUCKDUCKGO,
            BTreeMap::from([(DUCKDUCKGO.to_owned(), results.len())]),
            Vec::new(),
        );
        Ok((results, Vec::new()))
    }

    /// How long DuckDuckGo is still left alone after its bot check, if it is.
    fn pause_left(&self) -> Option<Duration> {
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
            .send()
            .await
            .map_err(WebError::failed)?;
        let status = response.status();
        let body = read_at_most(response, RESULTS_MAX_BYTES).await?;
        let html = String::from_utf8_lossy(&body);
        let bot_check = status == StatusCode::ACCEPTED
            || html.contains("anomaly-modal")
            || html.contains("Unfortunately, bots use DuckDuckGo too");
        Ok((!bot_check).then(|| duckduckgo_rows(&html)))
    }

    /// The readable text of one page: its `<article>` or `<main>` when it has one, else the whole
    /// body, without scripts and navigation, cut to `max` (200 to 20,000) characters.
    pub async fn page(&self, address: &str, max: i64) -> Result<Value, WebError> {
        let url = Url::parse(address)
            .map_err(|_| WebError::BadRequest("http and https links only".into()))?;
        self.check(&url).await?;
        let max = max.clamp(200, 20_000) as usize;

        let response = self
            .pages
            .get(url)
            .header("Accept", "text/html,text/plain;q=0.9")
            .send()
            .await
            .map_err(WebError::failed)?;
        let content_type = response
            .headers()
            .get("content-type")
            .and_then(|v| v.to_str().ok())
            .unwrap_or("")
            .to_owned();
        if !content_type.contains("html") && !content_type.contains("text/plain") {
            let kind = if content_type.is_empty() {
                "unknown type"
            } else {
                &content_type
            };
            return Err(WebError::BadRequest(format!("not a text page ({kind})")));
        }
        let final_url = response.url().to_string();
        let raw = read_at_most(response, PAGE_MAX_BYTES).await?;
        let text = decode(&raw, &content_type);

        let (text, title) = if content_type.contains("html") {
            let page = PageText::of(&text);
            let body = if page.main.trim().chars().count() > 600 {
                page.main
            } else {
                page.all
            };
            (body, page.title.trim().to_owned())
        } else {
            (text, String::new())
        };
        let text = tidy(&text);
        let chars = text.chars().count();
        Ok(json!({
            "url": final_url,
            "title": title.chars().take(200).collect::<String>(),
            "text": text.chars().take(max).collect::<String>(),
            "truncated": chars > max,
            "chars": chars,
        }))
    }

    /// Downloads the file at `address` into a temporary file in `folder`, for the sandbox's
    /// code: public addresses only, as [`page`](Self::page) opens, with no cookies or
    /// credentials. Gives up past `max_bytes`, or after `time`.
    pub async fn download(
        &self,
        address: &str,
        folder: &Path,
        max_bytes: u64,
        time: Duration,
    ) -> Result<Downloaded, WebError> {
        let url = Url::parse(address.trim())
            .ok()
            .filter(|url| is_web_address(url.as_str()))
            .ok_or_else(|| WebError::BadRequest("http and https links only".into()))?;
        if !url.username().is_empty() || url.password().is_some() {
            return Err(WebError::BadRequest(
                "a link with a user name or password in it".into(),
            ));
        }
        self.check(&url).await?;
        let failed = |error: reqwest::Error| {
            if error.is_timeout() {
                timed_out(time)
            } else {
                WebError::Failed(why_not(&error))
            }
        };
        let fetch = async {
            let response = self
                .pages
                .get(url)
                .header("Accept", "*/*")
                .timeout(time)
                .send()
                .await
                .map_err(failed)?;
            let status = response.status();
            if !status.is_success() {
                return Err(WebError::Failed(format!("the server answered {status}")));
            }
            if response.content_length().is_some_and(|n| n > max_bytes) {
                return Err(too_large(max_bytes));
            }
            let header = |name: &str| {
                response
                    .headers()
                    .get(name)
                    .and_then(|v| v.to_str().ok())
                    .unwrap_or_default()
                    .to_owned()
            };
            let content_type = header("content-type");
            let disposition = header("content-disposition");
            let final_url = response.url().to_string();

            let file = tempfile::NamedTempFile::new_in(folder).map_err(WebError::failed)?;
            let mut out = tokio::fs::File::from_std(file.reopen().map_err(WebError::failed)?);
            let mut hash = Sha256::new();
            let mut size = 0u64;
            let mut head = Vec::new();
            let mut stream = response.bytes_stream();
            while let Some(piece) = stream.next().await {
                let piece = piece.map_err(failed)?;
                size += piece.len() as u64;
                if size > max_bytes {
                    return Err(too_large(max_bytes));
                }
                if head.len() < HEAD_BYTES {
                    let wanted = (HEAD_BYTES - head.len()).min(piece.len());
                    head.extend_from_slice(&piece[..wanted]);
                }
                hash.update(&piece);
                out.write_all(&piece).await.map_err(WebError::failed)?;
            }
            out.flush().await.map_err(WebError::failed)?;
            out.sync_all().await.map_err(WebError::failed)?;
            if size == 0 {
                return Err(WebError::Failed("the file is empty".into()));
            }
            Ok(Downloaded {
                url: final_url,
                content_type,
                disposition,
                size,
                hash: hex::encode(hash.finalize()),
                head,
                file,
            })
        };
        // the request's own timeout covers the body too; this, the time to write it
        tokio::time::timeout(time + Duration::from_secs(5), fetch)
            .await
            .unwrap_or_else(|_| Err(timed_out(time)))
    }
}

/// How much of a file's start [`Downloaded`] keeps, to tell its type by.
pub const HEAD_BYTES: usize = 64;

/// A file downloaded for the sandbox, in a temporary file until it's kept.
#[derive(Debug)]
pub struct Downloaded {
    /// where it came from in the end, after redirects
    pub url: String,
    /// its Content-Type, as the server sent it
    pub content_type: String,
    /// its Content-Disposition, which may name it
    pub disposition: String,
    pub size: u64,
    /// its SHA-256, as the store keeps it by
    pub hash: String,
    /// its first bytes, to tell its type by
    pub head: Vec<u8>,
    /// the bytes, gone when this is dropped
    pub file: tempfile::NamedTempFile,
}

fn too_large(max_bytes: u64) -> WebError {
    WebError::Failed(format!(
        "the file is larger than {}",
        crate::fetch::limit_text(max_bytes)
    ))
}

fn timed_out(time: Duration) -> WebError {
    WebError::Failed(format!(
        "it took longer than {}",
        crate::sandbox::spoken(time)
    ))
}

/// Why a request failed, with its causes: reqwest's own error says little beyond "error sending
/// request".
fn why_not(error: &reqwest::Error) -> String {
    let mut why = error.to_string();
    let mut source = std::error::Error::source(error);
    while let Some(inner) = source {
        why = format!("{why}: {inner}");
        source = inner.source();
    }
    why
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

/// An http or https address with a site in it: not `http:///go/v1/…`, which an engine behind
/// SearXNG may answer with, and which leads nowhere.
/// (The URL standard would read that as the site `go`, so the text itself is checked first.)
fn is_web_address(url: &str) -> bool {
    let Some(rest) = url
        .strip_prefix("http://")
        .or_else(|| url.strip_prefix("https://"))
    else {
        return false;
    };
    !rest.starts_with(['/', '\\'])
        && Url::parse(url).is_ok_and(|url| url.host_str().is_some_and(|h| !h.is_empty()))
}

/// A reply's body, up to `max` bytes.
async fn read_at_most(response: reqwest::Response, max: usize) -> Result<Vec<u8>, WebError> {
    let mut body = Vec::new();
    let mut stream = response.bytes_stream();
    while let Some(piece) = stream.next().await {
        body.extend_from_slice(&piece.map_err(WebError::failed)?);
        if body.len() >= max {
            body.truncate(max);
            break;
        }
    }
    Ok(body)
}

/// Text in the charset its Content-Type names, UTF-8 when it names none.
fn decode(raw: &[u8], content_type: &str) -> String {
    let label = content_type
        .split(';')
        .filter_map(|part| part.trim().strip_prefix("charset="))
        .next()
        .map(|label| label.trim_matches('"'));
    let encoding = label
        .and_then(|l| encoding_rs::Encoding::for_label(l.as_bytes()))
        .unwrap_or(encoding_rs::UTF_8);
    encoding.decode(raw).0.into_owned()
}

/// Entities decoded, white space collapsed, cut to `max` characters.
fn clean(text: &str, max: usize) -> String {
    let decoded: String = Html::parse_fragment(text).root_element().text().collect();
    decoded
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .chars()
        .take(max)
        .collect()
}

/// Runs of spaces as one, and no blank lines.
fn tidy(text: &str) -> String {
    text.split('\n')
        .map(|line| line.split_whitespace().collect::<Vec<_>>().join(" "))
        .filter(|line| !line.is_empty())
        .collect::<Vec<_>>()
        .join("\n")
}

// ------------------------------------------------------------------ DuckDuckGo's page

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

    #[test]
    fn a_web_address_has_a_site() {
        assert!(is_web_address("https://example.com/a"));
        assert!(is_web_address("http://203.0.113.7:8080/"));
        assert!(!is_web_address("http:///go/v1/abc"));
        assert!(!is_web_address("https://"));
        assert!(!is_web_address("ftp://example.com/a"));
        assert!(!is_web_address("/go/v1/abc"));
    }

    #[test]
    fn charsets() {
        assert_eq!(decode(b"caf\xe9", "text/html; charset=ISO-8859-1"), "café");
        assert_eq!(decode("café".as_bytes(), "text/html"), "café");
    }
}
