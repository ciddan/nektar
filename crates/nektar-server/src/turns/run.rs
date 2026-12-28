//! A turn's work: a reply, written. The older messages are summarized first when the context is
//! too full (summary.rs), then the request is made of the shown branch and streamed from the
//! model, with the tools between rounds (tools/), as the page did it (`generate` in
//! chat.svelte.ts). Before each round the turn makes room in the context when the round wouldn't
//! fit (room.rs), or ends there. The reply is saved as it grows, at most once a second and at each
//! round's end, and at its end with its stats; each change is an event for the pages following
//! (reply.rs). A model call that fails for now is made again (again.rs), and a model that goes
//! round in circles is told so once (circles.rs). A message that steers the reply is taken up
//! between its tool calls, and another reply goes on from it (steer.rs). A reply that stopped
//! before it was done goes on with its work (going_on.rs). A conversation's first
//! reply then has the model name it (title.rs), and a prompt that asks for them has it suggest
//! what the user could send next (suggest.rs).

use std::future::Future;
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};

use opentelemetry::trace::SpanContext;
use serde_json::{Value, json};
use tracing::field::Empty;
use tracing::{Instrument, Span};
use tracing_opentelemetry::OpenTelemetrySpanExt;

use super::again::{self, Tries};
use super::answer::{Answer, Said, Stop, Stopped};
use super::circles::{self, Circles};
use super::context::{COMPACT_AT, cut_for, tokens_used};
use super::going_on;
use super::last_round;
use super::memories::Remembered;
use super::progress;
use super::reply::{Mark, Reply};
use super::request::{
    InPaths, Sizes, api_messages, branch_pictures, sent_again, sent_from, system_split,
    system_text, with_system_prompt,
};
use super::room::{
    Level, Measure, Rounds, answer_reserve, fits, forget_thoughts, guess_request,
    guess_sent_messages, has_room, low_mark, shorten_latest,
};
use super::steer::{self, SteeredWith, Steers};
use super::steps::{CompactStep, Compaction, State, Step};
use super::suggest::{self, Suggesting};
use super::summary::{self, Summarize};
use super::title::{self, Naming};
use super::tools::{
    Call, ImageSearching, Picturing, Sandboxed, Settled, Tools, asks_in, changes_in,
    memory_settled, settled_notes, told,
};
use super::unread::{self, Unread, sent_args};
use super::{End, Kind, Phase, Turn, TurnEvent, TurnSettings};
use crate::App;
use crate::chat::{Load, Own};
use crate::reasoning::{self, Effort};
use crate::runner::Runner;
use crate::store::{Message, Role, Skill};
use crate::telemetry::metrics;

/// A turn's work, in its span: a child of the span it starts in, the request's that asked for it.
/// A turn sent from the queue, `queued`, begins a trace of its own instead, linked to the
/// request that queued its message when that is known.
pub fn run(
    app: Arc<App>,
    turn: Arc<Turn>,
    setup: Setup,
    queued: Option<Option<SpanContext>>,
) -> impl Future<Output = ()> + Send + 'static {
    let parent = match queued {
        Some(_) => None,
        None => tracing::Span::current().id(),
    };
    let kind = json!(setup.kind);
    let span = tracing::info_span!(
        parent: parent,
        "turn",
        otel.name = "chat turn",
        nektar.chat.id = turn.conversation.as_str(),
        nektar.turn.id = turn.id.as_str(),
        nektar.turn.kind = kind.as_str().unwrap_or_default(),
        gen_ai.request.model = setup.settings.model.as_str(),
        nektar.reasoning = setup.reasoning.name(),
        nektar.runner = Empty,
        nektar.rounds = Empty,
        nektar.steers = Empty,
        nektar.skipped = Empty,
        nektar.retries = Empty,
        nektar.loops = Empty,
        nektar.finish = Empty,
        nektar.outcome = Empty,
    );
    if let Some(Some(link)) = queued {
        span.add_link(link);
    }
    write(app, turn, setup).instrument(span)
}

/// Tells the page that the turn starts, and keeps what a message that steers it is sent with.
fn starts(turn: &Turn, reply: &Message, settings: &TurnSettings) {
    let (model, web) = (&settings.model, settings.web);
    turn.emit(TurnEvent::Start { reply, model, web });
    let _ = turn.with.set(SteeredWith {
        model: model.clone(),
        web,
    });
}

async fn write(app: Arc<App>, turn: Arc<Turn>, setup: Setup) {
    let Setup {
        kind,
        conversation,
        given,
        mut branch,
        mut reply,
        skills,
        chosen,
        settings,
        reasoning,
        suggest,
        mut summarize,
        sandboxed,
        image_runs,
        web_rounds,
        image_search,
        speak,
    } = setup;
    let mut stop = turn.stopping();
    // a reply going on suggests again once it's done
    reply.body.remove("suggestions");
    starts(&turn, &reply, &settings);
    let speech = speak.and_then(|voice| read_aloud(&app, &turn, voice));
    let mut reply = Reply::new(app.clone(), turn.clone(), conversation, reply, speech);

    compact_first(
        &app,
        &turn,
        &mut stop,
        &mut branch,
        &mut summarize,
        &mut reply,
    )
    .await;

    // a reply that goes on ends the branch as it was: from here on it is the turn's own
    let going_on = branch.pop_if(|_| kind == Kind::Continue);
    let first = names(kind, &branch, &given);
    let asked = Asked {
        kind,
        branch: &branch,
        going_on: going_on.as_ref(),
        skills,
        chosen,
        settings: &settings,
        reasoning,
        prompt: &summarize.prompt,
        memories: &summarize.memories,
        pictures: summarize.pictures,
        sandboxed,
        image_runs,
        web_rounds,
        image_search,
    };
    let mut request = first_request(&app, &mut reply, asked).await;
    let mut room = Room::new(&request, &mut branch, &mut summarize, settings.max_tokens);

    reply.phase(Phase::Reading);
    let mut written = Written::starting_now();
    if going_on.is_some() && !request.is_fresh() {
        written.first = First::GoingOn;
    }
    let rounds = write_rounds(
        &app,
        &mut request,
        &mut reply,
        &mut written,
        &mut room,
        &mut stop,
    );
    let outcome = rounds.await;
    let reasoning = reasoning_used(&app, &settings.model, reasoning, room.last, &reply).await;
    finish(&mut reply, outcome, &written, &request, reasoning).await;
    turn.finish(End::reply(&reply.message));

    // what follows gives way to a message sent now
    let mut stop = stop.or_steered();
    if first && reply.message.body.get("finish") == Some(&json!("stop")) {
        let named = Naming {
            conversation: &reply.conversation,
            given: &given,
            model: &summarize.model,
            prompt: &summarize.prompt,
            memories: &summarize.memories.text,
            question: &branch[0],
            reply: &reply.message,
            exchange: 2 + reply.added,
        };
        let title = title::name_conversation(&app, &mut stop, named).await;
        if let Some(title) = title.as_deref() {
            turn.emit(TurnEvent::Title { title });
        }
    }
    // then what the user could send next, when the prompt asks for that
    if let Some(steering) = suggest.as_deref() {
        suggest_after(
            &app,
            &mut stop,
            &reply,
            (&request.body, &written.last),
            steering,
        )
        .await;
    }
    // the log is closed by `watch_turn`, once it has said what runs next
}

