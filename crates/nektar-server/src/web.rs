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

use std::collections::{BTreeMap, HashMap, HashSet};
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use futures_util::StreamExt;
use reqwest::dns::{Addrs, Name, Resolve, Resolving};
use reqwest::{StatusCode, redirect};
use scraper::{ElementRef, Html, Node, Selector};
use serde_json::{Value, json};
use url::Url;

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
    /// for the pages the model opens: public addresses only
    pages: reqwest::Client,
}

impl WebSearch {
    pub fn new(searx: String, duckduckgo: Vec<String>) -> Self {
        let client = reqwest::Client::builder()
            .user_agent(USER_AGENT)
            .build()
            .expect("an HTTP client");
        let pages = reqwest::Client::builder()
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
        *self.choices.lock().unwrap() = choices;
        self.cache.lock().unwrap().clear();
    }

    /// Whether DuckDuckGo is asked when SearXNG doesn't answer.
    fn duckduckgo_on(&self) -> bool {
        !self
            .choices
            .lock()
            .unwrap()
            .off
            .iter()
            .any(|name| name == DUCKDUCKGO)
    }

    /// Whether Settings turned any of SearXNG's engines off or on: if not, SearXNG chooses.
    fn engines_changed(&self) -> bool {
        let choices = self.choices.lock().unwrap();
        let mut named = choices.off.iter().chain(&choices.on);
        named.any(|name| name.starts_with(SEARXNG_ENGINE))
    }

    /// The engines a search asks, of SearXNG's (by name, with whether SearXNG has it on itself).
    fn engines_on(&self, engines: &[(String, bool)]) -> Vec<String> {
        let choices = self.choices.lock().unwrap().clone();
        engines
            .iter()
            .filter(|(name, default)| is_on(&choices, name, *default))
            .map(|(name, _)| name.clone())
            .collect()
    }

