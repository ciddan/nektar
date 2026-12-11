//! The web tools: a search, and opening a page, with a step in the reply for each and the
//! pages read among its sources.

use std::sync::Arc;

use serde_json::{Value, json};

use super::Call;
use crate::App;
use crate::turns::reply::Reply;
use crate::turns::steps::{State, Step, WebKind, WebStep};
use crate::web::WebError;

/// How many times one answer may search or open pages.
pub(super) const WEB_ROUNDS: usize = 3;

/// Runs a web search or reads a page, with a step in the reply for it, and the results cited by
/// number among the reply's sources; answers what the model is given.
pub(super) async fn web_tool(app: &Arc<App>, call: &Call, reply: &mut Reply) -> String {
    let args: Value = serde_json::from_str(if call.args.is_empty() {
        "{}"
    } else {
        &call.args
    })
    .unwrap_or(Value::Null);
    let opens = call.name == "open";
    let q = args["query"]
        .as_str()
        .or_else(|| args["q"].as_str())
        .unwrap_or("");
    let url = args["url"].as_str().unwrap_or("");
    let mut step = WebStep {
        kind: if opens {
            WebKind::Open
        } else {
            WebKind::Search
        },
        q: q.to_owned(),
        url: url.to_owned(),
        title: None,
        state: State::Run,
        err: None,
        results: Vec::new(),
    };
    let at = reply.add_step(Step::Web(&step));
    let mut sources = reply.field("sources");
    let result = if opens {
        open_page(app, url, &mut step, &mut sources).await
    } else {
        search(app, q, &mut step, &mut sources).await
    };
    let answer = match result {
        Ok(text) => {
            step.state = State::Ok;
            text
        }
        Err(why) => {
            let answer = format!("Error: {why}");
            step.state = State::Err;
            step.err = Some(why);
            answer
        }
    };
    reply.set("sources", json!(sources));
    reply.set_step(at, Step::Web(&step));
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

/// Opens a page: its text for the model, cited as one of the reply's sources.
async fn open_page(
    app: &Arc<App>,
    url: &str,
    step: &mut WebStep,
    sources: &mut Vec<Value>,
) -> Result<String, String> {
    if !url.starts_with("http://") && !url.starts_with("https://") {
        return Err("invalid link".into());
    }
    let page = app.web.page(url, 4000).await.map_err(web_error)?;
    let found = page["url"].as_str().unwrap_or(url);
    let title = page["title"].as_str().unwrap_or("");
    let n = cite(sources, found, title);
    step.results = vec![n];
    step.title = Some(title.to_owned());
    let cut = if page["truncated"] == true {
        "\n[text cut]"
    } else {
        ""
    };
    Ok(format!(
        "[{n}] {title}\n{found}\n\n{}{cut}",
        page["text"].as_str().unwrap_or("")
    ))
}

/// Searches the web: the results for the model, each cited among the reply's sources, after
/// the engine's direct answer when it gave one.
async fn search(
    app: &Arc<App>,
    q: &str,
    step: &mut WebStep,
    sources: &mut Vec<Value>,
) -> Result<String, String> {
    if q.trim().is_empty() {
        return Err("empty search".into());
    }
    let found = app.web.search(q, 6).await.map_err(web_error)?;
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
    let listed = if lines.is_empty() {
        format!("No results for \"{q}\".")
    } else {
        format!("Results for \"{q}\":\n\n{}", lines.join("\n\n"))
    };
    Ok(direct + &listed)
}

fn web_error(error: WebError) -> String {
    match error {
        WebError::BadRequest(why) | WebError::Failed(why) => why,
    }
}