/// Whether the reply to `branch` names the conversation, once it ends as it should: its first
/// does, unless the user already has. One that goes on may have before, when it had ended then.
fn names(kind: Kind, branch: &[Message], given: &str) -> bool {
    let [question] = branch else {
        return false;
    };
    question.parent.is_none()
        && match kind {
            Kind::Send => true,
            Kind::Continue => title::given_by_the_page(given, question),
            _ => false,
        }
}

/// Has the model suggest what the user could send next, after a reply that ended as it should
/// and says something: `last` is the turn's last request and the round it was answered with.
async fn suggest_after(
    app: &Arc<App>,
    stop: &mut Stop,
    reply: &Reply,
    last: (&Value, &Round),
    steering: &str,
) {
    let finished = reply.message.body.get("finish") == Some(&json!("stop"));
    if !finished || reply.content().trim().is_empty() {
        return;
    }
    let (request, round) = last;
    let suggesting = Suggesting {
        conversation: &reply.conversation,
        reply: &reply.message.id,
        request,
        answer: &round.text,
        thought: &round.reasoning,
        steering,
    };
    suggest::suggest_replies(app, &reply.turn, stop, suggesting).await;
}

/// What a turn's first request is made of.
struct Asked<'a> {
    kind: Kind,
    /// the shown branch to the question, summarized where it had to be
    branch: &'a [Message],
    /// the reply after it, when that goes on
    going_on: Option<&'a Message>,
    skills: Vec<Skill>,
    chosen: Option<Skill>,
    settings: &'a TurnSettings,
    reasoning: Effort,
    /// the conversation's system prompt
    prompt: &'a str,
    memories: &'a Remembered,
    /// the model reads pictures
    pictures: bool,
    sandboxed: Option<Sandboxed>,
    /// Settings' "Workflow runs in one answer"
    image_runs: usize,
    /// Settings' rounds of searches and pages in one answer
    web_rounds: usize,
    /// Settings' image search
    image_search: ImageSearching,
}

/// A turn's request to the model, which grows with each round, and what goes with it.
pub(super) struct Request {
    pub(super) body: Value,
    /// what the system message holds besides the conversation's prompt, for the Monitor
    split: Value,
    /// where the messages sent begin in the branch: at its latest summary
    pub(super) from: usize,
    /// where the turn's own messages begin in the request's, after the branch's
    pub(super) start: usize,
    pub(super) tools: Tools,
    /// what the tools add to the system message
    tool_system: String,
    /// the model reads pictures, so it is shown the ones its tools make
    pub(super) pictures: bool,
}

impl Request {
    /// Whether it has nothing of the turn's own yet: only what it sends of the branch.
    pub(super) fn is_fresh(&self) -> bool {
        self.own().is_empty()
    }

    /// The turn's own messages, after the branch's.
    fn own(&self) -> &[Value] {
        self.body["messages"]
            .as_array()
            .and_then(|sent| sent.get(self.start..))
            .unwrap_or_default()
    }

    /// Sends the branch as it is now, from its message at `from` on.
    pub(super) async fn sent_again_from(&mut self, app: &Arc<App>, room: &Room<'_>, from: usize) {
        summarized_from(app, self, room.branch, from, room.summarize).await;
    }
}

/// What a request sends of the branch.
struct History<'a> {
    branch: &'a [Message],
    /// where its latest summary is
    from: usize,
    pictures: bool,
    /// the conversation's system prompt
    prompt: &'a str,
    /// the memories the conversation is given
    memories: &'a str,
    /// what the tools add to the system message
    tool_system: &'a str,
}

/// The messages a request sends of the branch, from its latest summary on, after the system
/// message. A past reply that neither said nor did anything isn't sent (see [`sent_again`]).
async fn sent_history(app: &Arc<App>, history: History<'_>, in_paths: &InPaths) -> Vec<Value> {
    let History {
        branch,
        from,
        pictures,
        prompt,
        memories,
        tool_system,
    } = history;
    let mut shown: Vec<Message> = branch[from..]
        .iter()
        .filter(|m| sent_again(m))
        .cloned()
        .collect();
    tell_settled(app, &mut shown).await;
    let sizes = picture_sizes(app, &shown).await;
    let mut messages = api_messages(&shown, from, pictures, in_paths, &sizes);
    if !tool_system.is_empty() {
        messages.insert(0, json!({"role": "system", "content": tool_system}));
    }
    with_system_prompt(messages, &system_text(prompt, memories, branch, from))
}

/// Ends each question with a note of the model's proposals, trainings and memories the user
/// approved, rejected or undid since the question before it (see `tools::settled_notes`).
pub(super) async fn tell_settled(app: &Arc<App>, messages: &mut [Message]) {
    let steps = || {
        let replies = messages.iter().filter(|m| m.role == Role::Assistant);
        replies.flat_map(|m| {
            let steps = m.body.get("steps").and_then(Value::as_array);
            steps.into_iter().flatten()
        })
    };
    let ids: Vec<String> = steps()
        .filter(|s| s["kind"] == "proposal")
        .filter_map(|s| s["proposal"].as_str().map(str::to_owned))
        .collect();
    let asks = asks_in(steps());
    let memories = changes_in(steps());
    if ids.is_empty() && asks.is_empty() && memories.is_empty() {
        return;
    }
    let read = app.store.run(move |store| {
        let proposals = store.settled_proposals(&ids)?;
        let mut settled: Vec<Settled> = proposals.iter().filter_map(Settled::of).collect();
        settled.extend(store.ask_news(&asks)?.into_iter().map(told));
        settled.extend(
            store
                .settled_memories(&memories)?
                .into_iter()
                .filter_map(memory_settled),
        );
        Ok(settled)
    });
    let settled = match read.await {
        Ok(settled) => settled,
        Err(error) => {
            tracing::warn!("what the user settled couldn't be read: {error}");
            return;
        }
    };
    let notes = settled_notes(messages, &settled);
    for (message, note) in messages.iter_mut().zip(notes) {
        if let Some(note) = note {
            message.content = format!("{}\n\n{note}", message.content);
        }
    }
}

/// The sizes of the pictures in `messages`, for the model to know how large each is.
pub(super) async fn picture_sizes(app: &Arc<App>, messages: &[Message]) -> Sizes {
    let hashes: Vec<String> = branch_pictures(messages)
        .into_iter()
        .map(|picture| picture.hash)
        .collect();
    let read = app.store.run(move |store| {
        Ok(hashes
            .into_iter()
            .filter_map(|hash| store.picture_size(&hash).map(|size| (hash, size)))
            .collect())
    });
    read.await.unwrap_or_default()
}

