//! A turn's reply, written: the request made of the shown branch, streamed from the model, with
//! web search and skills between rounds, as the page did it (`generate` in chat.svelte.ts). The
//! reply is saved as it grows, at most once a second and at each round's end, and at its end with
//! its stats; each change is an event for the pages following.

use std::sync::Arc;
use std::time::{Duration, Instant};

use axum::http::StatusCode;
use futures_util::StreamExt;
use serde_json::{Value, json};
use tokio::sync::watch;

use super::request::{
    SKILL_TOOL, UsedSkill, api_messages, sent_from, skill_exchange, skill_text, skill_tool,
    skills_in, skills_system, system_text, today, used_skill, web_system, web_tools,
    with_system_prompt,
};
use super::{Turn, TurnSettings};
use crate::App;
use crate::responses::SseLines;
use crate::store::{Message, Skill};
use crate::web::WebError;

/// How many times one answer may search or open pages.
const WEB_ROUNDS: usize = 3;
/// How many times one answer may call tools at all: the searches, and loading skills.
const MAX_ROUNDS: usize = WEB_ROUNDS + 3;
/// How often a reply being written is saved, at most.
const SAVE_EVERY: Duration = Duration::from_secs(1);
/// The most of a failed answer read for its error.
const MAX_ERROR: usize = 1 << 20;

/// What a turn starts from.
pub struct Setup {
    pub conversation: String,
    /// the shown branch, to the question
    pub branch: Vec<Message>,
    /// the reply, as saved at the start
    pub reply: Message,
    /// the conversation's system prompt
    pub prompt: String,
    /// the skills the model may load
    pub skills: Vec<Skill>,
    /// the skill the user chose for this question
    pub chosen: Option<Skill>,
    pub settings: TurnSettings,
    /// the model reads pictures
    pub pictures: bool,
}

/// The reply as it is written: each change saved in time and sent to the pages following.
struct Reply {
    app: Arc<App>,
    turn: Arc<Turn>,
    conversation: String,
    message: Message,
    saved: Instant,
    /// what the reply is doing, as the pages show it
    phase: &'static str,
}

impl Reply {
    fn phase(&mut self, phase: &'static str) {
        if phase != self.phase {
            self.phase = phase;
            self.turn.emit(json!({"type": "phase", "phase": phase}));
        }
    }

    fn content(&mut self) -> &str {
        &self.message.content
    }

    fn reasoning(&self) -> &str {
        self.message
            .body
            .get("reasoning")
            .and_then(Value::as_str)
            .unwrap_or("")
    }

    fn add_content(&mut self, text: &str) {
        self.message.content.push_str(text);
        self.turn.emit(json!({"type": "content", "text": text}));
    }

    fn add_reasoning(&mut self, text: &str) {
        let reasoning = format!("{}{text}", self.reasoning());
        self.message
            .body
            .insert("reasoning".into(), json!(reasoning));
        self.turn.emit(json!({"type": "reasoning", "text": text}));
    }

    /// Sets one of the reply's other fields: its web steps, sources, skills.
    fn set(&mut self, field: &str, value: Value) {
        self.message.body.insert(field.into(), value.clone());
        self.turn
            .emit(json!({"type": "reply", "fields": {field: value}}));
    }

    fn field(&self, field: &str) -> Vec<Value> {
        self.message
            .body
            .get(field)
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default()
    }

    async fn save(&mut self) {
        self.saved = Instant::now();
        let message = self.message.clone();
        let conversation = self.conversation.clone();
        let saved = self
            .app
            .store
            .run(move |store| store.save_reply(&conversation, &message))
            .await;
        if let Err(error) = saved {
            eprintln!("nektar: saving the reply being written: {error}");
        }
    }

    async fn save_in_time(&mut self) {
        if self.saved.elapsed() >= SAVE_EVERY {
            self.save().await;
        }
    }
}

/// A tool call as the stream gives it, in pieces.
#[derive(Default, Clone)]
struct Call {
    id: String,
    name: String,
    args: String,
}

/// What one round of the reply streamed.
#[derive(Default)]
struct Round {
    calls: Vec<Call>,
    text: String,
    reasoning: String,
    finish: Option<String>,
    usage: Option<Value>,
    timings: Option<Value>,
}

/// How a round ended early.
enum Stopped {
    /// the user stopped it
    ByUser,
    Failed(String),
}

