//! An earlier reply as later turns send it again: its rounds in the order they happened, each what
//! the model said and the calls it made, then the calls' results, and its answer after them. So
//! the model sees why it did each thing, in the shape its rounds had while it wrote them (`run.rs`).
//!
//! The results are shortened: a run's code and output are cut, a page is its title and links, and
//! what was read is only named. The reply said what mattered of them, and the model can call the
//! tool again. Its thinking isn't sent.
//!
//! A reply that goes on (going_on.rs) is sent the same way in its own turn, but as whole as its
//! steps have it, and with what the model thought before each round ([`Telling::Whole`]).
//!
//! A reply saved before round ends were kept, or whose text was edited since, has its steps in
//! order, one call to a message, and then its text.

use serde_json::{Value, json};

use super::progress::note_on;
use super::request::{
    CLONE_TOOL, DOWNLOAD_TOOL, IMAGE_TOOL, INSTALL_TOOL, InPaths, MAP_TOOL, QUEUED, RUN_TOOL,
    SKILL_FILE_TOOL, Sizes, count_pictures, cut, field_text, list, made_pictures, picture_label,
    size_text,
};
use super::steps::{
    CloneStep, DocumentAction, DocumentStep, DownloadStep, ImageSearchStep, ImageStep, InstallStep,
    MapStep, ReadStep, RoundEnd, RunStep, State, Step, WebKind, WebStep, steps_of,
};
use super::tools::{
    FIND_TOOL, PROPOSE_TOOL, READ_TOOL, VIEW_TOOL, earlier_memory, earlier_proposal,
    earlier_training, earlier_view, found_then, place_line,
};
use crate::store::Message;
use crate::web::markdown_link;

/// The most of an earlier run's code, and of its output and errors, sent again with the
/// conversation, in characters.
const EARLIER_CODE: usize = 4000;
const EARLIER_OUTPUT: usize = 1500;

/// What the model is told of a step the user stopped before it ended.
const STOPPED: &str = "The user stopped it.";

/// A step of an earlier reply, as the call it was and what the model is told of it.
struct Told {
    /// its place among the reply's steps
    at: usize,
    tool: &'static str,
    args: Value,
    note: String,
}

/// How much is told of a reply's work.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Telling {
    /// to a later turn: shortened, without what the model thought
    Short,
    /// to the reply's own turn as it goes on: the code whole, and as much of its output as a run's
    /// result has, in characters
    Whole { output: usize },
}

impl Telling {
    /// How many of reply `m`'s rounds aren't told at all: those its own turn has a note of
    /// (progress.rs).
    fn left_out(self, m: &Message, ends: &[RoundEnd]) -> usize {
        match self {
            Telling::Short => 0,
            Telling::Whole { .. } => note_on(m, ends).map_or(0, |(_, rounds)| rounds),
        }
    }
}

/// An earlier reply's work, and what it said after it.
pub(super) struct Replayed {
    /// its calls, with what it said before them, and their results
    pub(super) work: Vec<Value>,
    /// what it said last: its answer, or nothing when it stopped among its calls
    pub(super) answer: String,
    /// what it thought before that
    pub(super) thought: String,
}

/// What reply `m` did and said, as later turns send it; `key` names its calls.
pub(super) fn replayed(m: &Message, key: &str, in_paths: &InPaths, sizes: &Sizes) -> Replayed {
    replayed_as(m, key, in_paths, sizes, Telling::Short)
}

/// What reply `m` did and said, told as `telling` says; `key` names its calls.
pub(super) fn replayed_as(
    m: &Message,
    key: &str,
    in_paths: &InPaths,
    sizes: &Sizes,
    telling: Telling,
) -> Replayed {
    let mut told = told_steps(m, in_paths, sizes, telling)
        .into_iter()
        .peekable();
    let mut work = Vec::new();
    let reasoning = field_text(m, "reasoning");
    let ends = round_ends(m);
    if ends.is_empty() {
        for step in told {
            add_round(&mut work, Before::default(), key, &[step]);
        }
        let answer = m.content.clone();
        return Replayed {
            work,
            answer,
            thought: reasoning.to_owned(),
        };
    }
    // what was said and thought and not yet sent: of a round none of whose steps are told, it
    // goes with what was said next, as chat templates expect no two answers in a row
    let mut before = Before::default();
    let (mut text_from, mut thought_from) = (0, 0);
    let (noted, ends) = ends.split_at(telling.left_out(m, &ends));
    if let Some(end) = noted.last() {
        while told.next_if(|step| step.at < end.steps).is_some() {}
        (text_from, thought_from) = (end.content, end.reasoning);
    }
    for end in ends {
        say(&mut before.said, m.content[text_from..end.content].trim());
        if telling != Telling::Short {
            let thought = reasoning[thought_from..end.reasoning].trim();
            say(&mut before.thought, thought);
        }
        (text_from, thought_from) = (end.content, end.reasoning);
        let steps: Vec<Told> =
            std::iter::from_fn(|| told.next_if(|step| step.at < end.steps)).collect();
        if !steps.is_empty() {
            add_round(&mut work, std::mem::take(&mut before), key, &steps);
        }
    }
    say(&mut before.said, m.content[text_from..].trim_start());
    say(&mut before.thought, reasoning[thought_from..].trim());
    let rest: Vec<Told> = told.collect();
    if !rest.is_empty() {
        // stopped among the calls of its last round
        if telling == Telling::Short {
            before.thought.clear();
        }
        add_round(&mut work, std::mem::take(&mut before), key, &rest);
    }
    Replayed {
        work,
        answer: before.said,
        thought: before.thought,
    }
}

/// What the model said and thought before a round's calls.
#[derive(Default)]
struct Before {
    said: String,
    thought: String,
}

/// What a reply's calls add to what is sent, for guessing its size; empty when they add nothing.
pub fn calls_text(m: &Message) -> String {
    told_steps(m, &InPaths::new(), &Sizes::new(), Telling::Short)
        .into_iter()
        .map(|step| step.args.to_string() + &step.note)
        .collect()
}

/// Adds `more` to what was `said`, as a paragraph of its own.
fn say(said: &mut String, more: &str) {
    if !said.is_empty() && !more.is_empty() {
        said.push_str("\n\n");
    }
    said.push_str(more);
}