/// Makes the turn's first request: the branch from its latest summary on, what the tools add to
/// the system message, the skills the answer starts with, what a reply that goes on did before,
/// and the tools themselves. The reply is given the fields the tools fill in, unless it has them.
async fn first_request(app: &Arc<App>, reply: &mut Reply, asked: Asked<'_>) -> Request {
    let Asked {
        kind,
        branch,
        going_on,
        skills,
        chosen,
        settings,
        reasoning,
        prompt,
        memories,
        pictures,
        sandboxed,
        image_runs,
        web_rounds,
        image_search,
    } = asked;
    let web = settings.web.then_some(web_rounds);
    let end = branch.len();
    // Nektar's look at pictures stays one as it goes on
    let looked = going_on.is_some() && branch[end - 1].body.contains_key("event");
    let picturing = Picturing {
        comfy: app.comfy_address(),
        settings: settings.clone(),
        looking: kind == Kind::Event || looked,
        most: image_runs,
        sees: pictures,
        image_search,
    };
    // the skill chosen for the message is loaded already in a reply that goes on
    let chosen = chosen.filter(|_| going_on.is_none());
    let chosen_now = chosen.as_ref();
    // with what a reply that goes on loaded, made and found
    let known: Vec<Message> = branch.iter().chain(going_on).cloned().collect();
    let mut tools = Tools::new(app, web, skills, chosen_now, sandboxed, picturing, &known).await;
    tools.offer_documents(app).await;
    tools.offer_training(app, &branch[end - 1].body);
    tools
        .offer_memories(app, memories.limits, &reply.conversation, &known)
        .await;

    let from = sent_from(branch);
    let tool_system = tools.system().join("\n\n");
    let history = History {
        branch,
        from,
        pictures,
        prompt,
        memories: &memories.text,
        tool_system: &tool_system,
    };
    let in_paths = tools.in_paths();
    let mut messages = sent_history(app, history, &in_paths).await;
    for (field, filled) in [("steps", tools.has_steps()), ("sources", web.is_some())] {
        if filled && !reply.message.body.contains_key(field) {
            reply.set(field, json!([]));
        }
    }
    let start = messages.len();
    let own = match going_on {
        Some(reply) => {
            let sizes = picture_sizes(app, std::slice::from_ref(reply)).await;
            going_on::own_messages(reply, &end.to_string(), &in_paths, &sizes, tools.output())
        }
        None => going_on::Own::default(),
    };
    messages.extend(own.skills);
    messages.extend(tools.start_with(chosen, reply, end - 1));
    messages.extend(own.work);

    let mut body = json!({
        "model": settings.model,
        "messages": messages,
        "reasoning": reasoning.name(),
        "stream": true,
        "stream_options": {"include_usage": true},
    });
    // the model's own temperature comes in place of the page's (see crate::sampling)
    let own = app.sampling.of(&settings.model).temperature;
    if let Some(temperature) = own.or(settings.temperature) {
        body["temperature"] = json!(temperature);
    }
    if let Some(max) = settings.max_tokens.filter(|&max| max > 0) {
        body["max_completion_tokens"] = json!(max);
    }
    if tools.any() {
        body["tools"] = json!(tools.definitions());
        body["tool_choice"] = json!("auto");
    }
    Request {
        body,
        split: system_split(&memories.text, branch, from, &tool_system),
        from,
        start,
        tools,
        tool_system,
        pictures,
    }
}

/// What a turn makes room in the context with, between its rounds.
pub(super) struct Room<'a> {
    /// the model's context, in tokens; where its runner doesn't say, nothing is checked
    size: Option<u64>,
    /// the output limit set in Settings
    max_tokens: Option<u64>,
    measure: Measure,
    /// the turn's rounds of tool calls, whose older results may be cleared
    pub(super) rounds: Rounds,
    /// the shown branch, to the question: a summary written between rounds is kept on it. Not the
    /// messages that steered the turn once it had done something, which are among its own in the
    /// request
    pub(super) branch: &'a mut Vec<Message>,
    summarize: &'a mut Summarize,
    /// how many notes of its progress the turn has had written (progress.rs)
    notes: usize,
    /// what the model was told of how full the context is
    level: Level,
    /// the last round's room, which its thinking was held to
    last: Option<reasoning::Room>,
}

impl<'a> Room<'a> {
    /// That of a turn whose first `request` was made of `branch`.
    fn new(
        request: &Request,
        branch: &'a mut Vec<Message>,
        summarize: &'a mut Summarize,
        max_tokens: Option<u64>,
    ) -> Self {
        Room {
            size: summarize.size,
            max_tokens,
            measure: first_measure(request, branch, summarize),
            rounds: Rounds::of(request.own()),
            branch,
            summarize,
            notes: 0,
            level: Level::default(),
            last: None,
        }
    }
}

/// How a turn's first request is measured: as the page's meter counts the branch (with the
/// model's own count of the last reply, where it has one), and what the turn adds to it guessed.
fn first_measure(request: &Request, branch: &[Message], summarize: &Summarize) -> Measure {
    let mut measure = Measure::new();
    let sent = request.body["messages"]
        .as_array()
        .map_or(&[][..], Vec::as_slice);
    let total = guess_request(&request.body);
    let history = guess_sent_messages(&sent[..request.start.min(sent.len())]);
    let counted = tokens_used(
        branch,
        branch.len(),
        &summarize.system(),
        summarize.pictures,
    );
    measure.counted(counted + total.saturating_sub(history), total);
    measure
}

/// Makes room for the next round, with Settings' Auto-compaction on. Once the room gets short and
/// much of the context is the turn's own work, the model writes a note of it, to go on from.
/// Otherwise, or when that isn't enough, older tool results of the turn are cleared; the latest are
/// shortened when they alone don't fit; and the messages before the question are summarized when
/// the prompt still wouldn't leave the reply its reserve. Each shows as a step of the reply.
/// Answers whether the round fits.
async fn make_room(
    app: &Arc<App>,
    request: &mut Request,
    reply: &mut Reply,
    room: &mut Room<'_>,
    stop: &mut Stop,
) -> Result<bool, Stopped> {
    let Some(size) = room.size else {
        return Ok(true);
    };
    let (max, measure) = (room.max_tokens, room.measure);
    let used = measure.of(&request.body);
    if has_room(used, size, max) {
        return Ok(true);
    }
    if !room.summarize.auto {
        return Ok(fits(used, size, max));
    }

    // down to the low mark, so that the runner's prompt cache isn't broken again next round
    let low = low_mark(size, max);
    let enough = |body: &Value| measure.of(body) <= low;
    let span = tracing::info_span!("make room", nektar.cleared = Empty);
    let much = size / OWN_WORK;
    let noted = note_progress(app, request, reply, room, stop, much);
    let noted = noted.instrument(span.clone()).await?;
    if has_room(measure.of(&request.body), size, max) {
        return Ok(true);
    }
    let cleared = room.rounds.clear(&mut request.body, request.start, enough);
    span.record("nektar.cleared", cleared);
    if cleared > 0 {
        let step = CompactStep {
            results: Some(cleared),
            ..CompactStep::new(Compaction::Cleared, State::Ok)
        };
        reply.add_step(Step::Compact(&step));
    }
    if has_room(measure.of(&request.body), size, max) {
        return Ok(true);
    }

    if !fits(measure.of(&request.body), size, max) {
        let shortened = shorten_latest(&mut request.body, request.start, (size, low), measure);
        if shortened > 0 {
            let step = CompactStep {
                results: Some(shortened),
                ..CompactStep::new(Compaction::Shortened, State::Ok)
            };
            reply.add_step(Step::Compact(&step));
        }
        if has_room(measure.of(&request.body), size, max) {
            return Ok(true);
        }
    }

    if fits(measure.of(&request.body), size, max) {
        return Ok(true);
    }
    summarize_earlier(app, request, reply, room, stop)
        .instrument(span.clone())
        .await?;
    if fits(measure.of(&request.body), size, max) {
        return Ok(true);
    }
    if !noted {
        note_progress(app, request, reply, room, stop, 0)
            .instrument(span)
            .await?;
    }
    if !fits(measure.of(&request.body), size, max) {
        // the latest round alone is too much: it may have thought for most of the context
        forget_thoughts(&mut request.body, request.start, 0);
    }
    Ok(fits(measure.of(&request.body), size, max))
}

