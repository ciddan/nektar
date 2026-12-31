//! The model runners: FastFlowLM's `flm serve` on the NPU, llama.cpp's `llama-server` on the
//! GPU or CPU, and an OpenAI-compatible API elsewhere ([`crate::remote`]). A chat goes to the
//! runner that lists its model.
//!
//! The NPU and the GPU are separate, but they share the machine's memory, so one model stays in
//! memory across both. Before a request for one runner's model, the other's is freed:
//!
//! - llama.cpp's router unloads its model (`POST /models/unload`).
//! - FLM can't unload, but `flm serve` started without a model holds only a small stand-in. So
//!   an flm serve nektar started is started again without one. One started elsewhere is left
//!   as it is.
//!
//! nektar also loads a llama.cpp model itself (`POST /models/load`), rather than leaving it to
//! the router, to time the load for `/profile`.
//!
//! The API elsewhere takes no memory here: a request for one of its models frees nothing, and
//! doesn't wait for a switch between the others.
//!
//! When llama.cpp hands the GPU over to ComfyUI, the router nektar runs first writes the slot
//! that holds the chat to a file (`POST /slots/{id}?action=save`, in its `--slot-save-path`),
//! and reads it back once the model has loaded again, so a long prompt isn't read anew. The
//! file is used once, and dropped when the model's options change, when it goes, or when the
//! router starts again.

mod router;
#[cfg(test)]
mod unknown_tests;

use std::collections::{HashMap, HashSet, VecDeque};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

use axum::http::StatusCode;
use parking_lot::{Mutex, RwLock};
use serde_json::{Value, json};
use tokio::time::sleep;
use tracing::Instrument;

use self::router::{Listed, LoadState, Slot, busiest_slot, error_message, slot_holding};
use crate::App;
use crate::answers::{note, quoted};
use crate::load_log::{self, Ended};
use crate::page_cache;
use crate::remote::Remote;
use crate::telemetry::metrics;
use crate::upstream::Upstream;

/// How long the router's model list may take.
const LIST_TIMEOUT: Duration = Duration::from_secs(5);
/// How long a model may take to load.
const LOAD_TIMEOUT: Duration = Duration::from_secs(600);
/// How long freeing a model may take.
const UNLOAD_TIMEOUT: Duration = Duration::from_secs(30);
/// How long the router may take to read its presets again, unloading a model whose preset
/// changed.
const RELOAD_TIMEOUT: Duration = Duration::from_secs(60);
/// How long an flm serve nektar is starting may take to answer.
const FLM_START_TIMEOUT: Duration = Duration::from_secs(60);
/// How often a load or unload is checked on.
const POLL: Duration = Duration::from_millis(250);
/// How long a failure the router reports may be a past one, before nektar's load has begun.
const STALE_FAILURE: Duration = Duration::from_secs(3);
/// How many times the router's log is read for how a model's server ended, a little apart: the
/// router says so a moment after the reply broke off.
const ENDED_READS: usize = 4;
/// The file a model's prompt cache is kept in across a hand-over, in the slot folder.
const KEPT_SLOT: &str = "nektar-hand-over.bin";
/// How long writing or reading a slot may take: a long chat's cache is a gigabyte or more.
const SLOT_TIMEOUT: Duration = Duration::from_secs(120);

/// A slot written to [`KEPT_SLOT`]: the model's, and which slot it was.
#[derive(Debug, Clone, PartialEq)]
struct KeptSlot {
    model: String,
    slot: u64,
}

/// What runs a model. Written as its name in the API (see [`Runner::id`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, ts_rs::TS)]
pub enum Runner {
    #[serde(rename = "flm")]
    Flm,
    #[serde(rename = "llama.cpp")]
    Llama,
    /// an OpenAI-compatible API elsewhere
    #[serde(rename = "remote")]
    Remote,
}

impl Runner {
    /// The runner's name in the API: `owned_by` and `runner` in `/v1/models`, and `/profile`.
    pub fn id(self) -> &'static str {
        match self {
            Runner::Flm => "flm",
            Runner::Llama => "llama.cpp",
            Runner::Remote => "remote",
        }
    }

    /// The engine, for `/health`'s `arch`.
    pub fn engine(self) -> &'static str {
        match self {
            Runner::Flm => "FastFlowLM",
            Runner::Llama => "llama.cpp",
            Runner::Remote => "remote API",
        }
    }

    /// The name of its processes, to sample their memory and CPU; none for an API elsewhere.
    pub fn process(self) -> Option<&'static str> {
        match self {
            Runner::Flm => Some("flm"),
            Runner::Llama => Some("llama-server"),
            Runner::Remote => None,
        }
    }

    /// Its server, for messages.
    pub fn server(self) -> &'static str {
        self.process().unwrap_or("the remote API")
    }
}

pub struct Runners {
    /// llama.cpp's server, when nektar has one
    llama: Option<Arc<Upstream>>,
    /// the API elsewhere, when the settings name one; replaced when they change
    remote: RwLock<Option<Arc<Remote>>>,
    /// its models as last listed, as `/v1/models` gives them to the page
    llama_models: Mutex<Vec<Value>>,
    /// held while making room for a model; the runner of the last model asked for
    active: tokio::sync::Mutex<Option<Runner>>,
    /// the router's slot folder, when nektar runs it
    slot_dir: Option<PathBuf>,
    /// the router's log, when nektar runs it: why a model couldn't load, or stopped
    log_file: Option<PathBuf>,
    /// the slot kept there at the last hand-over, until the model loads again
    kept: Mutex<Option<KeptSlot>>,
    /// each llama.cpp model's latest chat requests, newest last: a hand-over keeps the chat's
    recent: Mutex<HashMap<String, VecDeque<RecentRequest>>>,
}