/// Adds a round: what the model said with its calls, and then their results.
fn add_round(work: &mut Vec<Value>, before: Before, key: &str, steps: &[Told]) {
    // not as a turn names the calls its runner gave no id (`call_id` in run.rs)
    let id = |step: &Told| format!("call_step_{key}_{}", step.at);
    let calls: Vec<Value> = steps
        .iter()
        .map(|step| {
            json!({
                "id": id(step), "type": "function",
                "function": {"name": step.tool, "arguments": step.args.to_string()},
            })
        })
        .collect();
    let mut said = json!({"role": "assistant", "content": before.said, "tool_calls": calls});
    if !before.thought.is_empty() {
        said["reasoning_content"] = json!(before.thought);
    }
    work.push(said);
    work.extend(steps.iter().map(|step| {
        json!({
            "role": "tool", "tool_call_id": id(step), "name": step.tool, "content": step.note,
        })
    }));
}

/// Where the reply's rounds ended, its text and reasoning counted in bytes here. None when one
/// doesn't fit the reply as it is, as `fittingEnds` has it on the page (turn-work.ts).
pub(super) fn round_ends(m: &Message) -> Vec<RoundEnd> {
    let kept = m.body.get("rounds").cloned().unwrap_or_default();
    let ends: Vec<RoundEnd> = serde_json::from_value(kept).unwrap_or_default();
    let steps = list(m, "steps").len();
    in_bytes(&m.content, field_text(m, "reasoning"), steps, ends).unwrap_or_default()
}

/// Round ends counted in UTF-16 units, counted in bytes of `text` and `reasoning`; none when they
/// aren't in order, go past those or the reply's `steps`, or fall inside a character.
fn in_bytes(
    text: &str,
    reasoning: &str,
    steps: usize,
    ends: Vec<RoundEnd>,
) -> Option<Vec<RoundEnd>> {
    let (mut text, mut reasoning) = (Counted::new(text), Counted::new(reasoning));
    let mut before = 0;
    ends.into_iter()
        .map(|end| {
            let fits = (before..=steps).contains(&end.steps);
            before = end.steps;
            fits.then_some(RoundEnd {
                reasoning: reasoning.bytes_at(end.reasoning)?,
                content: text.bytes_at(end.content)?,
                steps: end.steps,
            })
        })
        .collect()
}

/// A text counted from its start in UTF-16 units and in bytes.
struct Counted<'a> {
    chars: std::str::Chars<'a>,
    units: usize,
    bytes: usize,
}

impl<'a> Counted<'a> {
    fn new(text: &'a str) -> Self {
        Counted {
            chars: text.chars(),
            units: 0,
            bytes: 0,
        }
    }

    /// Where `units` UTF-16 units end, in bytes; none when that is before what was counted, past
    /// the end or inside a character.
    fn bytes_at(&mut self, units: usize) -> Option<usize> {
        while self.units < units {
            let c = self.chars.next()?;
            self.units += c.len_utf16();
            self.bytes += c.len_utf8();
        }
        (self.units == units).then_some(self.bytes)
    }
}

/// The steps of reply `m` that the model is told of, in order.
fn told_steps(m: &Message, in_paths: &InPaths, sizes: &Sizes, telling: Telling) -> Vec<Told> {
    steps_of(&m.body)
        .iter()
        .enumerate()
        .filter_map(|(at, step)| {
            let (tool, (args, note)) = told(m, step, in_paths, sizes, telling)?;
            Some(Told {
                at,
                tool,
                args,
                note,
            })
        })
        .collect()
}

/// `step` of reply `m` as its call, the tool and its arguments, and a note of how it went. None
/// for one that never ended, and for those that aren't told: pictures that weren't made, proposals
/// refused, calls that couldn't be read, and the room made in the context.
fn told(
    m: &Message,
    step: &Step,
    in_paths: &InPaths,
    sizes: &Sizes,
    telling: Telling,
) -> Option<(&'static str, (Value, String))> {
    let state = step.state();
    match step {
        Step::Image(s) if state == State::Ok || step.is_background() => {
            return Some((IMAGE_TOOL, image(m, s, sizes)));
        }
        // the reply's own turn is to know that it tried
        Step::Image(s) if telling != Telling::Short => return Some((IMAGE_TOOL, not_made(s))),
        Step::Training(s) if state == State::Ok || telling != Telling::Short => {
            return Some(earlier_training(s));
        }
        _ if state == State::Run => return None,
        _ => {}
    }
    Some(match step {
        Step::Proposal(s) if state == State::Ok => (PROPOSE_TOOL, earlier_proposal(s)),
        Step::Web(s) if s.kind == WebKind::Search => ("search", search(m, s, telling)),
        Step::Web(s) => ("open", open(m, s, telling)),
        Step::ImageSearch(s) => ("search", image_search(s)),
        Step::Map(s) => (MAP_TOOL, map(s)),
        Step::Clone(s) => (CLONE_TOOL, clone(s, in_paths)),
        Step::Install(s) => (INSTALL_TOOL, install(s, in_paths)),
        Step::Download(s) => (DOWNLOAD_TOOL, download(m, s, in_paths)),
        Step::Run(s) => (RUN_TOOL, run(s, telling)),
        Step::View(s) => (VIEW_TOOL, earlier_view(s)),
        Step::Read(s) => (SKILL_FILE_TOOL, read_file(s)),
        Step::Document(s) if s.action == DocumentAction::Find => (FIND_TOOL, find_documents(s)),
        Step::Document(s) => (READ_TOOL, read_document(s)),
        Step::Memory(s) => earlier_memory(s),
        Step::Image(_)
        | Step::Proposal(_)
        | Step::Training(_)
        | Step::Compact(_)
        | Step::Unread(_)
        | Step::Unknown(_) => return None,
    })
}

/// What a step that failed, or that the user stopped, is told as; none for one that ended well.
fn went_wrong(err: Option<&String>, state: State) -> Option<String> {
    match err.filter(|why| !why.is_empty()) {
        Some(why) => Some(format!("Error: {why}")),
        None => (state == State::Stopped).then(|| STOPPED.to_owned()),
    }
}

