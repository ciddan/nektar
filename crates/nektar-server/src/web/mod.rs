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
//!
//! The map tool asks data services for JSON the same way ([`WebSearch::json`]): a geocoder for
//! where places are, and Wikipedia for a line about each ([`MapServices`]).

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

pub use self::page_text::{Link, markdown_link};
use crate::store::SearchChoices;
use crate::telemetry::http::SendTraced;

/// Who asks the search engines: as it always has. They get nothing from Nektar but its users'
/// searches, so their answer to this is left alone (see docs/web-search.md).
const SEARCH_USER_AGENT: &str = "Mozilla/5.0 (nektar local search)";

/// Who fetches a page the model opens or a file it downloads: Nektar by name and version, and
/// nothing about the user. Data services want an honest name (Nominatim's and Wikimedia's
/// policies ask for one), and some refuse anything that claims to be a browser: Overpass answers
/// that with 406, and OpenStreetMap's tile server with a picture saying "Access blocked".
const FETCH_USER_AGENT: &str = concat!("Nektar/", env!("CARGO_PKG_VERSION"));

/// The most of a data service's JSON answer read.
const JSON_MAX_BYTES: usize = 2 << 20;

/// How long a data service has to answer, the whole of it.
const JSON_TIME: Duration = Duration::from_secs(10);

/// The services the map tool asks, each an address without a trailing slash: the public ones,
/// unless the tests name their stand-ins.
#[derive(Debug, Clone)]
pub struct MapServices {
    /// Nominatim, OpenStreetMap's geocoder, asked first
    pub nominatim: String,
    /// Photon, the geocoder asked when Nominatim fails
    pub photon: String,
    /// Wikipedia, with `{lang}` where its language goes: `https://{lang}.wikipedia.org`
    pub wikipedia: String,
    /// how long Nominatim is left between two requests: a second, as its policy asks
    pub nominatim_every: Duration,
}

impl Default for MapServices {
    fn default() -> Self {
        MapServices {
            nominatim: "https://nominatim.openstreetmap.org".to_owned(),
            photon: "https://photon.komoot.io".to_owned(),
            wikipedia: "https://{lang}.wikipedia.org".to_owned(),
            nominatim_every: Duration::from_secs(1),
        }
    }
}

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

/// The image engines Settings lists, of those SearXNG loads, in the order it lists them: each
/// its name in SearXNG, its group in Settings, and Nektar's own default where it differs from
/// SearXNG's. Icon sets, memes and GIFs, regional search engines and small metasearch sites are
/// left out; an image engine SearXNG has on that isn't here is listed under "Other", so one a
/// search asks is never hidden. A list of names, not a limit: not a setting.
const IMAGE_ENGINES: [(&str, &str, Option<bool>); 12] = [
    ("bing images", "Image search", None),
    ("brave.images", "Image search", None),
    ("google cse images", "Image search", None),
    ("google images", "Image search", None),
    // DuckDuckGo has put a bot check on this machine's address once: asked only when turned on
    ("duckduckgo images", "Image search", Some(false)),
    ("qwant images", "Image search", None),
    ("yandex images", "Image search", None),
    ("wikicommons.images", "Free to reuse", None),
    ("openverse", "Free to reuse", None),
    ("flickr", "Free to reuse", None),
    ("public domain image archive", "Free to reuse", None),
    ("pinterest", "Social", None),
];

/// The group Settings lists an image engine SearXNG has on, and Nektar doesn't name, under.
const OTHER_IMAGE_ENGINES: &str = "Other";

/// Whether an image engine is asked when Settings hasn't turned it: Nektar's default for it, else
/// SearXNG's.
fn image_default(name: &str, searx_on: bool) -> bool {
    IMAGE_ENGINES
        .iter()
        .find(|(listed, _, _)| *listed == name)
        .and_then(|(_, _, default)| *default)
        .unwrap_or(searx_on)
}

/// What an image search lets through: SearXNG's `safesearch`, 0 to 2.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum SafeSearch {
    Off,
    #[default]
    Moderate,
    Strict,
}

impl SafeSearch {
    /// Settings' word for it; moderate for none, or one it doesn't know.
    pub fn from_setting(value: Option<&str>) -> Self {
        match value {
            Some("off") => Self::Off,
            Some("strict") => Self::Strict,
            _ => Self::Moderate,
        }
    }

    fn level(self) -> u8 {
        match self {
            Self::Off => 0,
            Self::Moderate => 1,
            Self::Strict => 2,
        }
    }
}

/// Where a search goes.
enum Provider {
    /// SearXNG, asking these engines; None: those it chooses itself
    Searx(Option<Vec<String>>),
    DuckDuckGo,
    /// nothing that answers is turned on
    Nothing,
}

/// What a search's results come from, a page at a time.
enum Source {
    /// SearXNG, asking these engines for pages; None: those it chooses itself
    Searx(Option<Vec<String>>),
    /// SearXNG, asking these engines for pictures
    Pictures(Vec<String>, SafeSearch),
    DuckDuckGo,
}

/// A search for pictures.
#[derive(Debug, Clone, Copy)]
pub struct PictureSearch<'a> {
    pub query: &'a str,
    /// how many a page has at most, 1 to [`MOST_IMAGE_RESULTS`]
    pub n: usize,
    pub safe: SafeSearch,
    /// the one engine to ask, when it's named
    pub engine: Option<&'a str>,
    /// which page of them, from 1
    pub page: usize,
}

impl PictureSearch<'_> {
    /// The search as the cache knows it, whichever its page; `query` is its own, as it's sent.
    fn key(&self, query: &str) -> (String, usize) {
        let search = format!("{}/{}", engine_key(self.engine), cache_key(query));
        (
            format!("images/{}/{search}", self.safe.level()),
            self.n.clamp(1, MOST_IMAGE_RESULTS),
        )
    }
}

/// The most pages of results one search has: a safety bound, not a setting. Each may be a
/// request to every engine, and results this far down are seldom what was looked for.
pub const MOST_PAGES: usize = 10;

/// What a search has found so far, and how it was given out: a page of SearXNG's holds more than
/// one of Nektar's, so those not shown yet come before it's asked for its next.
#[derive(Debug, Clone, Default)]
struct Found {
    /// the results, each address once
    rows: Vec<Value>,
    /// the direct answers that came with the first
    answers: Vec<Value>,
    /// how many of the source's pages these are
    asked: usize,
    /// where each page given out ends in `rows`
    ends: Vec<usize>,
}

impl Found {
    /// How many of the results are on the pages given out.
    fn shown(&self) -> usize {
        self.ends.last().copied().unwrap_or(0)
    }