/// What the stats are made of, as the reply is written.
struct Clock {
    /// when the prompt was sent
    start: Instant,
    first: Option<Instant>,
    /// pieces of text, which stand in for tokens when no usage comes
    pieces: u64,
    load_s: Option<f64>,
}

pub async fn run(app: Arc<App>, turn: Arc<Turn>, setup: Setup) {
    let Setup {
        conversation,
        branch,
        reply,
        prompt,
        skills,
        chosen,
        settings,
        pictures,
    } = setup;
    let mut stop = turn.stop.subscribe();
    turn.emit(json!({"type": "start", "reply": reply}));
    let mut reply = Reply {
        app: app.clone(),
        turn: turn.clone(),
        conversation,
        message: reply,
        saved: Instant::now(),
        phase: "",
    };

    // From the latest summary on. A past turn with no answer text (stopped while reasoning) is not
    // sent back: the model never saw a turn that is all reasoning, and answers it by thinking out
    // loud.
    let end = branch.len();
    let from = sent_from(&branch);
    let history: Vec<Message> = branch[from..]
        .iter()
        .filter(|m| !(m.role == "assistant" && m.content.trim().is_empty()))
        .cloned()
        .collect();
    let web_on = settings.web;
    let skills_on = !skills.is_empty();
    let mut messages = api_messages(&history, from, pictures);
    let tool_system: Vec<String> = [
        web_on.then(|| web_system(&today())),
        skills_on.then(|| skills_system(&skills)),
    ]
    .into_iter()
    .flatten()
    .collect();
    if !tool_system.is_empty() {
        messages.insert(
            0,
            json!({"role": "system", "content": tool_system.join("\n\n")}),
        );
    }
    if web_on {
        reply.set("steps", json!([]));
        reply.set("sources", json!([]));
    }
    let mut messages = with_system_prompt(messages, &system_text(&prompt, &branch, from));
    // the skills the conversation has loaded, which needn't load again; and the one the user chose
    let mut loaded = skills_in(&branch);
    if let Some(chosen) = chosen.filter(|s| !s.name.trim().is_empty() && !s.text.trim().is_empty())
    {
        let used = UsedSkill {
            name: chosen.name.trim().to_owned(),
            text: chosen.text,
        };
        reply.set("skills", json!([used_skill(&used, true)]));
        messages.extend(skill_exchange(
            std::slice::from_ref(&used),
            &(end - 1).to_string(),
        ));
        loaded.push(used);
    }

    let mut body = json!({
        "model": settings.model,
        "messages": messages,
        "enable_thinking": settings.reasoning,
        "stream": true,
        "stream_options": {"include_usage": true},
    });
    if let Some(temperature) = settings.temperature {
        body["temperature"] = json!(temperature);
    }
    if let Some(max) = settings.max_tokens.filter(|&max| max > 0) {
        body["max_completion_tokens"] = json!(max);
    }
    let tools_on = web_on || skills_on;
    if tools_on {
        let mut tools: Vec<Value> = Vec::new();
        if web_on {
            tools.extend(web_tools());
        }
        if skills_on {
            tools.push(skill_tool(&skills));
        }
        body["tools"] = json!(tools);
        body["tool_choice"] = json!("auto");
    }

    reply.phase("reading");
    let mut clock = Clock {
        start: Instant::now(),
        first: None,
        pieces: 0,
        load_s: None,
    };
    let mut last = Round::default();
    let mut out_total = 0;
    let mut saw_usage = false;
    let mut searches = 0;
    let outcome: Result<(), Stopped> = async {
        for round in 0.. {
            if round > 0 && !reply.reasoning().is_empty() && !reply.reasoning().ends_with("\n\n") {
                reply.add_reasoning("\n\n");
            }
            last = stream_round(&app, &body, &mut reply, &mut clock, &mut stop).await?;
            if let Some(usage) = &last.usage {
                saw_usage = true;
                out_total += usage["completion_tokens"].as_u64().unwrap_or(0);
            }
            reply.save().await;
            let live: Vec<Call> = last.calls.iter().filter(|c| !c.name.is_empty()).cloned().collect();
            if !(tools_on && !live.is_empty()) || round >= MAX_ROUNDS {
                break;
            }
            // the round as the model wrote it (so the runner's cached prefix still matches), then
            // the results
            let calls: Vec<Value> = live
                .iter()
                .enumerate()
                .map(|(i, c)| {
                    json!({
                        "id": call_id(c, round, i),
                        "type": "function",
                        "function": {"name": c.name, "arguments": if c.args.is_empty() { "{}" } else { &c.args }},
                    })
                })
                .collect();
            let mut said = json!({"role": "assistant", "content": last.text, "tool_calls": calls});
            if !last.reasoning.trim().is_empty() {
                said["reasoning_content"] = json!(last.reasoning);
            }
            push_message(&mut body, said);
            let searching = live.iter().any(|c| c.name != SKILL_TOOL);
            if searching {
                reply.phase("searching");
            }
            for (i, call) in live.iter().enumerate() {
                let result = if call.name == SKILL_TOOL && skills_on {
                    use_skill(call, &mut reply, &mut loaded, &skills)
                } else if !web_on || call.name == SKILL_TOOL {
                    format!("There is no tool named {}.", call.name)
                } else if searches < WEB_ROUNDS {
                    tokio::select! {
                        result = web_tool(&app, call, &mut reply) => result,
                        _ = stopped(&mut stop) => return Err(Stopped::ByUser),
                    }
                } else {
                    "Search limit reached for this answer: answer now with what you found, citing the sources.".to_owned()
                };
                push_message(
                    &mut body,
                    json!({"role": "tool", "tool_call_id": call_id(call, round, i), "name": call.name, "content": result}),
                );
            }
            if searching {
                searches += 1;
            }
            if !reply.content().is_empty() && !reply.content().ends_with('\n') {
                reply.add_content("\n\n");
            }
            reply.phase("reading");
        }
        Ok(())
    }
    .await;

    let finish = match outcome {
        Ok(()) => last.finish.clone().unwrap_or_else(|| "incomplete".into()),
        Err(Stopped::ByUser) => "aborted".into(),
        Err(Stopped::Failed(why)) => {
            reply
                .message
                .body
                .insert("error".into(), json!(format!("Error: {why}")));
            "error".into()
        }
    };
    reply.message.body.insert("finish".into(), json!(finish));
    let stats = stats(&last, &clock, saw_usage.then_some(out_total), from);
    reply.message.body.insert("stats".into(), stats);
    reply.save().await;
    turn.emit(json!({"type": "end", "reply": reply.message}));
    turn.end();
}