/// The text of a field a step may not have.
fn text(field: Option<&String>) -> &str {
    field.map_or("", String::as_str)
}

/// The sources that step `s` of `m` found: their numbers among the reply's, titles and addresses.
fn found<'a>(m: &'a Message, s: &WebStep) -> Vec<(usize, &'a str, &'a str)> {
    let sources = list(m, "sources");
    let source = |n: &usize| {
        let s = sources.get(n.checked_sub(1)?)?;
        Some((*n, s["title"].as_str()?, s["url"].as_str()?))
    };
    s.results.iter().filter_map(source).collect()
}

/// A web search, and its results by title and address: so an address found in one answer can be
/// used in the next. Not the snippets: the reply said what mattered of those. A reply that goes on
/// cites them by the numbers they have.
fn search(m: &Message, s: &WebStep, telling: Telling) -> (Value, String) {
    let note = went_wrong(s.err.as_ref(), s.state).unwrap_or_else(|| {
        let lines: Vec<String> = found(m, s)
            .iter()
            .map(|(n, title, url)| match telling {
                Telling::Short => format!("- {title}: {url}"),
                Telling::Whole { .. } => format!("[{n}] {title}: {url}"),
            })
            .collect();
        if lines.is_empty() {
            format!("No results for \"{}\" then.", s.q)
        } else {
            format!("Results for \"{}\" then:\n{}", s.q, lines.join("\n"))
        }
    });
    let args = json!({"query": s.q});
    (searched(args, s.engine.as_ref(), s.page, None), note)
}

/// A page opened, and its title and links, not its text; or what the file there was.
fn open(m: &Message, s: &WebStep, telling: Telling) -> (Value, String) {
    let url = s.url.as_str();
    // what open said of a file before it read text of any kind
    let unread = text(s.err.as_ref())
        .strip_prefix("not a text page (")
        .and_then(|kind| kind.strip_suffix(')'));
    let mime = text(s.mime.as_ref());
    let note = if let Some(kind) = unread {
        format!(
            "{url} wasn't read then: open read web pages and plain text alone, and it was \
             {kind}. open reads text of any kind now."
        )
    } else if let Some(wrong) = went_wrong(s.err.as_ref(), s.state) {
        wrong
    } else if !mime.is_empty() {
        let size = s.size.map_or_else(|| "size unknown".to_owned(), size_text);
        format!("{url} was a file, not text to read: {mime}, {size}.")
    } else {
        let (n, title, url) = found(m, s).first().copied().unwrap_or((0, "", url));
        let page = if title.is_empty() || title == url {
            url.to_owned()
        } else {
            format!("\"{title}\", {url},")
        };
        let mut note = match telling {
            Telling::Short => format!("Read {page} then."),
            Telling::Whole { .. } => format!(
                "[{n}] Read {page} before the answer stopped. Its text wasn't kept: open it again \
                 if you still need something from it."
            ),
        };
        let links: Vec<String> = s
            .links
            .iter()
            .flatten()
            .map(|link| markdown_link(&link.text, &link.url))
            .collect();
        if !links.is_empty() {
            note.push_str(&format!(" Its links, files first:\n{}", links.join("\n")));
        }
        note
    };
    (json!({"url": url}), note)
}

/// An earlier search's `args` as they go again: with the engine it named, and the page and
/// number of pictures it asked for.
fn searched(
    mut args: Value,
    engine: Option<&String>,
    page: Option<usize>,
    count: Option<usize>,
) -> Value {
    if let Some(engine) = engine.filter(|name| !name.is_empty()) {
        args["engine"] = json!(engine);
    }
    for (key, asked) in [("page", page), ("count", count)] {
        if let Some(asked) = asked {
            args[key] = json!(asked);
        }
    }
    args
}

/// A search for pictures: those it found, by their ids, which the model may still look at.
fn image_search(s: &ImageSearchStep) -> (Value, String) {
    let note = went_wrong(s.err.as_ref(), s.state)
        .unwrap_or_else(|| found_then(&s.q, s.page.unwrap_or(1), &s.pictures));
    let args = json!({"query": s.q, "kind": "images"});
    (searched(args, s.engine.as_ref(), s.page, s.count), note)
}

/// A repository cloned, and how it went. One the sandbox no longer has (`in_paths`), as a fork or
/// an import of the conversation has none, is said to need cloning again.
fn clone(s: &CloneStep, in_paths: &InPaths) -> (Value, String) {
    let mut args = json!({"url": s.url});
    let reference = text(s.reference.as_ref());
    if !reference.is_empty() {
        args["ref"] = json!(reference);
    }
    let repo = s.repo.as_str();
    let (path, commit) = (text(s.path.as_ref()), text(s.commit.as_ref()));
    let name = path.rsplit('/').next().unwrap_or_default();
    let gone = in_paths
        .repos
        .as_ref()
        .is_some_and(|repos| !repos.contains(name));
    let note = if let Some(wrong) = went_wrong(s.err.as_ref(), s.state) {
        wrong
    } else if gone {
        format!("Cloned {repo} then, but {path} isn't there now: clone it again to use it.")
    } else if commit.is_empty() {
        format!("Cloned {repo}, but it is empty: in {path}.")
    } else {
        let size = size_text(s.size.unwrap_or(0));
        format!("Cloned {repo} at commit {commit}, {size}: in {path}.")
    };
    (args, note)
}

