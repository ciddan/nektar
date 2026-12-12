//! A turn's work. A reply, written: the older messages summarized first when the context is too
//! full, then the request made of the shown branch, streamed from the model, with web search and
//! skills between rounds, as the page did it (`generate` in chat.svelte.ts). The reply is saved as
//! it grows, at most once a second and at each round's end, and at its end with its stats; each
//! change is an event for the pages following. A conversation's first reply then has the model
//! name it. Or a summary alone: "Summarize now", or one for a fork.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

use axum::http::StatusCode;
use futures_util::StreamExt;
use serde_json::{Value, json};
use tokio::sync::watch;

use super::context::{COMPACT_AT, cut_for, guess_messages, guess_tokens, tokens_used};
use super::jobs::{IN_FLIGHT, Job, Landed};
use super::request::{
    IMAGE_TOOL, InPaths, LABEL_LENGTH, Picture, QUEUED, RUN_TOOL, SKILL_FILE_TOOL, SKILL_TOOL,
    UsedFile, UsedSkill, WORKFLOW_FOR_IMAGES, api_message, api_messages, branch_pictures,
    changed_skill_exchange, changed_skill_text, count_pictures, cut, field_text, image_tool,
    load_skill, picture_label, run_system, run_tool, sent_from, size_text, skill_exchange,
    skill_file_tool, skill_text, skill_tool, skills_in, skills_system, system_split, system_text,
    today, used_skill, web_system, web_tools, with_system_prompt,
};
use super::{Kind, Turn, TurnSettings};
use crate::comfy::{self, JobState, Workflow};
use crate::responses::SseLines;
use crate::sandbox::{self, Language, TurnFolder};
use crate::store::{Message, Skill, SkillFile};
use crate::web::WebError;
use crate::{App, prompt_parts};

/// How many times one answer may search or open pages.
const WEB_ROUNDS: usize = 3;
/// How many times one answer may call tools at all: the searches, and loading skills.
const MAX_ROUNDS: usize = WEB_ROUNDS + 3;
/// How many times one answer may run code, and the rounds it adds when it may.
const RUN_ROUNDS: usize = 6;
/// The most of a run's output, and of its errors, the model is given, in characters.
const MODEL_OUTPUT: usize = 8000;
/// The most of them kept on the reply's step, in characters.
const STEP_OUTPUT: usize = 16_000;
/// How often a reply being written is saved, at most.
const SAVE_EVERY: Duration = Duration::from_secs(1);
/// The most of a failed answer read for its error.
const MAX_ERROR: usize = 1 << 20;
/// A context size to plan a summary with, when the model's isn't known.
const SOME_CONTEXT: u64 = 8192;

const SUMMARIZE: &str = "Summarize the conversation so far, so that it can go on without it. \
    Keep what matters for going on: what the user wants and asked for, what was decided, and the \
    facts, names, numbers, code, commands and file names involved, and what is still open. Write \
    it as short notes in the conversation's language, with no introduction or comment.";
/// Added when the conversation was summarized before.
const SUMMARIZE_AGAIN: &str = " Include what the earlier summary says that still matters.";
/// Sent after a reply that was cut off, to have it go on.
const CONTINUE: &str = "Your last reply was cut off. Continue it from exactly where it stopped, \
    without repeating anything.";
/// Asks for a conversation's title, after its first reply.
const TITLE: &str = "Write a title for this conversation: two to six words, in its language. \
    Reply with the title alone, without quotes or a full stop.";

/// What a summary is written with.
pub struct Summarize {
    /// the conversation's system prompt
    pub prompt: String,
    pub model: String,
    /// the model's context, in tokens, where known
    pub size: Option<u64>,
    /// the model reads pictures
    pub pictures: bool,
    /// Settings' Auto-compaction is on
    pub auto: bool,
}

/// The original of a file attached in the conversation.
pub struct Attached {
    /// its name as attached
    pub name: String,
    pub hash: String,
    /// where the store keeps it
    pub path: PathBuf,
    /// written by code in an earlier answer, not attached
    pub written: bool,
}

/// The sandbox, ready for a turn: what it has, and the files it is given.
pub struct Sandboxed {
    pub inventory: String,
    pub originals: Vec<Attached>,
}

/// The sandbox in a turn: its folder, made at the first run and removed with the turn.
struct Coding {
    sandboxed: Sandboxed,
    folder: Option<TurnFolder>,
    runs: usize,
}

/// What a reply starts from.
pub struct Setup {
    /// "send", "again" or "continue"
    pub kind: Kind,
    pub conversation: String,
    /// the conversation's title when the question was sent: one the model gives it replaces it
    pub given: String,
    /// the shown branch, to the question; to the reply, when it goes on
    pub branch: Vec<Message>,
    /// the reply, as saved at the start
    pub reply: Message,
    /// the skills the model may load
    pub skills: Vec<Skill>,
    /// the skill the user chose for this question
    pub chosen: Option<Skill>,
    pub settings: TurnSettings,
    pub summarize: Summarize,
    /// the sandbox the model may run code in
    pub sandboxed: Option<Sandboxed>,
}

/// The reply as it is written: each change saved in time and sent to the pages following.
struct Reply {
    app: Arc<App>,
    turn: Arc<Turn>,
    conversation: String,
    message: Message,
    saved: Instant,
}