/// The note `asking` asks for, asked for again when the model called a tool instead.
async fn written_note(
    app: &Arc<App>,
    turn: &Turn,
    stop: &mut Stop,
    asking: Value,
) -> Result<String, Stopped> {
    let mut wrote = summary::written(app, turn, stop, &asking).await?;
    if let Some(again) = progress::ask_again(asking, &wrote) {
        wrote = summary::written(app, turn, stop, &again).await?;
    }
    let note = progress::note_of(&wrote).map(str::to_owned);
    note.ok_or_else(|| Stopped::Failed("the model called a tool instead".into()))
}

/// The turn's own work is much of the context when it takes this share of it.
const OWN_WORK: u64 = 4;

/// Has the model write a note of the turn's work before its latest round, which the request then
/// goes on from (progress.rs), when that takes the place of `least` tokens and of more than the
/// note may be. Answers whether it was asked for.
async fn note_progress(
    app: &Arc<App>,
    request: &mut Request,
    reply: &mut Reply,
    room: &mut Room<'_>,
    stop: &mut Stop,
    least: u64,
) -> Result<bool, Stopped> {
    let (Some(size), Some(latest)) = (room.size, progress::latest_round(request.own())) else {
        return Ok(false);
    };
    let least = least.max(progress::longest(size));
    if room.notes >= progress::MOST || progress::takes(request.own(), latest, room.measure) <= least
    {
        return Ok(false);
    }
    let places = (request.start, request.start + latest);
    let llama = app.runner_for(request.body["model"].as_str()).await == Runner::Llama;
    let Some(asking) = progress::asking(&request.body, places, size, room.measure, llama) else {
        return Ok(false);
    };
    room.notes += 1;
    let mut step = CompactStep::new(Compaction::Noted, State::Run);
    let at = reply.add_step(Step::Compact(&step));
    let turn = reply.turn.clone();
    let note = written_note(app, &turn, stop, asking).await;
    reply.phase(Phase::Reading);
    let stopped = match note {
        Ok(note) => {
            let own = progress::noted(&note, request.own(), latest);
            room.rounds
                .keep_latest(latest, progress::latest_round(&own).unwrap_or(0));
            if let Some(messages) = request.body["messages"].as_array_mut() {
                messages.truncate(request.start);
                messages.extend(own);
            }
            step.note = Some(note);
            step.state = State::Ok;
            None
        }
        Err(why) => step.failed(why),
    };
    reply.set_step(at, Step::Compact(&step));
    stopped.map_or(Ok(true), Err)
}

/// Summarizes the messages before the question, where there are any not summarized yet, and
/// rebuilds the request on the summary.
async fn summarize_earlier(
    app: &Arc<App>,
    request: &mut Request,
    reply: &mut Reply,
    room: &mut Room<'_>,
    stop: &mut Stop,
) -> Result<(), Stopped> {
    let Some(size) = room.size else {
        return Ok(());
    };
    let branch = &mut *room.branch;
    let Some(cut) = cut_for(branch, branch.len(), size, false, room.summarize.pictures) else {
        return Ok(());
    };
    let mut step = CompactStep::new(Compaction::Summarized, State::Run);
    let at = reply.add_step(Step::Compact(&step));
    let turn = reply.turn.clone();
    let summary = summary::write_summary(app, &turn, stop, branch, cut, room.summarize, size);
    let summary = summary.await;
    reply.phase(Phase::Reading);
    let stopped = match summary {
        Ok(summary) => {
            let conversation = reply.conversation.clone();
            summary::keep_summary(app, &turn, &conversation, &mut branch[cut], &summary).await;
            let memories = &mut room.summarize.memories;
            memories.renew(app, &conversation, &branch[cut].id).await;
            summarized_from(app, request, branch, cut, room.summarize).await;
            step.state = State::Ok;
            None
        }
        Err(why) => step.failed(why),
    };
    reply.set_step(at, Step::Compact(&step));
    stopped.map_or(Ok(()), Err)
}

impl CompactStep {
    fn new(how: Compaction, state: State) -> Self {
        CompactStep {
            how,
            results: None,
            note: None,
            state,
            err: None,
        }
    }

    /// What it was writing wasn't written, for `why`: answered when that ends the turn too.
    fn failed(&mut self, why: Stopped) -> Option<Stopped> {
        match why {
            Stopped::ByUser | Stopped::ToSteer => {
                self.state = State::Stopped;
                Some(why)
            }
            Stopped::Failed(why) | Stopped::Unavailable { why, .. } => {
                self.state = State::Err;
                self.err = Some(why);
                None
            }
        }
    }
}

/// Rebuilds the request on the summary kept at `from` of `branch`: the messages before the
/// turn's own are those from the summary on.
async fn summarized_from(
    app: &Arc<App>,
    request: &mut Request,
    branch: &[Message],
    from: usize,
    summarize: &Summarize,
) {
    let memories = &summarize.memories.text;
    let history = History {
        branch,
        from,
        pictures: request.pictures,
        prompt: &summarize.prompt,
        memories,
        tool_system: &request.tool_system,
    };
    let mut messages = sent_history(app, history, &request.tools.in_paths()).await;
    let start = messages.len();
    if let Some(sent) = request.body["messages"].as_array() {
        messages.extend_from_slice(&sent[request.start.min(sent.len())..]);
    }
    request.body["messages"] = json!(messages);
    request.split = system_split(memories, branch, from, &request.tool_system);
    request.start = start;
    request.from = from;
}

/// What the rounds have written so far, for the reply's stats.
pub(super) struct Written {
    clock: Clock,
    /// the last round streamed
    last: Round,
    /// the tokens written in all rounds, once the runner has said how many
    out_total: Option<u64>,
    /// the runner's count of the conversation, before the reply's own work
    first: First,
}

/// The runner's count of a reply's first round: of the conversation as it was sent, without what
/// the reply did since (`first` in its stats, for the context's meter).
#[derive(Clone, Copy)]
enum First {
    /// the reply's first round isn't counted yet
    Awaited,
    /// `prompt` tokens, sent from message `from` of the branch
    Counted { prompt: u64, from: usize },
    /// the first round had more than the conversation: the rounds before a message that steered
    /// the turn, which later turns are sent shorter
    Unknown,
    /// the reply went on from its own work, which the count has too: it isn't said
    GoingOn,
}

impl Written {
    /// Nothing written yet, the clock started, for a reply that follows on the turn's own rounds.
    pub(super) fn after_rounds() -> Self {
        Written {
            first: First::Unknown,
            ..Self::starting_now()
        }
    }