/// Packages installed, and how it went. A set the conversation no longer has (`in_paths`), as an
/// import of it has none, is said to need installing again.
fn install(s: &InstallStep, in_paths: &InPaths) -> (Value, String) {
    let args = match &s.manifest {
        Some(manifest) => json!({"manifest": manifest}),
        None => json!({"packages": s.packages, "language": s.language}),
    };
    let gone = in_paths
        .packages
        .as_ref()
        .is_some_and(|languages| !languages.contains(text(s.language.as_ref())));
    let path = text(s.path.as_ref());
    let what = match text(s.project.as_ref()) {
        "" => String::new(),
        project => format!(" for {project}"),
    };
    let note = if let Some(wrong) = went_wrong(s.err.as_ref(), s.state) {
        wrong
    } else if gone {
        format!(
            "Installed packages{what} then, but {path} isn't there now: install them \
             again to use them."
        )
    } else {
        let asked: Vec<String> = s
            .installed
            .iter()
            .flatten()
            .map(|(name, version)| format!("{name} {version}"))
            .collect();
        let asked = if asked.is_empty() {
            String::new()
        } else {
            format!(" ({})", asked.join(", "))
        };
        let count = s.count.unwrap_or(0);
        let packages = if count == 1 { "package" } else { "packages" };
        format!(
            "Installed {count} {packages}{what} with {}{asked}, {}: in {path}.",
            text(s.installer.as_ref()),
            size_text(s.size.unwrap_or(0)),
        )
    };
    (args, note)
}

/// A file downloaded, and how it went. One the sandbox no longer has (`in_paths`), as when the
/// Files page deleted it, is said to need downloading again.
fn download(m: &Message, s: &DownloadStep, in_paths: &InPaths) -> (Value, String) {
    // with no sandbox to ask, the downloads are told as they were
    let sandbox_known = in_paths.repos.is_some();
    let files = list(m, "files");
    let (name, hash) = (text(s.name.as_ref()), text(s.hash.as_ref()));
    // a file deleted is gone whether or not the sandbox is asked
    let kept = files.iter().any(|f| f["hash"] == hash);
    let gone = !kept || sandbox_known && !in_paths.files.contains_key(hash);
    let note = if let Some(wrong) = went_wrong(s.err.as_ref(), s.state) {
        wrong
    } else if gone {
        format!(
            "Downloaded {name} then, but it isn't in /work/in now: download it again to use \
             it."
        )
    } else {
        let path = in_paths.files.get(hash).map_or_else(
            || text(s.path.as_ref()).to_owned(),
            |name| format!("/work/in/{name}"),
        );
        format!(
            "Downloaded {name} ({}, {}) from {}: in {path}.",
            text(s.mime.as_ref()),
            size_text(s.size.unwrap_or(0)),
            text(s.final_url.as_ref()),
        )
    };
    (json!({"url": s.url}), note)
}

/// Code run, and how it ended, with its output.
fn run(s: &RunStep, telling: Telling) -> (Value, String) {
    let (code, output) = match telling {
        Telling::Short => (EARLIER_CODE, EARLIER_OUTPUT),
        Telling::Whole { output } => (usize::MAX, output),
    };
    let args = json!({"language": s.language, "code": cut(&s.code, code)});
    let err = text(s.err.as_ref());
    let mut note = vec![if !err.is_empty() {
        format!("It couldn't run: {err}")
    } else if s.state == State::Stopped {
        STOPPED.to_owned()
    } else if s.timed_out == Some(true) {
        "Stopped: it ran out of time.".to_owned()
    } else {
        match s.exit.flatten() {
            Some(code) => format!("Exit code {code}."),
            None => "It ended without an exit code.".to_owned(),
        }
    }];
    for (wrote, title) in [(&s.stdout, "Output"), (&s.stderr, "Errors")] {
        let wrote = text(wrote.as_ref());
        if !wrote.is_empty() {
            note.push(format!("{title}:\n{}", cut(wrote, output)));
        }
    }
    let files = s.files.as_deref().unwrap_or_default();
    if !files.is_empty() {
        note.push(format!("It wrote: {}.", files.join(", ")));
    }
    (args, note.join("\n\n"))
}

/// The call that ran a workflow, with its slots as they were set.
fn image_args(s: &ImageStep) -> Value {
    json!({"skill": s.skill, "file": s.file, "slots": s.slots})
}

/// A workflow run that made no pictures: why.
fn not_made(s: &ImageStep) -> (Value, String) {
    let note = match &s.err {
        Some(why) => format!("Error: {why}"),
        None => STOPPED.to_owned(),
    };
    (image_args(s), note)
}

/// A workflow run that made pictures, and what it was told: the slots as set, seed included, and
/// each picture's label and size (when `sizes` has it), to hand it to a workflow again. One made
/// in the background, as it was queued.
fn image(m: &Message, s: &ImageStep, sizes: &Sizes) -> (Value, String) {
    if s.background == Some(true) {
        return (image_args(s), QUEUED.to_owned());
    }
    let made = made_pictures(m);
    let lines: Vec<String> = s
        .pictures
        .iter()
        .flatten()
        .map(|hash| {
            let name = made
                .iter()
                .find(|(h, _)| h == hash)
                .and_then(|(_, name)| name.clone())
                .unwrap_or_default();
            match sizes.get(hash) {
                Some((width, height)) => {
                    format!("- {}: {name} ({width}×{height})", picture_label(hash))
                }
                None => format!("- {}: {name}", picture_label(hash)),
            }
        })
        .collect();
    let note = format!(
        "Made {} with {}, shown to the user in your reply:\n{}",
        count_pictures(lines.len()),
        s.file,
        lines.join("\n")
    );
    (image_args(s), note)
}

/// A map shown: what was found where, and what wasn't.
fn map(s: &MapStep) -> (Value, String) {
    let places: Vec<String> = s
        .places
        .iter()
        .map(|place| format!("- {}", place_line(place)))
        .collect();
    let note = if s.state == State::Stopped {
        STOPPED.to_owned()
    } else if places.is_empty() {
        let why = s.err.as_deref().unwrap_or("not found");
        format!("Error: {why}. No map was shown.")
    } else {
        let mut note = format!("Showed a map then of:\n{}", places.join("\n"));
        if !s.missing.is_empty() {
            note.push_str(&format!("\nNot found: {}.", s.missing.join(", ")));
        }
        note
    };
    (json!({"places": s.asked}), note)
}

/// A skill's file read: that it was, not its text.
fn read_file(s: &ReadStep) -> (Value, String) {
    let (skill, file) = (&s.skill, &s.file);
    let note = match text(s.err.as_ref()) {
        "" => format!("Read {file} of the skill {skill} then: read it again to see it."),
        why => format!("Error: {why}"),
    };
    (json!({"skill": skill, "file": file}), note)
}