/// A chat request a llama.cpp model answered, as it went to llama-server.
#[derive(Clone)]
struct RecentRequest {
    prompt_tokens: u64,
    /// how many tokens its slot held once it was answered, when known
    held: Option<u64>,
    /// a round of a conversation's turn
    round: bool,
    path: String,
    body: Value,
}

/// What a chat request to a llama.cpp model came to.
#[derive(Clone, Copy)]
pub struct Answered {
    pub prompt_tokens: u64,
    /// the tokens of its reply, thinking and calls too, when the server told
    pub reply_tokens: Option<u64>,
    /// it is a round of a conversation's turn
    pub round: bool,
}

impl Runners {
    pub fn new(
        llama: Option<Upstream>,
        remote: Option<Remote>,
        slot_dir: Option<PathBuf>,
        log_file: Option<PathBuf>,
    ) -> Self {
        let runners = Self {
            llama: llama.map(Arc::new),
            remote: RwLock::new(remote.map(Arc::new)),
            llama_models: Mutex::default(),
            active: tokio::sync::Mutex::new(None),
            slot_dir,
            log_file,
            kept: Mutex::new(None),
            recent: Mutex::default(),
        };
        // one from before is of a model nektar no longer knows it had
        runners.forget_slot(None);
        runners
    }

    pub fn llama(&self) -> Option<&Upstream> {
        self.llama.as_deref()
    }

    pub fn llama_upstream(&self) -> Option<Arc<Upstream>> {
        self.llama.clone()
    }

    /// The API elsewhere, as the settings name it now.
    pub fn remote(&self) -> Option<Arc<Remote>> {
        self.remote.read().clone()
    }

    /// Uses the API the settings name now, or none.
    pub fn set_remote(&self, remote: Option<Remote>) {
        *self.remote.write() = remote.map(Arc::new);
    }

