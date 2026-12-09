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

use std::collections::HashSet;
use std::sync::{Arc, Mutex, RwLock};
use std::time::{Duration, Instant};

use axum::http::StatusCode;
use serde_json::{Value, json};
use tokio::time::sleep;

use crate::App;
use crate::remote::Remote;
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

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Runner {
    Flm,
    Llama,
    /// an OpenAI-compatible API elsewhere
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
}

impl Runners {
    pub fn new(llama_url: Option<&str>, remote: Option<Remote>) -> Result<Self, String> {
        let llama = llama_url
            .map(|url| Upstream::new(url, "llama-server").map(Arc::new))
            .transpose()?;
        Ok(Self {
            llama,
            remote: RwLock::new(remote.map(Arc::new)),
            llama_models: Mutex::default(),
            active: tokio::sync::Mutex::new(None),
        })
    }

    pub fn llama(&self) -> Option<&Upstream> {
        self.llama.as_deref()
    }

    pub fn llama_upstream(&self) -> Option<Arc<Upstream>> {
        self.llama.clone()
    }

    /// The API elsewhere, as the settings name it now.
    pub fn remote(&self) -> Option<Arc<Remote>> {
        self.remote.read().unwrap().clone()
    }

    /// Uses the API the settings name now, or none.
    pub fn set_remote(&self, remote: Option<Remote>) {
        *self.remote.write().unwrap() = remote.map(Arc::new);
    }