/// A search of the user's documents: how many it found.
fn find_documents(s: &DocumentStep) -> (Value, String) {
    let note = match (text(s.err.as_ref()), s.found.unwrap_or(0)) {
        ("", 0) => "Found no documents then.".to_owned(),
        ("", 1) => "Found 1 document then: search again to see it.".to_owned(),
        ("", n) => format!("Found {n} documents then: search again to see them."),
        (why, _) => format!("Error: {why}"),
    };
    let asked = [("query", &s.query), ("document_type", &s.document_type)];
    (asked_of(asked), note)
}

/// One of the user's documents read: that it was, not its text, which may have changed.
fn read_document(s: &DocumentStep) -> (Value, String) {
    let note = match text(s.err.as_ref()) {
        "" => {
            let part = match text(s.path.as_ref()) {
                "" => String::new(),
                path => format!("{path} of "),
            };
            format!(
                "Read {part}the {} \"{}\" then: read it again to see it.",
                text(s.document_type.as_ref()),
                text(s.topic.as_ref())
            )
        }
        why => format!("Error: {why}"),
    };
    let asked = [
        ("document_type", &s.document_type),
        ("topic", &s.topic),
        ("path", &s.path),
    ];
    (asked_of(asked), note)
}

/// The arguments a document step was called with: those of `asked` it has.
fn asked_of<const N: usize>(asked: [(&str, &Option<String>); N]) -> Value {
    asked
        .into_iter()
        .filter_map(|(key, value)| Some((key.to_owned(), json!(value.as_ref()?))))
        .collect::<serde_json::Map<_, _>>()
        .into()
}

#[cfg(test)]
mod tests {
    use std::collections::HashSet;

    use super::*;
    use crate::turns::request::api_messages;

    fn message(role: &str, content: &str, body: Value) -> Message {
        Message {
            id: String::new(),
            parent: None,
            created: 0,
            role: serde_json::from_value(json!(role)).unwrap(),
            content: content.into(),
            body: body.as_object().cloned().unwrap_or_default(),
        }
    }

    fn ran(code: &str) -> Value {
        json!({"kind": "run", "language": "python", "code": code, "state": "ok", "exit": 0,
               "stdout": "", "stderr": ""})
    }

    /// What is sent of reply `m`, a line for each message: who, what it says, and the code or
    /// the tools of its calls.
    fn sent_lines(m: &Message) -> Vec<String> {
        api_messages(
            std::slice::from_ref(m),
            1,
            false,
            &InPaths::new(),
            &Sizes::new(),
        )
        .iter()
        .map(|sent| {
            let calls: Vec<String> = sent["tool_calls"]
                .as_array()
                .into_iter()
                .flatten()
                .map(|call| {
                    let args = call["function"]["arguments"].as_str().unwrap();
                    let args: Value = serde_json::from_str(args).unwrap();
                    args["code"].as_str().unwrap_or("?").to_owned()
                })
                .collect();
            let content = sent["content"].as_str().unwrap();
            let who = sent["role"].as_str().unwrap();
            format!("{who}: {content} [{}]", calls.join(", "))
        })
        .collect()
    }

    const RESULT: &str = "tool: Exit code 0. []";

    #[test]
    fn a_reply_goes_again_round_by_round_with_what_it_said_in_each() {
        let text = "First I look.\n\nNow both.\n\nIt is 42.";
        let m = message(
            "assistant",
            text,
            json!({
                "steps": [ran("a"), ran("b"), ran("c"), ran("d")],
                "rounds": [
                    {"reasoning": 0, "content": 15, "steps": 1},
                    {"reasoning": 0, "content": 26, "steps": 3},
                    // a round without a word
                    {"reasoning": 0, "content": 26, "steps": 4},
                ],
            }),
        );
        assert_eq!(
            sent_lines(&m),
            [
                "assistant: First I look. [a]",
                RESULT,
                "assistant: Now both. [b, c]",
                RESULT,
                RESULT,
                "assistant:  [d]",
                RESULT,
                "assistant: It is 42. []",
            ]
        );
        // each result names the call it answers
        let work = replayed(&m, "7", &InPaths::new(), &Sizes::new()).work;
        assert_eq!(work[2]["tool_calls"][1]["id"], "call_step_7_2");
        assert_eq!(work[4]["tool_call_id"], "call_step_7_2");
    }

    #[test]
    fn a_reply_without_fitting_round_ends_goes_again_a_call_at_a_time_and_then_its_text() {
        let whole = ["assistant:  [a]", RESULT, "assistant:  [b]", RESULT];
        let round = |reasoning: usize, content: usize, steps: usize| json!({"reasoning": reasoning, "content": content, "steps": steps});
        for rounds in [
            // from before they were kept, or with its text edited since
            Value::Null,
            // past the text, the steps or the reasoning
            json!([round(0, 9, 1)]),
            json!([round(0, 2, 3)]),
            json!([round(4, 2, 1)]),
            // not in order
            json!([round(0, 3, 1), round(0, 2, 2)]),
            json!([round(0, 2, 2), round(0, 3, 1)]),
            json!([round(2, 2, 1), round(1, 3, 2)]),
            // not round ends at all
            json!(["x"]),
        ] {
            let m = message(
                "assistant",
                "Done.",
                json!({"reasoning": "hmm", "steps": [ran("a"), ran("b")], "rounds": rounds}),
            );
            let sent = sent_lines(&m);
            assert_eq!(sent[..4], whole, "{rounds}");
            assert_eq!(sent[4..], ["assistant: Done. []"], "{rounds}");
        }
    }

    #[test]
    fn a_round_s_end_is_counted_as_the_page_counts_text() {
        // the bee is two UTF-16 units and four bytes, the å one and two
        let sent = |content: usize| {
            sent_lines(&message(
                "assistant",
                "På 🐝\n\nKlart.",
                json!({"steps": [ran("a")],
                       "rounds": [{"reasoning": 0, "content": content, "steps": 1}]}),
            ))
        };
        assert_eq!(
            sent(7),
            ["assistant: På 🐝 [a]", RESULT, "assistant: Klart. []"]
        );
        // in the middle of the bee: it doesn't fit
        assert_eq!(
            sent(4),
            ["assistant:  [a]", RESULT, "assistant: På 🐝\n\nKlart. []"]
        );
    }

