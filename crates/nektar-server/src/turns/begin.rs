//! How a turn that writes a reply is started, whoever asks for it: the page, with a question or
//! for a reply again (mod.rs); the queue, whose next message is sent (queue.rs); or a note of
//! Nektar's in the chat, which the model answers (notes.rs). Each has the runner first
//! ([`Turns::begin`](super::Turns)), says what is saved, and does its own when that fails.

use std::sync::Arc;

use opentelemetry::trace::SpanContext;
use serde_json::Value;

use super::memories::{self, Remembered};
use super::slots::{self, Slots};
use super::{
    Turn, TurnSettings, give_up, prompt_of, request, run, suggest, summary, tools, watch_turn,
};
use crate::App;
use crate::model_facts::ModelFacts;
use crate::page_limits::AnswerLimits;
use crate::reasoning::{Effort, chat_level};
use crate::store::{Conversation, Error, MemorySettings, Message, Role, Skill, Store};

/// What a reply is written from, as its turn begins.
pub(super) struct Begins {
    /// the conversation's title as the turn was asked for: one the model gives it replaces it
    pub(super) given: String,
    /// the reply to write, as it was saved
    pub(super) reply: Message,
    /// what the store has for the turn
    pub(super) stored: Stored,
}

/// Starts `turn`, which has the runner: `save` saves what it begins with, and the reply is written
/// with `settings` by a task of its own, watched to its end. A message from the queue comes with
/// the link to the request that `queued` it, if there is one. Answers what `save` did besides; or
/// why nothing was started, and then the runner is free again.
pub(super) async fn start_reply<T: Send + 'static>(
    app: &Arc<App>,
    turn: &Arc<Turn>,
    settings: TurnSettings,
    queued: Option<Option<SpanContext>>,
    save: impl FnOnce(&Store) -> Result<(Begins, T), Error> + Send + 'static,
) -> Result<T, Error> {
    let saved = app.store.run(save).await;
    let (begins, besides) = saved.inspect_err(|_| {
        if queued.is_some() {
            // (the queue sees to its own: this message is held or dropped before the next is sent)
            app.turns.forget(turn);
        } else {
            give_up(app, turn);
        }
    })?;
    let setup = reply_setup(app, turn, begins, settings).await;
    let work = tokio::spawn(run::run(app.clone(), turn.clone(), setup, queued));
    tokio::spawn(watch_turn(app.clone(), turn.clone(), work));
    Ok(besides)
}

/// What the store holds for a turn: the shown branch, the prompt's text and the skills.
pub(super) struct Stored {
    pub(super) branch: Vec<Message>,
    /// the conversation's system prompt, as written: its slots are filled in for the turn
    /// ([`filled_prompt`])
    prompt: String,
    /// the conversation's title, and the project it is in, for the prompt's slots
    title: String,
    project: Option<String>,
    /// what steers the reply suggestions, when the prompt has the model suggest replies
    suggest: Option<String>,
    skills: Vec<Skill>,
    chosen: Option<Skill>,
    /// Settings' "Running code" is on
    advanced: bool,
    /// Settings' Auto-compaction: a turn summarizes the older messages first when the context
    /// is too full
    auto_compact: bool,
    /// the originals of what the branch's questions attached
    originals: Vec<tools::Attached>,
    /// Settings' git hosts of the user's own, which the sandbox's repositories may be cloned
    /// from besides GitHub and GitLab
    git_hosts: Vec<String>,
    /// Settings' limits on what the answer's tools do
    limits: AnswerLimits,
    /// the level the conversation asks its model to reason at, before it's clamped to what the
    /// model can do
    reasoning: Effort,
    /// the conversation's replies are read aloud as they're written
    speak: bool,
    /// Settings' for memories, where the conversation has them on
    memories: Option<MemorySettings>,
}

/// What a turn takes of its conversation as the store or the page has it: its prompt, its
/// reasoning level, whether its replies are read aloud, and whether it has memories.
pub(super) struct Chat {
    id: String,
    title: String,
    project_id: Option<String>,
    prompt_id: Option<String>,
    reasoning: Option<Effort>,
    /// none: as the store has it
    speak: Option<bool>,
    /// none: as the store has it
    memories: Option<bool>,
}