impl Reply {
    fn phase(&self, phase: &'static str) {
        self.turn.phase(phase);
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

    /// Sets one of the reply's other fields: its web steps, sources, skills. The steps and files
    /// of pictures being made in the background are as their jobs have them, which are newer.
    fn set(&mut self, field: &str, mut value: Value) {
        self.message.body.insert(field.into(), value.clone());
        if field == "steps" || field == "files" {
            self.app.jobs.merge_into(&mut self.message);
            value = self.message.body[field].clone();
        }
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
        self.app.jobs.merge_into(&mut self.message);
        let message = self.message.clone();
        let conversation = self.conversation.clone();
        let app = self.app.clone();
        // what pictures being made in the background have of it, as the save begins: a job may
        // have saved a newer step since
        let saved = self
            .app
            .store
            .run(move |store| {
                store.save_reply_merged(&conversation, &message, |reply| {
                    app.jobs.merge_into(reply);
                })
            })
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
pub(super) enum Stopped {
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
        kind,
        conversation,
        given,
        mut branch,
        reply,
        skills,
        chosen,
        settings,
        summarize,
        sandboxed,
    } = setup;
    let pictures = summarize.pictures;
    // a reply going on: as it was, without tools
    let cont = kind == Kind::Continue;
    let (skills, chosen) = if cont {
        (Vec::new(), None)
    } else {
        (skills, chosen)
    };
    let prompt = summarize.prompt.clone();
    let mut stop = turn.stop.subscribe();
    turn.emit(json!({"type": "start", "reply": reply}));
    let mut reply = Reply {
        app: app.clone(),
        turn: turn.clone(),
        conversation,
        message: reply,
        saved: Instant::now(),
    };

    // Too full a context leaves the reply no room: the older messages are summarized first,
    // unless Settings turned that off.
    if let Some(size) = summarize.size.filter(|_| summarize.auto) {
        let end = branch.len();
        let used = tokens_used(&branch, end, &prompt, pictures) as f64;
        let cut = (used > COMPACT_AT * size as f64)
            .then(|| cut_for(&branch, end, size, false, pictures))
            .flatten();
        if let Some(cut) = cut {
            match write_summary(&app, &turn, &mut stop, &branch, cut, &summarize, size).await {
                Ok(summary) => {
                    keep_summary(&app, &turn, &reply.conversation, &mut branch[cut], &summary)
                        .await;
                }
                Err(Stopped::ByUser) => {}
                Err(Stopped::Failed(why)) => reply.set(
                    "error",
                    json!(format!("Couldn't summarize the earlier messages: {why}")),
                ),
            }
        }
    }

    // From the latest summary on. A past turn with no answer text (stopped while reasoning) is not
    // sent back: the model never saw a turn that is all reasoning, and answers it by thinking out
    // loud.
    let end = branch.len();
    let from = sent_from(&branch);
    // (the reply going on is sent as it is)
    let going_on = |k: usize| cont && from + k == end - 1;
    let history: Vec<Message> = branch[from..]
        .iter()
        .enumerate()
        .filter(|(k, m)| going_on(*k) || !(m.role == "assistant" && m.content.trim().is_empty()))
        .map(|(_, m)| m.clone())
        .collect();
    let web_on = settings.web && !cont;
    let skills_on = !skills.is_empty();
    let mut coding = sandboxed.filter(|_| !cont).map(|sandboxed| Coding {
        sandboxed,
        folder: None,
        runs: 0,
    });
    let run_on = coding.is_some();
    // ComfyUI, where skills' workflows make pictures (not when a reply goes on), and what the
    // skills' files are to it
    let comfy = app.comfy_address().filter(|_| !cont);
    let what = match &comfy {
        Some(base) => {
            let files = skills.iter().chain(&chosen).flat_map(|s| &s.files);
            what_files_are(&app, base, files).await
        }
        None => HashMap::new(),
    };
    // where the code finds each of the conversation's files, named with the message it came with
    let in_paths: InPaths = match &coding {
        Some(coding) => {
            let originals = &coding.sandboxed.originals;
            let names = sandbox::in_names(originals.iter().map(|o| o.name.as_str()));
            originals
                .iter()
                .map(|o| o.hash.clone())
                .zip(names)
                .collect()
        }
        None => InPaths::new(),
    };
    let mut messages = api_messages(&history, from, pictures, &in_paths);
    let tool_system: Vec<String> = [
        web_on.then(|| web_system(&today())),
        skills_on.then(|| skills_system(&skills)),
        run_on.then(run_system),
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
    if web_on || run_on {
        reply.set("steps", json!([]));
    }
    if web_on {
        reply.set("sources", json!([]));
    }
    let mut messages = with_system_prompt(messages, &system_text(&prompt, &branch, from));
    if cont {
        messages.push(json!({"role": "user", "content": CONTINUE}));
    }
    // the skills the conversation has loaded, which needn't load again; and the one the user chose
    let mut loaded = skills_in(&branch);
    if let Some(chosen) = chosen.filter(|s| !s.name.trim().is_empty() && !s.text.trim().is_empty())
    {
        let used = UsedSkill::of(&chosen, &what);
        reply.set("skills", json!([used_skill(&used, true)]));
        messages.extend(skill_exchange(
            std::slice::from_ref(&used),
            &(end - 1).to_string(),
        ));
        // in place of the version an earlier answer loaded, whose files may have changed
        load_skill(&mut loaded, used);
    }
    // a skill loaded earlier that has changed since: the model is given it again, as the
    // model's own use_skill would, rather than go on by the instructions and files it had
    if !cont {
        let changed: Vec<UsedSkill> = loaded
            .iter()
            .filter_map(|old| {
                let key = |name: &str| name.trim().to_lowercase();
                let now = skills.iter().find(|s| key(&s.name) == key(&old.name))?;
                let now = UsedSkill::of(now, &what);
                (!old.same_as(&now)).then_some(now)
            })
            .collect();
        if !changed.is_empty() {
            let mut all = reply.field("skills");
            all.extend(changed.iter().map(|used| used_skill(used, false)));
            reply.set("skills", json!(all));
            messages.extend(changed_skill_exchange(
                &changed,
                &format!("{}_changed", end - 1),
            ));
            for used in changed {
                load_skill(&mut loaded, used);
            }
        }
    }

    let mut body = json!({
        "model": settings.model,
        "messages": messages,
        "enable_thinking": settings.reasoning,
        "stream": true,
        "stream_options": {"include_usage": true},
    });
    // for the Monitor: what the system message holds besides the conversation's prompt
    body[prompt_parts::SYSTEM_SPLIT] = system_split(&branch, from, &tool_system.join("\n\n"));
    // the model's own temperature comes in place of the page's (see crate::sampling)
    let own = app.sampling.of(&settings.model).temperature;
    if let Some(temperature) = own.or(settings.temperature) {
        body["temperature"] = json!(temperature);
    }
    if let Some(max) = settings.max_tokens.filter(|&max| max > 0) {
        body["max_completion_tokens"] = json!(max);
    }
    // a skill that carries files: one to load, or one loaded
    let files_on =
        skills.iter().any(|s| !s.files.is_empty()) || loaded.iter().any(|s| !s.files.is_empty());
    // a workflow that runs: in a skill to load, or one loaded
    let images_on = comfy.is_some()
        && (what.values().any(|w| w.starts_with(WORKFLOW_FOR_IMAGES))
            || loaded
                .iter()
                .flat_map(|s| &s.files)
                .any(|f| f.what.starts_with(WORKFLOW_FOR_IMAGES)));
    let tools_on = web_on || skills_on || run_on || files_on || images_on;
    let max_rounds =
        MAX_ROUNDS + if run_on { RUN_ROUNDS } else { 0 } + if images_on { IMAGE_CALLS } else { 0 };
    if tools_on {
        let mut tools: Vec<Value> = Vec::new();
        if web_on {
            tools.extend(web_tools());
        }
        if skills_on {
            tools.push(skill_tool(&skills));
        }
        if files_on {
            tools.push(skill_file_tool());
        }
        if images_on {
            tools.push(image_tool(app.comfy_side_by_side()));
        }
        if let Some(coding) = &coding {
            tools.push(run_tool(&coding.sandboxed.inventory));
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
    let mut images = ImageRuns {
        runs: 0,
        in_chat: branch_pictures(&branch),
        background: app.comfy_side_by_side(),
        settings: settings.clone(),
        looking: kind == Kind::Event,
    };
    let outcome: Result<(), Stopped> = async {
        if *stop.borrow() {
            return Err(Stopped::ByUser);
        }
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
            if !(tools_on && !live.is_empty()) || round >= max_rounds {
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
            let searching = live.iter().any(|c| searching_tool(&c.name));
            // the pictures made this round, for a model that reads them
            let mut made: Vec<String> = Vec::new();
            for (i, call) in live.iter().enumerate() {
                let result = if call.name == SKILL_TOOL && skills_on {
                    use_skill(call, &mut reply, &mut loaded, &skills, &what)
                } else if let (IMAGE_TOOL, Some(base)) = (call.name.as_str(), comfy.as_deref()) {
                    let (answer, new) =
                        generate_image(&app, call, &mut reply, &loaded, base, &mut stop, &mut images)
                            .await?;
                    made.extend(new);
                    answer
                } else if call.name == SKILL_FILE_TOOL && files_on {
                    read_skill_file(&app, call, &mut reply, &loaded).await
                } else if let (RUN_TOOL, Some(coding)) = (call.name.as_str(), coding.as_mut()) {
                    reply.phase("running");
                    tokio::select! {
                        result = run_code(&app, call, &mut reply, coding, &loaded) => result,
                        _ = stopped(&mut stop) => return Err(Stopped::ByUser),
                    }
                } else if !web_on || !searching_tool(&call.name) {
                    format!("There is no tool named {}.", call.name)
                } else if searches < WEB_ROUNDS {
                    reply.phase("searching");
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
            if pictures && !made.is_empty() {
                push_message(&mut body, pictures_message(&made));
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
    turn.finish(json!({"type": "end", "reply": reply.message}));

    // a first reply names the conversation, unless the user already has
    let first = kind == Kind::Send && branch.len() == 1 && branch[0].parent.is_none();
    if first && reply.message.body.get("finish") == Some(&json!("stop")) {
        let (conversation, question) = (&reply.conversation, &branch[0]);
        let named = Naming {
            conversation,
            given: &given,
            model: &summarize.model,
            question,
            reply: &reply.message,
        };
        if let Some(title) = name_conversation(&app, &mut stop, named).await.as_deref() {
            turn.emit(json!({"type": "title", "title": title}));
        }
    }
    turn.end();
}

/// "Summarize now", or a summary for a fork: the messages of `branch` before `cut` summarized,
/// and with `keep` the summary kept on the message at `cut`.
pub async fn summary_turn(
    app: Arc<App>,
    turn: Arc<Turn>,
    conversation: String,
    mut branch: Vec<Message>,
    cut: usize,
    keep: bool,
    summarize: Summarize,
) {
    let mut stop = turn.stop.subscribe();
    let size = summarize.size.unwrap_or(SOME_CONTEXT);
    let end = match write_summary(&app, &turn, &mut stop, &branch, cut, &summarize, size).await {
        Ok(summary) => {
            if keep {
                keep_summary(&app, &turn, &conversation, &mut branch[cut], &summary).await;
            }
            json!({"type": "end", "summary": summary})
        }
        Err(Stopped::ByUser) => json!({"type": "end", "stopped": true}),
        Err(Stopped::Failed(why)) => json!({"type": "end", "error": why}),
    };
    turn.finish(end);
    turn.end();
}

/// Has the model summarize the messages of `branch` before `cut`, with the summary already made
/// of those before them. The request begins as the conversation's last one did, so the runner's
/// cache of that prompt spares reading it again.
async fn write_summary(
    app: &Arc<App>,
    turn: &Turn,
    stop: &mut watch::Receiver<bool>,
    branch: &[Message],
    cut: usize,
    summarize: &Summarize,
    size: u64,
) -> Result<String, Stopped> {
    turn.phase("summarizing");
    let from = sent_from(&branch[..cut]);
    let system = system_text(&summarize.prompt, branch, from);
    let longest = (size as f64 / 10.0).round().min(2000.0);
    // what doesn't fit in the context is left out, oldest first, so the rest can still be read
    let room = size as f64 * 0.9 - longest - guess_tokens(&format!("{system}{SUMMARIZE}")) as f64;
    let older: Vec<Message> = branch[from..cut]
        .iter()
        .filter(|m| m.role == "user" || !m.content.trim().is_empty())
        .cloned()
        .collect();
    let mut start = 0;
    while older.len() - start > 1
        && guess_messages(&older[start..], summarize.pictures) as f64 > room
    {
        start += 1;
        while older.get(start).is_some_and(|m| m.role == "assistant") {
            start += 1;
        }
    }
    let again = if field_text(&branch[from], "summary").is_empty() {
        ""
    } else {
        SUMMARIZE_AGAIN
    };
    let mut messages = api_messages(&older[start..], 0, summarize.pictures, &InPaths::new());
    messages.push(json!({"role": "user", "content": format!("{SUMMARIZE}{again}")}));
    let body = json!({
        "model": summarize.model,
        "messages": with_system_prompt(messages, &system),
        "temperature": 0.2,
        "enable_thinking": false,
        "stream": true,
        "max_completion_tokens": longest as u64,
    });
    let summary = answer_text(app, &body, false, Some((turn, "summarizing")), stop).await?;
    let summary = summary.trim();
    if summary.is_empty() {
        return Err(Stopped::Failed("the model wrote nothing".into()));
    }
    Ok(summary.to_owned())
}

/// Keeps a summary on its message, saved, and tells the pages following.
async fn keep_summary(
    app: &Arc<App>,
    turn: &Turn,
    conversation: &str,
    message: &mut Message,
    summary: &str,
) {
    message.body.insert("summary".into(), json!(summary));
    let (conversation, id, text) = (
        conversation.to_owned(),
        message.id.clone(),
        summary.to_owned(),
    );
    let saved = app
        .store
        .run(move |store| store.save_summary(&conversation, &id, &text))
        .await;
    if let Err(error) = saved {
        eprintln!("nektar: saving a summary: {error}");
    }
    turn.emit(json!({"type": "summary", "message": message.id, "summary": summary}));
}

/// A conversation to name, and what it is named from.
struct Naming<'a> {
    conversation: &'a str,
    /// its title when the question was sent: a name the user gives meanwhile stays
    given: &'a str,
    model: &'a str,
    question: &'a Message,
    reply: &'a Message,
}

/// Has the model name a conversation from its first exchange, unless it has been renamed or has
/// more than that exchange. The request begins as the turn's did, so the runner's cache of that
/// prompt spares reading it again. Pictures stay out. Answers the title given.
async fn name_conversation(
    app: &Arc<App>,
    stop: &mut watch::Receiver<bool>,
    naming: Naming<'_>,
) -> Option<String> {
    let Naming {
        conversation,
        given,
        model,
        question,
        reply,
    } = naming;
    let id = conversation.to_owned();
    let (count, prompt, named) = app
        .store
        .run(move |store| {
            let (entry, _) = store.conversation(&id)?;
            let prompt = match entry.prompt_id {
                Some(prompt) => store.prompts()?.into_iter().find(|p| p.id == prompt),
                None => None,
            };
            let named = entry.title;
            Ok::<_, crate::store::Error>((store.message_count(&id)?, prompt.map(|p| p.text), named))
        })
        .await
        .ok()?;
    if count != 2 || named != given {
        return None;
    }
    let messages = vec![
        api_message(question, false, &InPaths::new()),
        api_message(reply, false, &InPaths::new()),
        json!({"role": "user", "content": TITLE}),
    ];
    let system = system_text(
        &prompt.unwrap_or_default(),
        std::slice::from_ref(question),
        0,
    );
    let body = json!({
        "model": model,
        "messages": with_system_prompt(messages, &system),
        "temperature": 0.3,
        "enable_thinking": false,
        "stream": true,
        "max_completion_tokens": 24,
    });
    let text = answer_text(app, &body, true, None, stop).await.ok()?;
    let title = clean_title(&text);
    if title.is_empty() {
        return None;
    }
    let (id, given, named) = (conversation.to_owned(), given.to_owned(), title.clone());
    let renamed = app
        .store
        .run(move |store| store.rename_unless_renamed(&id, &given, &named))
        .await;
    renamed.ok().filter(|&renamed| renamed).map(|_| title)
}

/// A title as a model may write it, made plain: its first line, without a "Title:" label,
/// Markdown, quotes or a full stop, and not too long.
pub fn clean_title(text: &str) -> String {
    let mut line = text.trim().split('\n').next().unwrap_or("");
    if line
        .get(..5)
        .is_some_and(|head| head.eq_ignore_ascii_case("title"))
    {
        let rest = line[5..].trim_start();
        if let Some(rest) = rest.strip_prefix(':') {
            line = rest.trim_start();
        }
    }
    let plain: String = line.chars().filter(|c| !"*_#`".contains(*c)).collect();
    let quotes = |c: char| "\"'“”‘’«»".contains(c);
    let title = plain
        .trim()
        .trim_matches(quotes)
        .trim_end_matches(['.', '。'])
        .trim();
    let units: Vec<u16> = title.encode_utf16().collect();
    if units.len() > 60 {
        String::from_utf16_lossy(&units[..57]).trim_end().to_owned() + "…"
    } else {
        title.to_owned()
    }
}

/// The text a request is answered with, read whole. With `phases`, a model loading meanwhile is
/// told to the pages, and the phase given after it.
async fn answer_text(
    app: &Arc<App>,
    body: &Value,
    aside: bool,
    phases: Option<(&Turn, &'static str)>,
    stop: &mut watch::Receiver<bool>,
) -> Result<String, Stopped> {
    let answer = tokio::select! {
        answer = crate::chat::ask(app.clone(), body, aside) => answer,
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
    let mut text = String::new();
    loop {
        let piece = tokio::select! {
            piece = stream.next() => piece,
            _ = stopped(stop) => return Err(Stopped::ByUser),
        };
        let Some(piece) = piece else { break };
        let piece = piece.map_err(|e| Stopped::Failed(e.to_string()))?;
        for data in lines.feed(&piece) {
            if data == b"[DONE]" {
                return Ok(text);
            }
            let Ok(chunk) = serde_json::from_slice::<Value>(&data) else {
                continue;
            };
            if let Some(error) = chunk.get("error") {
                let message = error["message"].as_str().unwrap_or("the reply failed");
                return Err(Stopped::Failed(message.to_owned()));
            }
            if chunk["object"] == "nektar.load" {
                if let Some((turn, after)) = phases {
                    turn.phase(match chunk["state"].as_str() {
                        Some("loaded") => after,
                        Some("waiting") => "waiting",
                        _ => "loading",
                    });
                }
                continue;
            }
            if let Some(piece) = chunk["choices"][0]["delta"]["content"].as_str() {
                text.push_str(piece);
            }
        }
    }
    Ok(text)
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
    let calls = delta["tool_calls"]
        .as_array()
        .filter(|calls| !calls.is_empty());
    if calls.is_some() {
        // its calls' arguments: a picture's prompt may take the model a while to write
        reply.phase("calling");
    }
    for call in calls.into_iter().flatten() {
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
        if reasoning.contains('\n') {
            stop_a_loop(&round.reasoning)?;
        }
        reply.add_reasoning(reasoning);
        if reply.turn.phase_now() != "writing" {
            reply.phase("thinking");
        }
    }
    if let Some(text) = delta["content"].as_str().filter(|t| !t.is_empty()) {
        clock.first.get_or_insert_with(Instant::now);
        clock.pieces += 1;
        round.text.push_str(text);
        if text.contains('\n') {
            stop_a_loop(&round.text)?;
        }
        reply.add_content(text);
        reply.phase("writing");
    }
    if let Some(finish) = choice["finish_reason"].as_str() {
        round.finish = Some(finish.to_owned());
    }
    Ok(())
}

/// How many times in a row the same lines come before Nektar stops a reply as a loop.
const LOOP_REPEATS: usize = 6;
/// The fewest characters lines must have to count as a loop: short ones, as a table's rule or a
/// list's dash, may well repeat.
const LOOP_CHARS: usize = 24;
/// The most lines that repeat together as one loop.
const LOOP_LINES: usize = 4;

/// Stops the round when the model is going round in circles, writing the same lines over and over
/// at the end of `text`, which it would do until its tokens run out.
fn stop_a_loop(text: &str) -> Result<(), Stopped> {
    let Some(repeated) = looping(text) else {
        return Ok(());
    };
    let mut quoted: String = repeated.chars().take(120).collect();
    if quoted.len() < repeated.len() {
        quoted.push('…');
    }
    Err(Stopped::Failed(format!(
        "the model went round in circles, writing \"{quoted}\" {LOOP_REPEATS} times in a row, \
         so Nektar stopped it"
    )))
}

/// The lines the end of `text` repeats: a block of one to [`LOOP_LINES`] lines, the same
/// [`LOOP_REPEATS`] times or more in a row. Blank lines don't count; the last line counts once
/// it ends.
fn looping(text: &str) -> Option<String> {
    let ended = text.ends_with('\n');
    let mut lines: Vec<&str> = text
        .rsplit('\n')
        .skip(usize::from(!ended))
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .take(LOOP_LINES * LOOP_REPEATS)
        .collect();
    lines.reverse();
    (1..=LOOP_LINES).find_map(|size| {
        let block = lines.get(lines.len().checked_sub(size)?..)?;
        let chars: usize = block.iter().map(|line| line.chars().count()).sum();
        let repeats = lines
            .rchunks_exact(size)
            .take_while(|chunk| chunk == &block)
            .count();
        (chars >= LOOP_CHARS && repeats >= LOOP_REPEATS).then(|| block.join(" "))
    })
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

/// Whether a tool is one of web search's: any but the skills' and the sandbox's.
fn searching_tool(name: &str) -> bool {
    ![SKILL_TOOL, SKILL_FILE_TOOL, RUN_TOOL, IMAGE_TOOL].contains(&name)
}

/// Most of a skill's text file the model is given, in characters.
const SKILL_FILE_TEXT: usize = 12_000;

/// Reads a text file of a loaded skill, as the skill carried it when it was loaded, with a step
/// in the reply for it. Answers what the model is given.
async fn read_skill_file(
    app: &Arc<App>,
    call: &Call,
    reply: &mut Reply,
    loaded: &[UsedSkill],
) -> String {
    let args: Value = serde_json::from_str(if call.args.is_empty() {
        "{}"
    } else {
        &call.args
    })
    .unwrap_or(Value::Null);
    let skill_name = args["skill"].as_str().unwrap_or("").trim().to_owned();
    let file_name = args["file"].as_str().unwrap_or("").trim().to_owned();
    let read = read_skill_text(app, &skill_name, &file_name, loaded).await;
    let mut step = json!({"kind": "read", "skill": skill_name, "file": file_name});
    let answer = match read {
        Ok((skill, file, text)) => {
            step["skill"] = json!(skill);
            step["file"] = json!(file);
            step["state"] = json!("ok");
            step["chars"] = json!(text.chars().count());
            format!(
                "The file \"{file}\" of the skill \"{skill}\":\n\n{}",
                cut(&text, SKILL_FILE_TEXT)
            )
        }
        Err(why) => {
            step["state"] = json!("err");
            step["err"] = json!(why);
            format!("Error: {why}")
        }
    };
    let mut steps = reply.field("steps");
    steps.push(step);
    reply.set("steps", json!(steps));
    reply.save().await;
    answer
}

/// The text of a loaded skill's file: the skill's and the file's names as the skill has them,
/// and the text; or why it can't be read.
async fn read_skill_text(
    app: &Arc<App>,
    skill: &str,
    file: &str,
    loaded: &[UsedSkill],
) -> Result<(String, String, String), String> {
    let (used, carried) = loaded_file(loaded, skill, file)?;
    let bytes = file_bytes(app, carried).await?;
    let text = String::from_utf8(bytes)
        .ok()
        .filter(|text| !text.contains('\0'))
        .ok_or_else(|| {
            format!(
                "\"{}\" isn't a text file ({}): it can't be read as text.",
                carried.name, carried.mime
            )
        })?;
    Ok((used.name.clone(), carried.name.clone(), text))
}

/// A loaded skill and a file it carried then, by their names; or why there is none.
fn loaded_file<'a>(
    loaded: &'a [UsedSkill],
    skill: &str,
    file: &str,
) -> Result<(&'a UsedSkill, &'a UsedFile), String> {
    let same = |other: &str| other.trim().to_lowercase() == skill.to_lowercase();
    let Some(used) = loaded.iter().find(|s| same(&s.name)) else {
        return Err(format!(
            "The skill \"{skill}\" isn't loaded: load it with {SKILL_TOOL} first."
        ));
    };
    let Some(carried) = used.file(file) else {
        let names: Vec<String> = used
            .files
            .iter()
            .map(|f| format!("\"{}\"", f.name))
            .collect();
        return Err(if names.is_empty() {
            format!("The skill \"{}\" carries no files.", used.name)
        } else {
            format!(
                "The skill \"{}\" carries no file named \"{file}\". Its files are {}.",
                used.name,
                names.join(", ")
            )
        });
    };
    Ok((used, carried))
}

/// A skill's file, as the store keeps it.
async fn file_bytes(app: &Arc<App>, file: &UsedFile) -> Result<Vec<u8>, String> {
    let gone = || format!("The file \"{}\" is no longer kept.", file.name);
    let path = app.store.attachment_path(&file.hash).ok_or_else(gone)?;
    tokio::fs::read(&path).await.map_err(|_| gone())
}

/// What the skills' files are to the model, by hash, for those Nektar recognizes: a ComfyUI
/// workflow that runs, with its slots, or one that can't, and why.
async fn what_files_are<'a>(
    app: &Arc<App>,
    base: &str,
    files: impl Iterator<Item = &'a SkillFile>,
) -> HashMap<String, String> {
    let json: Vec<&SkillFile> = files
        .filter(|f| f.mime == "application/json" || f.name.to_lowercase().ends_with(".json"))
        .collect();
    let mut what = HashMap::new();
    if json.is_empty() {
        return what;
    }
    let info = app.comfy.object_info(base).await;
    let info = info.as_deref().map_err(|_| "ComfyUI didn't answer");
    for file in json {
        let Some(path) = app.store.attachment_path(&file.hash) else {
            continue;
        };
        let Ok(bytes) = tokio::fs::read(&path).await else {
            continue;
        };
        let text = match comfy::recognize(&bytes, info) {
            None => continue,
            Some(Ok(slots)) => format!("{WORKFLOW_FOR_IMAGES} Slots: {slots}."),
            Some(Err(why)) => format!("A ComfyUI workflow that can't run: {why}"),
        };
        what.insert(file.hash.clone(), text);
    }
    what
}

/// Most workflow runs the model may ask for in one answer, and how long one may take.
const IMAGE_CALLS: usize = 4;
const IMAGE_LIMIT: Duration = Duration::from_secs(10 * 60);

/// What the model is told when it calls for pictures while it looks at those it made.
const NO_PICTURES_NOW: &str = "Don't make pictures now: tell the user how those you made came \
    out. They ask for others if they want them.";

/// Runs the workflow a call names, with a step in the reply for it; the pictures are kept in the
/// store and named on the reply (`files`). Answers what the model is given and the pictures'
/// hashes; stops the job when the user stops the turn. When ComfyUI shares the GPU side by side
/// and the model doesn't wait, ComfyUI makes them in the background, followed by a job (see
/// [`super::jobs`]), and the call answers at once.
async fn generate_image(
    app: &Arc<App>,
    call: &Call,
    reply: &mut Reply,
    loaded: &[UsedSkill],
    base: &str,
    stop: &mut watch::Receiver<bool>,
    images: &mut ImageRuns,
) -> Result<(String, Vec<String>), Stopped> {
    let args: Value = serde_json::from_str(if call.args.is_empty() {
        "{}"
    } else {
        &call.args
    })
    .unwrap_or(Value::Null);
    let skill = args["skill"].as_str().unwrap_or("").trim().to_owned();
    let file = args["file"].as_str().unwrap_or("").trim().to_owned();
    let values = args["slots"].as_object().cloned().unwrap_or_default();
    let wait = args["wait"].as_bool().unwrap_or(false);
    let mut steps = reply.field("steps");
    steps.push(
        json!({"kind": "image", "skill": skill, "file": file, "slots": values,
                      "state": "run"}),
    );
    let at = steps.len() - 1;
    reply.set("steps", json!(steps));
    let mut step = steps[at].clone();

    if images.looking {
        return Ok(failed(reply, at, step, NO_PICTURES_NOW.to_owned()));
    }
    if images.runs >= IMAGE_CALLS {
        let why = format!(
            "At most {IMAGE_CALLS} workflow runs an answer: answer now with what you made."
        );
        return Ok(failed(reply, at, step, why));
    }
    let background = images.background && !wait;
    if background && app.jobs.making_in(&reply.conversation) >= IN_FLIGHT {
        let why =
            format!("{IN_FLIGHT} pictures are being made already: wait for them, or set wait.");
        return Ok(failed(reply, at, step, why));
    }
    let filled =
        match fill_workflow(app, base, loaded, &skill, &file, &values, &images.in_chat).await {
            Ok(filled) => filled,
            Err(why) => return Ok(failed(reply, at, step, why)),
        };
    images.runs += 1;
    if let Ok((used, carried)) = loaded_file(loaded, &skill, &file) {
        step["skill"] = json!(used.name);
        step["file"] = json!(carried.name);
    }
    step["slots"] = json!(filled.set);
    step["state"] = json!("queued");
    step["started"] = json!(crate::store::now_ms());
    if background {
        step["background"] = json!(true);
    } else if images.background {
        // it could have been made in the background: the model waited for it
        step["waited"] = json!(true);
    }
    set_step(reply, at, &step);
    reply.save().await;
    if !background {
        reply.phase("generating");
    }
    // what ComfyUI says of the job as it runs: the node, and the sampler's steps
    let following = match app.comfy.follow(base, &reply.message.id).await {
        Ok(following) => Some(following),
        Err(why) => {
            eprintln!("nektar: following the picture's progress: {why}");
            None
        }
    };
    let id = match app
        .comfy
        .submit(base, &filled.graph, &reply.message.id)
        .await
    {
        Ok(id) => id,
        Err(why) => return Ok(failed(reply, at, step, why)),
    };

    if background {
        let job = Job::new(
            &reply.conversation,
            &reply.message.id,
            at,
            step.clone(),
            images.settings.clone(),
        );
        app.jobs.add(job.clone());
        set_step(reply, at, &step);
        tokio::spawn(run_job(
            app.clone(),
            job,
            base.to_owned(),
            id,
            following,
            filled,
            step,
        ));
        return Ok((QUEUED.to_owned(), Vec::new()));
    }

    let started = Instant::now();
    let made = follow_comfy(
        app,
        &mut Sink::Reply(reply),
        base,
        &id,
        following,
        &filled.graph,
        at,
        &mut step,
        stop,
    )
    .await?;
    let made = match made {
        Ok(made) => made,
        Err(why) => return Ok(failed(reply, at, step, why)),
    };
    let seconds = started.elapsed().as_secs_f64();
    let kept = keep_pictures(app, made).await;
    let mut files = reply.field("files");
    files.extend(kept.files);
    reply.set("files", json!(files));
    // a later run in this answer may be handed them
    images
        .in_chat
        .extend(kept.hashes.iter().map(|hash| Picture {
            hash: hash.clone(),
            name: None,
        }));
    step["state"] = json!("ok");
    step["pictures"] = json!(kept.hashes);
    step["seconds"] = json!((seconds * 10.0).round() / 10.0);
    set_step(reply, at, &step);
    reply.save().await;

    let answer = format!(
        "Made {} with {} in {:.0} s, shown to the user in your reply:\n{}\nSlots set: {}.",
        count_pictures(kept.hashes.len()),
        step["file"].as_str().unwrap_or_default(),
        seconds,
        kept.lines.join("\n"),
        slots_set(&filled),
    );
    Ok((answer, kept.hashes))
}

/// The slots a run set, as the model is told them.
fn slots_set(filled: &comfy::Filled) -> String {
    let set: Vec<String> = filled
        .set
        .iter()
        .map(|(name, value)| format!("{name} = {value}"))
        .collect();
    if set.is_empty() {
        "none".to_owned()
    } else {
        set.join(", ")
    }
}

/// Where a picture being made shows how it goes: on the reply being written, or, made in the
/// background, on its job.
enum Sink<'a> {
    Reply(&'a mut Reply),
    Job(&'a Arc<App>, &'a Job),
}

impl Sink<'_> {
    /// The step as it is now; saved at once with `now`, else in time.
    async fn step(&mut self, at: usize, step: &Value, now: bool) {
        match self {
            Sink::Reply(reply) => {
                set_step(reply, at, step);
                if now {
                    reply.save().await;
                } else {
                    reply.save_in_time().await;
                }
            }
            Sink::Job(app, job) => job.set_step(app, step.clone(), None, now).await,
        }
    }

    fn preview(&self, preview: Option<Value>) {
        match self {
            Sink::Reply(reply) => reply.turn.show_preview(preview),
            Sink::Job(_, job) => job.feed.show_preview(preview),
        }
    }
}

/// Follows ComfyUI's job `id` until it ends, keeping `step` up to date in `sink`, and stops it
/// if the user stops it. Answers the pictures made, or why there are none.
#[allow(clippy::too_many_arguments)]
async fn follow_comfy(
    app: &Arc<App>,
    sink: &mut Sink<'_>,
    base: &str,
    id: &str,
    mut following: Option<comfy::Following>,
    graph: &serde_json::Map<String, Value>,
    at: usize,
    step: &mut Value,
    stop: &mut watch::Receiver<bool>,
) -> Result<Result<Vec<comfy::Made>, String>, Stopped> {
    let previews_from = previews_from(graph);
    let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
    let waiting = app.comfy.wait(base, id, IMAGE_LIMIT, move |state| {
        let _ = tx.send(state.clone());
    });
    tokio::pin!(waiting);
    let made = loop {
        tokio::select! {
            made = &mut waiting => break made,
            Some(state) = rx.recv() => {
                match state {
                    // (the websocket said it is running: a poll from before can't say otherwise)
                    JobState::Queued { .. } if step.get("node").is_some() => continue,
                    JobState::Queued { ahead } => {
                        step["state"] = json!("queued");
                        step["ahead"] = json!(ahead);
                    }
                    _ => {
                        step["state"] = json!("running");
                        forget(step, &["ahead"]);
                    }
                }
                sink.step(at, step, true).await;
            }
            Some((job, progress)) = next_progress(&mut following) => {
                if job != id {
                    continue;
                }
                if let comfy::Progress::Preview(preview) = progress {
                    if preview.from == previews_from {
                        sink.preview(Some(json!({
                            "type": "preview",
                            "step": at,
                            "src": format!("data:{};base64,{}", preview.mime, preview.data),
                        })));
                    }
                    continue;
                }
                step["state"] = json!("running");
                forget(step, &["ahead"]);
                match progress {
                    comfy::Progress::Node(node) => {
                        step["node"] = json!(comfy::node_name(graph, &node));
                        forget(step, &["progress"]);
                    }
                    comfy::Progress::Steps { done, of } => step["progress"] = json!([done, of]),
                    comfy::Progress::Preview(_) => {}
                }
                // a node is news to a page that reloads; a step of one is soon old
                let now = step.get("progress").is_none();
                sink.step(at, step, now).await;
            }
            _ = stopped(stop) => {
                sink.preview(None);
                app.comfy.cancel(base, id).await;
                step["state"] = json!("stopped");
                forget(step, &["ahead", "node", "progress"]);
                sink.step(at, step, false).await;
                return Err(Stopped::ByUser);
            }
        }
    };
    drop(following);
    sink.preview(None);
    forget(step, &["ahead", "node", "progress"]);
    Ok(made)
}

/// Pictures made, kept in the store: as the reply names them (`files`), their hashes, and a line
/// for each to tell the model.
struct Kept {
    files: Vec<Value>,
    hashes: Vec<String>,
    lines: Vec<String>,
}

async fn keep_pictures(app: &Arc<App>, made: Vec<comfy::Made>) -> Kept {
    let mut kept = Kept {
        files: Vec::new(),
        hashes: Vec::new(),
        lines: Vec::new(),
    };
    for picture in made {
        let mime = sandbox::mime_for(&picture.filename);
        let size = picture.bytes.len();
        let dimensions = png_size(&picture.bytes);
        let bytes = picture.bytes;
        let stored = app.store.run(move |store| store.upload(mime, &bytes)).await;
        let hash = match stored {
            Ok(hash) => hash,
            Err(error) => {
                eprintln!(
                    "nektar: keeping {}, from ComfyUI: {error}",
                    picture.filename
                );
                continue;
            }
        };
        kept.files
            .push(json!({"name": picture.filename, "hash": hash, "mime": mime, "size": size}));
        kept.lines.push(match dimensions {
            Some((width, height)) => format!(
                "- {}: {} ({width}×{height})",
                picture_label(&hash),
                picture.filename
            ),
            None => format!("- {}: {}", picture_label(&hash), picture.filename),
        });
        kept.hashes.push(hash);
    }
    kept
}

/// A picture made in the background: ComfyUI followed until it is done, the reply's step kept
/// up to date, and then the note that says how it went waits for the runner (see
/// [`super::jobs`]).
async fn run_job(
    app: Arc<App>,
    job: Arc<Job>,
    base: String,
    id: String,
    following: Option<comfy::Following>,
    filled: comfy::Filled,
    mut step: Value,
) {
    let mut stop = job.feed.stop.subscribe();
    let started = Instant::now();
    let file = step["file"].as_str().unwrap_or_default().to_owned();
    let made = follow_comfy(
        &app,
        &mut Sink::Job(&app, &job),
        &base,
        &id,
        following,
        &filled.graph,
        job.at,
        &mut step,
        &mut stop,
    )
    .await;
    let landed = match made {
        Err(_) => Landed {
            note: format!("(Nektar: the user stopped the pictures you queued with {file}.)"),
            state: "stopped",
            pictures: Vec::new(),
        },
        Ok(Err(why)) => {
            step["state"] = json!("err");
            step["err"] = json!(why);
            Landed {
                note: format!(
                    "(Nektar: the pictures you queued with {file} couldn't be made: {why})"
                ),
                state: "err",
                pictures: Vec::new(),
            }
        }
        Ok(Ok(made)) => {
            let seconds = started.elapsed().as_secs_f64();
            let kept = keep_pictures(&app, made).await;
            step["state"] = json!("ok");
            step["pictures"] = json!(kept.hashes);
            step["seconds"] = json!((seconds * 10.0).round() / 10.0);
            job.set_step(&app, step.clone(), Some(kept.files), true)
                .await;
            let (made, it, how) = if kept.hashes.len() == 1 {
                ("picture".to_string(), "it", "it came")
            } else {
                (count_pictures(kept.hashes.len()), "them", "they came")
            };
            let are = if kept.hashes.len() == 1 { "is" } else { "are" };
            let landed = Landed {
                note: format!(
                    "(Nektar: the {made} you queued with {file} {are} done, shown to the user \
                     with your reply that asked for {it}:\n{}\nSlots set: {}.\nIf you can see \
                     {it} here, tell the user briefly how {how} out. Don't make others unless \
                     the user asks.)",
                    kept.lines.join("\n"),
                    slots_set(&filled),
                ),
                state: "ok",
                pictures: kept.hashes,
            };
            job.land(landed);
            super::jobs::post_waiting(app.clone()).await;
            return;
        }
    };
    job.set_step(&app, step, None, true).await;
    job.land(landed);
    super::jobs::post_waiting(app.clone()).await;
}

/// Where the previews of a job of `graph` are taken from: KJNodes' Model Preview Override where
/// the workflow has it, which stops ComfyUI's own while it samples; else ComfyUI.
fn previews_from(graph: &serde_json::Map<String, Value>) -> comfy::PreviewFrom {
    if graph
        .values()
        .any(|node| node["class_type"] == comfy::KJ_PREVIEW_NODE)
    {
        comfy::PreviewFrom::Kj
    } else {
        comfy::PreviewFrom::Comfy
    }
}

/// What ComfyUI's websocket says next, if it is open; never, once it has closed.
async fn next_progress(
    following: &mut Option<comfy::Following>,
) -> Option<(String, comfy::Progress)> {
    if let Some(open) = following {
        if let Some(event) = open.next().await {
            return Some(event);
        }
        *following = None;
    }
    std::future::pending().await
}

/// Takes fields off a step that no longer hold.
fn forget(step: &mut Value, fields: &[&str]) {
    if let Some(step) = step.as_object_mut() {
        for field in fields {
            step.remove(*field);
        }
    }
}

/// Sets the reply's step `at`.
fn set_step(reply: &mut Reply, at: usize, step: &Value) {
    let mut steps = reply.field("steps");
    steps[at] = step.clone();
    reply.set("steps", json!(steps));
}

/// Marks the reply's step `at` failed, and answers what the model is told.
fn failed(reply: &mut Reply, at: usize, mut step: Value, why: String) -> (String, Vec<String>) {
    step["state"] = json!("err");
    step["err"] = json!(why);
    set_step(reply, at, &step);
    (format!("Error: {why}"), Vec::new())
}

/// A loaded skill's workflow filled in with the values a call gives; or why it can't be.
async fn fill_workflow(
    app: &Arc<App>,
    base: &str,
    loaded: &[UsedSkill],
    skill: &str,
    file: &str,
    values: &serde_json::Map<String, Value>,
    pictures: &[Picture],
) -> Result<comfy::Filled, String> {
    let (_, carried) = loaded_file(loaded, skill, file)?;
    let bytes = file_bytes(app, carried).await?;
    let workflow = Workflow::read(&bytes)?;
    let info = app.comfy.object_info(base).await?;
    let kinds = workflow.kinds(&info)?;
    // each picture the model hands a slot, by its label, put in ComfyUI's input folder first
    let mut values = values.clone();
    let mut labels = Vec::new();
    // and each it doesn't, bypassed: a Load Image without a picture would fail the run
    let mut left = Vec::new();
    for slot in workflow.picture_slots(&kinds) {
        let given = values
            .get(slot)
            .filter(|v| !v.is_null() && v.as_str() != Some(""));
        let Some(given) = given else {
            values.remove(slot);
            left.push(slot);
            continue;
        };
        let picture =
            find_picture(pictures, given).map_err(|why| format!("The slot {slot}: {why}"))?;
        let hash = picture.hash.clone();
        let (mime, bytes) = app
            .store
            .run(move |store| store.attachment(&hash))
            .await
            .map_err(|error| {
                format!(
                    "The picture {} couldn't be read: {error}",
                    picture_label(&picture.hash)
                )
            })?;
        let extension = match mime.as_str() {
            "image/png" => "png",
            "image/webp" => "webp",
            "image/gif" => "gif",
            _ => "jpg",
        };
        let name = format!(
            "{}.{extension}",
            &picture.hash[..16.min(picture.hash.len())]
        );
        let uploaded = app.comfy.upload(base, &name, &mime, bytes).await?;
        values.insert(slot.to_owned(), json!(uploaded));
        labels.push((slot.to_owned(), picture_label(&picture.hash)));
    }
    let mut filled = workflow.fill(&kinds, &values)?;
    workflow.leave_out(&mut filled.graph, &left, &info)?;
    // the step and the model's answer name the picture as the model does, not as ComfyUI does
    for (slot, label) in labels {
        filled.set.insert(slot, json!(label));
    }
    Ok(filled)
}

/// The picture in the conversation a slot's value names: by its label ("picture 3f9a2c", or
/// its start), or a made picture's file name.
fn find_picture<'a>(pictures: &'a [Picture], given: &Value) -> Result<&'a Picture, String> {
    let labels = || {
        pictures
            .iter()
            .map(|p| picture_label(&p.hash))
            .collect::<Vec<_>>()
            .join(", ")
    };
    if pictures.is_empty() {
        return Err("this chat has no pictures to give it: the user can attach one.".to_owned());
    }
    let Some(text) = given.as_str().map(str::trim).filter(|t| !t.is_empty()) else {
        return Err(format!("it takes a picture's label, one of {}.", labels()));
    };
    let lower = text.to_lowercase();
    let key = lower
        .strip_prefix("picture")
        .unwrap_or(&lower)
        .trim()
        .trim_start_matches('#');
    let by_label: Vec<&Picture> = if key.len() >= 4 && key.chars().all(|c| c.is_ascii_hexdigit()) {
        pictures
            .iter()
            .filter(|p| p.hash.starts_with(key))
            .collect()
    } else {
        Vec::new()
    };
    let found = if by_label.is_empty() {
        pictures
            .iter()
            .filter(|p| {
                p.name
                    .as_deref()
                    .is_some_and(|name| name.eq_ignore_ascii_case(text))
            })
            .collect()
    } else {
        by_label
    };
    match found.as_slice() {
        [picture] => Ok(picture),
        [] => Err(format!(
            "there's no {text} in this chat. Its pictures are {}.",
            labels()
        )),
        _ => Err(format!(
            "{text} could be more than one picture: give its whole label, {} characters.",
            LABEL_LENGTH
        )),
    }
}

/// A PNG's width and height, from its header.
fn png_size(bytes: &[u8]) -> Option<(u32, u32)> {
    let header = bytes.get(..24)?;
    if &header[..8] != b"\x89PNG\r\n\x1a\n" || &header[12..16] != b"IHDR" {
        return None;
    }
    let number = |at: usize| u32::from_be_bytes(header[at..at + 4].try_into().expect("four bytes"));
    Some((number(16), number(20)))
}

/// An answer's workflow runs: how many it has made, and the pictures in the conversation a run
/// may be handed, the user's and those made, as it goes on.
struct ImageRuns {
    runs: usize,
    in_chat: Vec<Picture>,
    /// ComfyUI makes pictures in the background, unless the model waits for them: it shares the
    /// GPU side by side with the chat model
    background: bool,
    /// what the reply is written with, for Nektar's look at pictures made in the background
    settings: TurnSettings,
    /// Nektar's look at pictures made in the background: no more are made in it
    looking: bool,
}

/// What the model is told of the pictures it is shown after a tool's answer.
const PICTURES_SHOWN: &str = "This message is from Nektar, not from the user: the pictures \
                              your generate_image call made, for you to see how they came out. \
                              The user sees them in your reply.";

/// The pictures a round made, for a model that reads pictures to look at: in a message of the
/// user's, as a tool's answer can't carry them in every chat template, which says they are the
/// model's own, not the user's.
fn pictures_message(hashes: &[String]) -> Value {
    let mut content = vec![json!({"type": "text", "text": PICTURES_SHOWN})];
    content.extend(hashes.iter().map(|hash| {
        json!({"type": "image_url", "image_url": {"url": format!("/store/attachments/{hash}")}})
    }));
    json!({"role": "user", "content": content})
}

/// Loads the skill a call names into the reply; answers what the model is given.
fn use_skill(
    call: &Call,
    reply: &mut Reply,
    loaded: &mut Vec<UsedSkill>,
    skills: &[Skill],
    what: &HashMap<String, String>,
) -> String {
    let args: Value = serde_json::from_str(if call.args.is_empty() {
        "{}"
    } else {
        &call.args
    })
    .unwrap_or(Value::Null);
    let name = args["name"].as_str().unwrap_or("").trim().to_owned();
    let same = |other: &str| other.trim().to_lowercase() == name.to_lowercase();
    let earlier = loaded.iter().position(|s| same(&s.name));
    let skill = match (earlier, skills.iter().find(|s| same(&s.name))) {
        // loaded already, as it is now (or since deleted): what the model has stands
        (Some(k), Some(skill)) if loaded[k].same_as(&UsedSkill::of(skill, what)) => {
            return format!("The skill \"{name}\" is already loaded: follow its instructions.");
        }
        (Some(_), None) => {
            return format!("The skill \"{name}\" is already loaded: follow its instructions.");
        }
        (None, None) => {
            let names: Vec<String> = skills
                .iter()
                .map(|s| format!("\"{}\"", s.name.trim()))
                .collect();
            return format!(
                "There is no skill named \"{name}\". The skills are {}.",
                names.join(", ")
            );
        }
        (_, Some(skill)) => skill,
    };
    let used = UsedSkill::of(skill, what);
    let mut all = reply.field("skills");
    all.push(used_skill(&used, false));
    reply.set("skills", json!(all));
    let text = skill_text(&used);
    match earlier {
        // changed since it was loaded: these instructions replace the earlier ones
        Some(k) => {
            let changed = changed_skill_text(&used);
            loaded[k] = used;
            changed
        }
        None => {
            loaded.push(used);
            text
        }
    }
}

/// Runs the code a call gives in the sandbox, with a step in the reply for it; the files it writes
/// are kept in the store and named on the reply (`files`). Answers what the model is given.
async fn run_code(
    app: &Arc<App>,
    call: &Call,
    reply: &mut Reply,
    coding: &mut Coding,
    loaded: &[UsedSkill],
) -> String {
    if coding.runs >= RUN_ROUNDS {
        return "Run limit reached for this answer: answer now with what you have.".to_owned();
    }
    coding.runs += 1;
    let args: Value = serde_json::from_str(if call.args.is_empty() {
        "{}"
    } else {
        &call.args
    })
    .unwrap_or(Value::Null);
    let code = args["code"].as_str().unwrap_or_default();
    let language = match args["language"].as_str() {
        Some("bash" | "sh" | "shell") => Some(Language::Bash),
        Some("python" | "python3") | None => Some(Language::Python),
        Some(_) => None,
    };
    let mut steps = reply.field("steps");
    steps.push(json!({
        "kind": "run",
        "language": language.map_or("python", Language::as_str),
        "code": code,
        "state": "run",
    }));
    let at = steps.len() - 1;
    reply.set("steps", json!(steps));
    let mut step = steps[at].clone();

    let ran = match language {
        None => Err("The language must be python or bash.".to_owned()),
        Some(_) if code.trim().is_empty() => Err("There is no code to run.".to_owned()),
        Some(language) => match folder(app, reply, coding, loaded).await {
            Ok(folder) => app.sandbox.run(folder, language, code).await,
            Err(why) => Err(why),
        },
    };
    let answer = match ran {
        Ok(run) => {
            let out = coding.folder.as_ref().map(TurnFolder::out);
            let given = keep_written(app, reply, out, &run.files).await;
            step["state"] = json!(if run.exit == Some(0) && !run.timed_out {
                "ok"
            } else {
                "err"
            });
            step["exit"] = json!(run.exit);
            step["timedOut"] = json!(run.timed_out);
            step["stdout"] = json!(cut(&run.stdout, STEP_OUTPUT));
            step["stderr"] = json!(cut(&run.stderr, STEP_OUTPUT));
            step["files"] = json!(given);
            step["notes"] = json!(run.notes);
            run_answer(&run, &given)
        }
        Err(why) => {
            step["state"] = json!("err");
            step["err"] = json!(why);
            format!("Error: {why}")
        }
    };
    let mut steps = reply.field("steps");
    steps[at] = step;
    reply.set("steps", json!(steps));
    reply.save().await;
    answer
}

/// The turn's folder in the sandbox, made the first time with copies of the originals. Each run
/// gives it the files of the skills loaded by then.
async fn folder<'a>(
    app: &Arc<App>,
    reply: &Reply,
    coding: &'a mut Coding,
    loaded: &[UsedSkill],
) -> Result<&'a TurnFolder, String> {
    if coding.folder.is_none() {
        let sandbox = app.sandbox.clone();
        let turn = reply.message.id.clone();
        let originals: Vec<(String, PathBuf)> = coding
            .sandboxed
            .originals
            .iter()
            .map(|o| (o.name.clone(), o.path.clone()))
            .collect();
        let made = tokio::task::spawn_blocking(move || sandbox.turn_folder(&turn, &originals))
            .await
            .map_err(|e| e.to_string())?
            .map_err(|e| format!("Couldn't give the sandbox the files: {e}"))?;
        coding.folder = Some(made);
    }
    let folder = coding.folder.as_ref().expect("made");
    let skills: Vec<(String, Vec<(String, PathBuf)>)> = loaded
        .iter()
        .map(|skill| {
            let files = skill
                .files
                .iter()
                .filter_map(|f| Some((f.name.clone(), app.store.attachment_path(&f.hash)?)))
                .filter(|(_, path)| path.is_file())
                .collect();
            (skill.name.clone(), files)
        })
        .collect();
    let path = folder.path().to_owned();
    tokio::task::spawn_blocking(move || TurnFolder::give_skills(&path, &skills))
        .await
        .map_err(|e| e.to_string())?
        .map_err(|e| format!("Couldn't give the sandbox the skills' files: {e}"))?;
    Ok(folder)
}

/// Keeps the files a run wrote or changed in the store, and names them on the reply in place of
/// earlier ones of the same name. Answers their names.
async fn keep_written(
    app: &Arc<App>,
    reply: &mut Reply,
    out: Option<PathBuf>,
    files: &[sandbox::OutFile],
) -> Vec<String> {
    let Some(out) = out else {
        return Vec::new();
    };
    let mut kept = reply.field("files");
    let mut names = Vec::new();
    for file in files.iter().filter(|f| f.changed) {
        let path = out.join(&file.name);
        let mime = sandbox::mime_for(&file.name);
        let stored = app
            .store
            .run(move |store| {
                let bytes = std::fs::read(&path)?;
                store.upload(mime, &bytes)
            })
            .await;
        let hash = match stored {
            Ok(hash) => hash,
            Err(error) => {
                eprintln!(
                    "nektar: keeping {}, written in the sandbox: {error}",
                    file.name
                );
                continue;
            }
        };
        let entry = json!({"name": file.name, "hash": hash, "mime": mime, "size": file.size});
        match kept.iter().position(|k| k["name"] == file.name.as_str()) {
            Some(k) => kept[k] = entry,
            None => kept.push(entry),
        }
        names.push(file.name.clone());
    }
    if !names.is_empty() {
        reply.set("files", json!(kept));
    }
    names
}

/// What the model is told of a run: how it ended, what it printed, and the files in `out`.
fn run_answer(run: &sandbox::Run, given: &[String]) -> String {
    let mut parts = vec![match run.exit {
        _ if run.timed_out => format!(
            "Stopped: it ran out of time ({} seconds).",
            sandbox::TIME_LIMIT.as_secs()
        ),
        Some(code) => format!("Exit code {code}."),
        None => "It ended without an exit code.".to_owned(),
    }];
    if !run.stdout.is_empty() {
        parts.push(format!("Output:\n{}", cut(&run.stdout, MODEL_OUTPUT)));
    }
    if !run.stderr.is_empty() {
        parts.push(format!("Errors:\n{}", cut(&run.stderr, MODEL_OUTPUT)));
    }
    if run.stdout.is_empty() && run.stderr.is_empty() {
        parts.push("It printed nothing.".to_owned());
    }
    if !run.files.is_empty() {
        let listed: Vec<String> = run
            .files
            .iter()
            .map(|f| {
                let new = if given.contains(&f.name) {
                    ", written now"
                } else {
                    ""
                };
                format!("{} ({}{new})", f.name, size_text(f.size))
            })
            .collect();
        parts.push(format!("Files in /work/out: {}.", listed.join(", ")));
    }
    if !given.is_empty() {
        parts.push(format!("The user can download: {}.", given.join(", ")));
    }
    parts.extend(run.notes.iter().cloned());
    parts.join("\n\n")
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

#[cfg(test)]
mod tests {
    use super::{Picture, clean_title, cut, find_picture, looping, previews_from, run_answer};
    use crate::comfy::PreviewFrom;
    use crate::sandbox::{OutFile, Run};
    use crate::turns::request::run_tool;
    use serde_json::{Value, json};

    #[test]
    fn a_line_said_six_times_in_a_row_is_a_loop() {
        let line = "Wait, I'll call generate_image for the first one.";
        let five = format!("Let me think.\n\n{}", format!("{line}\n\n").repeat(5));
        assert_eq!(looping(&five), None);
        let six = format!("{five}{line}\n");
        assert_eq!(looping(&six).as_deref(), Some(line));
        // the line being written doesn't count until it ends
        assert_eq!(looping(&format!("{five}{line}")), None);
    }

    #[test]
    fn a_few_lines_said_over_and_over_are_a_loop() {
        let lines = "Actually, I'll do all four.\nWait, I'll call it for the first one.\n";
        assert_eq!(
            looping(&lines.repeat(6)).as_deref(),
            Some("Actually, I'll do all four. Wait, I'll call it for the first one.")
        );
        assert_eq!(looping(&lines.repeat(5)), None);
    }

    #[test]
    fn short_lines_that_repeat_are_no_loop() {
        // a table's rows, a list of dashes: short, and often the same
        assert_eq!(looping(&"| --- | --- |\n".repeat(10)), None);
        assert_eq!(looping(&"-\n".repeat(30)), None);
        // nor lines that only look alike
        let steps: String = (1..=10)
            .map(|i| format!("Step {i}: call the tool once more.\n"))
            .collect();
        assert_eq!(looping(&steps), None);
    }

    #[test]
    fn long_output_is_cut_saying_how_much() {
        assert_eq!(cut("short", 10), "short");
        assert_eq!(cut("åäöabc", 3), "åäö\n[cut: 3 more characters]");
    }

    #[test]
    fn the_model_is_told_how_a_run_ended() {
        let stopped = Run {
            exit: None,
            timed_out: true,
            stdout: String::new(),
            stderr: String::new(),
            files: vec![OutFile {
                name: "old.csv".into(),
                size: 2400,
                changed: false,
            }],
            notes: vec!["Stopped after 30 seconds; its output and files are lost.".into()],
        };
        assert_eq!(
            run_answer(&stopped, &[]),
            "Stopped: it ran out of time (30 seconds).\n\nIt printed nothing.\n\n\
             Files in /work/out: old.csv (2 kB).\n\n\
             Stopped after 30 seconds; its output and files are lost."
        );
        let failed = Run {
            exit: Some(1),
            timed_out: false,
            stdout: String::new(),
            stderr: "NameError: x\n".into(),
            files: Vec::new(),
            notes: Vec::new(),
        };
        assert_eq!(
            run_answer(&failed, &[]),
            "Exit code 1.\n\nErrors:\nNameError: x\n"
        );
    }

    #[test]
    fn a_workflow_with_kjnodes_preview_node_has_its_previews_and_another_comfyui_s() {
        let graph = |nodes: Value| nodes.as_object().unwrap().clone();
        let kj = graph(json!({
            "3": {"class_type": "KSampler", "inputs": {}},
            "12": {"class_type": "ModelPreviewOverrideKJ", "inputs": {}},
        }));
        assert_eq!(previews_from(&kj), PreviewFrom::Kj);
        let plain = graph(json!({"3": {"class_type": "KSampler", "inputs": {}}}));
        assert_eq!(previews_from(&plain), PreviewFrom::Comfy);
    }

    #[test]
    fn the_run_tool_is_the_same_whatever_files_the_conversation_has() {
        // the files are named with their messages: the tools go at the top of the prompt, and a
        // change there has the model read the whole conversation again
        let tool = run_tool("Python 3.13.");
        let description = tool["function"]["description"].as_str().unwrap();
        assert!(description.contains("as \"(In /work/in: photo.png.)\""));
        assert!(description.ends_with("The sandbox has:\nPython 3.13."));
    }

    #[test]
    fn a_title_is_made_plain_as_the_page_made_it() {
        assert_eq!(
            clean_title("Title: **Garden plans.**\nmore"),
            "Garden plans"
        );
        assert_eq!(clean_title("  \"Fågelsång i maj。\" "), "Fågelsång i maj");
        assert_eq!(clean_title("«Ideas»"), "Ideas");
        assert_eq!(clean_title("titles of books"), "titles of books");
        let long = clean_title(&"word ".repeat(20));
        // 57 characters, then the ellipsis
        assert_eq!(long.encode_utf16().count(), 58);
        assert!(long.ends_with('…'));
    }

    #[test]
    fn a_picture_is_found_by_its_label_its_start_or_a_made_one_s_name() {
        let pictures = [
            Picture {
                hash: "3f9a2c0011".into(),
                name: None,
            },
            Picture {
                hash: "3f9b770022".into(),
                name: Some("nektar_00001_.png".into()),
            },
        ];
        let found = |given: Value| find_picture(&pictures, &given).map(|p| p.hash.clone());
        assert_eq!(found(json!("picture 3f9a2c")).unwrap(), "3f9a2c0011");
        assert_eq!(found(json!("Picture #3F9B77")).unwrap(), "3f9b770022");
        assert_eq!(found(json!("3f9a2c00")).unwrap(), "3f9a2c0011");
        assert_eq!(found(json!("nektar_00001_.png")).unwrap(), "3f9b770022");
        assert_eq!(
            found(json!("picture 3f9")).unwrap_err(),
            "there's no picture 3f9 in this chat. Its pictures are picture 3f9a2c, picture 3f9b77."
        );
        assert_eq!(
            found(json!("3f9a")).unwrap(),
            "3f9a2c0011",
            "four characters are enough when only one picture starts so"
        );
        let alike = [
            Picture {
                hash: "abcd1".into(),
                name: None,
            },
            Picture {
                hash: "abcd2".into(),
                name: None,
            },
        ];
        assert_eq!(
            find_picture(&alike, &json!("abcd")).unwrap_err(),
            "abcd could be more than one picture: give its whole label, 6 characters."
        );
        assert_eq!(
            find_picture(&[], &json!("picture 3f9a2c")).unwrap_err(),
            "this chat has no pictures to give it: the user can attach one."
        );
        assert!(
            found(json!(3))
                .unwrap_err()
                .starts_with("it takes a picture's label")
        );
    }
}