    /// For Settings: SearXNG and its engines, DuckDuckGo, which is turned off, which a search
    /// goes to now, and what the last one got.
    pub async fn providers(&self) -> Value {
        let choices = self.choices.lock().unwrap().clone();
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
            "last": self.last.lock().unwrap().clone(),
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
            .map_or(0, |since| since.as_millis() as u64);
        *self.last.lock().unwrap() = json!({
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
        let cache = self.cache.lock().unwrap();
        let (found_at, found) = cache.get(key)?;
        (found_at.elapsed() < CACHE_FOR).then(|| found.clone())
    }

    /// Keeps a search's results, dropping those too old, and the oldest past CACHE_MOST.
    fn keep(&self, key: (String, usize), found: Value) {
        let mut cache = self.cache.lock().unwrap();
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
            *self.paused_until.lock().unwrap() = Some(Instant::now() + BOT_CHECK_PAUSE);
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
        let until = (*self.paused_until.lock().unwrap())?;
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
        check_public_url(&url).await?;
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
}

/// An http or https address.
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

fn is_web_address(url: &str) -> bool {
    url.starts_with("http://") || url.starts_with("https://")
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

// ------------------------------------------------------------------ public addresses

/// An address on the internet: not this machine, a private network, a link-local, shared,
/// documentation, benchmarking, multicast or reserved range.
pub fn is_public(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(ip) => is_public_v4(ip),
        IpAddr::V6(ip) => match ip.to_ipv4_mapped() {
            Some(v4) => is_public_v4(v4),
            None => is_public_v6(ip),
        },
    }
}

fn is_public_v4(ip: Ipv4Addr) -> bool {
    let [a, b, c, _] = ip.octets();
    !(ip.is_unspecified()
        || ip.is_loopback()
        || ip.is_private()
        || ip.is_link_local()
        || ip.is_broadcast()
        || ip.is_documentation()
        || ip.is_multicast()
        || a == 0
        || (a == 100 && (64..128).contains(&b)) // shared, carrier-grade NAT
        || (a == 192 && b == 0 && c == 0) // IETF protocol assignments
        || (a == 198 && (18..20).contains(&b)) // benchmarking
        || a >= 240) // reserved
}

fn is_public_v6(ip: Ipv6Addr) -> bool {
    let first = ip.segments()[0];
    !(ip.is_unspecified()
        || ip.is_loopback()
        || ip.is_multicast()
        || (first & 0xfe00) == 0xfc00 // unique local
        || (first & 0xffc0) == 0xfe80 // link-local
        || first == 0x2001 && ip.segments()[1] == 0x0db8 // documentation
        || first == 0x0064 && ip.segments()[1] == 0xff9b) // NAT64, a v4 address inside
}

/// An address the page may open: http or https, and, when it names a literal address, a public
/// one. Names are checked when they're resolved, by [`PublicResolver`].
fn check_literal_address(url: &Url) -> Result<(), String> {
    if !matches!(url.scheme(), "http" | "https") {
        return Err("http and https links only".into());
    }
    match url.host() {
        None => Err("http and https links only".into()),
        Some(url::Host::Ipv4(ip)) if !is_public(ip.into()) => {
            Err(format!("not a public address: {ip}"))
        }
        Some(url::Host::Ipv6(ip)) if !is_public(ip.into()) => {
            Err(format!("not a public address: {ip}"))
        }
        Some(_) => Ok(()),
    }
}

/// The address checked before anything is sent, so a private one is a bad request, not a
/// network failure.
async fn check_public_url(url: &Url) -> Result<(), WebError> {
    check_literal_address(url).map_err(WebError::BadRequest)?;
    if let Some(url::Host::Domain(name)) = url.host() {
        let addresses = public_addresses(name).await;
        addresses.map_err(|error| match error {
            Resolution::NotPublic(message) => WebError::BadRequest(message),
            Resolution::Failed(message) => WebError::Failed(message),
        })?;
    }
    Ok(())
}

enum Resolution {
    NotPublic(String),
    Failed(String),
}

/// A name's addresses, every one of them public.
async fn public_addresses(name: &str) -> Result<Vec<SocketAddr>, Resolution> {
    let addresses: Vec<SocketAddr> = tokio::net::lookup_host((name, 0))
        .await
        .map_err(|e| Resolution::Failed(format!("{name}: {e}")))?
        .collect();
    if addresses.is_empty() {
        return Err(Resolution::Failed(format!("no address for {name}")));
    }
    if addresses.iter().any(|a| !is_public(a.ip())) {
        return Err(Resolution::NotPublic(format!(
            "not a public address: {name}"
        )));
    }
    Ok(addresses)
}

/// Resolves names for the page client, refusing any that answers a non-public address: the
/// connection then uses the addresses that were checked.
struct PublicResolver;

impl Resolve for PublicResolver {
    fn resolve(&self, name: Name) -> Resolving {
        Box::pin(async move {
            match public_addresses(name.as_str()).await {
                Ok(addresses) => Ok(Box::new(addresses.into_iter()) as Addrs),
                Err(Resolution::NotPublic(message) | Resolution::Failed(message)) => {
                    Err(message.into())
                }
            }
        })
    }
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

// ------------------------------------------------------------------ a page's readable text

/// Elements skipped whole, with what's inside them.
const SKIPPED: [&str; 13] = [
    "script", "style", "noscript", "svg", "template", "iframe", "nav", "footer", "form", "button",
    "select", "aside", "header",
];
/// Roles of navigation, not content.
const SKIPPED_ROLES: [&str; 5] = ["navigation", "banner", "contentinfo", "menu", "search"];
/// Words in a class or id that mark navigation, menus, language lists or banners.
const NAVIGATION_WORDS: [&str; 22] = [
    "nav",
    "navbar",
    "navbox",
    "menu",
    "sidebar",
    "footer",
    "cookie",
    "cookies",
    "banner",
    "portlet",
    "interlanguage",
    "toc",
    "share",
    "breadcrumb",
    "breadcrumbs",
    "related",
    "advert",
    "ads",
    "lang",
    "languages",
    "catlinks",
    "printfooter",
];
const VOID: [&str; 14] = [
    "br", "img", "input", "meta", "link", "hr", "area", "base", "col", "embed", "source", "track",
    "wbr", "param",
];
/// Elements that start a new line.
const BLOCKS: [&str; 15] = [
    "p",
    "div",
    "br",
    "li",
    "h1",
    "h2",
    "h3",
    "h4",
    "h5",
    "h6",
    "tr",
    "section",
    "article",
    "pre",
    "blockquote",
];

#[derive(Default)]
struct PageText {
    /// the whole page's text
    all: String,
    /// the text inside `<article>` and `<main>`
    main: String,
    title: String,
}

impl PageText {
    fn of(html: &str) -> Self {
        let document = Html::parse_document(html);
        let mut text = Self::default();
        if let Ok(title) = Selector::parse("title")
            && let Some(element) = document.select(&title).next()
        {
            text.title = element.text().collect();
        }
        text.walk(document.root_element(), false);
        text
    }

    fn push(&mut self, piece: &str, in_main: bool) {
        self.all += piece;
        if in_main {
            self.main += piece;
        }
    }

    fn walk(&mut self, element: ElementRef, in_main: bool) {
        let tag = element.value().name();
        if tag == "title" || VOID.contains(&tag) {
            if tag == "br" {
                self.push("\n", in_main);
            }
            return;
        }
        if is_skipped(element) && !(tag == "header" && in_main) {
            return; // a header inside the article is its title
        }
        let in_main = in_main || tag == "article" || tag == "main";
        let block = BLOCKS.contains(&tag);
        if block {
            self.push("\n", in_main);
        }
        for child in element.children() {
            match child.value() {
                Node::Text(text) => self.push(text, in_main),
                Node::Element(_) => {
                    self.walk(ElementRef::wrap(child).expect("an element"), in_main)
                }
                _ => {}
            }
        }
        if block {
            self.push("\n", in_main);
        }
    }
}

/// Navigation, menus, banners or hidden parts, by tag, role, class or id. The page's outer
/// elements are judged by tag and role only: their classes describe the page, not a menu.
fn is_skipped(element: ElementRef) -> bool {
    let el = element.value();
    let tag = el.name();
    if SKIPPED.contains(&tag) || el.attr("role").is_some_and(|r| SKIPPED_ROLES.contains(&r)) {
        return true;
    }
    if matches!(tag, "html" | "body" | "main" | "article") {
        return false;
    }
    let marks = format!(
        "{} {}",
        el.attr("class").unwrap_or(""),
        el.attr("id").unwrap_or("")
    );
    let navigation = marks
        .split(|c: char| c.is_whitespace() || c == '_' || c == '-')
        .any(|word| NAVIGATION_WORDS.contains(&word.to_ascii_lowercase().as_str()));
    navigation || el.attr("aria-hidden") == Some("true") || el.attr("hidden").is_some()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn public_addresses_only() {
        for private in [
            "127.0.0.1",
            "10.1.2.3",
            "192.168.1.1",
            "172.16.0.1",
            "169.254.1.1",
            "100.64.0.1",
            "0.0.0.0",
            "::1",
            "fe80::1",
            "fd00::1",
            "::ffff:127.0.0.1",
        ] {
            assert!(!is_public(private.parse().unwrap()), "{private}");
        }
        for public in ["93.184.216.34", "1.1.1.1", "2606:4700:4700::1111"] {
            assert!(is_public(public.parse().unwrap()), "{public}");
        }
    }

    #[test]
    fn literal_addresses_are_checked() {
        let check = |u: &str| check_literal_address(&Url::parse(u).unwrap());
        assert!(check("http://127.0.0.1:8790/health").is_err());
        assert!(check("http://[::1]/").is_err());
        assert!(check("file:///etc/passwd").is_err());
        assert!(check("https://example.com/").is_ok());
    }

    #[tokio::test]
    async fn a_name_for_this_machine_is_refused() {
        let url = Url::parse("http://localhost:8790/").unwrap();
        assert!(matches!(
            check_public_url(&url).await,
            Err(WebError::BadRequest(_))
        ));
    }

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
    fn page_text_keeps_the_article_and_drops_navigation() {
        let html = r#"<html><head><title> A page </title><script>var x</script></head><body class="nav">
            <nav>Home | About</nav><div class="sidebar-menu">Menu</div>
            <article><header><h1>Heading</h1></header><p>First   paragraph.</p>
              <div aria-hidden="true">hidden</div><p>Second<br>line</p></article>
            <footer>Footer</footer></body></html>"#;
        let page = PageText::of(html);
        assert_eq!(page.title.trim(), "A page");
        assert_eq!(tidy(&page.main), "Heading\nFirst paragraph.\nSecond\nline");
        assert!(
            !page.all.contains("Home")
                && !page.all.contains("Menu")
                && !page.all.contains("Footer")
        );
        assert!(!page.all.contains("var x"));
    }

    #[test]
    fn charsets() {
        assert_eq!(decode(b"caf\xe9", "text/html; charset=ISO-8859-1"), "café");
        assert_eq!(decode("café".as_bytes(), "text/html"), "café");
    }
}