impl Chat {
    pub(super) fn of(conversation: &Conversation) -> Self {
        Chat {
            id: conversation.id.clone(),
            title: conversation.title.clone(),
            project_id: conversation.project_id.clone(),
            prompt_id: conversation.prompt_id.clone(),
            reasoning: conversation.reasoning,
            speak: conversation.speak,
            memories: conversation.memories,
        }
    }
}

/// What a turn in `chat` is written with, but for its branch ([`Stored::on`]). It is read before
/// the turn saves anything: a turn that can't be started leaves nothing of itself.
pub(super) fn stored_for(
    store: &Store,
    chat: &Chat,
    chosen: Option<String>,
) -> Result<Stored, Error> {
    let prompt = prompt_of(store, chat.prompt_id.as_deref())?;
    let suggest = prompt.as_ref().and_then(suggest::steering);
    let prompt = prompt.map(|p| p.text).unwrap_or_default();
    let (title, project) =
        store.conversation_place(&chat.id, &chat.title, chat.project_id.as_deref())?;
    let settings = store.settings()?;
    let reasoning = chat_level(chat.reasoning, &settings);
    let speak = match chat.speak {
        Some(speak) => speak,
        None => store.speaks(&chat.id)?,
    };
    let memories = memories::settings_for(store, &chat.id, chat.memories)?;
    // Settings' skills turned off: those that come with Nektar, which can't be deleted
    let off: Vec<&str> = settings
        .get("skillsOff")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .collect();
    let mut skills = store.all_skills()?;
    skills.retain(|skill| !off.contains(&skill.id.as_str()));
    let skills = request::usable(skills);
    let chosen = chosen.and_then(|id| skills.iter().find(|s| s.id == id).cloned());
    // "Running code": on unless turned off; without Podman there's no sandbox all the same
    let advanced = settings.get("advancedTools") != Some(&Value::Bool(false));
    // on unless turned off
    let auto_compact = settings.get("autoCompact") != Some(&Value::Bool(false));
    let git_hosts = settings
        .get("gitHosts")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .map(str::trim)
        .filter(|h| !h.is_empty())
        .map(str::to_owned)
        .collect();
    let limits = AnswerLimits::from_settings(&settings);
    Ok(Stored {
        branch: Vec::new(),
        prompt,
        title,
        project,
        suggest,
        skills,
        chosen,
        advanced,
        auto_compact,
        originals: Vec::new(),
        git_hosts,
        limits,
        reasoning,
        speak,
        memories,
    })
}

impl Stored {
    /// With the branch the turn goes on from, and the files it names.
    pub(super) fn on(mut self, store: &Store, branch: Vec<Message>) -> Self {
        if self.advanced {
            self.originals = originals_in(store, &branch);
        }
        self.branch = branch;
        self
    }
}

/// The files the branch's messages name (`files`), each once, that the store has: the originals
/// the questions attached, those code wrote in earlier answers, the latest of each name, and
/// those downloaded. A file downloaded neither replaces nor is replaced by another of its name:
/// each is its own, and `/work/in` names them apart ([`crate::sandbox::in_names`]).
pub(super) fn originals_in(store: &Store, branch: &[Message]) -> Vec<tools::Attached> {
    let mut originals: Vec<tools::Attached> = Vec::new();
    // the hashes among them of the files downloaded
    let mut downloaded: Vec<String> = Vec::new();
    let files = branch.iter().flat_map(|m| {
        let written = m.role == Role::Assistant;
        m.body
            .get("files")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .map(move |file| (file, written))
    });
    for (file, written) in files {
        let text = |field: &str| file.get(field).and_then(Value::as_str).unwrap_or_default();
        let (name, hash) = (text("name"), text("hash"));
        if originals.iter().any(|o| o.hash == hash) {
            continue;
        }
        let from_web = file.get("url").is_some_and(Value::is_string);
        let Some(path) = store.attachment_path(hash).filter(|path| path.is_file()) else {
            continue;
        };
        let file = tools::Attached {
            name: name.to_owned(),
            hash: hash.to_owned(),
            path,
            written,
        };
        let replaces = |o: &tools::Attached| {
            written && !from_web && o.written && o.name == name && !downloaded.contains(&o.hash)
        };
        match originals.iter().position(replaces) {
            Some(k) => originals[k] = file,
            None => originals.push(file),
        }
        if from_web {
            downloaded.push(hash.to_owned());
        }
    }
    originals
}

