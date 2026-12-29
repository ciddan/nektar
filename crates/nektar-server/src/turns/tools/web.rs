//! The web tools: a search, and opening a page, with a step in the reply for each and the
//! pages read among its sources. Pages the model opens together are fetched side by side.

use std::collections::HashMap;
use std::sync::Arc;
use std::time::{Duration, Instant};

use futures_util::StreamExt as _;
use futures_util::stream::FuturesUnordered;
use serde::Deserialize;
use serde_json::{Value, json};
use tokio::sync::Semaphore;
use tracing::{Instrument as _, Span};

use super::ReadCall;
use super::args::{text_as_written, text_if_any, whole_number_or_text};
use super::download::{file_type, name_from};
use super::image_search::{ImageSearching, Next, search_images};
use super::outcome::{CanFail, Outcome, failed};
use super::searching::Searching;
use super::shared::Calling;
use super::{DOWNLOAD_TOOL, Offered};
use crate::App;
use crate::page_limits::WebLimits;
use crate::turns::answer::{Stop, Stopped, stopped};
use crate::turns::reply::Reply;
use crate::turns::request::size_text;
use crate::turns::steps::{ImageSearchStep, PageLink, State, Step, WebKind, WebStep};
use crate::web::{Page, Read, ReadLimits, WebError};

/// How many pages are fetched at once.
pub(crate) const PAGES_AT_ONCE: usize = 4;
/// How many of them from one host, as a browser would, and not as a crawler.
const PAGES_OF_A_HOST: usize = 2;

/// The most of a page's links a step keeps, for later answers.
const STEP_LINKS: usize = 30;

/// The longest address of a link a step keeps, in bytes: a signed address may run to kilobytes.
const LINK_ADDRESS: usize = 300;

impl WebLimits {
    /// How much of what `open` reads the model is given.
    fn reading(self) -> ReadLimits {
        ReadLimits {
            page: self.page_chars,
            text: self.text_chars,
        }
    }
}

/// What a call of `search` gives. A model may write a number as text.
#[derive(Default, Deserialize)]
#[serde(default)]
struct SearchArgs {
    #[serde(deserialize_with = "text_as_written")]
    query: Option<String>,
    /// as other search tools name the query
    #[serde(deserialize_with = "text_as_written")]
    q: Option<String>,
    #[serde(deserialize_with = "text_as_written")]
    kind: Option<String>,
    #[serde(deserialize_with = "text_if_any")]
    engine: Option<String>,
    #[serde(deserialize_with = "whole_number_or_text")]
    page: Option<usize>,
    #[serde(deserialize_with = "whole_number_or_text")]
    count: Option<usize>,
}

/// What a call of `open` gives.
#[derive(Default, Deserialize)]
#[serde(default)]
struct OpenArgs {
    #[serde(deserialize_with = "text_as_written")]
    url: Option<String>,
}

/// What a call to `search` asks for.
#[derive(Debug, Clone, Copy)]
pub(super) struct Asked<'a> {
    pub(super) q: &'a str,
    /// the one engine to ask, when the call names it
    pub(super) engine: Option<&'a str>,
    /// which page of the results, from 1
    pub(super) page: usize,
    /// how many pictures to find, when the call says
    pub(super) count: Option<usize>,
}

impl<'a> Asked<'a> {
    fn from_args(args: &'a SearchArgs) -> Self {
        let q = args.query.as_deref().or(args.q.as_deref());
        Asked {
            q: q.unwrap_or(""),
            engine: args.engine.as_deref(),
            page: args.page.unwrap_or(1).max(1),
            count: args.count,
        }
    }

    /// The page as a step keeps it: none for the first.
    fn later_page(self) -> Option<usize> {
        (self.page > 1).then_some(self.page)
    }
}

