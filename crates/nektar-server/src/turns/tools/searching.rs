//! Web search: `search`, for pages and pictures, and `open`, which reads a page. A round that
//! calls either uses up one of the rounds Settings allows an answer; how they search and read is
//! in web.rs.

use std::sync::Arc;

use serde_json::{Value, json};
use tracing::Span;

use super::ReadCall;
use super::family::{Family, Named as _, Stopping, tools};
use super::image_search::Next;
use super::outcome::Outcome;
use super::shared::{Calling, Given, Shared};
use super::web::{self, Opened};
use super::{Call, DOWNLOAD_TOOL, ImageSearching, MAP_TOOL, Offered};
use crate::App;
use crate::page_limits::WebLimits;
use crate::store::Message;
use crate::turns::Phase;
use crate::turns::answer::{Stop, Stopped};
use crate::turns::reply::Reply;
use crate::turns::request::today;
use crate::turns::steps::{Step, WebKind};
use crate::web::{MOST_PAGES, SearchEngines};

/// The tool that searches the web, or for pictures.
pub const SEARCH_TOOL: &str = "search";
/// The tool that reads a page.
pub const OPEN_TOOL: &str = "open";

tools! {
    pub(super) enum Tool {
        Search = SEARCH_TOOL,
        Open = OPEN_TOOL,
    }
}

/// Web search in an answer, when it is on.
pub(super) struct Searching {
    pub(super) limits: WebLimits,
    /// Settings' image search
    pub(super) pictures: ImageSearching,
    /// the search engines the model may name: none without SearXNG
    pub(super) engines: SearchEngines,
    /// the rounds that searched the web or opened pages
    rounds: usize,
    /// how many of them a message that steers the answer gives back
    steer_rounds: usize,
}

impl Searching {
    /// Whether the answer has a round of searches and pages left.
    pub(super) fn has_rounds(&self) -> bool {
        self.rounds < self.limits.rounds
    }

    /// The rounds left after this one.
    fn left_after(&self) -> usize {
        self.limits.rounds.saturating_sub(self.rounds + 1)
    }

    /// Ends a round whose `calls` were answered: one that searched or opened pages counts. No
    /// other tool's does, nor that of a name no tool has.
    pub(super) fn round_done(&mut self, calls: &[Call]) {
        if calls.iter().any(|call| Tool::named(&call.name).is_some()) {
            self.rounds += 1;
        }
    }

    /// How many of `calls`, from the first, open pages that are fetched side by side: none when
    /// the answer has no round of them left, which a call says.
    pub(super) fn opens(&self, calls: &[Call]) -> usize {
        if !self.has_rounds() {
            return 0;
        }
        let opens = calls.iter();
        let opens = opens.take_while(|call| Tool::named(&call.name) == Some(Tool::Open));
        opens.take(web::PAGES_AT_ONCE).count()
    }