    #[test]
    fn a_reply_stopped_in_a_round_ends_with_the_calls_it_made() {
        let mut never = ran("c");
        never["state"] = json!("run");
        let m = message(
            "assistant",
            "One.\n\nTwo.",
            json!({"steps": [ran("a"), ran("b"), never],
                   "rounds": [{"reasoning": 0, "content": 6, "steps": 1}]}),
        );
        assert_eq!(
            sent_lines(&m),
            ["assistant: One. [a]", RESULT, "assistant: Two. [b]", RESULT]
        );
    }

    #[test]
    fn what_was_said_before_a_call_that_isn_t_told_goes_with_what_was_said_next() {
        let unread = json!({"kind": "unread", "tool": "run", "chars": 9, "cut_off": true,
                            "state": "err"});
        let m = message(
            "assistant",
            "One.\n\nTwo.\n\nDone.",
            json!({"steps": [unread, ran("a")],
                   "rounds": [{"reasoning": 0, "content": 6, "steps": 1},
                              {"reasoning": 0, "content": 12, "steps": 2}]}),
        );
        assert_eq!(
            sent_lines(&m),
            ["assistant: One.\n\nTwo. [a]", RESULT, "assistant: Done. []"]
        );
    }

    #[test]
    fn what_a_reply_read_is_told_again_without_its_text() {
        let steps = json!([
            {"kind": "read", "skill": "Charts", "file": "notes.md", "state": "ok", "chars": 900},
            {"kind": "read", "skill": "Charts", "file": "x.md", "state": "err", "err": "No x.md."},
            {"kind": "document", "action": "find", "query": "fox", "state": "ok", "found": 2},
            {"kind": "document", "action": "find", "state": "ok", "found": 0},
            {"kind": "document", "action": "read", "document_type": "character", "topic": "Fox",
             "path": "$.look", "version": 3, "id": "d1", "state": "ok", "chars": 80},
            {"kind": "document", "action": "read", "document_type": "character", "topic": "Fox",
             "state": "ok", "chars": 800},
        ]);
        let m = message("assistant", "Done.", json!({"steps": steps}));
        let work = replayed(&m, "1", &InPaths::new(), &Sizes::new()).work;
        let calls: Vec<(&str, Value)> = work
            .iter()
            .filter_map(|sent| {
                let call = &sent["tool_calls"][0]["function"];
                let args = serde_json::from_str(call["arguments"].as_str()?).unwrap();
                Some((call["name"].as_str()?, args))
            })
            .collect();
        assert_eq!(
            calls,
            [
                (
                    "read_skill_file",
                    json!({"skill": "Charts", "file": "notes.md"})
                ),
                (
                    "read_skill_file",
                    json!({"skill": "Charts", "file": "x.md"})
                ),
                ("find_documents", json!({"query": "fox"})),
                ("find_documents", json!({})),
                (
                    "read_document",
                    json!({"document_type": "character", "topic": "Fox", "path": "$.look"})
                ),
                (
                    "read_document",
                    json!({"document_type": "character", "topic": "Fox"})
                ),
            ]
        );
        let notes: Vec<&str> = work
            .iter()
            .filter(|sent| sent["role"] == "tool")
            .map(|sent| sent["content"].as_str().unwrap())
            .collect();
        assert_eq!(
            notes,
            [
                "Read notes.md of the skill Charts then: read it again to see it.",
                "Error: No x.md.",
                "Found 2 documents then: search again to see them.",
                "Found no documents then.",
                "Read $.look of the character \"Fox\" then: read it again to see it.",
                "Read the character \"Fox\" then: read it again to see it.",
            ]
        );
    }

    #[test]
    fn a_reply_s_searches_and_pages_go_again_with_their_addresses() {
        let steps = json!([
            {"kind": "search", "q": "Kalmar population", "url": "", "state": "ok", "results": [1, 2]},
            {"kind": "open", "q": "", "url": "https://stats.example/kalmar", "state": "ok",
             "title": "Kalmar in numbers", "results": [1],
             "links": [
                {"text": "The table", "url": "https://stats.example/kalmar.csv", "file": true},
                {"text": "About", "url": "https://stats.example/about", "file": false},
             ]},
            {"kind": "open", "q": "", "url": "https://stats.example/all.zip", "state": "ok",
             "results": [], "mime": "application/zip", "size": 2_300_000},
            {"kind": "open", "q": "", "url": "https://stats.example/gone", "state": "err",
             "err": "the server answered 404 Not Found: there is no page at that address.",
             "results": []},
            {"kind": "search", "q": "nothing", "url": "", "state": "ok", "results": []},
            {"kind": "open", "q": "", "url": "https://stats.example/towns.csv", "state": "err",
             "err": "not a text page (text/csv)", "results": []},
            {"kind": "open", "q": "", "url": "https://x.example", "state": "run", "results": []},
        ]);
        let sources = json!([
            {"url": "https://stats.example/kalmar", "title": "Kalmar in numbers"},
            {"url": "https://wiki.example/Kalmar", "title": "Kalmar"},
        ]);
        let m = message(
            "assistant",
            "About 41,000.",
            json!({"steps": steps, "sources": sources}),
        );
        let exchange = replayed(&m, "1", &InPaths::new(), &Sizes::new()).work;
        let calls: Vec<String> = exchange
            .iter()
            .filter_map(|e| {
                let f = &e["tool_calls"][0]["function"];
                Some(format!(
                    "{} {}",
                    f["name"].as_str()?,
                    f["arguments"].as_str()?
                ))
            })
            .collect();
        assert_eq!(
            calls,
            [
                r#"search {"query":"Kalmar population"}"#,
                r#"open {"url":"https://stats.example/kalmar"}"#,
                r#"open {"url":"https://stats.example/all.zip"}"#,
                r#"open {"url":"https://stats.example/gone"}"#,
                r#"search {"query":"nothing"}"#,
                r#"open {"url":"https://stats.example/towns.csv"}"#,
            ]
        );
        let notes: Vec<&str> = exchange
            .iter()
            .filter(|e| e["role"] == "tool")
            .map(|e| e["content"].as_str().unwrap())
            .collect();
        assert_eq!(
            notes,
            [
                "Results for \"Kalmar population\" then:\n- Kalmar in numbers: \
                 https://stats.example/kalmar\n- Kalmar: https://wiki.example/Kalmar",
                "Read \"Kalmar in numbers\", https://stats.example/kalmar, then. Its links, files \
                 first:\n[The table](https://stats.example/kalmar.csv)\n\
                 [About](https://stats.example/about)",
                "https://stats.example/all.zip was a file, not text to read: application/zip, 2.3 \
                 MB.",
                "Error: the server answered 404 Not Found: there is no page at that address.",
                "No results for \"nothing\" then.",
                // as open said it before it read text of any kind
                "https://stats.example/towns.csv wasn't read then: open read web pages and plain \
                 text alone, and it was text/csv. open reads text of any kind now.",
            ]
        );
    }