    /// Holds back requests that would switch between the runners, or load a model, while the
    /// guard lives: as llama-server starts again.
    pub async fn hold(&self) -> tokio::sync::MutexGuard<'_, Option<Runner>> {
        self.active.lock().await
    }

    /// llama.cpp's models, listed now, as the page sees them.
    pub async fn list_llama(&self) -> Result<Vec<Value>, String> {
        let raw = self.raw_llama_models().await?;
        let models: Vec<Value> = raw.iter().map(Listed::for_page).collect();
        *self.llama_models.lock() = models.clone();
        Ok(models)
    }

    /// A llama.cpp model as last listed.
    pub fn llama_model(&self, model: &str) -> Option<Value> {
        let models = self.llama_models.lock();
        models.iter().find(|m| m["id"] == model).cloned()
    }

    /// The runner that has `model`: llama.cpp's when it lists it, else the remote API's when it
    /// lists it, else FLM's. A request that
    /// names no model goes to the runner of the last one asked for.
    pub async fn runner_for(&self, model: Option<&str>) -> Runner {
        let Some(model) = model.filter(|m| !m.is_empty()) else {
            return self.active.lock().await.unwrap_or(Runner::Flm);
        };
        if self.llama.is_some() {
            if self.llama_model(model).is_none() {
                // a model added since the last list, or one another runner has
                let _ = self.list_llama().await;
            }
            if self.llama_model(model).is_some() {
                return Runner::Llama;
            }
        }
        if let Some(remote) = self.remote() {
            if remote.model(model).is_none() {
                let _ = remote.list().await;
            }
            if remote.model(model).is_some() {
                return Runner::Remote;
            }
        }
        Runner::Flm
    }

    /// Makes room for `model` on `runner`: frees the other runner's model and, on llama.cpp,
    /// loads this one. Answers how long the load took, in seconds.
    pub async fn prepare(
        &self,
        app: &App,
        runner: Runner,
        model: Option<&str>,
    ) -> Result<f64, String> {
        if runner == Runner::Remote {
            return Ok(0.0);
        }
        let mut active = self.active.lock().await;
        match runner {
            Runner::Remote => unreachable!("answered above"),
            Runner::Flm => {
                if *active != Some(Runner::Flm)
                    && self.llama.is_some()
                    && let Err(why) = self.unload_llama(None, "switch").await
                {
                    tracing::warn!("couldn't free llama.cpp's model: {why}");
                }
                // after a restart without a model, flm serve takes a moment to answer
                app.flm_serve.wait_ready(FLM_START_TIMEOUT).await;
                app.flm_serve.mark_used();
                *active = Some(Runner::Flm);
                Ok(0.0)
            }
            Runner::Llama => {
                // after a restart, llama-server takes a moment to answer
                app.llama_serve.wait_ready().await;
                let unload = tracing::info_span!(
                    "model unload",
                    nektar.runner = Runner::Flm.id(),
                    nektar.reason = "switch",
                );
                if app.flm_serve.holds_model() == Some(true)
                    && let Err(why) = app.flm_serve.empty(&app.library).instrument(unload).await
                {
                    tracing::warn!("couldn't free flm serve's model: {why:?}");
                }
                *active = Some(Runner::Llama);
                match model {
                    Some(model) => self.load_llama(model, || model_files(app, model)).await,
                    None => Ok(0.0),
                }
            }
        }
    }

    /// Whether [`Runners::prepare`] will load `model` first: a llama.cpp model the router hasn't
    /// loaded. The chat route tells the page so, as the load takes seconds.
    pub async fn will_load(&self, runner: Runner, model: Option<&str>) -> bool {
        let (Runner::Llama, Some(model)) = (runner, model) else {
            return false;
        };
        let Ok(models) = self.raw_llama_models().await else {
            return false;
        };
        models
            .iter()
            .find(|m| m.id == model)
            .and_then(|m| m.state.as_ref())
            .is_some_and(|state| *state != LoadState::Loaded)
    }

    /// Frees whatever model the router has in memory, as before ComfyUI takes the GPU. A router
    /// that doesn't answer, or none, holds nothing.
    /// With `keep_cache`, the model's prompt cache is kept first, for when it loads again.
    pub async fn free_llama(&self, keep_cache: bool) -> Result<(), String> {
        let _switch = self.active.lock().await;
        if self.llama.is_none() {
            return Ok(());
        }
        let Ok(models) = self.raw_llama_models().await else {
            return Ok(());
        };
        let loaded = models
            .iter()
            .find(|m| m.state == Some(LoadState::Loaded))
            .map(|m| m.id.as_str());
        // with none loaded, as for the second of a turn's pictures, a slot kept stays kept
        match loaded {
            Some(model) if keep_cache => self.keep_slot(model).await,
            _ if !keep_cache => self.forget_slot(None),
            _ => {}
        }
        self.unload_llama(None, "gpu handover").await
    }

    /// Drops the prompt cache kept at a hand-over, and the chat requests a hand-over would keep:
    /// `model`'s, or any. Its options changed, or it went, or the router starts again, so it may
    /// no longer fit.
    pub fn forget_slot(&self, model: Option<&str>) {
        match model {
            Some(model) => drop(self.recent.lock().remove(model)),
            None => self.recent.lock().clear(),
        }
        self.drop_kept(model);
    }

    /// Notes a chat request `model` answered, as it went to llama-server, and what it came to: of
    /// the `keep` latest, a hand-over keeps one's cache (see [`Self::chats_request`]).
    pub fn note_request(
        &self,
        model: &str,
        answered: Answered,
        path: &str,
        body: Value,
        keep: usize,
    ) {
        let mut recent = self.recent.lock();
        let requests = recent.entry(model.to_owned()).or_default();
        requests.push_back(RecentRequest {
            prompt_tokens: answered.prompt_tokens,
            // the reply's last token is never read
            held: answered
                .reply_tokens
                .map(|reply| (answered.prompt_tokens + reply).saturating_sub(1)),
            round: answered.round,
            path: path.to_owned(),
            body,
        });
        while requests.len() > keep.max(1) {
            requests.pop_front();
        }
    }

    /// Drops the slot kept at a hand-over: `model`'s, or any.
    fn drop_kept(&self, model: Option<&str>) {
        let mut kept = self.kept.lock();
        let theirs = kept
            .as_ref()
            .is_none_or(|k| model.is_none_or(|m| k.model == m));
        if !theirs {
            return;
        }
        *kept = None;
        if let Some(dir) = &self.slot_dir {
            let _ = std::fs::remove_file(dir.join(KEPT_SLOT));
        }
    }

    /// Writes the slot that holds `model`'s chat to the slot folder: the one with the longest
    /// prompt. A router that can't, or a model with nothing cached, keeps nothing.
    ///
    /// The chat's prompt is seldom in a slot by then: with a unified KV cache, llama-server moves
    /// an idle slot's prompt to its prompt cache in RAM when the next request starts, such as a
    /// chat's follow-up questions after its reply, and that cache goes with the model. So the
    /// chat's own among the model's latest requests is asked again first, for one token:
    /// llama-server takes its prompt back from RAM into a slot, which is then the one saved.
    /// Not when a slot still holds it: asking again would cut off the reply written after the
    /// prompt, which the chat's next request goes on from.
    async fn keep_slot(&self, model: &str) {
        self.drop_kept(None);
        let (Some(upstream), Some(_)) = (&self.llama, &self.slot_dir) else {
            return;
        };
        let request = self.chats_request(model);
        let held = request.as_ref().and_then(|r| r.held);
        let mut slot = match held {
            Some(held) => slot_holding(&slots_of(upstream, model).await, held),
            None => None,
        };
        if slot.is_none() {
            if let Some(request) = request {
                bring_back(upstream, model, request).await;
            }
            slot = busiest_slot(&slots_of(upstream, model).await);
        }
        let Some(slot) = slot else {
            return;
        };
        let asked = json!({"model": model, "filename": KEPT_SLOT});
        let path = format!("/slots/{slot}?action=save");
        match upstream.post_json(&path, &asked, SLOT_TIMEOUT, None).await {
            Ok((status, answer)) if status.is_success() => {
                tracing::info!(
                    "kept {} tokens of {model}'s prompt cache for after ComfyUI ({} MB in \
                     {:.1} s)",
                    answer["n_saved"],
                    answer["n_written"].as_u64().unwrap_or(0) >> 20,
                    answer["timings"]["save_ms"].as_f64().unwrap_or(0.0) / 1000.0
                );
                *self.kept.lock() = Some(KeptSlot {
                    model: model.to_owned(),
                    slot,
                });
            }
            Ok((status, answer)) => tracing::warn!(
                "couldn't keep {model}'s prompt cache: {}",
                error_message(&answer).unwrap_or_else(|| format!("HTTP {status}"))
            ),
            Err(why) => tracing::warn!("couldn't keep {model}'s prompt cache: {why}"),
        }
    }

    /// The chat's request among `model`'s latest, which its next will start like: the newest round
    /// of a turn. A note of the turn's work, written when its context was full, is longer than the
    /// rounds after it, so length doesn't tell. Requests from other apps don't say what they are:
    /// with no round among them, the newest of those nearly as long as the longest, as a chat whose
    /// history was cut to fit comes back shorter than it was, and its follow-ups are much shorter.
    fn chats_request(&self, model: &str) -> Option<RecentRequest> {
        let recent = self.recent.lock();
        let requests = recent.get(model)?;
        if let Some(round) = requests.iter().rev().find(|r| r.round) {
            return Some(round.clone());
        }
        let longest = requests.iter().map(|r| r.prompt_tokens).max()?;
        requests
            .iter()
            .rev()
            .find(|r| r.prompt_tokens * 4 >= longest * 3)
            .cloned()
    }

    /// Reads the slot kept at a hand-over back in, once `model` has loaded again; drops one
    /// kept of another model. Either way the file is used once.
    async fn restore_slot(&self, model: &str) {
        let kept = self.kept.lock().clone();
        let Some(kept) = kept else {
            return;
        };
        if let (true, Some(upstream)) = (kept.model == model, &self.llama) {
            let asked = json!({"model": model, "filename": KEPT_SLOT});
            let path = format!("/slots/{}?action=restore", kept.slot);
            match upstream.post_json(&path, &asked, SLOT_TIMEOUT, None).await {
                Ok((status, answer)) if status.is_success() => tracing::info!(
                    "read {} tokens of {model}'s prompt cache back in {:.1} s",
                    answer["n_restored"],
                    answer["timings"]["restore_ms"].as_f64().unwrap_or(0.0) / 1000.0
                ),
                Ok((status, answer)) => tracing::warn!(
                    "couldn't read {model}'s prompt cache back: {}",
                    error_message(&answer).unwrap_or_else(|| format!("HTTP {status}"))
                ),
                Err(why) => tracing::warn!("couldn't read {model}'s prompt cache back: {why}"),
            }
        }
        self.drop_kept(None);
    }

    /// Frees `model` from the router's memory when it has it there, as before its registration
    /// goes.
    pub async fn free_llama_model(&self, model: &str) -> Result<(), String> {
        let _switch = self.active.lock().await;
        // a router that doesn't answer holds nothing that could be freed
        let Ok(models) = self.raw_llama_models().await else {
            return Ok(());
        };
        let held = models
            .iter()
            .any(|m| m.id == model && m.state.as_ref().is_some_and(LoadState::is_held));
        self.forget_slot(Some(model));
        if held {
            self.unload_llama(None, "removed").await
        } else {
            Ok(())
        }
    }

    /// Has the router read its presets again (`GET /models?reload=1`, llama.cpp b9023 on). It
    /// lists the models added and forgets those removed, and unloads a loaded one whose preset
    /// changed. Answers false when it doesn't answer.
    pub async fn reload_llama_presets(&self) -> Result<bool, String> {
        let upstream = self.llama.as_ref().ok_or("no llama-server")?;
        let Ok((status, answer)) = upstream
            .get_json("/models?reload=1", RELOAD_TIMEOUT, None)
            .await
        else {
            return Ok(false);
        };
        if status != StatusCode::OK {
            let why = error_message(&answer).unwrap_or_else(|| format!("HTTP {status}"));
            return Err(format!("llama-server couldn't read its presets: {why}"));
        }
        match router::listed(&answer) {
            Some(models) => {
                *self.llama_models.lock() = models.iter().map(Listed::for_page).collect();
            }
            None => note("llama-server", "its model list has no data"),
        }
        Ok(true)
    }

    /// The router's model list, as it gives it.
    async fn raw_llama_models(&self) -> Result<Vec<Listed>, String> {
        let upstream = self.llama.as_ref().ok_or("no llama-server")?;
        let (status, list) = upstream.get_json("/v1/models", LIST_TIMEOUT, None).await?;
        if status != StatusCode::OK {
            return Err(format!("llama-server answered HTTP {status}"));
        }
        router::listed(&list).ok_or_else(|| "llama-server's model list has no data".to_owned())
    }

    /// Loads `model` on the router, freeing any other it has, and waits until it's loaded.
    /// A server that isn't a router (no status in its list) has its one model loaded already.
    /// Loads `model` (its `files`, asked for only when it loads), unless it is loaded. Answers
    /// how long the load took, in seconds: none when it was loaded.
    async fn load_llama(
        &self,
        model: &str,
        files: impl FnOnce() -> Vec<PathBuf>,
    ) -> Result<f64, String> {
        let upstream = self.llama.as_ref().ok_or("no llama-server")?;
        let models = self
            .raw_llama_models()
            .await
            .map_err(|why| upstream.unreachable_message(why))?;
        let Some(state) = models
            .into_iter()
            .find(|m| m.id == model)
            .and_then(|m| m.state)
        else {
            return Ok(0.0);
        };
        if state == LoadState::Loaded {
            return Ok(0.0);
        }
        // asked for by a request; one llama-server put to sleep when idle is woken
        let reason = if state == LoadState::Sleeping {
            "woken"
        } else {
            "asked"
        };
        let runner = Runner::Llama.id();
        let span = tracing::info_span!(
            "model load",
            gen_ai.request.model = model,
            nektar.runner = runner,
            nektar.reason = reason,
        );
        let loaded = self
            .load_now(model, state, files)
            .instrument(span.clone())
            .await;
        match &loaded {
            Ok(load_s) => {
                metrics::model_load(model, runner, reason, Duration::from_secs_f64(*load_s));
                metrics::model_loaded(model, runner, true);
            }
            Err(_) => crate::telemetry::fail(&span, "the model didn't load"),
        }
        loaded
    }

    /// Loads `model`, in `state` now and not loaded: see [`Runners::load_llama`].
    async fn load_now(
        &self,
        model: &str,
        mut state: LoadState,
        files: impl FnOnce() -> Vec<PathBuf>,
    ) -> Result<f64, String> {
        let upstream = self.llama.as_ref().ok_or("no llama-server")?;
        if state == LoadState::Sleeping {
            // it wakes by itself on a request, but untimed: it's stopped and loaded instead
            self.unload_llama(None, "woken").await?;
            state = LoadState::Unloaded;
        }
        self.unload_llama(Some(model), "switch").await?;

        // what of its files the page cache still holds, for the log, and the rest read ahead
        let files = files();
        let cached = if files.is_empty() {
            None
        } else {
            let paths = files.clone();
            tokio::task::spawn_blocking(move || page_cache::cached(&paths))
                .await
                .ok()
        };
        let reading_ahead = (!files.is_empty())
            .then(|| tokio::task::spawn_blocking(move || page_cache::read_ahead(&files)));

        let started = Instant::now();
        if state != LoadState::Loading {
            let (status, answer) = upstream
                .post_json("/models/load", &json!({"model": model}), LIST_TIMEOUT, None)
                .await
                .map_err(|why| upstream.unreachable_message(why))?;
            if !status.is_success() {
                return Err(format!(
                    "llama-server didn't load {model}: {}",
                    error_message(&answer).unwrap_or_else(|| format!("HTTP {status}"))
                ));
            }
        }
        let mut seen_loading = false;
        // the last state it was in that Nektar doesn't know
        let mut unknown = None;
        loop {
            sleep(POLL).await;
            let models = self
                .raw_llama_models()
                .await
                .map_err(|why| upstream.unreachable_message(why))?;
            let entry = models.into_iter().find(|m| m.id == model);
            let failure = entry.as_ref().and_then(|m| m.exit_code);
            match entry.and_then(|m| m.state) {
                Some(LoadState::Loaded) => {
                    // the prompt cache kept while ComfyUI had the GPU, counted as the load's
                    self.restore_slot(model).await;
                    let load_s = started.elapsed().as_secs_f64();
                    if let Some(cached) = cached {
                        log_load(model, load_s, cached, reading_ahead).await;
                    }
                    return Ok(load_s);
                }
                Some(LoadState::Loading) => seen_loading = true,
                // a failure from before this load began shows until the load starts
                Some(LoadState::Failed) if seen_loading || started.elapsed() > STALE_FAILURE => {
                    return Err(self.load_failure(model, failure).await);
                }
                Some(LoadState::Unloaded) if seen_loading => {
                    return Err(format!("llama-server stopped loading {model}."));
                }
                Some(LoadState::Unknown(state)) if seen_loading => {
                    return Err(format!(
                        "llama-server stopped loading {model}: its state is now {}, which Nektar \
                         doesn't know.",
                        quoted(&state)
                    ));
                }
                // on its way to loaded, as far as Nektar can tell
                Some(LoadState::Unknown(state)) => unknown = Some(state),
                None => return Err(format!("llama-server no longer lists {model}.")),
                Some(LoadState::Failed | LoadState::Unloaded | LoadState::Sleeping) => {}
            }
            if started.elapsed() > LOAD_TIMEOUT {
                return Err(too_long(model, unknown.as_deref()));
            }
        }
    }

    /// Why `model` couldn't load, with its exit code: the lines of the router's log that say
    /// so, and where the log is. A router nektar didn't start has its log elsewhere.
    async fn load_failure(&self, model: &str, exit_code: Option<i64>) -> String {
        let code = exit_code.map_or(String::new(), |code| format!(" (exit code {code})"));
        let failed = format!("llama-server couldn't load {model}{code}");
        let Some(log_file) = self.log_file.clone() else {
            return format!(
                "{failed}. Nektar didn't start this llama-server, so its log is wherever it runs."
            );
        };
        let read = || {
            let (log_file, model) = (log_file.clone(), model.to_owned());
            tokio::task::spawn_blocking(move || load_log::cause(&log_file, &model))
        };
        let mut cause = read().await.unwrap_or_default();
        if cause.is_empty() {
            // the router may not have written the server's last lines yet
            sleep(POLL * 2).await;
            cause = read().await.unwrap_or_default();
        }
        let shown = load_log::shown_path(&log_file);
        if cause.is_empty() {
            format!("{failed}. Its log may say why: {shown}")
        } else {
            format!(
                "{failed}:\n{}\nThe full log is in {shown}",
                cause.join("\n")
            )
        }
    }

    /// Why asking `model` again won't help, its reply having broken off: its llama.cpp server ran
    /// out of the GPU's memory reading or answering the request, which the same request would do
    /// again. None when it ended otherwise, or when the log of the router can't tell: nektar
    /// didn't start it, or another runner has the model.
    pub async fn ran_out_of_memory(&self, model: &str) -> Option<String> {
        let log_file = self.log_file.as_ref()?;
        if self.runner_for(Some(model)).await != Runner::Llama {
            return None;
        }
        for read in 0..ENDED_READS {
            if read > 0 {
                sleep(POLL).await;
            }
            let (log_file, name) = (log_file.clone(), model.to_owned());
            let ended = tokio::task::spawn_blocking(move || load_log::ended(&log_file, &name));
            match ended.await.ok()? {
                Some(Ended::OutOfMemory) => {
                    tracing::warn!("llama.cpp ran out of GPU memory while {model} answered");
                    return Some(format!(
                        "llama.cpp ran out of GPU memory while {model} was answering. To leave \
                         more free, change the model's run options: keep more of it in system \
                         memory (--n-cpu-moe or --n-gpu-layers in its extra arguments), or give \
                         it a smaller context."
                    ));
                }
                Some(Ended::Otherwise) => return None,
                None => {}
            }
        }
        None
    }

    /// Unloads every model the router has in memory but `keep`, and waits until they're gone.
    /// `reason`, for telemetry: why (switch, gpu handover, removed, woken).
    async fn unload_llama(&self, keep: Option<&str>, reason: &str) -> Result<(), String> {
        let upstream = self.llama.as_ref().ok_or("no llama-server")?;
        let in_memory = |models: &[Listed]| -> Vec<String> {
            models
                .iter()
                .filter(|m| m.state.as_ref().is_some_and(LoadState::is_held))
                .map(|m| &m.id)
                .filter(|id| Some(id.as_str()) != keep)
                .cloned()
                .collect()
        };
        let models = self.raw_llama_models().await?;
        let mut loaded: HashSet<String> = in_memory(&models).into_iter().collect();
        if loaded.is_empty() {
            return Ok(());
        }
        let runner = Runner::Llama.id();
        let span = tracing::info_span!(
            "model unload",
            nektar.runner = runner,
            nektar.reason = reason,
            nektar.models = loaded.len(),
        );
        for model in &loaded {
            metrics::model_loaded(model, runner, false);
        }
        let unloading = async {
            for model in &loaded {
                upstream
                    .post_json(
                        "/models/unload",
                        &json!({"model": model}),
                        LIST_TIMEOUT,
                        None,
                    )
                    .await?;
            }
            let started = Instant::now();
            while !loaded.is_empty() {
                if started.elapsed() > UNLOAD_TIMEOUT {
                    return Err(format!(
                        "llama-server still has {} in memory",
                        loaded.into_iter().collect::<Vec<_>>().join(", ")
                    ));
                }
                sleep(POLL).await;
                loaded = in_memory(&self.raw_llama_models().await?)
                    .into_iter()
                    .collect();
            }
            Ok(())
        };
        unloading.instrument(span).await
    }
}