    /// Opens the pages that `calls` name, as many as [`Searching::opens`] said, each in its span.
    /// Answers how each went, and why the user ended the work, if they did.
    pub(super) async fn open(
        &self,
        app: &Arc<App>,
        calls: &[(ReadCall<'_>, Span)],
        reply: &mut Reply,
        offered: Offered,
        stop: &mut Stop,
    ) -> (Vec<Opened>, Option<Stopped>) {
        reply.phase(Phase::Searching);
        // this round is one of them
        let left = self.left_after();
        web::open_pages(app, calls, reply, offered, left, self.limits, stop).await
    }
}

impl Family for Searching {
    type Tool = Tool;

    async fn of(given: &Given<'_>, shared: &mut Shared) -> Option<Self> {
        let engines = if shared.offered.images {
            given.app.web.engines().await.unwrap_or_default()
        } else {
            SearchEngines::default()
        };
        shared.offered.web.then_some(Searching {
            limits: given.limits.web,
            pictures: ImageSearching::of(given.limits),
            engines,
            rounds: 0,
            steer_rounds: given.limits.rounds.steer,
        })
    }

    fn system(&self, shared: &Shared) -> Option<String> {
        Some(web_system(&today(), shared.offered.images))
    }

    fn keeps_steps(&self) -> bool {
        true
    }

    fn offers(&self, tool: Tool, _shared: &Shared) -> bool {
        match tool {
            Tool::Search | Tool::Open => true,
        }
    }

    fn definition(&self, tool: Tool, shared: &Shared) -> Value {
        match tool {
            Tool::Search => search_tool(shared.offered, &self.engines, self.pictures.most),
            Tool::Open => open_tool(shared.offered, self.limits),
        }
    }

    fn rounds(&self, tool: Tool, _shared: &Shared) -> usize {
        match tool {
            Tool::Search => self.limits.rounds,
            // the same rounds
            Tool::Open => 0,
        }
    }

    fn stopping(tool: Tool) -> Stopping {
        match tool {
            Tool::Search => Stopping::Marked(|step| match step {
                Step::Web(step) => step.kind == WebKind::Search,
                step => matches!(step, Step::ImageSearch(_)),
            }),
            // the pages open side by side end by themselves ([`Searching::open`])
            Tool::Open => Stopping::Finishes,
        }
    }

    async fn call(&mut self, tool: Tool, mut at: Calling<'_>) -> Result<Outcome, Stopped> {
        if !self.has_rounds() {
            let told = "Search limit reached for this answer: answer now with what you found, \
                        citing the sources.";
            return Ok(Outcome::past_limit(told));
        }
        match tool {
            Tool::Search => {
                at.reply.phase(Phase::Searching);
                let next = Next {
                    look: at.shared.sees,
                    download: at.offered.code,
                };
                Ok(web::web_tool(at, self, self.left_after(), next).await)
            }
            // (the loop opens pages before it comes to this, one alone too)
            Tool::Open => {
                let call = ReadCall {
                    call: at.call,
                    args: at.args,
                };
                let calls = [(call, Span::current())];
                let opened = self.open(at.app, &calls, at.reply, at.offered, &mut at.stop);
                match opened.await {
                    (_, Some(why)) => Err(why),
                    (mut opened, None) => {
                        let answer = opened.pop().and_then(|page| page.answer);
                        Ok(answer.unwrap_or_default().into())
                    }
                }
            }
        }
    }

    fn steered(&mut self, _ended: &Message) {
        self.rounds = self.rounds.saturating_sub(self.steer_rounds);
    }
}

/// The tool that searches the web, or for pictures: as many as `most_pictures` a search. It lists
/// the `engines` it may be asked to search with alone.
fn search_tool(offered: Offered, engines: &SearchEngines, most_pictures: usize) -> Value {
    let mut search = "Search the web. Use it for recent facts, news, prices, versions, dates, or \
                      when you are not sure of something. Returns numbered results with title, \
                      link and snippet."
        .to_owned();
    let mut properties = json!({
        "query": {"type": "string", "description": "the search: a few words, in the language that fits best"},
    });
    if offered.images {
        search.push_str(
            " With kind images it finds pictures instead, and shows them to the user as a grid in \
             your reply: use it when the user wants to see something, or you need a picture to use.",
        );
        properties["kind"] = json!({
            "type": "string",
            "enum": ["web", "images"],
            "description": "images: pictures, shown to the user as a grid; web (the default): pages",
        });
        properties["count"] = json!({
            "type": "integer",
            "description": format!(
                "with kind images, how many pictures to find and show, 1 to {most_pictures}: the \
                 number the user asks for (2 for \"two pictures\", 1 for \"a picture\"). Leave it out \
                 when they don't say: {most_pictures} then."
            ),
        });
    }
    if let Some(engine) = engine_property(offered, engines) {
        properties["engine"] = engine;
    }
    properties["page"] = json!({
        "type": "integer",
        "description": format!(
            "which page of the results, 1 (the default) to {MOST_PAGES}: for more of a search you \
             made, the next one, with everything else the same"
        ),
    });
    json!({
        "type": "function",
        "function": {
            "name": SEARCH_TOOL,
            "description": search,
            "parameters": {
                "type": "object",
                "properties": properties,
                "required": ["query"],
            },
        },
    })
}

/// `search`'s `engine`: the engines it may name, those for pictures when it searches for them.
/// None when there are none.
fn engine_property(offered: Offered, engines: &SearchEngines) -> Option<Value> {
    let pictures: &[String] = if offered.images { &engines.images } else { &[] };
    let mut names: Vec<&String> = engines.web.iter().collect();
    names.extend(pictures.iter().filter(|name| !engines.web.contains(name)));
    if names.is_empty() {
        return None;
    }
    let mut description = "search with this engine alone: when the user asks for one, or a search \
                           of them all found nothing useful. Leave it out otherwise: they are all \
                           asked at once."
        .to_owned();
    for (what, listed) in [
        ("pages", &engines.web[..]),
        ("pictures (kind images)", pictures),
    ] {
        if !listed.is_empty() {
            description.push_str(&format!(" For {what}: {}.", listed.join(", ")));
        }
    }
    let only: Vec<&str> = (names.iter())
        .filter(|name| engines.named.contains(name))
        .map(|name| name.as_str())
        .collect();
    if !only.is_empty() {
        description.push_str(&format!(
            " Never asked with the others, so name one when the user asks for it, and only then: {}.",
            only.join(", ")
        ));
    }
    Some(json!({"type": "string", "enum": names, "description": description}))
}

/// The tool that reads a page. It points to download_file for a file it doesn't read, when that's
/// `offered`.
fn open_tool(offered: Offered, limits: WebLimits) -> Value {
    let files = if offered.code {
        format!(
            " Anything else (a PDF, a picture, an archive) it only tells what it is: fetch that \
             for code to read with {DOWNLOAD_TOOL}."
        )
    } else {
        " Anything else (a PDF, a picture, an archive) it only tells what it is.".to_owned()
    };
    let open = format!(
        "Read what is at an address: a web page's text, cut to {} characters, with \
         its links written [words](address) and the files it links to listed after it; or a text \
         file (JSON, CSV, XML, code), cut to {} characters.{files} Use it on a link \
         from the results when the snippet is not enough, or on a link a page gave.",
        limits.page_chars, limits.text_chars
    );
    json!({
        "type": "function",
        "function": {
            "name": OPEN_TOOL,
            "description": open,
            "parameters": {
                "type": "object",
                "properties": {"url": {"type": "string", "description": "the address to read"}},
                "required": ["url"],
            },
        },
    })
}

/// What the model is told of web search, with today's date, as "Thursday, December 10, 2026".
fn web_system(today: &str, images: bool) -> String {
    let pictures = if images {
        "When the user wants to see pictures of something, or you need a picture to use, call \
         search with kind images: the pictures are shown to the user as a grid in your reply, so \
         don't list their addresses. "
    } else {
        ""
    };
    format!(
        "Today is {today}. You have three tools: search (a web search), open (reads a page) and {MAP_TOOL} (shows places on a map in your reply). Your memory is old and can be wrong: for people, projects, companies, products, numbers, dates, news or any fact worth checking, call search before answering, with a query you choose. Do not search for greetings, questions about yourself, calculations, creative writing or general explanations. \
         Cite a source by its number in square brackets, for example [1], only if that number is among the results you received; with no results write no numbers. \
         When the user asks where a place is, or to see places on a map, call {MAP_TOOL}: don't draw a map, or make one with code, to show where something is. \
         {pictures}Always answer in the language of the user's last message, whatever language the search results are in."
    )
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;
    use crate::page_limits::DownloadLimits;
    use crate::turns::steps::{ImageSearchStep, WebStep};
    use crate::turns::tools::download::download_tool;

    #[test]
    fn search_takes_a_kind_only_when_pictures_can_be_searched_for() {
        let offered = |images| Offered {
            web: true,
            code: false,
            images,
        };
        let search = |o| search_tool(o, &SearchEngines::default(), 50)["function"].clone();
        let with = search(offered(true));
        assert_eq!(
            with["parameters"]["properties"]["kind"]["enum"],
            json!(["web", "images"])
        );
        assert_eq!(with["parameters"]["required"], json!(["query"]));
        assert!(
            with["description"]
                .as_str()
                .unwrap()
                .contains("With kind images")
        );
        let without = search(offered(false));
        assert!(without["parameters"]["properties"]["kind"].is_null());
        assert!(without["parameters"]["properties"]["count"].is_null());
        let count = |most| {
            let search = search_tool(offered(true), &SearchEngines::default(), most);
            let count = &search["function"]["parameters"]["properties"]["count"];
            count["description"].as_str().unwrap().to_owned()
        };
        assert!(count(50).contains("1 to 50") && count(50).ends_with("50 then."));
        assert!(count(5).contains("1 to 5:") && count(5).ends_with("5 then."));
        assert!(!without["description"].as_str().unwrap().contains("images"));

        assert!(web_system("today", true).contains("call search with kind images"));
        assert!(!web_system("today", false).contains("kind images"));
    }

    #[test]
    fn search_lists_the_engines_it_may_ask_alone() {
        let engines = SearchEngines {
            web: vec!["bing".into(), "both".into()],
            images: vec!["bing images".into(), "both".into()],
            named: Vec::new(),
        };
        let engine = |images, engines: &SearchEngines| {
            let offered = Offered {
                web: true,
                code: false,
                images,
            };
            search_tool(offered, engines, 50)["function"]["parameters"]["properties"]["engine"]
                .clone()
        };
        let all = engine(true, &engines);
        assert_eq!(all["enum"], json!(["bing", "both", "bing images"]));
        let description = all["description"].as_str().unwrap();
        assert!(
            description
                .ends_with("For pages: bing, both. For pictures (kind images): bing images, both."),
            "{description}"
        );
        let pages = engine(false, &engines);
        assert_eq!(pages["enum"], json!(["bing", "both"]));
        assert!(!pages["description"].as_str().unwrap().contains("pictures"));
        assert!(engine(true, &SearchEngines::default()).is_null());

        // those only a search naming them asks are listed, and said to be
        let engines = SearchEngines {
            named: vec!["bing".into(), "bing images".into()],
            ..engines
        };
        let said = |images| {
            let property = engine(images, &engines);
            assert!(property["enum"].to_string().contains("\"bing\""));
            property["description"].as_str().unwrap().to_owned()
        };
        assert!(said(true).ends_with("and only then: bing, bing images."));
        assert!(said(false).ends_with("and only then: bing."));
    }

    #[test]
    fn a_search_stopped_has_its_step_marked_whatever_it_looks_for() {
        let Stopping::Marked(its) = Searching::stopping(Tool::Search) else {
            panic!("a search is dropped where it is")
        };
        assert!(its(&Step::ImageSearch(ImageSearchStep::default())));
        assert!(its(&Step::Web(WebStep::begun(WebKind::Search))));
        assert!(!its(&Step::Web(WebStep::begun(WebKind::Open))));
    }

    #[test]
    fn open_and_download_file_name_each_other_only_when_both_are_offered() {
        let offered = |web, code| Offered {
            web,
            code,
            images: false,
        };
        let open = |o| {
            open_tool(o, WebLimits::default())["function"]["description"]
                .as_str()
                .unwrap()
                .to_owned()
        };
        assert!(open(offered(true, true)).contains("download_file"));
        assert!(!open(offered(true, false)).contains("download_file"));
        assert!(!open(offered(true, true)).contains("PDF's text"));
        let download = |o| {
            download_tool(DownloadLimits::default(), o)["function"]["description"]
                .as_str()
                .unwrap()
                .to_owned()
        };
        let with_web = download(offered(true, true));
        assert!(with_web.contains("use open for those") && with_web.contains("a search's results"));
        let without = download(offered(false, true));
        assert!(
            !without.contains("open") && !without.contains("search"),
            "{without}"
        );
    }
}