    /// Nothing written yet, the clock started.
    pub(super) fn starting_now() -> Self {
        Written {
            clock: Clock {
                start: Instant::now(),
                first: None,
                pieces: 0,
                load_s: None,
            },
            last: Round::default(),
            out_total: None,
            first: First::Awaited,
        }
    }

    /// The runner counted `prompt` tokens in a round's request, sent from message `from`.
    fn counted(&mut self, prompt: u64, from: usize) {
        if matches!(self.first, First::Awaited) {
            self.first = First::Counted { prompt, from };
        }
    }

    /// The stats of the reply written; `from`: where its request began in the branch.
    pub(super) fn stats(&self, from: usize) -> Value {
        let mut stats = stats(&self.last, &self.clock, self.out_total, from);
        match self.first {
            // a summary written since stands in for some of what was counted
            First::Counted { prompt, from: then } if then == from => {
                stats["first"] = json!(prompt);
            }
            First::GoingOn => {}
            _ => stats["first"] = Value::Null,
        }
        stats
    }
}

/// How a turn's rounds ended, when nothing stopped them.
enum Ended {
    /// the model answered, or had its rounds
    Done,
    /// the next round wouldn't fit in the context, and no room could be made for it
    Full,
    /// the model went on calling tools in the round it was asked to answer in
    Limit,
}

/// A round that called tools, as the model wrote it, so that the runner's cached prefix still
/// matches; the calls' results follow it. A call that can't be read goes without its arguments.
fn round_written(last: &Round, live: &[Call], round: usize) -> Value {
    let calls: Vec<Value> = live
        .iter()
        .enumerate()
        .map(|(i, c)| {
            json!({
                "id": call_id(c, round, i),
                "type": "function",
                "function": {"name": c.name, "arguments": sent_args(&c.args)},
            })
        })
        .collect();
    let mut said = json!({"role": "assistant", "content": last.text, "tool_calls": calls});
    if !last.reasoning.trim().is_empty() {
        said["reasoning_content"] = json!(last.reasoning);
    }
    said
}

/// Streams the reply round by round: after a round that calls tools, the calls are answered and
/// the model is asked again, until it calls none or has had its rounds: in the last it is asked
/// to answer (last_round.rs). Before each round, room is made for it in the context; when none
/// can be, the rounds end there.
async fn write_rounds(
    app: &Arc<App>,
    request: &mut Request,
    reply: &mut Reply,
    written: &mut Written,
    room: &mut Room<'_>,
    stop: &mut Stop,
) -> Result<Ended, Stopped> {
    if let Some(why) = stop.asked() {
        return Err(why);
    }
    // the model and the tools give way to a message sent now
    let mut now = stop.or_steered();
    let mut steers = Steers::default();
    // the rounds just before this one whose calls did nothing
    let mut idle = 0;
    let mut loops = 0;
    for round in 0.. {
        if !make_room(app, request, reply, room, stop).await? {
            return Ok(Ended::Full);
        }
        if matches!(now.asked(), Some(Stopped::ToSteer))
            && steers.take(app, request, reply, room, written).await
        {
            idle = 0;
            continue;
        }
        let last_round = last_round::is_last(round, request.tools.max_rounds(), idle);
        ready_round(request, room, last_round, &reply.turn);
        if !reply.reasoning().is_empty() && !reply.reasoning().ends_with("\n\n") {
            reply.add_reasoning("\n\n");
        }
        let guessed = guess_request(&request.body);
        let (body, split) = (&request.body, &request.split);
        tracing::Span::current().record("nektar.rounds", round + 1);
        let span = tracing::info_span!("round", nektar.round = round);
        let mut said = Round::default();
        let mark = reply.mark();
        let into = (&mut said, &mut written.clock);
        let streamed = stream_tries(app, (body, split), reply, mark, into, &mut now);
        match streamed.instrument(span).await {
            Ok(None) => written.last = said,
            Ok(Some(circles)) => {
                loops += 1;
                second_chance(loops, &circles, &said, &mut request.body, reply, mark).await?;
                continue;
            }
            Err(Stopped::ToSteer) => {
                // what it said stays; what it thought and the calls it was writing don't
                if !said.text.trim().is_empty() {
                    let said = json!({"role": "assistant", "content": said.text});
                    push_message(&mut request.body, said);
                }
                written.last = said;
                if steers.take(app, request, reply, room, written).await {
                    reply.phase(Phase::Reading);
                    idle = 0;
                    continue;
                }
                // taken out of the queue as it was sent: only the stop is left of it
                return Err(Stopped::ByUser);
            }
            Err(why) => return Err(why),
        }
        if let Some(usage) = &written.last.usage {
            let wrote = usage["completion_tokens"].as_u64().unwrap_or(0);
            *written.out_total.get_or_insert(0) += wrote;
            if let Some(prompt) = usage["prompt_tokens"].as_u64() {
                reply.turn.now_has(prompt + wrote);
                room.measure.counted(prompt, guessed);
                written.counted(prompt, request.from);
            }
        }
        reply.save().await;
        let last = &written.last;
        let live = last.live_calls();
        if live.is_empty() || !request.tools.any() {
            break;
        }
        if last_round {
            return Ok(Ended::Limit);
        }
        let said = round_written(last, &live, round);
        push_message(&mut request.body, said);
        let called = Called {
            live: &live,
            round,
            cut_off: last.finish.as_deref() == Some("length"),
        };
        // (a call that can't be read isn't sent again as it was written)
        if (0..live.len()).all(|i| called.unread(i).is_none()) {
            room.measure
                .counted_with_reply(last.usage.as_ref(), &request.body);
        }
        let answered = answer_calls(app, request, reply, room, called, &mut now).await?;
        steers.skipped += answered.left_out;
        idle = if answered.idle == live.len() {
            idle + 1
        } else {
            0
        };
        reply.end_round();
        if !reply.content().is_empty() && !reply.content().ends_with('\n') {
            reply.add_content("\n\n");
        }
        if steers.take(app, request, reply, room, written).await {
            idle = 0;
        }
        reply.phase(Phase::Reading);
    }
    Ok(Ended::Done)
}

impl Round {
    /// Its tool calls, but for pieces of one without a name.
    fn live_calls(&self) -> Vec<Call> {
        let named = self.calls.iter().filter(|c| !c.name.is_empty());
        named.cloned().collect()
    }
}

/// Takes back a round, begun at `mark`, that went round in circles, and tells the model: all of
/// it when it was still thinking, and of a text all but the lines' first time, which the model
/// goes on from. The turn ends there instead when it isn't its first of `loops`, or the round's
/// text is being read aloud.
async fn second_chance(
    loops: u32,
    circles: &Circles,
    said: &Round,
    body: &mut Value,
    reply: &mut Reply,
    mark: Mark,
) -> Result<(), Stopped> {
    tracing::Span::current().record("nektar.loops", loops);
    if loops > 1 || !reply.can_cut_back(mark) {
        return Err(Stopped::Failed(circles.why()));
    }
    if circles.in_text {
        reply.cut_text_back(mark, circles.first);
        if !reply.content().ends_with("\n\n") {
            reply.add_content("\n");
        }
        let kept = said.text[..circles.first].trim_end();
        push_message(body, json!({"role": "assistant", "content": kept}));
    } else {
        reply.cut_back(mark);
    }
    circles::tell(body);
    reply.phase(Phase::Reading);
    reply.save().await;
    Ok(())
}