fn call_id(call: &Call, round: usize, i: usize) -> String {
    if call.id.is_empty() {
        format!("call_{round}_{i}")
    } else {
        call.id.clone()
    }
}

fn push_message(body: &mut Value, message: Value) {
    if let Some(messages) = body["messages"].as_array_mut() {
        messages.push(message);
    }
}

/// Settles when the user stops the turn.
async fn stopped(stop: &mut watch::Receiver<bool>) {
    if stop.wait_for(|&stopped| stopped).await.is_err() {
        std::future::pending::<()>().await;
    }
}

/// One round: the request sent, and its reply streamed into the turn's.
async fn stream_round(
    app: &Arc<App>,
    body: &Value,
    reply: &mut Reply,
    clock: &mut Clock,
    stop: &mut watch::Receiver<bool>,
) -> Result<Round, Stopped> {
    let answer = tokio::select! {
        answer = crate::chat::ask(app.clone(), body, false) => answer,
        _ = stopped(stop) => return Err(Stopped::ByUser),
    };
    let status = answer.status();
    if status != StatusCode::OK {
        let bytes = axum::body::to_bytes(answer.into_body(), MAX_ERROR)
            .await
            .unwrap_or_default();
        return Err(Stopped::Failed(error_text(&bytes, status)));
    }
    let mut stream = answer.into_body().into_data_stream();
    let mut lines = SseLines::default();
    let mut round = Round::default();
    loop {
        let piece = tokio::select! {
            piece = stream.next() => piece,
            _ = stopped(stop) => return Err(Stopped::ByUser),
        };
        let Some(piece) = piece else { break };
        let piece = piece.map_err(|e| Stopped::Failed(e.to_string()))?;
        for data in lines.feed(&piece) {
            if data == b"[DONE]" {
                return Ok(round);
            }
            let Ok(chunk) = serde_json::from_slice::<Value>(&data) else {
                continue; // a line that is not JSON: skipped
            };
            read_chunk(&chunk, &mut round, reply, clock)?;
        }
        reply.save_in_time().await;
    }
    Ok(round)
}