    /// Holds back requests that would switch between the runners, or load a model, while the
    /// guard lives: as llama-server starts again.
    pub async fn hold(&self) -> tokio::sync::MutexGuard<'_, Option<Runner>> {
        self.active.lock().await
    }

    /// llama.cpp's models, listed now, as the page sees them.
    pub async fn list_llama(&self) -> Result<Vec<Value>, String> {
        let raw = self.raw_llama_models().await?;
        let models: Vec<Value> = raw.iter().map(page_entry).collect();
        *self.llama_models.lock().unwrap() = models.clone();
        Ok(models)
    }

    /// A llama.cpp model as last listed.
    pub fn llama_model(&self, model: &str) -> Option<Value> {
        let models = self.llama_models.lock().unwrap();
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
                    && let Err(why) = self.unload_llama(None).await
                {
                    eprintln!("nektar: couldn't free llama.cpp's model: {why}");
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
                if app.flm_serve.holds_model() == Some(true)
                    && let Err(why) = app.flm_serve.empty(&app.library).await
                {
                    eprintln!("nektar: couldn't free flm serve's model: {why:?}");
                }
                *active = Some(Runner::Llama);
                match model {
                    Some(model) => self.load_llama(model).await,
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
            .find(|m| m["id"] == model)
            .and_then(load_state)
            .is_some_and(|state| state != LoadState::Loaded)
    }

    /// Frees whatever model the router has in memory, as before ComfyUI takes the GPU. A router
    /// that doesn't answer, or none, holds nothing.
    pub async fn free_llama(&self) -> Result<(), String> {
        let _switch = self.active.lock().await;
        if self.llama.is_none() || self.raw_llama_models().await.is_err() {
            return Ok(());
        }
        self.unload_llama(None).await
    }

    /// Frees `model` from the router's memory when it has it there, as before its registration
    /// goes.
    pub async fn free_llama_model(&self, model: &str) -> Result<(), String> {
        let _switch = self.active.lock().await;
        // a router that doesn't answer holds nothing that could be freed
        let Ok(models) = self.raw_llama_models().await else {
            return Ok(());
        };
        let held = models.iter().any(|m| {
            m["id"] == model
                && matches!(
                    load_state(m),
                    Some(LoadState::Loaded | LoadState::Loading | LoadState::Sleeping)
                )
        });
        if held {
            self.unload_llama(None).await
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
        if let Some(Value::Array(models)) = answer.get("data") {
            *self.llama_models.lock().unwrap() = models.iter().map(page_entry).collect();
        }
        Ok(true)
    }

    /// The router's model list, as it gives it.
    async fn raw_llama_models(&self) -> Result<Vec<Value>, String> {
        let upstream = self.llama.as_ref().ok_or("no llama-server")?;
        let (status, list) = upstream.get_json("/v1/models", LIST_TIMEOUT, None).await?;
        if status != StatusCode::OK {
            return Err(format!("llama-server answered HTTP {status}"));
        }
        match list.get("data") {
            Some(Value::Array(models)) => Ok(models.clone()),
            _ => Err("llama-server's model list has no data".to_owned()),
        }
    }

    /// Loads `model` on the router, freeing any other it has, and waits until it's loaded.
    /// A server that isn't a router (no status in its list) has its one model loaded already.
    async fn load_llama(&self, model: &str) -> Result<f64, String> {
        let upstream = self.llama.as_ref().ok_or("no llama-server")?;
        let models = self
            .raw_llama_models()
            .await
            .map_err(|why| upstream.unreachable_message(why))?;
        let Some(mut state) = models
            .iter()
            .find(|m| m["id"] == model)
            .and_then(load_state)
        else {
            return Ok(0.0);
        };
        if state == LoadState::Loaded {
            return Ok(0.0);
        }
        if state == LoadState::Sleeping {
            // it wakes by itself on a request, but untimed: it's stopped and loaded instead
            self.unload_llama(None).await?;
            state = LoadState::Unloaded;
        }
        self.unload_llama(Some(model)).await?;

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
        loop {
            sleep(POLL).await;
            let models = self
                .raw_llama_models()
                .await
                .map_err(|why| upstream.unreachable_message(why))?;
            let entry = models.iter().find(|m| m["id"] == model);
            let failure = entry.and_then(|m| m["status"]["exit_code"].as_i64());
            match entry.and_then(load_state) {
                Some(LoadState::Loaded) => return Ok(started.elapsed().as_secs_f64()),
                Some(LoadState::Loading) => seen_loading = true,
                // a failure from before this load began shows until the load starts
                Some(LoadState::Failed) if seen_loading || started.elapsed() > STALE_FAILURE => {
                    let code = failure.map_or(String::new(), |code| format!(" (exit code {code})"));
                    return Err(format!(
                        "llama-server couldn't load {model}{code}. Its log says why."
                    ));
                }
                Some(LoadState::Unloaded) if seen_loading => {
                    return Err(format!("llama-server stopped loading {model}."));
                }
                None => return Err(format!("llama-server no longer lists {model}.")),
                _ => {}
            }
            if started.elapsed() > LOAD_TIMEOUT {
                return Err(format!(
                    "llama-server took more than {} minutes to load {model}.",
                    LOAD_TIMEOUT.as_secs() / 60
                ));
            }
        }
    }

    /// Unloads every model the router has in memory but `keep`, and waits until they're gone.
    async fn unload_llama(&self, keep: Option<&str>) -> Result<(), String> {
        let upstream = self.llama.as_ref().ok_or("no llama-server")?;
        let in_memory = |models: &[Value]| -> Vec<String> {
            models
                .iter()
                .filter(|m| {
                    matches!(
                        load_state(m),
                        Some(LoadState::Loaded | LoadState::Loading | LoadState::Sleeping)
                    )
                })
                .filter_map(|m| m["id"].as_str())
                .filter(|id| Some(*id) != keep)
                .map(str::to_owned)
                .collect()
        };
        let models = self.raw_llama_models().await?;
        let mut loaded: HashSet<String> = in_memory(&models).into_iter().collect();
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
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum LoadState {
    Unloaded,
    Loading,
    Loaded,
    /// loaded, then idle long enough (`--sleep-idle-seconds`) that its memory was freed; a
    /// request wakes it
    Sleeping,
    /// unloaded, after a load that failed
    Failed,
}

/// Where a model in the router's list stands; None for a server that isn't a router.
fn load_state(model: &Value) -> Option<LoadState> {
    let status = model.get("status")?;
    Some(match status["value"].as_str()? {
        "loaded" => LoadState::Loaded,
        "loading" => LoadState::Loading,
        "sleeping" => LoadState::Sleeping,
        _ if status["failed"] == true => LoadState::Failed,
        _ => LoadState::Unloaded,
    })
}

/// The message of an OpenAI-style error answer.
fn error_message(answer: &Value) -> Option<String> {
    let error = answer.get("error")?;
    error
        .get("message")
        .or(Some(error))
        .and_then(Value::as_str)
        .map(str::to_owned)
}

/// A model in llama.cpp's list, as `/v1/models` gives it to the page: its runner, what it reads,
/// whether it's loaded, and the context it runs with. llama.cpp's own `context_length` is the
/// one the model was trained with; the one it runs with is in its preset, or, once loaded, in
/// `meta.n_ctx`. The router's status (with the command it runs) stays out.
fn page_entry(raw: &Value) -> Value {
    let mut model = raw.as_object().cloned().unwrap_or_default();
    let status = model.remove("status");
    model.remove("context_length");
    model.insert("owned_by".into(), json!(Runner::Llama.id()));
    model.insert("runner".into(), json!(Runner::Llama.id()));
    let modalities = raw.pointer("/architecture/input_modalities").cloned();
    if let Some(modalities) = modalities.filter(Value::is_array) {
        model.insert("input_modalities".into(), modalities);
    }
    let loaded = match &status {
        Some(status) => status["value"] == "loaded",
        None => true,
    };
    model.insert("loaded".into(), json!(loaded));
    let context = status
        .as_ref()
        .and_then(|s| s["preset"].as_str())
        .and_then(preset_context)
        .or_else(|| {
            raw.pointer("/meta/n_ctx")
                .and_then(Value::as_u64)
                .filter(|&n| n > 0)
        });
    if let Some(context) = context {
        model.insert("context_length".into(), json!(context));
    }
    Value::Object(model)
}

/// The context size a router preset sets (`ctx-size`, or its short name `c`).
fn preset_context(preset: &str) -> Option<u64> {
    preset.lines().find_map(|line| {
        let (key, value) = line.split_once('=')?;
        matches!(key.trim(), "ctx-size" | "c")
            .then(|| value.trim().parse().ok())
            .flatten()
            .filter(|&n| n > 0)
    })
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

    fn router_model(id: &str, value: &str, preset: &str) -> Value {
        json!({
            "id": id, "object": "model", "owned_by": "llamacpp", "context_length": 262144,
            "status": {"value": value, "args": ["llama-server"], "preset": preset},
            "architecture": {"input_modalities": ["text", "image"], "output_modalities": ["text"]},
        })
    }

    #[test]
    fn a_router_model_shows_its_runner_its_inputs_and_the_context_it_runs_with() {
        let raw = router_model(
            "gemma",
            "unloaded",
            "[gemma]\nmodel = /m.gguf\nctx-size = 8192\n",
        );
        let model = page_entry(&raw);
        assert_eq!(model["owned_by"], "llama.cpp");
        assert_eq!(model["runner"], "llama.cpp");
        assert_eq!(model["input_modalities"], json!(["text", "image"]));
        assert_eq!(model["context_length"], 8192);
        assert_eq!(model["loaded"], false);
        assert!(
            model.get("status").is_none(),
            "the command it runs stays out"
        );
    }

    #[test]
    fn without_a_preset_context_a_loaded_model_gives_its_own() {
        let mut raw = router_model("gemma", "loaded", "[gemma]\nmodel = /m.gguf\n");
        raw["meta"] = json!({"n_ctx": 16384, "n_ctx_train": 262144});
        let model = page_entry(&raw);
        assert_eq!(model["context_length"], 16384);
        assert_eq!(model["loaded"], true);

        let raw = router_model("gemma", "unloaded", "[gemma]\nmodel = /m.gguf\n");
        assert!(page_entry(&raw).get("context_length").is_none());
    }

    #[test]
    fn a_plain_server_s_one_model_is_loaded() {
        let raw = json!({"id": "m.gguf", "object": "model", "meta": {"n_ctx_train": 4096}});
        let model = page_entry(&raw);
        assert_eq!(model["loaded"], true);
        assert_eq!(llama_context(&model), Some(4096));
        assert_eq!(load_state(&raw), None);
    }

    #[test]
    fn load_states() {
        assert_eq!(
            load_state(&router_model("a", "loaded", "")),
            Some(LoadState::Loaded)
        );
        assert_eq!(
            load_state(&router_model("a", "loading", "")),
            Some(LoadState::Loading)
        );
        assert_eq!(
            load_state(&router_model("a", "unloaded", "")),
            Some(LoadState::Unloaded)
        );
        assert_eq!(
            load_state(&router_model("a", "sleeping", "")),
            Some(LoadState::Sleeping)
        );
        let mut failed = router_model("a", "unloaded", "");
        failed["status"]["failed"] = json!(true);
        assert_eq!(load_state(&failed), Some(LoadState::Failed));
    }

    #[test]
    fn preset_contexts() {
        assert_eq!(preset_context("[a]\nc = 4096"), Some(4096));
        assert_eq!(preset_context("[a]\nctx-size=0\n"), None);
        assert_eq!(preset_context("[a]\nmodel = x"), None);
    }
}