/// Readies the request for its next round: the `last` is for answering, and in the others the
/// model is told how full the context is, when that has passed another point.
fn ready_round(request: &mut Request, room: &mut Room<'_>, last: bool, turn: &Turn) {
    let (body, start) = (&mut request.body, request.start);
    last_round::set(body, start, last);
    if let Some(size) = room.size.filter(|_| !last) {
        let used = room.measure.of(body);
        room.level
            .tell(body, start, (used, size), room.summarize.auto);
    }
    say_room(body, room, last);
    turn.now_has(room.measure.of(body));
}

/// Says in the request what its round may write: the chat request holds the thinking to it
/// (reasoning.rs). The `last` round has less to think about.
fn say_room(body: &mut Value, room: &mut Room<'_>, last: bool) {
    let Some(size) = room.size else {
        return;
    };
    let left = size.saturating_sub(room.measure.of(body));
    let reserve = answer_reserve(left, room.max_tokens);
    let round_room = reasoning::Room {
        room: left,
        reserve: if last {
            last_round::reserve(left, reserve)
        } else {
            reserve
        },
    };
    body["reasoning_room"] = json!(round_room);
    room.last = Some(round_room);
}

/// The tool calls of a round.
struct Called<'a> {
    live: &'a [Call],
    round: usize,
    /// the round's output reached its limit, so the last of them may be cut off
    cut_off: bool,
}

impl Called<'_> {
    /// Why call `i` can't be read, if it can't.
    fn unread(&self, i: usize) -> Option<Unread> {
        unread::unread(&self.live[i], self.cut_off && i + 1 == self.live.len())
    }
}

/// How a round's calls were answered.
#[derive(Default)]
struct Answered {
    /// how many were left out, for a message that steers the reply
    left_out: usize,
    /// how many did nothing: they couldn't be read, or were past their tool's limit
    idle: usize,
}

/// Answers a round's calls, each with a result after the round in the request. Before each, a
/// message that steers the reply is looked for: it is read before any more is done, so the rest
/// are left out. So are those after a call that a message sent now cut short. A call that can't
/// be read is answered with why, and not run (unread.rs). Pages opened next to each other are
/// fetched side by side, and count as one call here: a message waits for all of them.
async fn answer_calls(
    app: &Arc<App>,
    request: &mut Request,
    reply: &mut Reply,
    room: &mut Room<'_>,
    called: Called<'_>,
    stop: &mut Stop,
) -> Result<Answered, Stopped> {
    let Called { live, round, .. } = called;
    let (body, tools) = (&mut request.body, &mut request.tools);
    room.rounds.begin();
    let mut answered = Answered::default();
    let mut run: Vec<Call> = Vec::new();
    let mut cut_short = false;
    let unread = |i: usize| called.unread(i);
    let mut next = 0;
    while let Some(call) = live.get(next) {
        let skipped = cut_short || answered.left_out > 0 || steer::waits(app, reply).await;
        let why = unread(next).filter(|_| !skipped);
        let ran = !skipped && why.is_none();
        // the call did nothing, being past its tool's limit: only one answered alone is
        let mut past = false;
        let results = if skipped {
            answered.left_out += 1;
            vec![steer::NOT_RUN.to_owned()]
        } else if let Some(why) = why {
            answered.idle += 1;
            vec![refused_call(call, &why, reply)]
        } else {
            let read = (next..live.len()).take_while(|&i| unread(i).is_none());
            let opens = tools.opens(&live[next..next + read.count()]);
            let calls = &live[next..next + opens.max(1)];
            run.extend_from_slice(calls);
            let (results, ended) = if opens > 0 {
                traced_opens(tools, app, calls, reply, stop).await
            } else {
                let result = traced_call(tools, app, call, reply, stop).await;
                past = reply.was_past_limit();
                match result {
                    Ok(result) => (vec![Some(result)], None),
                    Err(why) => (vec![None], Some(why)),
                }
            };
            match ended {
                Some(Stopped::ToSteer) => cut_short = true,
                Some(why) => return Err(why),
                None => {}
            }
            let interrupted = || steer::interrupted(&call.name);
            let results = results.into_iter();
            results.map(|r| r.unwrap_or_else(interrupted)).collect()
        };
        for result in results {
            let call = &live[next];
            let id = call_id(call, round, next);
            let answer =
                json!({"role": "tool", "tool_call_id": id, "name": call.name, "content": result});
            let at = push_message(body, answer) - request.start;
            if ran {
                room.rounds.result(at, &call.name, &call.args);
                answered.idle += usize::from(past);
            }
            next += 1;
        }
    }
    if let Some(shown) = tools.round_done(&run, request.pictures) {
        let at = push_message(body, shown) - request.start;
        room.rounds.pictures(at);
    }
    Ok(answered)
}

/// Answers a call that can't be read, in a span as a call that ran has.
fn refused_call(call: &Call, why: &Unread, reply: &mut Reply) -> String {
    let span = tracing::info_span!(
        "tool call",
        otel.name = format!("execute_tool {}", call.name).as_str(),
        gen_ai.operation.name = "execute_tool",
        gen_ai.tool.name = call.name.as_str(),
        nektar.outcome = UNREADABLE,
    );
    metrics::tool(&call.name, UNREADABLE, Duration::ZERO);
    span.in_scope(|| unread::refuse(call, why, reply))
}

/// How telemetry has a call that couldn't be read.
const UNREADABLE: &str = "unreadable";

/// What the reply's stats say of its reasoning, the level `asked` for clamped as the chat
/// request clamped it: the model's caps are known once it has answered.
async fn reasoning_used(
    app: &App,
    model: &str,
    asked: Effort,
    last: Option<reasoning::Room>,
    reply: &Reply,
) -> Option<Value> {
    let runner = app.runners.runner_for(Some(model)).await;
    let caps = reasoning::caps_of(app, runner, model, true).await;
    let used = reasoning::used(asked, &caps, runner);
    let thinking = match last {
        Some(room) if runner == Runner::Llama => reasoning::thinking(used, &caps, room),
        _ => reasoning::Thinking::Free,
    };
    // llama.cpp writes the closing line where the budget ends the thinking
    let cut = reply.reasoning().contains(reasoning::CLOSING_LINE);
    reasoning::stats(asked, used, &caps, thinking, cut)
}