/// One event of the stream, into the round and the reply.
fn read_chunk(
    chunk: &Value,
    round: &mut Round,
    reply: &mut Reply,
    clock: &mut Clock,
) -> Result<(), Stopped> {
    if let Some(error) = chunk.get("error") {
        let message = error["message"].as_str().unwrap_or("the reply failed");
        return Err(Stopped::Failed(message.to_owned()));
    }
    if chunk["object"] == "nektar.load" {
        match chunk["state"].as_str() {
            Some("loaded") => {
                reply.phase("reading");
                clock.load_s = chunk["load_s"].as_f64();
            }
            Some("waiting") => reply.phase("waiting"),
            _ => reply.phase("loading"),
        }
        return Ok(());
    }
    if let Some(usage) = chunk.get("usage").filter(|u| u.is_object()) {
        round.usage = Some(usage.clone());
    }
    if let Some(timings) = chunk.get("timings").filter(|t| t.is_object()) {
        round.timings = Some(timings.clone());
    }
    let Some(choice) = chunk["choices"].get(0) else {
        return Ok(());
    };
    let delta = &choice["delta"];
    for call in delta["tool_calls"].as_array().into_iter().flatten() {
        let i = call["index"]
            .as_u64()
            .map_or(round.calls.len(), |i| i as usize);
        if round.calls.len() <= i {
            round.calls.resize(i + 1, Call::default());
        }
        let c = &mut round.calls[i];
        if let Some(id) = call["id"].as_str().filter(|id| !id.is_empty()) {
            c.id = id.to_owned();
        }
        if let Some(name) = call["function"]["name"].as_str() {
            c.name.push_str(name);
        }
        if let Some(args) = call["function"]["arguments"].as_str() {
            c.args.push_str(args);
        }
    }
    let reasoning = delta["reasoning_content"]
        .as_str()
        .or_else(|| delta["reasoning"].as_str())
        .filter(|r| !r.is_empty());
    if let Some(reasoning) = reasoning {
        clock.first.get_or_insert_with(Instant::now);
        clock.pieces += 1;
        round.reasoning.push_str(reasoning);
        reply.add_reasoning(reasoning);
        if reply.phase != "writing" {
            reply.phase("thinking");
        }
    }
    if let Some(text) = delta["content"].as_str().filter(|t| !t.is_empty()) {
        clock.first.get_or_insert_with(Instant::now);
        clock.pieces += 1;
        round.text.push_str(text);
        reply.add_content(text);
        reply.phase("writing");
    }
    if let Some(finish) = choice["finish_reason"].as_str() {
        round.finish = Some(finish.to_owned());
    }
    Ok(())
}

/// What a failed answer says went wrong.
fn error_text(bytes: &[u8], status: StatusCode) -> String {
    let answer: Option<Value> = serde_json::from_slice(bytes).ok();
    let message = answer.as_ref().and_then(|a| match &a["error"] {
        Value::String(message) => Some(message.clone()),
        error => error["message"].as_str().map(str::to_owned),
    });
    message.unwrap_or_else(|| status.to_string())
}

/// Loads the skill a call names into the reply; answers what the model is given.
fn use_skill(
    call: &Call,
    reply: &mut Reply,
    loaded: &mut Vec<UsedSkill>,
    skills: &[Skill],
) -> String {
    let args: Value = serde_json::from_str(if call.args.is_empty() {
        "{}"
    } else {
        &call.args
    })
    .unwrap_or(Value::Null);
    let name = args["name"].as_str().unwrap_or("").trim().to_owned();
    let same = |other: &str| other.trim().to_lowercase() == name.to_lowercase();
    if loaded.iter().any(|s| same(&s.name)) {
        return format!("The skill \"{name}\" is already loaded: follow its instructions.");
    }
    let Some(skill) = skills.iter().find(|s| same(&s.name)) else {
        let names: Vec<String> = skills
            .iter()
            .map(|s| format!("\"{}\"", s.name.trim()))
            .collect();
        return format!(
            "There is no skill named \"{name}\". The skills are {}.",
            names.join(", ")
        );
    };
    let used = UsedSkill {
        name: skill.name.trim().to_owned(),
        text: skill.text.clone(),
    };
    let mut all = reply.field("skills");
    all.push(used_skill(&used, false));
    reply.set("skills", json!(all));
    let text = skill_text(&used);
    loaded.push(used);
    text
}