/// That `model` wasn't loaded in the time it may take, with the state it was in if Nektar doesn't
/// know it.
fn too_long(model: &str, unknown: Option<&str>) -> String {
    let mut why = format!(
        "llama-server took more than {} minutes to load {model}.",
        LOAD_TIMEOUT.as_secs() / 60
    );
    if let Some(state) = unknown {
        let state = quoted(state);
        why.push_str(&format!(
            " It gave its state as {state}, which Nektar doesn't know."
        ));
    }
    why
}

/// The files of `model` as Nektar registered it: the model, and its projector and draft, which
/// load with it. None for a model the router has from elsewhere.
fn model_files(app: &App, model: &str) -> Vec<PathBuf> {
    app.llama_models
        .get(model)
        .map(|registered| registered.files.into_iter().map(|f| f.path).collect())
        .unwrap_or_default()
}

/// Says in the log how long `model` took to load, how much of its files the page cache held
/// before, and how long asking for the rest to be read ahead took, when that's done.
async fn log_load(
    model: &str,
    load_s: f64,
    cached: page_cache::Cached,
    reading_ahead: Option<tokio::task::JoinHandle<Duration>>,
) {
    let ahead = match reading_ahead {
        Some(task) if task.is_finished() => task
            .await
            .map(|took| format!(", the rest asked for in {:.1} s", took.as_secs_f64()))
            .unwrap_or_default(),
        Some(_) => ", the rest still being asked for".to_owned(),
        None => String::new(),
    };
    tracing::info!(
        "loaded {model} in {load_s:.1} s, with {} of its files in memory{ahead}",
        page_cache::describe(cached)
    );
}