/// Runs a web search, with a step in the reply for it, and the results cited by number among the
/// reply's sources; answers what the model is given: with the rounds of searches and pages
/// `left` after this one, and what it may do with the pictures it finds (`next`).
pub(super) async fn web_tool(
    at: Calling<'_>,
    searching: &Searching,
    left: usize,
    next: Next,
) -> Outcome {
    let (app, reply, offered) = (at.app, at.reply, at.offered);
    let Searching {
        limits,
        pictures: searching,
        engines,
        ..
    } = searching;
    let args: SearchArgs = at.args.read();
    let asked = Asked::from_args(&args);
    // an engine for pictures alone finds them, whether or not the call says so
    let pictures = args.kind.as_deref() == Some("images")
        || asked
            .engine
            .is_some_and(|name| engines.finds_pictures_alone(name));
    if pictures {
        let answer = image_search(app, asked, reply, offered, *searching, next).await;
        return answer.and(&rounds_left(left, limits.rounds));
    }
    let mut step = WebStep {
        q: asked.q.to_owned(),
        engine: asked.engine.map(str::to_owned),
        page: asked.later_page(),
        ..WebStep::begun(WebKind::Search)
    };
    let at = reply.add_step(Step::Web(step.clone()));
    let mut sources = reply.field("sources");
    let answer = match search(app, asked, limits.results, &mut step, &mut sources).await {
        Ok(text) => {
            step.state = State::Ok;
            text.into()
        }
        Err(why) => failed(&mut step, why),
    };
    reply.set("sources", json!(sources));
    reply.set_step(at, Step::Web(step.clone()));
    answer.and(&rounds_left(left, limits.rounds))
}

/// What a web tool's answer ends with: the rounds left for more.
fn rounds_left(left: usize, most: usize) -> String {
    format!("\n\n{left} of {most} rounds of searches and pages left in this answer.")
}

impl WebStep {
    /// A step that has just begun.
    pub(super) fn begun(kind: WebKind) -> Self {
        WebStep {
            kind,
            q: String::new(),
            engine: None,
            page: None,
            url: String::new(),
            title: None,
            state: State::Run,
            err: None,
            results: Vec::new(),
            mime: None,
            size: None,
            links: None,
        }
    }
}

/// Searches for pictures, with a step in the reply for it, when SearXNG answers: answers what
/// the model is given.
async fn image_search(
    app: &Arc<App>,
    asked: Asked<'_>,
    reply: &mut Reply,
    offered: Offered,
    searching: ImageSearching,
    next: Next,
) -> Outcome {
    let mut step = ImageSearchStep {
        q: asked.q.to_owned(),
        engine: asked.engine.map(str::to_owned),
        page: asked.later_page(),
        count: None,
        state: State::Run,
        err: None,
        pictures: Vec::new(),
    };
    let at = reply.add_step(Step::ImageSearch(step.clone()));
    let result = if offered.images {
        search_images(app, asked, &mut step, searching, next).await
    } else {
        Err(
            "searching for pictures needs SearXNG, which this chat's search doesn't have: \
             search pages instead"
                .to_owned(),
        )
    };
    let answer = match result {
        Ok(text) => {
            step.state = State::Ok;
            text.into()
        }
        Err(why) => failed(&mut step, why),
    };
    reply.set_step(at, Step::ImageSearch(step.clone()));
    reply.save().await;
    answer
}

/// A source's number among the reply's, by its address: the one it has, or the next.
fn cite(sources: &mut Vec<Value>, url: &str, title: &str) -> usize {
    match sources.iter().position(|s| s["url"] == url) {
        Some(k) => k + 1,
        None => {
            let title = if title.is_empty() { url } else { title };
            sources.push(json!({"url": url, "title": title}));
            sources.len()
        }
    }
}

/// How a call to open a page went.
pub(in crate::turns) struct Opened {
    /// what the model is given; none when the user ended the work before the page came
    pub(in crate::turns) answer: Option<String>,
    /// how long it took
    pub(in crate::turns) took: Duration,
}

/// A page being opened: its step in the reply, and what came of it.
struct Opening {
    at: usize,
    step: WebStep,
    came: Option<(Fetched, Duration)>,
}

/// A page or a file read; or why it couldn't be, and what to do next.
type Fetched = Result<Page, (String, String)>;

