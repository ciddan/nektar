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

mod fetch;
mod guard;
mod page_text;
mod search;

use std::collections::{HashMap, HashSet};
use std::net::SocketAddr;
use std::sync::Arc;
use std::time::{Duration, Instant};

use parking_lot::Mutex;
use reqwest::redirect;
use serde_json::Value;
use url::Url;

use self::guard::{PublicResolver, check_literal_address, check_public_url};
use self::search::Found;
use crate::store::SearchChoices;

pub use self::fetch::{Downloaded, Page, Read, ReadLimits};
/// for the tests of `open`
#[cfg(test)]
pub use self::page_text::Link;
pub use self::page_text::markdown_link;
pub use self::search::{
    DUCKDUCKGO, DUCKDUCKGO_PAGES, MOST_IMAGE_RESULTS, MOST_PAGES, MOST_RESULTS, PictureSearch,
    SEARXNG_ENGINE, SafeSearch, SearchEngines,
};

/// Who asks the search engines: as it always has. They get nothing from Nektar but its users'
/// searches, so their answer to this is left alone (see docs/web-search.md).
const SEARCH_USER_AGENT: &str = "Mozilla/5.0 (nektar local search)";

/// Who fetches a page the model opens or a file it downloads: Nektar by name and version, and
/// nothing about the user. Data services want an honest name (Nominatim's and Wikimedia's
/// policies ask for one), and some refuse anything that claims to be a browser: Overpass answers
/// that with 406, and OpenStreetMap's tile server with a picture saying "Access blocked".
const FETCH_USER_AGENT: &str = concat!("Nektar/", env!("CARGO_PKG_VERSION"));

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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_web_address_has_a_site() {
        assert!(is_web_address("https://example.com/a"));
        assert!(is_web_address("http://203.0.113.7:8080/"));
        assert!(!is_web_address("http:///go/v1/abc"));
        assert!(!is_web_address("https://"));
        assert!(!is_web_address("ftp://example.com/a"));
        assert!(!is_web_address("/go/v1/abc"));
    }
}