/// Asks `request` again for one token, so that llama-server takes its prompt back into a slot.
async fn bring_back(upstream: &Upstream, model: &str, request: RecentRequest) {
    let mut body = request.body;
    for key in [
        "stream",
        "stream_options",
        "max_completion_tokens",
        "n_predict",
    ] {
        body.as_object_mut().map(|b| b.remove(key));
    }
    body["max_tokens"] = json!(1);
    let why = match upstream
        .post_json(&request.path, &body, SLOT_TIMEOUT, None)
        .await
    {
        Ok((status, _)) if status.is_success() => None,
        Ok((status, answer)) => {
            Some(error_message(&answer).unwrap_or_else(|| format!("HTTP {status}")))
        }
        Err(why) => Some(why),
    };
    if let Some(why) = why {
        tracing::warn!("couldn't bring {model}'s latest prompt back to keep it: {why}");
    }
}

/// `model`'s slots, as the router's `GET /slots` tells of them; none when it doesn't.
async fn slots_of(upstream: &Upstream, model: &str) -> Vec<Slot> {
    let query = reqwest::Url::parse_with_params("http://router/slots", [("model", model)])
        .ok()
        .and_then(|url| url.query().map(str::to_owned))
        .unwrap_or_default();
    match upstream
        .get_json(&format!("/slots?{query}"), LIST_TIMEOUT, None)
        .await
    {
        Ok((status, answer)) if status.is_success() => router::slots(&answer),
        _ => Vec::new(),
    }
}