/// Opens the pages or files that `calls` name, side by side, each in its span. Each has a step
/// in the reply, done as its page comes; the pages are cited among the reply's sources in the
/// order of the calls once all are there, so that a page's number doesn't depend on which site
/// was fastest. When the user ends the work, those that had come are kept: answers why, too.
pub(in crate::turns) async fn open_pages(
    app: &Arc<App>,
    calls: &[(ReadCall<'_>, Span)],
    reply: &mut Reply,
    offered: Offered,
    // the rounds of searches and pages left after this one
    left: usize,
    limits: WebLimits,
    stop: &mut Stop,
) -> (Vec<Opened>, Option<Stopped>) {
    let began = Instant::now();
    let mut pages: Vec<Opening> = Vec::new();
    let mut hosts: HashMap<String, Arc<Semaphore>> = HashMap::new();
    let mut fetching = FuturesUnordered::new();
    for (i, (call, span)) in calls.iter().enumerate() {
        let asked: OpenArgs = call.args.read();
        let url = asked.url.unwrap_or_default();
        let step = WebStep {
            url: url.clone(),
            ..WebStep::begun(WebKind::Open)
        };
        pages.push(Opening {
            at: reply.add_step(Step::Web(step.clone())),
            step,
            came: None,
        });
        let host = reqwest::Url::parse(&url).ok();
        let host = host.and_then(|url| url.host_str().map(str::to_owned));
        let of_host = hosts.entry(host.unwrap_or_default());
        let turns = of_host.or_insert_with(|| Arc::new(Semaphore::new(PAGES_OF_A_HOST)));
        let turns = turns.clone();
        let fetch = async move {
            // (never closed)
            let _turn = turns.acquire().await;
            (i, fetch_page(app, &url, left, limits).await)
        };
        fetching.push(fetch.instrument(span.clone()));
    }
    let ended = loop {
        let (i, fetched) = tokio::select! {
            came = fetching.next() => match came {
                Some(came) => came,
                None => break None,
            },
            why = stopped(stop) => break Some(why),
        };
        let page = &mut pages[i];
        page.step.read(&fetched);
        reply.set_step(page.at, Step::Web(page.step.clone()));
        page.came = Some((fetched, began.elapsed()));
    };
    drop(fetching);

    let mut sources = reply.field("sources");
    let mut opened = Vec::new();
    for mut page in pages {
        let (answer, took) = match page.came {
            Some((Ok(read), took)) => (
                Some(page.step.answer(&read, &mut sources, offered)),
                Some(took),
            ),
            // the step keeps the reason alone: the next step is for this answer, with its tools
            Some((Err((why, next)), took)) => (Some(format!("Error: {why}{next}")), Some(took)),
            None => {
                page.step.state = State::Stopped;
                (None, None)
            }
        };
        reply.set_step(page.at, Step::Web(page.step.clone()));
        opened.push(Opened {
            answer: answer.map(|answer| answer + &rounds_left(left, limits.rounds)),
            took: took.unwrap_or_else(|| began.elapsed()),
        });
    }
    reply.set("sources", json!(sources));
    (opened, ended)
}

/// Fetches a page, or a file. Refused: why, and the next step, when this answer has one (`left`
/// rounds of searches and pages).
async fn fetch_page(app: &Arc<App>, url: &str, left: usize, limits: WebLimits) -> Fetched {
    if !url.starts_with("http://") && !url.starts_with("https://") {
        return Err(("invalid link".into(), String::new()));
    }
    app.web
        .page(url, limits.reading())
        .await
        .map_err(|error| match error {
            WebError::Missing(why) => missing_page(&why, left),
            error => (web_error(error), String::new()),
        })
}

impl WebStep {
    /// What was opened has come, or can't be read.
    fn read(&mut self, fetched: &Fetched) {
        let page = match fetched {
            Ok(page) => page,
            Err((why, _)) => {
                self.fail(why.clone());
                return;
            }
        };
        self.state = State::Ok;
        if let Read::File {
            content_type,
            size,
            head,
        } = &page.read
        {
            let mime = file_type(content_type, &name_from(None, "", &page.url), head);
            self.mime = Some(mime.to_owned());
            self.size = *size;
        } else {
            self.title = Some(page.title.clone());
            self.links = (!page.links.is_empty()).then(|| step_links(page));
        }
    }

    /// What the model is given of the page this step read: its text, cited as one of the reply's
    /// sources; or, for a file that isn't text, what it is, and which tool fetches it.
    fn answer(&mut self, page: &Page, sources: &mut Vec<Value>, offered: Offered) -> String {
        if let Some(mime) = &self.mime {
            return not_text(&page.url, mime, self.size, offered);
        }
        let n = cite(sources, &page.url, &page.title);
        self.results = vec![n];
        page_answer(n, page, offered)
    }
}

/// What the model is given of a page or a text file opened: its number among the sources, its
/// title and address, and its text, saying when it was cut.
fn page_answer(n: usize, page: &Page, offered: Offered) -> String {
    // past the most read, how long it is isn't known
    let length = if page.whole {
        format!("{} characters in all", page.chars)
    } else {
        format!("more than {} characters", page.chars)
    };
    let cut = if !page.truncated {
        String::new()
    } else if page.read == Read::Html || !offered.code {
        format!("\n[text cut: {length}]")
    } else {
        format!("\n[text cut: {length}. {DOWNLOAD_TOOL} fetches the whole file for code to read.]")
    };
    let title = if page.title.is_empty() {
        String::new()
    } else {
        format!(" {}", page.title)
    };
    format!("[{n}]{title}\n{}\n\n{}{cut}", page.url, page.text)
}

/// What the model is told of a file `open` doesn't read: its type and size, and that
/// `download_file` fetches it, when that's offered.
fn not_text(url: &str, mime: &str, size: Option<u64>, offered: Offered) -> String {
    let size = size.map_or_else(|| "size unknown".to_owned(), size_text);
    let next = if offered.code {
        format!(" {DOWNLOAD_TOOL} fetches it for code to read.")
    } else {
        String::new()
    };
    format!("{url} is a file, not text to read: {mime}, {size}.{next}")
}

/// Why there's no page: nothing at the address; and how to find where it is, while the answer
/// has a round of searches left (search comes with open).
fn missing_page(why: &str, left: usize) -> (String, String) {
    let next = if left > 0 {
        " Find its address with search."
    } else {
        ""
    };
    (
        format!("{why}: there is no page at that address."),
        next.to_owned(),
    )
}

/// A page's links as its step keeps them: those to files first, then the rest, in the page's
/// order, each once, at most [`STEP_LINKS`], and none whose address is longer than
/// [`LINK_ADDRESS`]: later answers are given them all again.
fn step_links(page: &Page) -> Vec<PageLink> {
    let mut seen = std::collections::HashSet::new();
    let (files, pages): (Vec<_>, Vec<_>) = page.links.iter().partition(|link| link.file);
    files
        .into_iter()
        .chain(pages)
        .filter(|link| link.url.len() <= LINK_ADDRESS && seen.insert(link.url.as_str()))
        .take(STEP_LINKS)
        .map(|link| PageLink {
            text: link.text.clone(),
            url: link.url.clone(),
            file: link.file,
        })
        .collect()
}

/// Searches the web: the results for the model, each cited among the reply's sources, after
/// the engine's direct answer when it gave one.
async fn search(
    app: &Arc<App>,
    Asked {
        q, engine, page, ..
    }: Asked<'_>,
    results: usize,
    step: &mut WebStep,
    sources: &mut Vec<Value>,
) -> Result<String, String> {
    if q.trim().is_empty() {
        return Err("empty search".into());
    }
    let found = app
        .web
        .search(q, results, engine, page)
        .await
        .map_err(web_error)?;
    let mut numbers = Vec::new();
    let lines: Vec<String> = found["results"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|r| {
            let url = r["url"].as_str().unwrap_or("");
            let title = r["title"].as_str().unwrap_or("");
            let n = cite(sources, url, title);
            numbers.push(n);
            let date = r["date"]
                .as_str()
                .map(|d| format!(" ({d})"))
                .unwrap_or_default();
            format!(
                "[{n}] {title}\n{url}{date}\n{}",
                r["snippet"].as_str().unwrap_or("")
            )
        })
        .collect();
    step.results = numbers;
    let answers: Vec<&str> = found["answers"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .collect();
    let direct = if answers.is_empty() {
        String::new()
    } else {
        format!("Direct answer: {}\n\n", answers.join(" "))
    };
    let listed = match (lines.is_empty(), page) {
        (true, 1) => format!("No results for \"{q}\"."),
        (true, _) => format!("No more results for \"{q}\": page {page} is past the last."),
        (false, 1) => format!("Results for \"{q}\":\n\n{}", lines.join("\n\n")),
        (false, _) => format!(
            "Results for \"{q}\", page {page}:\n\n{}",
            lines.join("\n\n")
        ),
    };
    Ok(direct + &listed)
}

fn web_error(error: WebError) -> String {
    match error {
        WebError::BadRequest(why) | WebError::Missing(why) | WebError::Failed(why) => why,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::web::Link;

    fn page(read: Read, chars: usize, whole: bool) -> Page {
        Page {
            url: "https://example.com/towns.csv".into(),
            title: String::new(),
            read,
            text: "name,people".into(),
            truncated: true,
            chars,
            whole,
            links: Vec::new(),
        }
    }

    #[test]
    fn a_page_and_a_text_file_are_read_as_far_as_settings_say() {
        let settings = json!({"webPageChars": 900, "webTextChars": 7000});
        let limits = WebLimits::from_settings(settings.as_object().unwrap()).reading();
        assert_eq!((limits.page, limits.text), (900, 7000));
        let limits = WebLimits::default().reading();
        assert_eq!((limits.page, limits.text), (4000, 12_000));
    }

    #[test]
    fn a_file_or_a_cut_text_names_download_file_only_when_code_runs() {
        let code = |code| Offered {
            web: true,
            code,
            images: false,
        };
        let url = "https://example.com/a.zip";
        assert_eq!(
            not_text(url, "application/zip", Some(2_300_000), code(true)),
            "https://example.com/a.zip is a file, not text to read: application/zip, 2.3 MB. \
             download_file fetches it for code to read."
        );
        assert_eq!(
            not_text(url, "application/zip", None, code(false)),
            "https://example.com/a.zip is a file, not text to read: application/zip, size unknown."
        );
        let text = page(Read::Text, 20_000, true);
        assert!(page_answer(1, &text, code(true)).ends_with(
            "[text cut: 20000 characters in all. download_file fetches the whole file for \
                 code to read.]"
        ));
        assert!(
            page_answer(1, &text, code(false)).ends_with("[text cut: 20000 characters in all]")
        );
        // a page is cut for the model's sake, with nothing for code
        let html = page(Read::Html, 9000, true);
        assert!(page_answer(1, &html, code(true)).ends_with("[text cut: 9000 characters in all]"));
        // past what's read, how long it is isn't known
        let huge = page(Read::Text, 3_000_000, false);
        assert!(
            page_answer(1, &huge, code(false))
                .ends_with("[text cut: more than 3000000 characters]")
        );
    }

    #[test]
    fn a_missing_page_is_searched_for_only_while_a_round_is_left() {
        let (why, next) = missing_page("the server answered 404 Not Found", 1);
        assert_eq!(
            why,
            "the server answered 404 Not Found: there is no page at that address."
        );
        assert_eq!(next, " Find its address with search.");
        assert_eq!(missing_page("gone", 0).1, "");
    }

    #[test]
    fn a_step_keeps_links_with_addresses_of_a_sensible_length_files_first() {
        let link = |url: String, file| Link {
            text: "words".into(),
            url,
            file,
        };
        let long = format!("https://example.com/signed.csv?{}", "x".repeat(400));
        let mut opened = page(Read::Html, 10, true);
        opened.links = vec![
            link("https://example.com/about".into(), false),
            link(long, true),
            link("https://example.com/data.csv".into(), true),
            link("https://example.com/data.csv".into(), true),
        ];
        let kept: Vec<(String, bool)> = step_links(&opened)
            .into_iter()
            .map(|l| (l.url, l.file))
            .collect();
        assert_eq!(
            kept,
            [
                ("https://example.com/data.csv".to_owned(), true),
                ("https://example.com/about".to_owned(), false)
            ]
        );
    }
}