    #[test]
    fn the_code_a_reply_ran_goes_again_cut_short() {
        let long = "x".repeat(2000);
        let steps = json!([
            {"kind": "run", "language": "python", "code": "print(6 * 7)", "state": "ok",
             "exit": 0, "stdout": "42\n", "stderr": "", "files": ["chart.png"]},
            {"kind": "run", "language": "bash", "code": "sleep 99", "state": "err",
             "exit": null, "timedOut": true, "stdout": "", "stderr": long},
            {"kind": "run", "language": "python", "code": "", "state": "err", "err": "There is no code to run."},
            {"kind": "run", "language": "python", "code": "1", "state": "run"},
        ]);
        let branch = [
            message("user", "Chart it", json!({})),
            message("assistant", "Done.", json!({"steps": steps})),
            message("user", "Thanks", json!({})),
        ];
        let sent = api_messages(&branch, 4, false, &InPaths::new(), &Sizes::new());
        let roles: Vec<&str> = sent.iter().map(|m| m["role"].as_str().unwrap()).collect();
        assert_eq!(
            roles,
            [
                "user",
                "assistant",
                "tool",
                "assistant",
                "tool",
                "assistant",
                "tool",
                "assistant",
                "user"
            ]
        );
        let call = &sent[1]["tool_calls"][0];
        assert_eq!(call["id"], "call_step_5_0");
        assert_eq!(call["function"]["name"], "run");
        assert_eq!(
            call["function"]["arguments"],
            json!({"language": "python", "code": "print(6 * 7)"}).to_string()
        );
        assert_eq!(sent[2]["tool_call_id"], "call_step_5_0");
        assert_eq!(
            sent[2]["content"],
            "Exit code 0.\n\nOutput:\n42\n\n\nIt wrote: chart.png."
        );
        let stopped = sent[4]["content"].as_str().unwrap();
        assert!(stopped.starts_with("Stopped: it ran out of time.\n\nErrors:\nxxx"));
        assert!(stopped.ends_with("[cut: 500 more characters]"), "{stopped}");
        assert_eq!(
            sent[6]["content"],
            "It couldn't run: There is no code to run."
        );
        assert_eq!(sent[7]["content"], "Done.");
        assert!(calls_text(&branch[1]).contains("print(6 * 7)"));
    }

    #[test]
    fn the_repositories_a_reply_cloned_go_again() {
        let steps = json!([
            {"kind": "run", "language": "bash", "code": "ls in/repos/tools", "state": "ok",
             "exit": 0, "stdout": "README.md\n", "stderr": ""},
            {"kind": "clone", "url": "https://github.com/me/tools", "repo": "me/tools",
             "ref": "v1", "state": "ok", "path": "/work/in/repos/tools", "commit": "abc1234",
             "size": 4_200_000},
            {"kind": "clone", "url": "https://example.com/a/b", "repo": "https://example.com/a/b",
             "state": "err", "err": "example.com isn't a host repositories can be cloned from."},
            {"kind": "clone", "url": "https://github.com/me/late", "repo": "me/late",
             "state": "run"},
        ]);
        let branch = [
            message("user", "Read my tools", json!({})),
            message("assistant", "Done.", json!({"steps": steps})),
        ];
        let sent = api_messages(&branch, 0, false, &InPaths::new(), &Sizes::new());
        // in the order they were done
        assert_eq!(sent[1]["tool_calls"][0]["function"]["name"], RUN_TOOL);
        let call = &sent[3]["tool_calls"][0];
        assert_eq!(call["id"], "call_step_1_1");
        assert_eq!(call["function"]["name"], CLONE_TOOL);
        assert_eq!(
            call["function"]["arguments"],
            json!({"url": "https://github.com/me/tools", "ref": "v1"}).to_string()
        );
        assert_eq!(
            sent[4]["content"],
            "Cloned me/tools at commit abc1234, 4.2 MB: in /work/in/repos/tools."
        );
        assert_eq!(
            sent[6]["content"],
            "Error: example.com isn't a host repositories can be cloned from."
        );
        assert_eq!(sent.len(), 8);
        assert!(calls_text(&branch[1]).contains("me/tools"));
    }

    #[test]
    fn a_repository_the_sandbox_no_longer_has_is_to_be_cloned_again() {
        let steps = json!([
            {"kind": "clone", "url": "https://github.com/me/tools", "repo": "me/tools",
             "state": "ok", "path": "/work/in/repos/tools", "commit": "abc1234", "size": 4000},
            {"kind": "clone", "url": "https://github.com/me/empty", "repo": "me/empty",
             "state": "ok", "path": "/work/in/repos/empty", "size": 0},
            {"kind": "clone", "url": "https://github.com/me/slow", "repo": "me/slow",
             "state": "stopped"},
            {"kind": "run", "language": "bash", "code": "sleep 99", "state": "stopped"},
        ]);
        let branch = [
            message("user", "Read them", json!({})),
            message("assistant", "Done.", json!({"steps": steps})),
        ];
        let told = |in_paths: &InPaths| -> Vec<Value> {
            api_messages(&branch, 0, false, in_paths, &Sizes::new())
                .into_iter()
                .filter(|m| m["role"] == "tool")
                .map(|m| m["content"].clone())
                .collect()
        };
        // a fork or an import: the conversation has no repositories
        let none = InPaths {
            repos: Some(HashSet::new()),
            ..InPaths::new()
        };
        assert_eq!(
            told(&none),
            [
                "Cloned me/tools then, but /work/in/repos/tools isn't there now: clone it again \
                 to use it.",
                "Cloned me/empty then, but /work/in/repos/empty isn't there now: clone it again \
                 to use it.",
                "The user stopped it.",
                "The user stopped it.",
            ]
        );
        let both = InPaths {
            repos: Some(["tools".to_owned(), "empty".to_owned()].into()),
            ..InPaths::new()
        };
        assert_eq!(
            told(&both)[..2],
            [
                "Cloned me/tools at commit abc1234, 4 kB: in /work/in/repos/tools.",
                "Cloned me/empty, but it is empty: in /work/in/repos/empty."
            ]
        );
    }