    /// Adds the source's next page: the results not found before. One with nothing new isn't
    /// counted, so it's asked for again: its engines may not have answered.
    fn add(&mut self, rows: Vec<Value>, answers: Vec<Value>) {
        // a picture by its own address: a page may have many
        let address = |row: &Value| row.get("image").unwrap_or(&row["url"]).to_string();
        if self.asked == 0 {
            self.answers = answers;
        }
        let mut seen: HashSet<String> = self.rows.iter().map(address).collect();
        let before = self.rows.len();
        self.rows
            .extend(rows.into_iter().filter(|row| seen.insert(address(row))));
        if self.rows.len() > before {
            self.asked += 1;
        }
    }

    /// Makes the next page, of up to `n` results; false when none is left.
    fn turn(&mut self, n: usize) -> bool {
        let start = self.shown();
        let end = self.rows.len().min(start + n);
        if end > start {
            self.ends.push(end);
        }
        end > start
    }

    /// Takes the pictures at these addresses off page `page`, and the page back, so it's made
    /// again with the next ones in their place. Only the last page made can be: those after it
    /// begin where it ends.
    fn take_back(&mut self, page: usize, lost: &[String]) {
        if self.ends.len() != page {
            return;
        }
        self.ends.pop();
        let start = self.shown();
        let mut at = 0;
        self.rows.retain(|row| {
            at += 1;
            at <= start || !lost.iter().any(|image| row["image"] == image.as_str())
        });
    }

    /// A page made before, from 1, as a search answers it.
    fn page(&self, query: &str, page: usize) -> Option<Value> {
        let end = *self.ends.get(page - 1)?;
        let start = page.checked_sub(2).map_or(0, |before| self.ends[before]);
        Some(self.answer(query, page, &self.rows[start..end]))
    }

    /// A page past the last one.
    fn nothing(&self, query: &str, page: usize) -> Value {
        self.answer(query, page, &[])
    }

    /// The direct answers go with the first page alone.
    fn answer(&self, query: &str, page: usize, rows: &[Value]) -> Value {
        let answers: &[Value] = if page == 1 { &self.answers } else { &[] };
        json!({"q": query, "results": rows, "answers": answers})
    }
}

/// A search's query, cut to a sensible length; refused when it's empty, or `page` isn't one a
/// search has.
fn asked_for(query: &str, page: usize) -> Result<String, WebError> {
    let query: String = query.trim().chars().take(400).collect();
    if query.is_empty() {
        return Err(WebError::BadRequest("an empty query".into()));
    }
    if !(1..=MOST_PAGES).contains(&page) {
        return Err(WebError::BadRequest(format!(
            "a search has pages 1 to {MOST_PAGES}, not {page}"
        )));
    }
    Ok(query)
}

/// A query as the cache knows it: the same words, whatever their case and spacing.
fn cache_key(query: &str) -> String {
    query
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .to_lowercase()
}

/// The engine a search names, as the cache knows it: empty for all.
fn engine_key(engine: Option<&str>) -> String {
    engine.map(cache_key).unwrap_or_default()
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

/// Whether SearXNG's engine `name` is asked only by a search that names it, when it's on.
fn is_named_only(choices: &SearchChoices, name: &str) -> bool {
    choices.named.contains(&format!("{SEARXNG_ENGINE}{name}"))
}

/// The engines a search may name, to ask one alone: SearXNG's that are on, as Settings turned
/// them, by name.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SearchEngines {
    /// for pages
    pub web: Vec<String>,
    /// for pictures
    pub images: Vec<String>,
    /// those of both that only a search naming them asks
    pub named: Vec<String>,
}

impl SearchEngines {
    /// Whether `name` is an engine for pictures and none for pages.
    pub fn finds_pictures_alone(&self, name: &str) -> bool {
        find_engine(&self.images, name).is_some() && find_engine(&self.web, name).is_none()
    }

    /// The engine `name` names, for pictures or for pages, as SearXNG writes it; or which ones
    /// there are.
    fn named(&self, name: &str, images: bool) -> Result<String, WebError> {
        let (engines, others, finds, not) = if images {
            (&self.images, &self.web, "pictures", "pages")
        } else {
            (&self.web, &self.images, "pages", "pictures")
        };
        if let Some(engine) = find_engine(engines, name) {
            return Ok(engine.to_owned());
        }
        let why = match find_engine(others, name) {
            Some(other) => format!("{other} finds {not}, not {finds}"),
            None => format!("no search engine named \"{name}\" is turned on"),
        };
        let there = if engines.is_empty() {
            format!("none for {finds} is turned on in Settings")
        } else {
            format!("those for {finds} are {}", engines.join(", "))
        };
        Err(WebError::BadRequest(format!("{why}: {there}")))
    }
}

/// The one of `engines` that `name` names, in any case.
fn find_engine<'a>(engines: &'a [String], name: &str) -> Option<&'a str> {
    let name = name.trim().to_lowercase();
    let found = engines.iter().find(|engine| engine.to_lowercase() == name);
    found.map(String::as_str)
}

/// Why a search of `engines` found nothing, when they are one engine that didn't answer.
fn unanswered(engines: &[String], unresponsive: &[Value]) -> Option<WebError> {
    let [engine] = engines else { return None };
    let failed = unresponsive.iter().find(|u| u["name"] == engine.as_str())?;
    let why = match failed["reason"].as_str() {
        Some(reason) if !reason.is_empty() => format!(": {reason}"),
        _ => String::new(),
    };
    Some(WebError::Failed(format!("{engine} didn't answer{why}")))
}

/// How long a search's results are given again for the same query.
const CACHE_FOR: Duration = Duration::from_secs(10 * 60);

/// The most searches whose results are kept.
const CACHE_MOST: usize = 200;

/// How long DuckDuckGo is left alone after it answers with its bot check.
const BOT_CHECK_PAUSE: Duration = Duration::from_secs(5 * 60);

/// The most of a page, or of a text file, read.
const PAGE_MAX_BYTES: usize = 3 << 20;

/// How much of a body is looked at to tell whether it's text.
const SNIFF_BYTES: usize = 8 << 10;

/// How long `open` waits for a page or a text file, the whole of it.
const PAGE_TIME: Duration = Duration::from_secs(10);

/// The share of a page's characters kept for the list of the files it links to: a quarter.
const FILE_LIST_SHARE: usize = 4;

/// How deep a page's elements may nest to be read: the parser's time grows with the square of
/// the depth, and no page that is read nests nearly as deep.
const MOST_NESTING: usize = 512;

/// The most of a DuckDuckGo results page read.
const RESULTS_MAX_BYTES: usize = 2 << 20;

/// Why a search or a page failed: the request (400), nothing at the address (404), or the
/// network (502).
#[derive(Debug)]
pub enum WebError {
    BadRequest(String),
    /// the server answered 404 or 410
    Missing(String),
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
    cache: Mutex<HashMap<(String, usize), (Instant, Found)>>,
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
            .user_agent(SEARCH_USER_AGENT)
            .build()
            .expect("an HTTP client");
        let mut pages = reqwest::Client::builder();
        for (name, address) in resolve {
            pages = pages.resolve(name, *address);
        }
        let pages = pages
            .user_agent(FETCH_USER_AGENT)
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