/// Runs a web search or reads a page, with a step in the reply for it, and the results cited by
/// number among the reply's sources; answers what the model is given.
async fn web_tool(app: &Arc<App>, call: &Call, reply: &mut Reply) -> String {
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
    let mut steps = reply.field("steps");
    steps.push(json!({
        "kind": if opens { "open" } else { "search" },
        "q": q, "url": url, "state": "run", "results": [],
    }));
    let at = steps.len() - 1;
    reply.set("steps", json!(steps));
    let mut sources = reply.field("sources");
    let mut cite = |url: &str, title: &str| match sources.iter().position(|s| s["url"] == url) {
        Some(k) => k + 1,
        None => {
            let title = if title.is_empty() { url } else { title };
            sources.push(json!({"url": url, "title": title}));
            sources.len()
        }
    };
    let mut step = steps[at].clone();
    let result: Result<String, String> = if opens {
        if !url.starts_with("http://") && !url.starts_with("https://") {
            Err("invalid link".into())
        } else {
            match app.web.page(url, 4000).await {
                Ok(page) => {
                    let found = page["url"].as_str().unwrap_or(url);
                    let title = page["title"].as_str().unwrap_or("");
                    let n = cite(found, title);
                    step["results"] = json!([n]);
                    step["title"] = json!(title);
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
                Err(error) => Err(web_error(error)),
            }
        }
    } else if q.trim().is_empty() {
        Err("empty search".into())
    } else {
        match app.web.search(q, 6).await {
            Ok(found) => {
                let mut numbers = Vec::new();
                let lines: Vec<String> = found["results"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .map(|r| {
                        let url = r["url"].as_str().unwrap_or("");
                        let title = r["title"].as_str().unwrap_or("");
                        let n = cite(url, title);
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
                step["results"] = json!(numbers);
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
            Err(error) => Err(web_error(error)),
        }
    };
    let answer = match result {
        Ok(text) => {
            step["state"] = json!("ok");
            text
        }
        Err(why) => {
            step["state"] = json!("err");
            step["err"] = json!(why);
            format!("Error: {why}")
        }
    };
    steps[at] = step;
    reply.set("sources", json!(sources));
    reply.set("steps", json!(steps));
    answer
}

fn web_error(error: WebError) -> String {
    match error {
        WebError::BadRequest(why) | WebError::Failed(why) => why,
    }
}

/// The reply's stats, as the page made them: tokens, speeds, the time to the first token and
/// the load, and where the request began (`from`).
fn stats(last: &Round, clock: &Clock, out_total: Option<u64>, from: usize) -> Value {
    let done = Instant::now();
    let usage = last.usage.as_ref();
    let timings = last.timings.as_ref();
    // No usage (stopped, failed): the count of streamed pieces stands in, marked as an estimate.
    let out = out_total.or((clock.pieces > 0).then_some(clock.pieces));
    let prompt = usage.and_then(|u| u["prompt_tokens"].as_u64());
    let cached = usage
        .and_then(|u| u["prompt_tokens_details"]["cached_tokens"].as_u64())
        .unwrap_or(0);
    let ttft = clock.first.map(|first| (first - clock.start).as_secs_f64());
    let read = prompt.map_or(0, |p| p.saturating_sub(cached));
    let pps = usage
        .and_then(|u| u["prefill_speed_tps"].as_f64())
        .or_else(|| timings.and_then(|t| t["prompt_per_second"].as_f64()))
        .or_else(|| match ttft {
            Some(ttft) if read > 0 && ttft > 0.0 => Some(read as f64 / ttft),
            _ => None,
        });
    let writing = clock.first.map(|first| (done - first).as_secs_f64());
    let tps = usage
        .and_then(|u| u["decoding_speed_tps"].as_f64())
        .or_else(|| timings.and_then(|t| t["predicted_per_second"].as_f64()))
        .or_else(|| match (out, writing) {
            (Some(out), Some(writing)) if out > 0 && writing > 2.0 => {
                Some(out.saturating_sub(1).max(1) as f64 / writing)
            }
            _ => None,
        });
    json!({
        "prompt": prompt,
        "cached": cached,
        "out": out,
        "approx": out_total.is_none() && clock.pieces > 0,
        "ttft": ttft,
        "load": clock.load_s,
        "pps": pps,
        "tps": tps,
        "from": from,
    })
}