/// The context a llama.cpp model runs with, for `/health`: as listed, else the one it was
/// trained with.
pub fn llama_context(model: &Value) -> Option<u64> {
    model["context_length"]
        .as_u64()
        .or_else(|| model.pointer("/meta/n_ctx_train").and_then(Value::as_u64))
}

/// Adds the runner to each of FLM's models in `/v1/models`.
pub fn mark_flm(models: &mut [Value]) {
    for model in models {
        if let Some(model) = model.as_object_mut() {
            model.insert("runner".into(), json!(Runner::Flm.id()));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const CHAT: &str = "/v1/chat/completions";

    /// A request whose prompt had `tokens`, and no more known of it.
    fn prompt_of(tokens: u64) -> Answered {
        Answered {
            prompt_tokens: tokens,
            reply_tokens: None,
            round: false,
        }
    }

    fn upstream(llama: &fake_flm::FakeLlama) -> Upstream {
        Upstream::new(&llama.url(), "llama-server").unwrap()
    }

    /// Runners for the stand-in router, keeping slots in `dir`, with gemma loaded and a long
    /// prompt in its cache.
    async fn runners_keeping_slots(dir: &std::path::Path) -> (Runners, fake_flm::FakeLlama) {
        let llama = fake_flm::FakeLlama::start(0).await.unwrap();
        llama.set_load_time(Duration::from_millis(50));
        llama.keep_slots_in(dir.to_owned());
        let runners = Runners::new(Some(upstream(&llama)), None, Some(dir.to_owned()), None);
        runners
            .load_llama("gemma-4-26b-a4b", Vec::new)
            .await
            .unwrap();
        llama.set_cached("gemma-4-26b-a4b", 56_038);
        (runners, llama)
    }

    #[tokio::test]
    async fn a_hand_over_keeps_the_chat_s_slot_and_the_next_load_reads_it_back() {
        let dir = tempfile::tempdir().unwrap();
        let (runners, llama) = runners_keeping_slots(dir.path()).await;
        let file = dir.path().join(KEPT_SLOT);

        runners.free_llama(true).await.unwrap();
        // the slot with the prompt, written before the model went
        let save = json!({"action": "save", "slot": 1, "model": "gemma-4-26b-a4b",
                          "filename": KEPT_SLOT});
        assert_eq!(llama.slot_actions(), [save]);
        assert!(llama.loaded().is_empty());
        assert!(file.exists());
        // ComfyUI asks again before the turn's next picture: nothing to free, and it stays kept
        runners.free_llama(true).await.unwrap();
        assert_eq!(llama.slot_actions().len(), 1);
        assert!(file.exists());

        runners
            .load_llama("gemma-4-26b-a4b", Vec::new)
            .await
            .unwrap();
        assert_eq!(llama.slot_actions()[1]["action"], "restore");
        assert_eq!(llama.slot_actions()[1]["slot"], 1);
        assert_eq!(llama.cached("gemma-4-26b-a4b"), 56_038);
        // used once
        assert!(!file.exists());
        runners.unload_llama(None, "switch").await.unwrap();
        runners
            .load_llama("gemma-4-26b-a4b", Vec::new)
            .await
            .unwrap();
        assert_eq!(llama.slot_actions().len(), 2);
    }

    #[tokio::test]
    async fn a_kept_slot_isn_t_read_into_another_model_or_after_its_options_change() {
        let dir = tempfile::tempdir().unwrap();
        let (runners, llama) = runners_keeping_slots(dir.path()).await;
        let file = dir.path().join(KEPT_SLOT);

        runners.free_llama(true).await.unwrap();
        runners.load_llama("qwen3-4b", Vec::new).await.unwrap();
        assert_eq!(llama.slot_actions().len(), 1, "only the save");
        assert!(!file.exists(), "dropped");

        // kept again, then the model's options change while ComfyUI works
        runners.unload_llama(None, "switch").await.unwrap();
        runners
            .load_llama("gemma-4-26b-a4b", Vec::new)
            .await
            .unwrap();
        llama.set_cached("gemma-4-26b-a4b", 900);
        runners.free_llama(true).await.unwrap();
        assert!(file.exists());
        runners.forget_slot(Some("qwen3-4b"));
        assert!(file.exists(), "another model's options");
        runners.forget_slot(Some("gemma-4-26b-a4b"));
        assert!(!file.exists());
        runners
            .load_llama("gemma-4-26b-a4b", Vec::new)
            .await
            .unwrap();
        assert_eq!(llama.slot_actions().len(), 2, "two saves, no restore");
    }

    /// With a unified KV cache, llama-server moves the chat's prompt out of its slot when its
    /// follow-up requests start, so the slot left with the longest prompt is seldom the chat's.
    #[tokio::test]
    async fn a_hand_over_brings_the_longest_latest_prompt_back_before_keeping_it() {
        let dir = tempfile::tempdir().unwrap();
        let (runners, llama) = runners_keeping_slots(dir.path()).await;
        llama.cache_prompts();
        let request = |text: &str| {
            json!({"model": "gemma-4-26b-a4b", "stream": true, "max_tokens": 512,
                   "stream_options": {"include_usage": true},
                   "messages": [{"role": "user", "content": text}]})
        };
        let note = |tokens, text: &str| {
            runners.note_request("gemma-4-26b-a4b", prompt_of(tokens), CHAT, request(text), 5);
        };
        note(20_000, "an old turn");
        note(13_000, "a turn before its history was cut");
        note(11_000, "the turn");
        note(700, "follow-up questions");
        note(5_000, "a summary");
        note(1_800, "who is on stage");
        // another model's longer prompt counts only for it
        runners.note_request("qwen3-4b", prompt_of(50_000), CHAT, request("elsewhere"), 5);
        // what the follow-ups left in the slots
        llama.set_cached("gemma-4-26b-a4b", 1_800);

        runners.free_llama(true).await.unwrap();
        let asked = llama.requests().pop().unwrap();
        assert_eq!(
            asked["messages"][0]["content"], "the turn",
            "the old turn is too old, and the one before the cut is older"
        );
        assert_eq!(asked["max_tokens"], 1);
        assert!(asked.get("stream").is_none() && asked.get("stream_options").is_none());
        // the slot saved is the one it went to, with the turn's prompt
        let saved = std::fs::read_to_string(dir.path().join(KEPT_SLOT)).unwrap();
        let turn_tokens = request("the turn")["messages"].to_string().len();
        assert_eq!(saved, turn_tokens.to_string());

        // a model whose options change forgets its requests: nothing to ask again
        runners
            .load_llama("gemma-4-26b-a4b", Vec::new)
            .await
            .unwrap();
        runners.forget_slot(Some("gemma-4-26b-a4b"));
        let before = llama.requests().len();
        runners.free_llama(true).await.unwrap();
        assert_eq!(llama.requests().len(), before);
    }

    /// After a note the turn's rounds are much shorter than it, and it begins as no other request.
    #[tokio::test]
    async fn a_hand_over_keeps_the_turn_s_newest_round_not_the_longer_note_before_it() {
        let dir = tempfile::tempdir().unwrap();
        let (runners, llama) = runners_keeping_slots(dir.path()).await;
        llama.cache_prompts();
        let note = |tokens, round, text: &str| {
            let request = json!({"model": "gemma-4-26b-a4b",
                                 "messages": [{"role": "user", "content": text}]});
            let answered = Answered {
                round,
                ..prompt_of(tokens)
            };
            runners.note_request("gemma-4-26b-a4b", answered, CHAT, request, 16);
        };
        note(144_098, true, "the round before the note");
        note(140_431, false, "the note");
        note(103_414, true, "a round");
        note(107_552, true, "the newest round");
        note(1_100, false, "follow-up questions");
        runners.free_llama(true).await.unwrap();
        let asked = llama.requests().pop().unwrap();
        assert_eq!(asked["messages"][0]["content"], "the newest round");
    }

    /// Asked again, the slot would lose the reply after the prompt, which the next round reads.
    #[tokio::test]
    async fn a_slot_that_still_holds_the_chat_is_kept_as_it_is_with_its_reply() {
        let dir = tempfile::tempdir().unwrap();
        let (runners, llama) = runners_keeping_slots(dir.path()).await;
        let model = "gemma-4-26b-a4b";
        let answered = Answered {
            reply_tokens: Some(6_550),
            round: true,
            ..prompt_of(37_415)
        };
        let request =
            || json!({"model": model, "messages": [{"role": "user", "content": "Go on"}]});
        runners.note_request(model, answered, CHAT, request(), 16);
        llama.set_cached(model, 43_964);
        runners.free_llama(true).await.unwrap();
        assert!(llama.requests().is_empty(), "nothing asked again");
        let kept = || std::fs::read_to_string(dir.path().join(KEPT_SLOT)).unwrap();
        assert_eq!(kept(), "43964");

        // another request took the slot since, such as follow-up questions or a stopped reply
        runners.load_llama(model, Vec::new).await.unwrap();
        llama.cache_prompts();
        llama.set_cached(model, 38_020);
        runners.free_llama(true).await.unwrap();
        assert_eq!(llama.requests().len(), 1);
        assert_eq!(
            kept(),
            request()["messages"].to_string().len().to_string(),
            "the chat's prompt, brought back"
        );
    }

    #[tokio::test]
    async fn nothing_is_kept_when_the_settings_say_not_to() {
        let dir = tempfile::tempdir().unwrap();
        let (runners, llama) = runners_keeping_slots(dir.path()).await;
        runners.free_llama(false).await.unwrap();
        assert!(llama.slot_actions().is_empty());
        assert!(llama.loaded().is_empty());
        assert!(!dir.path().join(KEPT_SLOT).exists());
    }

    #[tokio::test]
    async fn nothing_is_kept_of_an_empty_cache_or_by_a_router_that_can_t() {
        let dir = tempfile::tempdir().unwrap();
        let llama = fake_flm::FakeLlama::start(0).await.unwrap();
        llama.set_load_time(Duration::from_millis(50));
        let slots = Some(dir.path().to_owned());
        let runners = Runners::new(Some(upstream(&llama)), None, slots, None);
        runners
            .load_llama("gemma-4-26b-a4b", Vec::new)
            .await
            .unwrap();
        // nothing cached: no slot to keep
        runners.free_llama(true).await.unwrap();
        assert!(llama.slot_actions().is_empty());
        assert!(llama.loaded().is_empty());

        // a router without a slot folder refuses, and the model is freed all the same
        runners
            .load_llama("gemma-4-26b-a4b", Vec::new)
            .await
            .unwrap();
        llama.set_cached("gemma-4-26b-a4b", 500);
        runners.free_llama(true).await.unwrap();
        assert_eq!(llama.slot_actions().len(), 1);
        assert!(llama.loaded().is_empty());
        runners
            .load_llama("gemma-4-26b-a4b", Vec::new)
            .await
            .unwrap();
        assert_eq!(llama.slot_actions().len(), 1, "nothing to read back");
    }
}