    #[test]
    fn the_packages_a_reply_installed_go_again_and_say_when_they_are_gone() {
        let steps = json!([
            {"kind": "install", "manifest": "/work/in/repos/tools/package.json", "language": "node",
             "for": "tools", "installer": "pnpm", "state": "ok", "installed": [["left-pad", "1.1.0"]],
             "count": 3, "size": 42_000, "path": "/work/node_modules"},
            {"kind": "install", "packages": ["nope"], "language": "python", "state": "err",
             "err": "uv couldn't install the packages (exit code 1)."},
            {"kind": "install", "packages": ["jsr:@std/path@1"], "language": "deno", "state": "stopped"},
            {"kind": "install", "packages": ["numpy"], "language": "python", "state": "run"},
        ]);
        let branch = [
            message("user", "Set it up", json!({})),
            message("assistant", "Done.", json!({"steps": steps})),
        ];
        let sent = api_messages(&branch, 0, false, &InPaths::new(), &Sizes::new());
        let call = &sent[1]["tool_calls"][0];
        assert_eq!(call["id"], "call_step_1_0");
        assert_eq!(call["function"]["name"], INSTALL_TOOL);
        assert_eq!(
            call["function"]["arguments"],
            json!({"manifest": "/work/in/repos/tools/package.json"}).to_string()
        );
        assert_eq!(
            sent[2]["content"],
            "Installed 3 packages for tools with pnpm (left-pad 1.1.0), 42 kB: in /work/node_modules."
        );
        assert_eq!(
            sent[3]["tool_calls"][0]["function"]["arguments"],
            json!({"packages": ["nope"], "language": "python"}).to_string()
        );
        assert_eq!(
            sent[4]["content"],
            "Error: uv couldn't install the packages (exit code 1)."
        );
        assert_eq!(sent[6]["content"], STOPPED);
        assert_eq!(sent.len(), 8);
        assert!(calls_text(&branch[1]).contains("left-pad 1.1.0"));

        // an import: the conversation has no packages
        let none = InPaths {
            packages: Some(HashSet::new()),
            ..InPaths::new()
        };
        let sent = api_messages(&branch, 0, false, &none, &Sizes::new());
        assert_eq!(
            sent[2]["content"],
            "Installed packages for tools then, but /work/node_modules isn't there now: install \
             them again to use them."
        );
    }

    #[test]
    fn a_reply_s_searches_go_again_with_the_engine_page_and_count_they_named() {
        let steps = json!([
            {"kind": "search", "q": "rust", "engine": "brave", "url": "", "state": "ok", "results": []},
            {"kind": "imagesearch", "q": "crab", "engine": "bing images", "state": "ok", "pictures": []},
            {"kind": "search", "q": "all", "url": "", "state": "ok", "results": []},
            {"kind": "search", "q": "all", "page": 2, "url": "", "state": "ok", "results": []},
            {"kind": "imagesearch", "q": "crab", "page": 3, "count": 2, "state": "ok", "pictures": []},
        ]);
        let m = message("assistant", "Here.", json!({"steps": steps}));
        let asked: Vec<Value> = replayed(&m, "1", &InPaths::new(), &Sizes::new())
            .work
            .iter()
            .filter_map(|sent| sent["tool_calls"][0]["function"]["arguments"].as_str())
            .map(|args| serde_json::from_str(args).unwrap())
            .collect();
        assert_eq!(
            asked,
            [
                json!({"query": "rust", "engine": "brave"}),
                json!({"query": "crab", "kind": "images", "engine": "bing images"}),
                json!({"query": "all"}),
                json!({"query": "all", "page": 2}),
                json!({"query": "crab", "kind": "images", "page": 3, "count": 2}),
            ]
        );
    }

    #[test]
    fn a_reply_s_image_searches_go_again_with_their_pictures_ids() {
        let picture = json!({"id": "a1b2c3d4", "title": "Kalmar slott",
                             "page": "https://example.com/kalmar", "image": "https://example.com/k.jpg",
                             "size": [1600, 1067], "thumb": format!("a1b2c3d4{}", "0".repeat(56))});
        let steps = json!([
            {"kind": "imagesearch", "q": "Kalmar slott", "state": "ok", "pictures": [picture]},
            {"kind": "imagesearch", "q": "nothing", "state": "err", "err": "no image search engine is turned on in Settings", "pictures": []},
            {"kind": "imagesearch", "q": "later", "state": "run", "pictures": []},
        ]);
        let m = message("assistant", "Here.", json!({"steps": steps}));
        let exchange = replayed(&m, "1", &InPaths::new(), &Sizes::new()).work;
        assert_eq!(exchange.len(), 4);
        let call = &exchange[0]["tool_calls"][0]["function"];
        assert_eq!(call["name"], "search");
        let args: Value = serde_json::from_str(call["arguments"].as_str().unwrap()).unwrap();
        assert_eq!(args, json!({"query": "Kalmar slott", "kind": "images"}));
        let note = exchange[1]["content"].as_str().unwrap();
        assert!(
            note.contains("1 picture, shown to the user as a grid then"),
            "{note}"
        );
        assert!(note.contains("a1b2c3d4: Kalmar slott (1600×1067), on https://example.com/kalmar"));
        assert_eq!(
            exchange[3]["content"],
            "Error: no image search engine is turned on in Settings"
        );
    }
}