/// What a reply is written from: what the turn begins with, and what its model is.
async fn reply_setup(
    app: &Arc<App>,
    turn: &Turn,
    begins: Begins,
    settings: TurnSettings,
) -> run::Setup {
    let Begins {
        given,
        reply,
        stored,
    } = begins;
    let summarize = summarize_of(app, &turn.conversation, &stored, &settings).await;
    let sandboxed = sandbox_for(
        app,
        turn,
        stored.advanced,
        stored.originals,
        stored.git_hosts,
    )
    .await;
    run::Setup {
        kind: turn.kind,
        conversation: turn.conversation.clone(),
        given,
        branch: stored.branch,
        reply,
        skills: stored.skills,
        chosen: stored.chosen,
        settings,
        reasoning: stored.reasoning,
        suggest: stored.suggest,
        summarize,
        sandboxed,
        limits: stored.limits,
        speak: stored.speak.then(|| {
            let kokoro = app.kokoro_serve.settings();
            crate::speech::Voice {
                name: kokoro.voice().to_owned(),
                speed: kokoro.speed,
            }
        }),
    }
}

/// What a turn summarizes its conversation with: before its reply, or as all it does.
pub(super) async fn summarize_of(
    app: &Arc<App>,
    conversation: &str,
    stored: &Stored,
    settings: &TurnSettings,
) -> summary::Summarize {
    let ModelFacts {
        sees: pictures,
        context: size,
    } = ModelFacts::of(app, &settings.model).await;
    let (given, branch) = (stored.memories, &stored.branch);
    let memories = Remembered::of(app, given, &settings.model, conversation, branch).await;
    summary::Summarize {
        prompt: filled_prompt(app, stored, settings),
        memories,
        model: settings.model.clone(),
        size,
        pictures,
        auto: stored.auto_compact,
    }
}

/// The conversation's system prompt with its slots filled in for a turn written by
/// `settings.model` (slots.rs). The tools it names are those Settings give a turn, whatever this
/// one offers, so that the prompt, and the runner's cache of it, stay as they are from turn to
/// turn.
fn filled_prompt(app: &App, stored: &Stored, settings: &TurnSettings) -> String {
    if !stored.prompt.contains("{{") {
        return stored.prompt.clone();
    }
    let slots = Slots {
        model: settings.model.clone(),
        chat_title: stored.title.clone(),
        project: stored.project.clone(),
        web: settings.web,
        code: stored.advanced && app.sandbox.installed(),
        pictures: app.comfy_address().is_some(),
        ..Slots::now()
    };
    slots::fill(&stored.prompt, &slots)
}

/// The sandbox, for a reply written with Running code on, once it's built: with
/// the files attached, the conversation's repositories and packages, and the hosts the
/// repositories may be cloned from. An image that isn't there is built, for a later reply.
async fn sandbox_for(
    app: &Arc<App>,
    turn: &Turn,
    advanced: bool,
    originals: Vec<tools::Attached>,
    git_hosts: Vec<String>,
) -> Option<tools::Sandboxed> {
    if !advanced || !app.sandbox.ready_or_build().await {
        return None;
    }
    let inventory = app.sandbox.inventory().await?;
    let repos = {
        let (app, conversation) = (app.clone(), turn.conversation.clone());
        tokio::task::spawn_blocking(move || app.repos.of(&conversation))
            .await
            .unwrap_or_default()
            .into_iter()
            .map(|(name, _)| name)
            .collect()
    };
    let packages = {
        let (app, conversation) = (app.clone(), turn.conversation.clone());
        tokio::task::spawn_blocking(move || app.packages.languages(&conversation))
            .await
            .unwrap_or_default()
            .into_iter()
            .map(|language| language.ecosystem().name.to_owned())
            .collect()
    };
    Some(tools::Sandboxed {
        inventory,
        originals,
        repos,
        git_hosts,
        packages,
    })
}