/// Ends the reply: how it finished, its stats, and a last save; then tells telemetry.
async fn finish(
    reply: &mut Reply,
    outcome: Result<Ended, Stopped>,
    written: &Written,
    request: &Request,
    reasoning: Option<Value>,
) {
    // a reply written whole is read to its end; one stopped or failed, no further
    match (&outcome, reply.speech.take()) {
        (Ok(_), Some(speech)) => speech.end(),
        (_, speech) => drop(speech),
    }
    let finish = match outcome {
        Ok(Ended::Done) => written.last.finish.clone(),
        // the page says what to do: summarize, or start a new chat
        Ok(Ended::Full) => Some("full".into()),
        // calls that weren't run: what is left to do is still to be done
        Ok(Ended::Limit) => Some("limit".into()),
        Err(Stopped::ByUser | Stopped::ToSteer) => Some("aborted".into()),
        Err(Stopped::Failed(why) | Stopped::Unavailable { why, .. }) => {
            let error = json!(format!("Error: {why}"));
            reply.message.body.insert("error".into(), error);
            Some("error".into())
        }
    };
    let finish = finish.unwrap_or_else(|| "incomplete".into());
    reply.message.body.insert("finish".into(), json!(finish));
    let mut stats = written.stats(request.from);
    if let Some(reasoning) = reasoning {
        stats["reasoning"] = reasoning;
    }
    reply.message.body.insert("stats".into(), stats);
    reply.save().await;
    let model = request.body["model"].as_str().unwrap_or_default();
    let runner = reply.app.runners.runner_for(Some(model)).await;
    let retries = reply.turn.retries.load(Ordering::Relaxed);
    if retries > 0 {
        tracing::Span::current().record("nektar.retries", retries);
    }
    trace_turn(model, runner, &reply.message.body);
}

/// Tells telemetry how the turn went, from the reply's finish and stats: its span, and the
/// turns' metrics.
fn trace_turn(model: &str, runner: Runner, reply: &serde_json::Map<String, Value>) {
    let span = tracing::Span::current();
    let finish = reply.get("finish").and_then(Value::as_str).unwrap_or("");
    let outcome = match finish {
        "aborted" => "stopped",
        "error" => "failed",
        _ => "done",
    };
    span.record("nektar.runner", runner.id());
    span.record("nektar.finish", finish);
    span.record("nektar.outcome", outcome);
    if outcome == "failed" {
        crate::telemetry::fail(&span, "the reply failed");
    }
    let stats = reply.get("stats");
    let stat = |key: &str| stats.and_then(|s| s[key].as_f64());
    let took = stat("took").map_or(Duration::ZERO, Duration::from_secs_f64);
    metrics::turn(model, runner.id(), outcome, took, stat("ttft"), stat("tps"));
}

/// A tool call answered, in its span: the tool's name and how it ended, and for one that opens a
/// page, the page's host.
async fn traced_call(
    tools: &mut Tools,
    app: &Arc<App>,
    call: &Call,
    reply: &mut Reply,
    stop: &mut Stop,
) -> Result<String, Stopped> {
    let span = call_span(call);
    let started = Instant::now();
    let result = tools
        .call(app, call, reply, stop)
        .instrument(span.clone())
        .await;
    call_ended(&span, call, result.as_ref().err(), started.elapsed());
    result
}

/// Calls that open pages answered side by side, each in its span as [`traced_call`]'s: what the
/// model is given of each, none for those the user ended, and why they did.
async fn traced_opens(
    tools: &Tools,
    app: &Arc<App>,
    calls: &[Call],
    reply: &mut Reply,
    stop: &mut Stop,
) -> (Vec<Option<String>>, Option<Stopped>) {
    let spanned: Vec<(&Call, Span)> = calls.iter().map(|call| (call, call_span(call))).collect();
    let (opened, ended) = tools.open(app, &spanned, reply, stop).await;
    let results = spanned.iter().zip(opened).map(|((call, span), opened)| {
        let why = ended.as_ref().filter(|_| opened.answer.is_none());
        call_ended(span, call, why, opened.took);
        opened.answer
    });
    (results.collect(), ended)
}

/// The span of a tool call: the tool's name, and for one that opens a page, the page's host.
fn call_span(call: &Call) -> Span {
    let span = tracing::info_span!(
        "tool call",
        otel.name = format!("execute_tool {}", call.name).as_str(),
        gen_ai.operation.name = "execute_tool",
        gen_ai.tool.name = call.name.as_str(),
        server.address = Empty,
        nektar.outcome = Empty,
    );
    if let Some(host) = host_of(&call.args) {
        span.record("server.address", host.as_str());
    }
    span
}

/// Tells telemetry how a call ended, after `took`: `why` it was, when it has no answer.
fn call_ended(span: &Span, call: &Call, why: Option<&Stopped>, took: Duration) {
    let outcome = match why {
        None => "ok",
        Some(Stopped::ByUser) => "stopped",
        Some(Stopped::ToSteer) => "steered",
        Some(Stopped::Failed(_) | Stopped::Unavailable { .. }) => "failed",
    };
    span.record("nektar.outcome", outcome);
    if outcome == "failed" {
        crate::telemetry::fail(span, "the tool call failed");
    }
    metrics::tool(&call.name, outcome, took);
}

/// The host of the page a tool call's arguments name, if they name one: `url`, as `open` and
/// `download` have it. Only the host: the rest may say what the chat is about.
fn host_of(args: &str) -> Option<String> {
    let args: Value = serde_json::from_str(args).ok()?;
    let url = reqwest::Url::parse(args.get("url")?.as_str()?).ok()?;
    url.host_str().map(str::to_owned)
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
    /// the level the conversation asks its model to reason at; the chat request clamps it to
    /// what the model can do
    pub reasoning: Effort,
    /// what steers the reply suggestions, when the conversation's prompt has the model suggest
    /// replies
    pub suggest: Option<String>,
    pub summarize: Summarize,
    /// the sandbox the model may run code in
    pub sandboxed: Option<Sandboxed>,
    /// Settings' "Workflow runs in one answer"
    pub image_runs: usize,
    /// Settings' rounds of searches and pages in one answer
    pub web_rounds: usize,
    /// Settings' image search
    pub image_search: ImageSearching,
    /// the voice the reply is read aloud in, as it's written, when its conversation asks
    pub speak: Option<crate::speech::Voice>,
}

/// Too full a context leaves the reply no room: the older messages are summarized first, unless
/// Settings turned that off.
async fn compact_first(
    app: &Arc<App>,
    turn: &Turn,
    stop: &mut Stop,
    branch: &mut [Message],
    summarize: &mut summary::Summarize,
    reply: &mut Reply,
) {
    let Some(size) = summarize.size.filter(|_| summarize.auto) else {
        return;
    };
    let end = branch.len();
    let used = tokens_used(branch, end, &summarize.system(), summarize.pictures) as f64;
    let cut = (used > COMPACT_AT * size as f64)
        .then(|| cut_for(branch, end, size, false, summarize.pictures))
        .flatten();
    let Some(cut) = cut else {
        return;
    };
    match summary::write_summary(app, turn, stop, branch, cut, summarize, size).await {
        Ok(summary) => {
            let message = &mut branch[cut];
            summary::keep_summary(app, turn, &reply.conversation, message, &summary).await;
            let memories = &mut summarize.memories;
            memories.renew(app, &reply.conversation, &message.id).await;
        }
        Err(Stopped::ByUser | Stopped::ToSteer) => {}
        Err(Stopped::Failed(why) | Stopped::Unavailable { why, .. }) => reply.set(
            "error",
            json!(format!("Couldn't summarize the earlier messages: {why}")),
        ),
    }
}

