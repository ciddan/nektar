//! A search, for pages or for pictures: which engines it goes to, its pages of results, and those
//! kept for a while.

mod duckduckgo;
mod engines;
mod found;
mod searxng;

use std::collections::BTreeMap;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use scraper::Html;
use serde_json::{Value, json};

use self::engines::is_named_only;
use super::{WebError, WebSearch};

pub use self::duckduckgo::{DUCKDUCKGO, DUCKDUCKGO_PAGES};
pub use self::engines::{SEARXNG_ENGINE, SearchEngines};
pub(super) use self::found::Found;

/// The most pages of results one search has: a safety bound, not a setting. Each may be a
/// request to every engine, and results this far down are seldom what was looked for.
pub const MOST_PAGES: usize = 10;

/// The most results a page of a web search has: Settings' "Results of a search" at its most.
pub const MOST_RESULTS: usize = 10;

/// The most pictures one image search may return: Settings' "Image results" at its most.
pub const MOST_IMAGE_RESULTS: usize = 50;

/// How long a search's results are given again for the same query.
const CACHE_FOR: Duration = Duration::from_secs(10 * 60);

/// The most searches whose results are kept.
const CACHE_MOST: usize = 200;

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

impl WebSearch {
    /// `{"search": true, "engine": ...}`: SearXNG when it answers, else DuckDuckGo; `search` is
    /// false when neither can be asked.
    pub async fn status(&self) -> Value {
        match self.provider().await {
            Provider::Searx(_) => json!({"search": true, "engine": "searxng"}),
            Provider::DuckDuckGo => json!({"search": true, "engine": DUCKDUCKGO}),
            Provider::Nothing => json!({"search": false, "engine": null}),
        }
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
