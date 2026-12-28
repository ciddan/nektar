//! What llama-server answers of its models and their slots, read into types. A server that isn't
//! a router lists its one model without a status.
//!
//! A state Nektar doesn't know is kept by its word ([`LoadState::Unknown`]) and treated as one
//! that isn't loaded yet; any other part it doesn't know is left out, and said in the log
//! (`answers`).

use serde::Deserialize;
use serde_json::{Map, Value, json};

use super::Runner;
use crate::answers::{known, note, quoted};

const PROGRAM: &str = "llama-server";

/// Where a model of the router's is.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LoadState {
    Unloaded,
    Loading,
    Loaded,
    /// loaded, then idle long enough (`--sleep-idle-seconds`) that its memory was freed; a
    /// request wakes it
    Sleeping,
    /// unloaded, after a load that failed
    Failed,
    /// one Nektar doesn't know, by its word
    Unknown(String),
}

impl LoadState {
    fn named(value: &str, failed: bool) -> Self {
        match value {
            "loaded" => Self::Loaded,
            "loading" => Self::Loading,
            "sleeping" => Self::Sleeping,
            "unloaded" if !failed => Self::Unloaded,
            "unloaded" => Self::Failed,
            other => {
                note(PROGRAM, &format!("a model's state is {}", quoted(other)));
                if failed {
                    Self::Failed
                } else {
                    Self::Unknown(other.to_owned())
                }
            }
        }
    }

    /// Whether the router has the model in memory, or is getting it there.
    pub fn is_held(&self) -> bool {
        match self {
            Self::Loaded | Self::Loading | Self::Sleeping => true,
            Self::Unloaded | Self::Failed | Self::Unknown(_) => false,
        }
    }
}

/// A model in the list.
#[derive(Clone, Debug)]
pub struct Listed {
    pub id: String,
    /// where it is; none for a server that isn't a router
    pub state: Option<LoadState>,
    /// what its server ended with, when its load failed
    pub exit_code: Option<i64>,
    /// the context its preset gives it, else the one it runs with, once loaded
    context: Option<u64>,
    /// what it reads: text, pictures
    inputs: Option<Vec<String>>,
    /// the entry whole, for the page
    entry: Map<String, Value>,
}

impl Listed {
    /// None for an entry without an id, which nothing could be asked of.
    fn read(entry: &Value) -> Option<Self> {
        let Some(id) = known::<String>(PROGRAM, "a model's id", entry.get("id")) else {
            note(PROGRAM, "a model in its list has no id");
            return None;
        };
        let part = |path: &str| entry.pointer(path);
        let value = known::<String>(PROGRAM, "a model's status.value", part("/status/value"));
        if value.is_none() && entry.get("status").is_some() {
            note(PROGRAM, "a model's status has no value");
        }
        let failed = known(PROGRAM, "a model's status.failed", part("/status/failed"));
        let preset = known::<String>(PROGRAM, "a model's status.preset", part("/status/preset"));
        let runs_with = known::<u64>(PROGRAM, "a model's meta.n_ctx", part("/meta/n_ctx"));
        Some(Self {
            id,
            state: value.map(|value| LoadState::named(&value, failed.unwrap_or(false))),
            exit_code: known(PROGRAM, "a model's exit code", part("/status/exit_code")),
            context: preset
                .and_then(|preset| preset_context(&preset))
                .or(runs_with.filter(|&n| n > 0)),
            inputs: known(
                PROGRAM,
                "a model's input modalities",
                part("/architecture/input_modalities"),
            ),
            entry: entry.as_object().cloned().unwrap_or_default(),
        })
    }

    /// As `/v1/models` gives it to the page: its runner, what it reads, whether it's loaded, and
    /// the context it runs with. llama.cpp's own `context_length` is the one the model was
    /// trained with; the one it runs with is in its preset, or, once loaded, in `meta.n_ctx`. The
    /// router's status (with the command it runs) stays out.
    pub fn for_page(&self) -> Value {
        let mut model = self.entry.clone();
        let has_status = model.remove("status").is_some();
        model.remove("context_length");
        model.insert("owned_by".into(), json!(Runner::Llama.id()));
        model.insert("runner".into(), json!(Runner::Llama.id()));
        if let Some(inputs) = &self.inputs {
            model.insert("input_modalities".into(), json!(inputs));
        }
        // a server that isn't a router has its one model loaded
        let loaded = !has_status || self.state == Some(LoadState::Loaded);
        model.insert("loaded".into(), json!(loaded));
        if let Some(context) = self.context {
            model.insert("context_length".into(), json!(context));
        }
        Value::Object(model)
    }
}