/// Opens the speech session the reply is read into as it's written, and tells the page where its
/// audio is; or, when Kokoro is off or has stopped, why there is none.
fn read_aloud(
    app: &Arc<App>,
    turn: &Turn,
    voice: crate::speech::Voice,
) -> Option<crate::speech::Feed> {
    // a page's own session: it has no app's key
    match crate::speech::begin(app, voice, None) {
        Ok((id, feed)) => {
            turn.emit(TurnEvent::Speech {
                id: Some(&id),
                error: None,
            });
            Some(feed)
        }
        Err(why) => {
            turn.emit(TurnEvent::Speech {
                id: None,
                error: Some(&why),
            });
            None
        }
    }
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

/// What the stats are made of, as the reply is written.
struct Clock {
    /// when the prompt was sent
    start: Instant,
    first: Option<Instant>,
    /// pieces of text, which stand in for tokens when no usage comes
    pieces: u64,
    load_s: Option<f64>,
}

fn call_id(call: &Call, round: usize, i: usize) -> String {
    if call.id.is_empty() {
        format!("call_{round}_{i}")
    } else {
        call.id.clone()
    }
}

/// Adds a message to the request; answers where it is.
pub(super) fn push_message(body: &mut Value, message: Value) -> usize {
    match body["messages"].as_array_mut() {
        Some(messages) => {
            messages.push(message);
            messages.len() - 1
        }
        None => 0,
    }
}

/// One round, begun at `mark` in the reply and tried again when it fails for now (again.rs): what
/// the try before wrote is taken back first. When its tries are used, or its text is being read
/// aloud, what it wrote stays and the round ends there.
async fn stream_tries(
    app: &Arc<App>,
    (body, split): (&Value, &Value),
    reply: &mut Reply,
    mark: Mark,
    (round, clock): (&mut Round, &mut Clock),
    stop: &mut Stop,
) -> Result<Option<Circles>, Stopped> {
    let mut tries = Tries::default();
    let (first, pieces) = (clock.first, clock.pieces);
    loop {
        let failed = match stream_round(app, body, split, reply, (round, clock), stop).await {
            Err(failed) if reply.can_cut_back(mark) => failed,
            ended => return ended,
        };
        let wait = tries.next(failed, &app.config.retry_waits)?;
        reply.cut_back(mark);
        *round = Round::default();
        (clock.first, clock.pieces) = (first, pieces);
        again::wait(&reply.turn, wait, stop).await?;
        reply.phase(Phase::Reading);
    }
}

/// One round: the request sent, and its reply streamed into the turn's, and `into` the round and
/// its clock, as far as it comes. `split`: what the request's system message holds, for the
/// Monitor. A model going round in circles is left there, and what it repeated answered.
async fn stream_round(
    app: &Arc<App>,
    body: &Value,
    split: &Value,
    reply: &mut Reply,
    (round, clock): (&mut Round, &mut Clock),
    stop: &mut Stop,
) -> Result<Option<Circles>, Stopped> {
    let own = Own {
        aside: false,
        split: Some(split.clone()),
    };
    let mut answer = Answer::to(app, body, own, stop).await?;
    while let Some(said) = answer.next(stop).await? {
        match said {
            Said::Load(Load::Waiting) => reply.phase(Phase::Waiting),
            Said::Load(Load::Loading) => reply.phase(Phase::Loading),
            Said::Load(Load::Loaded { load_s }) => {
                reply.phase(Phase::Reading);
                clock.load_s = Some(load_s);
            }
            Said::Chunk(chunk) => {
                let circles = read_chunk(&chunk, round, reply, clock);
                if let Some(circles) = circles.filter(|circles| !circles.asked_for(body)) {
                    return Ok(Some(circles));
                }
            }
        }
        reply.save_in_time().await;
    }
    Ok(None)
}

/// One of the runner's events, into the round and the reply; the lines it repeats, when the model
/// is going round in circles.
fn read_chunk(
    chunk: &Value,
    round: &mut Round,
    reply: &mut Reply,
    clock: &mut Clock,
) -> Option<Circles> {
    if let Some(usage) = chunk.get("usage").filter(|u| u.is_object()) {
        round.usage = Some(usage.clone());
    }
    if let Some(timings) = chunk.get("timings").filter(|t| t.is_object()) {
        round.timings = Some(timings.clone());
    }
    let choice = chunk["choices"].get(0)?;
    let mut circles = None;
    let delta = &choice["delta"];
    let calls = delta["tool_calls"]
        .as_array()
        .filter(|calls| !calls.is_empty());
    if calls.is_some() {
        // its calls' arguments: a picture's prompt may take the model a while to write
        reply.phase(Phase::Calling);
    }
    for call in calls.into_iter().flatten() {
        let Some(i) = call_place(call, round.calls.len()) else {
            continue;
        };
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
        circles = circles::seen(&round.reasoning, reasoning, false);
        reply.add_reasoning(reasoning);
        if reply.turn.phase_now() != Some(Phase::Writing) {
            reply.phase(Phase::Thinking);
        }
    }
    if let Some(text) = delta["content"].as_str().filter(|t| !t.is_empty()) {
        clock.first.get_or_insert_with(Instant::now);
        clock.pieces += 1;
        round.text.push_str(text);
        if circles.is_none() {
            circles = circles::seen(&round.text, text, true);
        }
        reply.add_content(text);
        reply.phase(Phase::Writing);
    }
    if let Some(finish) = choice["finish_reason"].as_str() {
        round.finish = Some(finish.to_owned());
    }
    circles
}

/// The most tool calls one answer of the model's holds: a piece of a call numbered past it is
/// dropped, as the calls are a list as long as the highest number.
const MOST_CALLS: usize = 64;

/// Where a piece of a tool call goes among the `so_far` calls of its answer: where the runner's
/// `index` says, or after the last when it gives none. None past [`MOST_CALLS`].
fn call_place(call: &Value, so_far: usize) -> Option<usize> {
    let place = match call["index"].as_u64() {
        Some(index) => usize::try_from(index).ok()?,
        None => so_far,
    };
    (place < MOST_CALLS).then_some(place)
}

/// The reply's stats, as the page made them: tokens, speeds, the time to the first token and
/// the load, and where the request began (`from`). `out` is what all rounds wrote, and `last` what
/// the last did: its prompt holds the rest.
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
        .or(match ttft {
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
        "last": usage.and_then(|u| u["completion_tokens"].as_u64()),
        "out": out,
        "approx": out_total.is_none() && clock.pieces > 0,
        "ttft": ttft,
        "load": clock.load_s,
        "pps": pps,
        "tps": tps,
        "from": from,
        "took": (done - clock.start).as_secs_f64(),
    })
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::{MOST_CALLS, call_place};

    #[test]
    fn a_tool_call_goes_where_its_number_says_within_reason() {
        assert_eq!(call_place(&json!({"index": 0}), 0), Some(0));
        assert_eq!(call_place(&json!({"index": 2}), 1), Some(2));
        // a runner that doesn't number its calls: each piece is a call of its own
        assert_eq!(call_place(&json!({"id": "a"}), 3), Some(3));
        // a number no answer has would make a list that long
        assert_eq!(call_place(&json!({"index": MOST_CALLS}), 0), None);
        assert_eq!(call_place(&json!({"index": u64::MAX}), 0), None);
        assert_eq!(call_place(&json!({}), MOST_CALLS), None);
    }
}