    /// Whether Settings changed any of SearXNG's engines: if not, SearXNG chooses.
    fn engines_changed(&self) -> bool {
        let choices = self.choices.lock();
        let mut changed = choices.off.iter().chain(&choices.on).chain(&choices.named);
        changed.any(|name| name.starts_with(SEARXNG_ENGINE))
    }

    /// The engines on, of SearXNG's (by name, with whether SearXNG has it on itself): those only
    /// a search naming them asks among them.
    fn engines_on(&self, engines: &[(String, bool)]) -> Vec<String> {
        let choices = self.choices.lock().clone();
        engines
            .iter()
            .filter(|(name, default)| is_on(&choices, name, *default))
            .map(|(name, _)| name.clone())
            .collect()
    }

    /// For Settings: SearXNG and its engines, general and image, DuckDuckGo, which is turned off,
    /// which a search goes to now, and what the last one got.
    pub async fn providers(&self) -> Value {
        let choices = self.choices.lock().clone();
        let searx = if self.searx.is_empty() {
            Value::Null
        } else {
            let config = self.searx_config().await;
            let engines = config.as_ref().map(|c| engines_of(c, "general"));
            let listed: Vec<Value> = engines
                .iter()
                .flatten()
                .map(|(name, default)| {
                    let on = is_on(&choices, name, *default);
                    let named = is_named_only(&choices, name);
                    json!({"name": name, "on": on, "default": default, "named": named})
                })
                .collect();
            let images = config
                .as_ref()
                .map(|c| image_engines_listed(&engines_of(c, "images"), &choices))
                .unwrap_or_default();
            json!({
                "address": self.searx,
                "answers": config.is_some(),
                "engines": listed,
                "imageEngines": images,
            })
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
            "named": choices.named,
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
            let mut asked = self.engines_on(&engines);
            let choices = self.choices.lock().clone();
            asked.retain(|name| !is_named_only(&choices, name));
            if !asked.is_empty() {
                return Provider::Searx(Some(asked));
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
        Some(engines_of(&self.searx_config().await?, "general"))
    }

    /// SearXNG's `/config`: its engines among the rest. None when it doesn't answer.
    async fn searx_config(&self) -> Option<Value> {
        if self.searx.is_empty() {
            return None;
        }
        let body = self
            .client
            .get(format!("{}/config", self.searx))
            .timeout(Duration::from_secs(5))
            .send_traced()
            .await
            .ok()?
            .error_for_status()
            .ok()?
            .bytes()
            .await
            .ok()?;
        serde_json::from_slice(&body).ok()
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
            .send_traced()
            .await;
        health.is_ok_and(|r| r.status() == StatusCode::OK)
    }

    /// The engines a search may name; None when SearXNG doesn't answer.
    pub async fn engines(&self) -> Option<SearchEngines> {
        let config = self.searx_config().await?;
        let choices = self.choices.lock().clone();
        let images: Vec<String> = engines_of(&config, "images")
            .into_iter()
            .filter(|(name, searx_on)| is_on(&choices, name, image_default(name, *searx_on)))
            .map(|(name, _)| name)
            .collect();
        let web = self.engines_on(&engines_of(&config, "general"));
        let mut named: Vec<String> = web.iter().chain(&images).cloned().collect();
        named.retain(|name| is_named_only(&choices, name));
        named.sort();
        named.dedup();
        Some(SearchEngines { web, images, named })
    }

    /// A page (from 1) of up to `n` (1 to [`MOST_RESULTS`]) results for a query, and with the
    /// first SearXNG's direct answers: from the one `engine` named, or from all that are on.
    pub async fn search(
        &self,
        query: &str,
        n: usize,
        engine: Option<&str>,
        page: usize,
    ) -> Result<Value, WebError> {
        let query = asked_for(query, page)?;
        let n = n.clamp(1, MOST_RESULTS);
        let key = (
            format!("web/{}/{}", engine_key(engine), cache_key(&query)),
            n,
        );
        let kept = self.cached(&key);
        if let Some(found) = kept.as_ref().and_then(|kept| kept.page(&query, page)) {
            return Ok(found);
        }
        let source = if let Some(name) = engine {
            let on = self.engines().await.ok_or_else(|| {
                WebError::Failed(
                    "choosing a search engine needs SearXNG, and it doesn't answer".into(),
                )
            })?;
            Source::Searx(Some(vec![on.named(name, false)?]))
        } else {
            match self.provider().await {
                Provider::Searx(engines) => Source::Searx(engines),
                Provider::DuckDuckGo => Source::DuckDuckGo,
                Provider::Nothing => {
                    return Err(WebError::Failed(
                        "no search engine that answers is turned on in Settings".into(),
                    ));
                }
            }
        };
        self.find(&source, &query, page, key, kept).await
    }

    /// The `page` of a search, asking its source for what isn't `kept` already: at most one
    /// request for each page up to it.
    async fn find(
        &self,
        source: &Source,
        query: &str,
        page: usize,
        key: (String, usize),
        kept: Option<Found>,
    ) -> Result<Value, WebError> {
        let n = key.1;
        let mut found = kept.unwrap_or_default();
        while found.ends.len() < page {
            let left = found.rows.len() - found.shown();
            if left < n {
                match self.ask(source, query, found.asked + 1).await {
                    Ok((rows, answers)) => found.add(rows, answers),
                    // those left over are a page still
                    Err(_) if left > 0 => {}
                    Err(error) => return Err(error),
                }
            }
            if !found.turn(n) {
                break;
            }
        }
        let answer = found
            .page(query, page)
            .unwrap_or_else(|| found.nothing(query, page));
        // none found may be engines that didn't answer: they are asked again
        if !found.ends.is_empty() {
            self.keep(key, found);
        }
        Ok(answer)
    }

    /// Every result a source has on its page `pageno`, and the direct answers with them.
    async fn ask(
        &self,
        source: &Source,
        query: &str,
        pageno: usize,
    ) -> Result<(Vec<Value>, Vec<Value>), WebError> {
        match source {
            Source::Searx(engines) => self.searx(query, engines.as_deref(), pageno).await,
            Source::Pictures(engines, safe) => {
                let rows = self.searx_pictures(query, engines, *safe, pageno).await?;
                Ok((rows, Vec::new()))
            }
            // its plain pages are read once: there is no second
            Source::DuckDuckGo if pageno > 1 => Ok((Vec::new(), Vec::new())),
            Source::DuckDuckGo => Ok((self.duckduckgo(query).await?, Vec::new())),
        }
    }

    /// Whether pictures can be searched for: SearXNG is set and answers. DuckDuckGo, the
    /// fallback, searches pages alone.
    pub async fn searches_images(&self) -> bool {
        self.searx_answers().await
    }

    /// A page of the pictures `search` asks for, from SearXNG's image engines that are on
    /// (Nektar's defaults, then Settings'), or the one it names: each with its title, the page
    /// it's on, the picture's own address, its thumbnail's, its size when known, its format and
    /// the engine that found it.
    pub async fn search_images(&self, search: &PictureSearch<'_>) -> Result<Value, WebError> {
        let &PictureSearch {
            safe, engine, page, ..
        } = search;
        let query = asked_for(search.query, page)?;
        let key = search.key(&query);
        let kept = self.cached(&key);
        if let Some(found) = kept.as_ref().and_then(|kept| kept.page(&query, page)) {
            return Ok(found);
        }
        let on = self.engines().await.ok_or_else(|| {
            WebError::Failed("searching for pictures needs SearXNG, and it doesn't answer".into())
        })?;
        let engines = match engine {
            Some(name) => vec![on.named(name, true)?],
            None => {
                let mut asked = on.images.clone();
                asked.retain(|name| !on.named.contains(name));
                asked
            }
        };
        if engines.is_empty() && !on.images.is_empty() {
            return Err(WebError::Failed(format!(
                "every image search engine on is asked only when named: {}",
                on.images.join(", ")
            )));
        }
        if engines.is_empty() {
            return Err(WebError::Failed(
                "no image search engine is turned on in Settings".into(),
            ));
        }
        let source = Source::Pictures(engines, safe);
        self.find(&source, &query, page, key, kept).await
    }

    /// The same page of the same search, with the next pictures in place of those `lost` (by
    /// their addresses): the pages after it go on from there, so none is skipped or shown twice.
    pub async fn replace_pictures(
        &self,
        search: &PictureSearch<'_>,
        lost: &[String],
    ) -> Result<Value, WebError> {
        let key = search.key(&asked_for(search.query, search.page)?);
        if let Some((_, found)) = self.cache.lock().get_mut(&key) {
            found.take_back(search.page, lost);
        }
        self.search_images(search).await
    }

    /// The pictures on page `pageno` of SearXNG's answer, from these `engines`.
    async fn searx_pictures(
        &self,
        query: &str,
        engines: &[String],
        safe: SafeSearch,
        pageno: usize,
    ) -> Result<Vec<Value>, WebError> {
        let mut url = Url::parse(&format!("{}/search", self.searx)).map_err(WebError::failed)?;
        // the engines named always: Nektar's defaults aren't SearXNG's. Without `categories`: with
        // it, SearXNG asks every image engine it has on besides, those turned off here too
        url.query_pairs_mut()
            .append_pair("q", query)
            .append_pair("format", "json")
            .append_pair("language", "all")
            .append_pair("safesearch", &safe.level().to_string())
            .append_pair("engines", &engines.join(","));
        let (data, unresponsive) = self.searx_page(url, pageno).await?;
        let rows = image_rows(&data);
        match unanswered(engines, &unresponsive) {
            Some(error) if rows.is_empty() => Err(error),
            _ => Ok(rows),
        }
    }

    /// Page `pageno` of SearXNG's answer to the search at `url`, and the engines that didn't
    /// answer. Settings is told of the first page alone: later ones ask only the engines that
    /// have more than one, which says nothing of the others.
    async fn searx_page(
        &self,
        mut url: Url,
        pageno: usize,
    ) -> Result<(Value, Vec<Value>), WebError> {
        if pageno > 1 {
            url.query_pairs_mut()
                .append_pair("pageno", &pageno.to_string());
        }
        let data = self.searx_json(url).await?;
        let (by_engine, unresponsive) = tally(&data);
        if pageno == 1 {
            self.remember("searxng", by_engine, unresponsive.clone());
        }
        Ok((data, unresponsive))
    }

    /// SearXNG's answer to a search, as JSON; or the status it answered with in place of one.
    async fn searx_json(&self, url: Url) -> Result<Value, WebError> {
        let request = self.client.get(url).timeout(Duration::from_secs(15));
        let response = request.send_traced().await.map_err(WebError::failed)?;
        let status = response.status();
        if !status.is_success() {
            let why = if status == StatusCode::TOO_MANY_REQUESTS {
                ": it or one of its search engines limits how often it is asked"
            } else {
                ""
            };
            return Err(WebError::Failed(format!("SearXNG answered {status}{why}")));
        }
        let body = response.bytes().await.map_err(WebError::failed)?;
        serde_json::from_slice(&body).map_err(WebError::failed)
    }

    /// What the same search found, less than CACHE_FOR ago.
    fn cached(&self, key: &(String, usize)) -> Option<Found> {
        let cache = self.cache.lock();
        let (found_at, found) = cache.get(key)?;
        (found_at.elapsed() < CACHE_FOR).then(|| found.clone())
    }

    /// Keeps a search's results, dropping those too old, and the oldest past CACHE_MOST.
    fn keep(&self, key: (String, usize), found: Found) {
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
        engines: Option<&[String]>,
        pageno: usize,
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
        let (data, unresponsive) = self.searx_page(url, pageno).await?;
        let failed = unanswered(engines.unwrap_or_default(), &unresponsive);

        let mut results = Vec::new();
        for result in data["results"].as_array().into_iter().flatten() {
            let Some(url) = result["url"].as_str().filter(|u| is_web_address(u)) else {
                continue;
            };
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
            .collect::<Vec<_>>();
        match failed {
            Some(error) if results.is_empty() && answers.is_empty() => Err(error),
            _ => Ok((results, answers)),
        }
    }

    async fn duckduckgo(&self, query: &str) -> Result<Vec<Value>, WebError> {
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
            .send_traced()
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

    /// Fetches `address` for the model: an http or https link with no user name or password
    /// in it, at a public address, with no cookies or credentials. Answers the response when
    /// the server answered 2xx; [`WebError::Missing`] for 404 and 410.
    async fn fetch(
        &self,
        address: &str,
        accept: &str,
        time: Duration,
    ) -> Result<reqwest::Response, WebError> {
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
        let response = self
            .pages
            .get(url)
            .header("Accept", accept)
            .timeout(time)
            .send_traced()
            .await
            .map_err(|error| failed(&error, time))?;
        let status = response.status();
        if status == StatusCode::NOT_FOUND || status == StatusCode::GONE {
            return Err(WebError::Missing(format!("the server answered {status}")));
        }
        if !status.is_success() {
            return Err(WebError::Failed(format!("the server answered {status}")));
        }
        Ok(response)
    }

    /// What is at `address`, read for the model within `limits`: a page's readable text (its
    /// `<article>` or `<main>` when it has one, else the whole body, without scripts and
    /// navigation) with its links, a text file as it is, or, for anything else (a PDF, a
    /// picture, an archive), what it is.
    pub async fn page(&self, address: &str, limits: ReadLimits) -> Result<Page, WebError> {
        let response = self
            .fetch(address, "text/html, */*;q=0.8", PAGE_TIME)
            .await?;
        let content_type = header_text(&response, "content-type");
        let url = response.url().clone();
        let size = response.content_length();
        let mut stream = response.bytes_stream();
        let mut body = Vec::new();
        let mut ended = read_into(&mut stream, &mut body, SNIFF_BYTES, PAGE_TIME).await?;
        let head = &body[..body.len().min(SNIFF_BYTES)];
        let kind = body_kind(&content_type, head, ended && head.len() == body.len());
        let mut page = Page {
            url: url.to_string(),
            title: String::new(),
            read: kind.clone(),
            text: String::new(),
            truncated: false,
            chars: 0,
            whole: true,
            links: Vec::new(),
        };
        if let Read::File { .. } = kind {
            page.read = Read::File {
                content_type,
                size,
                head: body.into_iter().take(HEAD_BYTES).collect(),
            };
            return Ok(page);
        }
        if !ended {
            ended = read_into(&mut stream, &mut body, PAGE_MAX_BYTES, PAGE_TIME).await?;
        }
        // what's past the most read is left unread, and the text said to be longer
        page.whole = ended && body.len() <= PAGE_MAX_BYTES;
        body.truncate(PAGE_MAX_BYTES);
        let (text, max) = if kind == Read::Html {
            let html = decode(&body, &content_type);
            if page_text::nesting(&html) > MOST_NESTING {
                return Err(WebError::Failed(format!(
                    "its elements nest more than {MOST_NESTING} deep, too deep to read"
                )));
            }
            // parsing a large page takes a while: off the threads that answer requests
            let address = url.clone();
            let read = tokio::task::spawn_blocking(move || PageText::of(&html, &address))
                .await
                .map_err(|_| WebError::Failed("the page couldn't be read".into()))?;
            let main = if read.main.trim().chars().count() > 600 {
                read.main
            } else {
                read.all
            };
            page.title = read.title.trim().chars().take(200).collect();
            page.links = read.links;
            (tidy(&main), limits.page)
        } else {
            // a text file as it is: its spaces, tabs and indents are part of what it says
            let text = decode(&body, &content_type).replace("\r\n", "\n");
            (text.trim_matches('\n').to_owned(), limits.text)
        };
        page.chars = text.chars().count();
        let files = if kind == Read::Html {
            file_list(&page.links, max / FILE_LIST_SHARE)
        } else {
            String::new()
        };
        let room = max.saturating_sub(files.chars().count());
        page.truncated = page.chars > room || !page.whole;
        page.text = cut_text(&text, room) + &files;
        Ok(page)
    }

    /// Downloads the file at `address` into a temporary file in `folder`, for the sandbox's
    /// code: fetched as [`page`](Self::page) fetches. Gives up past `max_bytes`, or after
    /// `time`.
    pub async fn download(
        &self,
        address: &str,
        folder: &Path,
        max_bytes: u64,
        time: Duration,
    ) -> Result<Downloaded, WebError> {
        let fetch = async {
            let response = self.fetch(address, "*/*", time).await?;
            if response.content_length().is_some_and(|n| n > max_bytes) {
                return Err(too_large(max_bytes));
            }
            let content_type = header_text(&response, "content-type");
            let disposition = header_text(&response, "content-disposition");
            let final_url = response.url().to_string();

            let file = tempfile::NamedTempFile::new_in(folder).map_err(WebError::failed)?;
            let mut out = tokio::fs::File::from_std(file.reopen().map_err(WebError::failed)?);
            let mut hash = Sha256::new();
            let mut size = 0u64;
            let mut head = Vec::new();
            let mut stream = response.bytes_stream();
            while let Some(piece) = stream.next().await {
                let piece = piece.map_err(|error| failed(&error, time))?;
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

impl WebSearch {
    /// Asks a data service for JSON at `address`, fetched as [`page`](Self::page) fetches:
    /// what it answered, read whole.
    pub async fn json(&self, address: &str) -> Result<Value, WebError> {
        let response = self.fetch(address, "application/json", JSON_TIME).await?;
        let body = read_at_most(response, JSON_MAX_BYTES + 1).await?;
        if body.len() > JSON_MAX_BYTES {
            return Err(WebError::Failed("the service's answer was too long".into()));
        }
        serde_json::from_slice(&body)
            .map_err(|_| WebError::Failed("the service's answer wasn't JSON".into()))
    }
}

/// How much of what `open` reads is given.
#[derive(Debug, Clone, Copy)]
pub struct ReadLimits {
    /// the most of a page's text given, in characters, its list of files included
    pub page: usize,
    /// the most of a text file's text given, in characters
    pub text: usize,
}

impl Page {
    /// As `/web/page` answers it.
    pub fn to_json(&self) -> Value {
        let (kind, file) = match &self.read {
            Read::Html => ("page", Value::Null),
            Read::Text => ("text", Value::Null),
            Read::File {
                content_type, size, ..
            } => ("file", json!({"contentType": content_type, "size": size})),
        };
        let links: Vec<Value> = self
            .links
            .iter()
            .map(|link| json!({"text": link.text, "url": link.url, "file": link.file}))
            .collect();
        json!({
            "url": self.url,
            "title": self.title,
            "kind": kind,
            "text": self.text,
            "truncated": self.truncated,
            "chars": self.chars,
            "whole": self.whole,
            "links": links,
            "file": file,
        })
    }
}

/// What a body is, told by its type and its first bytes.
#[derive(Debug, Clone, PartialEq)]
pub enum Read {
    /// a web page, read as its text and links
    Html,
    /// text of any other kind, given as it is
    Text,
    /// anything else, a PDF too: not read, only told
    File {
        /// its Content-Type, as the server sent it
        content_type: String,
        /// its size, when the server said it
        size: Option<u64>,
        /// its first bytes, to tell its type by
        head: Vec<u8>,
    },
}

/// What `open` read at an address.
#[derive(Debug)]
pub struct Page {
    /// where it was in the end, after redirects
    pub url: String,
    /// a page's title
    pub title: String,
    pub read: Read,
    /// its text, cut to fit; a page's ends with the list of files it links to
    pub text: String,
    /// the text was cut
    pub truncated: bool,
    /// how long the text was, in characters, before it was cut
    pub chars: usize,
    /// the whole body was read: one past what `open` reads is longer than `chars` says
    pub whole: bool,
    /// a page's links, in its order
    pub links: Vec<Link>,
}

/// What a body is, by its first bytes `head` and its type: a web page by its type or its start;
/// else text when its type says so (`text/*`, or a charset this server knows) or it reads as
/// UTF-8, and it has no NUL in it, unless it's UTF-16; else a file. A PDF is a file: its text
/// is read by code in the sandbox, which bounds the time and memory a crafted one may take.
/// `ended`: `head` is the whole body.
fn body_kind(content_type: &str, head: &[u8], ended: bool) -> Read {
    let start = String::from_utf8_lossy(&head[..head.len().min(64)]);
    let start = start
        .trim_start_matches('\u{feff}')
        .trim_start()
        .to_ascii_lowercase();
    let mime = content_type
        .split(';')
        .next()
        .unwrap_or_default()
        .trim()
        .to_ascii_lowercase();
    let encoding = charset(content_type);
    let utf16 = head.starts_with(&[0xff, 0xfe])
        || head.starts_with(&[0xfe, 0xff])
        || encoding.is_some_and(|e| e == encoding_rs::UTF_16LE || e == encoding_rs::UTF_16BE);
    let file = Read::File {
        content_type: content_type.to_owned(),
        size: None,
        head: Vec::new(),
    };
    if head.starts_with(b"%PDF-") || (head.contains(&0) && !utf16) {
        file
    } else if mime.contains("html")
        || start.starts_with("<!doctype html")
        || start.starts_with("<html")
    {
        Read::Html
    } else if utf16 || mime.starts_with("text/") || encoding.is_some() || utf8_text(head, ended) {
        Read::Text
    } else {
        file
    }
}

/// The encoding a Content-Type's charset names, when this server knows it: `charset=binary`
/// names none.
fn charset(content_type: &str) -> Option<&'static encoding_rs::Encoding> {
    content_type
        .split(';')
        .filter_map(|part| {
            let (name, value) = part.split_once('=')?;
            name.trim()
                .eq_ignore_ascii_case("charset")
                .then(|| value.trim().trim_matches('"'))
        })
        .find_map(|label| encoding_rs::Encoding::for_label(label.as_bytes()))
}

/// Whether `head` reads as UTF-8 text: nothing that isn't UTF-8 but a character cut at its
/// end, when it isn't the whole body.
fn utf8_text(head: &[u8], ended: bool) -> bool {
    match std::str::from_utf8(head) {
        Ok(_) => true,
        Err(error) => !ended && error.error_len().is_none(),
    }
}

/// `text` cut to `most` characters, and back to before a link whose address the cut would
/// split: half an address leads nowhere.
fn cut_text(text: &str, most: usize) -> String {
    let mut cut: String = text.chars().take(most).collect();
    if cut.len() < text.len()
        && let Some(address) = cut.rfind("](")
        && !cut[address..].contains(')')
        && let Some(open) = cut[..address].rfind('[')
    {
        cut.truncate(open);
    }
    cut
}

/// The list of the files a page links to, to follow its text: each once, as `[words](address)`
/// on a line of its own, within `most` characters, saying how many more there are.
fn file_list(links: &[Link], most: usize) -> String {
    let mut seen = HashSet::new();
    let files: Vec<&Link> = links
        .iter()
        .filter(|link| link.file && seen.insert(link.url.as_str()))
        .collect();
    if files.is_empty() {
        return String::new();
    }
    let mut list = "\n\nFiles linked from this page:".to_owned();
    let mut listed = 0;
    for link in &files {
        let line = format!("\n{}", markdown_link(&link.text, &link.url));
        // room kept for the line that says how many are left out; a line too long for what's
        // left is left out, and the ones after it still listed
        if list.chars().count() + line.chars().count() + 40 > most {
            continue;
        }
        list.push_str(&line);
        listed += 1;
    }
    if listed == 0 {
        return String::new();
    }
    if listed < files.len() {
        list.push_str(&format!("\n(and {} more)", files.len() - listed));
    }
    list
}

/// A header's value, as text; empty when there's none.
fn header_text(response: &reqwest::Response, name: &str) -> String {
    response
        .headers()
        .get(name)
        .and_then(|v| v.to_str().ok())
        .unwrap_or_default()
        .to_owned()
}

/// Reads `stream` into `body` until it has at least `most` bytes, or the stream ends: answers
/// whether it ended. What it read past `most` stays, for a later call to go on after it.
async fn read_into<S>(
    stream: &mut S,
    body: &mut Vec<u8>,
    most: usize,
    time: Duration,
) -> Result<bool, WebError>
where
    S: futures_util::Stream<Item = reqwest::Result<bytes::Bytes>> + Unpin,
{
    while body.len() < most {
        match stream.next().await {
            None => return Ok(true),
            Some(piece) => body.extend_from_slice(&piece.map_err(|error| failed(&error, time))?),
        }
    }
    Ok(false)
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

/// Why a request failed: it took too long, or the network's own reason.
fn failed(error: &reqwest::Error, time: Duration) -> WebError {
    if error.is_timeout() {
        timed_out(time)
    } else {
        WebError::Failed(why_not(error))
    }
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
    // a byte-order mark, when there is one, says it before the charset does
    charset(content_type)
        .unwrap_or(encoding_rs::UTF_8)
        .decode(raw)
        .0
        .into_owned()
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

/// The most results a page of a web search has: Settings' "Results of a search" at its most.
pub const MOST_RESULTS: usize = 10;

/// The most pictures one image search may return: Settings' "Image results" at its most.
pub const MOST_IMAGE_RESULTS: usize = 50;

/// What a SearXNG search got from each engine, by name, and the engines that didn't answer,
/// with why, for Settings' line about the last search.
fn tally(data: &Value) -> (BTreeMap<String, usize>, Vec<Value>) {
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
    (by_engine, unresponsive)
}

/// The engines of a `category` in SearXNG's `/config`, by name, each with whether SearXNG has
/// it on itself, sorted, each once.
fn engines_of(config: &Value, category: &str) -> Vec<(String, bool)> {
    let mut engines: Vec<(String, bool)> = config["engines"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|engine| {
            let categories = engine["categories"].as_array();
            categories.is_some_and(|c| c.iter().any(|c| c == category))
        })
        .filter_map(|engine| {
            let name = engine["name"].as_str()?.to_owned();
            Some((name, engine["enabled"] == true))
        })
        .collect();
    engines.sort();
    engines.dedup_by(|a, b| a.0 == b.0);
    engines
}

/// The image engines Settings lists, of `loaded` (SearXNG's, each with whether it has it on):
/// those in [`IMAGE_ENGINES`], in its order, then any other SearXNG has on, under "Other". Each
/// with its group, whether a search asks it, and whether it would if Settings hadn't turned it.
fn image_engines_listed(loaded: &[(String, bool)], choices: &SearchChoices) -> Vec<Value> {
    let row = |name: &str, group: &str, searx_on: bool| {
        let default = image_default(name, searx_on);
        json!({
            "name": name,
            "group": group,
            "on": is_on(choices, name, default),
            "default": default,
            "named": is_named_only(choices, name),
        })
    };
    let loaded_on = |name: &str| loaded.iter().find(|(n, _)| n == name).map(|(_, on)| *on);
    let named = IMAGE_ENGINES
        .iter()
        .filter_map(|(name, group, _)| Some(row(name, group, loaded_on(name)?)));
    let others = loaded
        .iter()
        .filter(|(name, on)| *on && !IMAGE_ENGINES.iter().any(|(n, _, _)| n == name))
        .map(|(name, on)| row(name, OTHER_IMAGE_ENGINES, *on));
    named.chain(others).collect()
}

/// An address SearXNG gives for a picture, made whole: one that leaves out its scheme
/// (`//host/path`) is https. None for any that isn't a web address.
fn picture_address(value: &Value) -> Option<String> {
    let given = value.as_str()?.trim();
    let whole = match given.strip_prefix("//") {
        Some(rest) => format!("https://{rest}"),
        None => given.to_owned(),
    };
    is_web_address(&whole).then_some(whole)
}

/// A picture's size as SearXNG's `resolution` says it, "1920 x 1080" or "1920×1080".
fn resolution(text: &str) -> Option<[u32; 2]> {
    let (width, height) = text.split_once(['x', 'X', '×'])?;
    let number = |part: &str| part.trim().parse::<u32>().ok().filter(|n| *n > 0);
    Some([number(width)?, number(height)?])
}

/// The pictures of SearXNG's answer to an image search: those with a picture at a web address,
/// and the page it's on.
fn image_rows(data: &Value) -> Vec<Value> {
    let mut rows = Vec::new();
    for result in data["results"].as_array().into_iter().flatten() {
        let (Some(image), Some(page)) = (
            picture_address(&result["img_src"]),
            picture_address(&result["url"]),
        ) else {
            continue;
        };
        let thumb = picture_address(&result["thumbnail_src"]).unwrap_or_else(|| image.clone());
        let size = result["resolution"].as_str().and_then(resolution);
        rows.push(json!({
            "title": clean(result["title"].as_str().unwrap_or(""), 160),
            "page": page,
            "image": image,
            "thumb": thumb,
            "width": size.map(|[w, _]| w),
            "height": size.map(|[_, h]| h),
            "format": result["img_format"].as_str().map(|f| clean(f, 20)),
            "engine": result["engine"],
        }));
    }
    rows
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
    fn a_search_s_pages_show_what_is_left_over_first_and_each_result_once() {
        let rows = |numbers: std::ops::Range<usize>| -> Vec<Value> {
            let url = |n| json!({"url": format!("https://example.com/{n}")});
            numbers.map(url).collect()
        };
        let shown = |found: &Found, page| {
            let page = found.page("q", page)?;
            Some((page["results"].clone(), page["answers"].clone()))
        };
        let mut found = Found::default();
        assert!(!found.turn(3));
        found.add(rows(0..5), vec![json!("42")]);
        assert!(found.turn(3));
        // SearXNG's second page has two of its first again
        found.add(rows(3..7), vec![json!("43")]);
        assert_eq!(found.asked, 2);
        assert!(found.turn(3) && found.turn(3) && !found.turn(3));
        assert_eq!(shown(&found, 1), Some((json!(rows(0..3)), json!(["42"]))));
        assert_eq!(shown(&found, 2), Some((json!(rows(3..6)), json!([]))));
        assert_eq!(shown(&found, 3), Some((json!(rows(6..7)), json!([]))));
        assert_eq!(shown(&found, 4), None);
        // nothing new: that page is asked for again
        found.add(rows(0..7), Vec::new());
        assert_eq!(found.asked, 2);

        // two pictures on one page are two results
        let picture = |n| json!({"image": format!("https://example.com/{n}.jpg"), "page": "https://example.com"});
        let mut pictures = Found::default();
        pictures.add(vec![picture(1), picture(2), picture(1)], Vec::new());
        assert_eq!(pictures.rows.len(), 2);
    }

    #[test]
    fn a_page_of_pictures_taken_back_is_made_again_with_the_next_ones() {
        let address = |n: usize| format!("https://example.com/{n}.jpg");
        let shown = |found: &Found, page| -> Vec<String> {
            let page = found.page("q", page).unwrap();
            let rows = page["results"].as_array().unwrap().iter();
            rows.map(|row| row["image"].as_str().unwrap().to_owned())
                .collect()
        };
        let mut found = Found::default();
        let rows = (0..8).map(|n| json!({"image": address(n)})).collect();
        found.add(rows, Vec::new());
        assert!(found.turn(2) && found.turn(2));
        // the first has a page after it: it stays as it was given out
        found.take_back(1, &[address(0)]);
        assert_eq!(shown(&found, 1), [address(0), address(1)]);
        found.take_back(2, &[address(2)]);
        assert!(found.turn(2) && found.turn(2));
        assert_eq!(shown(&found, 1), [address(0), address(1)]);
        assert_eq!(shown(&found, 2), [address(3), address(4)]);
        assert_eq!(shown(&found, 3), [address(5), address(6)]);
    }

    #[test]
    fn image_results_keep_those_with_a_picture_and_its_page() {
        let data = json!({"results": [
            {"title": "Kalmar  slott", "url": "https://example.com/kalmar",
             "img_src": "https://example.com/k.jpg", "thumbnail_src": "//thumbs.example/k.jpg",
             "resolution": "1600 x 1067", "img_format": "jpeg", "engine": "bing images"},
            {"title": "no picture", "url": "https://example.com/none", "engine": "x"},
            {"title": "a data picture", "url": "https://example.com/d", "img_src": "data:image/png;base64,AAAA"},
            {"title": "no page", "img_src": "https://example.com/p.png"},
            {"title": "no thumbnail", "url": "https://example.com/t", "img_src": "https://example.com/t.png",
             "resolution": "640×480", "engine": "wikicommons.images"},
        ]});
        let rows = image_rows(&data);
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0]["title"], "Kalmar slott");
        assert_eq!(rows[0]["thumb"], "https://thumbs.example/k.jpg");
        assert_eq!(
            (rows[0]["width"].clone(), rows[0]["height"].clone()),
            (json!(1600), json!(1067))
        );
        assert_eq!(rows[0]["format"], "jpeg");
        // with no thumbnail, the picture is its own
        assert_eq!(rows[1]["thumb"], "https://example.com/t.png");
        assert_eq!(rows[1]["width"], 640);

        assert_eq!(resolution("1920 x 1080"), Some([1920, 1080]));
        assert_eq!(resolution("0 x 10"), None);
        assert_eq!(resolution("large"), None);
    }

    #[test]
    fn a_search_names_an_engine_that_is_on_for_what_it_finds() {
        let engines = SearchEngines {
            web: vec!["bing".into(), "both".into(), "brave".into()],
            images: vec!["bing images".into(), "both".into()],
            named: Vec::new(),
        };
        assert_eq!(engines.named(" Brave ", false).unwrap(), "brave");
        assert_eq!(engines.named("Bing Images", true).unwrap(), "bing images");
        let refused = |engines: &SearchEngines, name, images| match engines.named(name, images) {
            Err(WebError::BadRequest(why)) => why,
            other => panic!("{other:?}"),
        };
        assert_eq!(
            refused(&engines, "bing", true),
            "bing finds pages, not pictures: those for pictures are bing images, both"
        );
        assert_eq!(
            refused(&engines, "altavista", false),
            "no search engine named \"altavista\" is turned on: those for pages are bing, both, brave"
        );
        assert_eq!(
            refused(&SearchEngines::default(), "bing", false),
            "no search engine named \"bing\" is turned on: none for pages is turned on in Settings"
        );
        assert!(engines.finds_pictures_alone("BING images"));
        assert!(!engines.finds_pictures_alone("both"));
        assert!(!engines.finds_pictures_alone("altavista"));
    }

    #[test]
    fn one_engine_that_didn_t_answer_says_why() {
        let failed = [json!({"name": "brave", "reason": "too many requests"})];
        let why = |engines: &[String]| match unanswered(engines, &failed) {
            Some(WebError::Failed(why)) => Some(why),
            _ => None,
        };
        assert_eq!(
            why(&["brave".into()]).as_deref(),
            Some("brave didn't answer: too many requests")
        );
        assert_eq!(why(&["bing".into()]), None);
        assert_eq!(why(&["bing".into(), "brave".into()]), None);
    }

    #[test]
    fn settings_list_the_chosen_image_engines_and_any_other_searxng_has_on() {
        let config = json!({"engines": [
            {"name": "bing images", "categories": ["images", "web"], "enabled": true},
            {"name": "duckduckgo images", "categories": ["images"], "enabled": true},
            {"name": "google images", "categories": ["images", "web"], "enabled": false},
            {"name": "giphy", "categories": ["images"], "enabled": false},
            {"name": "my own images", "categories": ["images"], "enabled": true},
            {"name": "bing", "categories": ["general", "web"], "enabled": true},
        ]});
        let loaded = engines_of(&config, "images");
        assert_eq!(loaded.len(), 5);
        let rows = |choices: &SearchChoices| {
            image_engines_listed(&loaded, choices)
                .into_iter()
                .map(|r| format!("{} {} {} {}", r["group"], r["name"], r["on"], r["default"]))
                .collect::<Vec<_>>()
        };
        assert_eq!(
            rows(&SearchChoices::default()),
            [
                r#""Image search" "bing images" true true"#,
                r#""Image search" "google images" false false"#,
                // on in SearXNG, off in Nektar until turned on
                r#""Image search" "duckduckgo images" false false"#,
                r#""Other" "my own images" true true"#,
            ]
        );
        let choices = SearchChoices {
            off: vec!["searxng/bing images".into()],
            on: vec!["searxng/duckduckgo images".into()],
            named: Vec::new(),
        };
        let changed = rows(&choices);
        assert_eq!(changed[0], r#""Image search" "bing images" false true"#);
        assert_eq!(
            changed[2],
            r#""Image search" "duckduckgo images" true false"#
        );
        assert!(!image_default("duckduckgo images", true));
        assert!(image_default("bing images", true));
        assert!(!image_default("giphy", false));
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
    fn what_a_body_is_is_told_by_its_bytes_and_type() {
        let kind = |content_type: &str, head: &[u8]| body_kind(content_type, head, true);
        // a PDF is a file, whatever it's sent as: code reads it in the sandbox
        let pdf = |content_type| matches!(kind(content_type, b"%PDF-1.7\n"), Read::File { .. });
        assert!(pdf("application/pdf") && pdf("text/plain") && pdf(""));
        assert_eq!(kind("text/html; charset=utf-8", b"<p>hi"), Read::Html);
        assert_eq!(kind("", b"\xef\xbb\xbf <!DOCTYPE html><html>"), Read::Html);
        // text of any type: as the type says, or as its bytes read
        assert_eq!(kind("text/csv", b"name,pop\nKalmar,41000"), Read::Text);
        assert_eq!(
            kind("application/geo+json", b"{\"type\":\"Feature\"}"),
            Read::Text
        );
        assert_eq!(kind("application/x-weird", "Län\n".as_bytes()), Read::Text);
        assert_eq!(
            kind("application/x-weird; charset=latin1", b"L\xe4n"),
            Read::Text
        );
        assert!(matches!(
            kind("image/png", b"\x89PNG\r\n\x1a\n\0\0"),
            Read::File { .. }
        ));
        assert!(matches!(
            kind("application/zip", b"PK\x03\x04\x14\0"),
            Read::File { .. }
        ));
        assert!(matches!(kind("", b"L\xe4n"), Read::File { .. }));
        // a charset this server doesn't know, or a NUL, makes no text of a file
        let file =
            |content_type: &str, head: &[u8]| matches!(kind(content_type, head), Read::File { .. });
        assert!(file(
            "application/zip; charset=binary",
            b"PK\x03\x04\x14\0\0\0"
        ));
        assert!(file("text/plain", b"ab\0\0cd"));
        assert_eq!(
            kind("application/x-weird; CHARSET=\"UTF-8\"", b"\xff"),
            Read::Text
        );
        // UTF-16, which has NULs, by its byte-order mark or its charset
        assert_eq!(kind("", b"\xff\xfeK\0a\0"), Read::Text);
        assert_eq!(kind("text/csv; charset=utf-16le", b"K\0a\0"), Read::Text);
        // a character cut where the first bytes end is still text, unless the body ends there
        let cut = &"ä".as_bytes()[..1];
        assert_eq!(body_kind("", &[b"abc", cut].concat(), false), Read::Text);
        assert!(matches!(
            body_kind("", &[b"abc", cut].concat(), true),
            Read::File { .. }
        ));
    }

    #[test]
    fn a_page_lists_the_files_it_links_to_within_its_share() {
        let link = |text: &str, url: &str, file: bool| Link {
            text: text.into(),
            url: url.into(),
            file,
        };
        let links = [
            link("About", "https://example.com/about", false),
            link("The data", "https://example.com/data.csv", true),
            link("Again", "https://example.com/data.csv", true),
            link("The map", "https://example.com/map.geojson", true),
        ];
        assert_eq!(
            file_list(&links, 1000),
            "\n\nFiles linked from this page:\n[The data](https://example.com/data.csv)\n\
             [The map](https://example.com/map.geojson)"
        );
        // past its share, the rest are counted
        let short = file_list(&links, 130);
        assert!(short.ends_with("\n(and 1 more)"), "{short}");
        assert!(short.contains("data.csv") && !short.contains("map.geojson"));
        assert_eq!(file_list(&links[..1], 1000), "");
        // one too long to list leaves the others listed
        let long = format!("https://example.com/signed.csv?{}", "x".repeat(300));
        let links = [link("Signed", &long, true), links[3].clone()];
        let list = file_list(&links, 250);
        assert_eq!(
            list,
            "\n\nFiles linked from this page:\n[The map](https://example.com/map.geojson)\n(and 1 \
             more)"
        );
    }

    #[test]
    fn a_text_is_cut_before_an_address_it_would_split() {
        let text = "See [the table](https://example.com/towns.csv) for more.";
        assert_eq!(cut_text(text, 30), "See ");
        assert_eq!(
            cut_text(text, 50),
            "See [the table](https://example.com/towns.csv) for"
        );
        assert_eq!(cut_text("[a](b", 100), "[a](b");
    }

    #[test]
    fn charsets() {
        assert_eq!(decode(b"caf\xe9", "text/html; charset=ISO-8859-1"), "café");
        assert_eq!(decode("café".as_bytes(), "text/html"), "café");
    }
}