/// The models in an answer that lists them; none when it doesn't. One that can't be read is left
/// out.
pub fn listed(answer: &Value) -> Option<Vec<Listed>> {
    let models = answer.get("data")?.as_array()?;
    Some(models.iter().filter_map(Listed::read).collect())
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

/// A slot of a model's server (`GET /slots`).
#[derive(Clone, Copy, Debug, Deserialize)]
pub struct Slot {
    id: u64,
    /// how many tokens it holds; left out by a llama.cpp that doesn't say
    #[serde(default)]
    n_prompt_tokens: Option<u64>,
}

/// The slots in an answer that lists them. One that can't be read is left out.
pub fn slots(answer: &Value) -> Vec<Slot> {
    let Some(slots) = answer.as_array() else {
        note(PROGRAM, "its slots aren't a list");
        return Vec::new();
    };
    slots
        .iter()
        .filter_map(|slot| {
            let slot: Slot = known(PROGRAM, "a slot", Some(slot))?;
            if slot.n_prompt_tokens.is_none() {
                note(PROGRAM, "a slot has no n_prompt_tokens");
            }
            Some(slot)
        })
        .collect()
}

/// The slot that holds just `tokens`: a request's prompt and the reply to it. Any later request
/// in that slot would have changed the count.
pub fn slot_holding(slots: &[Slot], tokens: u64) -> Option<u64> {
    slots
        .iter()
        .find(|slot| slot.n_prompt_tokens == Some(tokens))
        .map(|slot| slot.id)
}

/// The slot with the longest prompt cached: the chat's. None when none has any.
pub fn busiest_slot(slots: &[Slot]) -> Option<u64> {
    slots
        .iter()
        .filter(|slot| slot.n_prompt_tokens.unwrap_or(0) > 0)
        .max_by_key(|slot| slot.n_prompt_tokens)
        .map(|slot| slot.id)
}

/// The message of an OpenAI-style error answer.
pub fn error_message(answer: &Value) -> Option<String> {
    let error = answer.get("error")?;
    error
        .get("message")
        .or(Some(error))
        .and_then(Value::as_str)
        .map(str::to_owned)
}

#[cfg(test)]
mod tests {
    use super::super::llama_context;
    use super::*;

    fn router_model(id: &str, value: &str, preset: &str) -> Value {
        json!({
            "id": id, "object": "model", "owned_by": "llamacpp", "context_length": 262144,
            "status": {"value": value, "args": ["llama-server"], "preset": preset},
            "architecture": {"input_modalities": ["text", "image"], "output_modalities": ["text"]},
        })
    }

    fn read(entry: &Value) -> Listed {
        Listed::read(entry).unwrap()
    }

    #[test]
    fn a_router_model_shows_its_runner_its_inputs_and_the_context_it_runs_with() {
        let raw = router_model(
            "gemma",
            "unloaded",
            "[gemma]\nmodel = /m.gguf\nctx-size = 8192\n",
        );
        let model = read(&raw).for_page();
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
        let model = read(&raw).for_page();
        assert_eq!(model["context_length"], 16384);
        assert_eq!(model["loaded"], true);

        let raw = router_model("gemma", "unloaded", "[gemma]\nmodel = /m.gguf\n");
        assert!(read(&raw).for_page().get("context_length").is_none());
    }

    #[test]
    fn a_plain_server_s_one_model_is_loaded() {
        let raw = json!({"id": "m.gguf", "object": "model", "meta": {"n_ctx_train": 4096}});
        let model = read(&raw).for_page();
        assert_eq!(model["loaded"], true);
        assert_eq!(llama_context(&model), Some(4096));
        assert_eq!(read(&raw).state, None);
    }

    #[test]
    fn load_states() {
        let state = |value: &str| read(&router_model("a", value, "")).state.unwrap();
        assert_eq!(state("loaded"), LoadState::Loaded);
        assert_eq!(state("loading"), LoadState::Loading);
        assert_eq!(state("unloaded"), LoadState::Unloaded);
        assert_eq!(state("sleeping"), LoadState::Sleeping);
        assert_eq!(state("warming"), LoadState::Unknown("warming".into()));
        assert!(!state("warming").is_held());
        let mut failed = router_model("a", "unloaded", "");
        failed["status"]["failed"] = json!(true);
        failed["status"]["exit_code"] = json!(1);
        let failed = read(&failed);
        assert_eq!(failed.state, Some(LoadState::Failed));
        assert_eq!(failed.exit_code, Some(1));
    }

    #[test]
    fn what_isn_t_as_nektar_knows_it_is_left_out_and_the_rest_kept() {
        // a model without an id is no model; the others are listed
        let answer = json!({"object": "list", "data": [
            {"object": "model"}, "gemma", router_model("a", "loaded", "")]});
        let ids = |answer: &Value| -> Option<Vec<String>> {
            Some(listed(answer)?.into_iter().map(|m| m.id).collect())
        };
        assert_eq!(ids(&answer), Some(vec!["a".to_owned()]));
        assert_eq!(ids(&json!({"models": []})), None);
        assert_eq!(ids(&json!({"data": {}})), None);

        // parts in another shape don't take the state with them
        let mut odd = router_model("a", "loading", "");
        odd["status"]["preset"] = json!({"ctx-size": 8192});
        odd["status"]["exit_code"] = json!("none");
        odd["status"]["failed"] = json!("no");
        odd["architecture"] = json!([]);
        odd["meta"] = json!({"n_ctx": "8192"});
        let odd = read(&odd);
        assert_eq!(odd.state, Some(LoadState::Loading));
        assert_eq!((odd.exit_code, odd.context), (None, None));
        // a status without a state: as today no state, and not shown as loaded
        let mut stateless = router_model("a", "loaded", "");
        stateless["status"] = json!("loaded");
        assert_eq!(read(&stateless).state, None);
        assert_eq!(read(&stateless).for_page()["loaded"], false);
    }

    #[test]
    fn a_slot_is_found_by_what_it_holds() {
        let slots = slots(&json!([
            {"id": 0, "n_prompt_tokens": 40}, {"id": 1, "n_prompt_tokens": 900, "is_processing": false},
            {"id": 2}, {"n_prompt_tokens": 5000}, {"id": 3, "n_prompt_tokens": null}]));
        assert_eq!(slots.len(), 4);
        assert_eq!(slot_holding(&slots, 40), Some(0));
        assert_eq!(slot_holding(&slots, 41), None);
        assert_eq!(busiest_slot(&slots), Some(1));
        assert_eq!(busiest_slot(&slots[2..]), None);
        assert!(super::slots(&json!({"slots": []})).is_empty());
    }

    #[test]
    fn preset_contexts() {
        assert_eq!(preset_context("[a]\nc = 4096"), Some(4096));
        assert_eq!(preset_context("[a]\nctx-size=0\n"), None);
        assert_eq!(preset_context("[a]\nmodel = x"), None);
    }
}
