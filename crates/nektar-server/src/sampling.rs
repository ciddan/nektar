//! Each model's sampling settings: its temperature, top-k, top-p, min-p and repetition penalty,
//! as Settings has them for it. They go into every chat request for that model, whatever its
//! runner, as fields of the request rather than options of the runner, so FLM's and the remote
//! API's models have them too, and changing one reloads nothing.
//!
//! A setting a model doesn't have is left out of its requests, and its runner's default holds
//! (llama-server's own, FLM's for that model, or the API's). A request that sets a field keeps
//! it: a model's settings fill in what the request leaves out. A turn's temperature is the
//! exception, in [`crate::turns`]: the page's one temperature is for the models without their
//! own, so a model's own temperature comes in its place.
//!
//! They're kept in the store, under the settings key `sampling`, and held here:
//!
//! - `GET /models/sampling`: `{"models": {"<id>": {"temperature": 1.0, "top_k": 64, ...}}}`
//! - `POST /models/sampling {"model", "temperature", "top_k", "top_p", "min_p",
//!   "repetition_penalty"}`: sets a model's, the fields left out or null being unset; with none
//!   set, the model has no settings any more. Answers as `GET`.
//!
//! The runners name the fields alike, except llama-server, whose `repeat_penalty` is the others'
//! `repetition_penalty`. A request may give the penalty by either name: it goes on by the name
//! its runner reads, and is the request's own, so the model's isn't added beside it. A remote API
//! that refuses one is asked again without it (see [`crate::remote`]).

use std::collections::BTreeMap;
use std::sync::Arc;

use axum::body::Bytes;
use axum::extract::State;
use axum::http::StatusCode;
use axum::response::Response;
use parking_lot::RwLock;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};

use crate::App;
use crate::json::reply;
use crate::runner::Runner;

/// One model's settings; each one unset keeps its runner's default.
#[derive(Debug, Default, Clone, Copy, PartialEq, Serialize, Deserialize, ts_rs::TS)]
#[serde(deny_unknown_fields)]
#[ts(optional_fields)]
pub struct Sampling {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub temperature: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub top_k: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub top_p: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub min_p: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub repetition_penalty: Option<f64>,
}

/// The largest top-k taken: more is the same as none.
const MAX_TOP_K: u32 = 1000;

impl Sampling {
    pub fn is_empty(&self) -> bool {
        *self == Self::default()
    }

    /// Why the settings can't be used, if they can't.
    fn check(&self) -> Result<(), &'static str> {
        let within = |value: Option<f64>, low: f64, high: f64| {
            value.is_none_or(|v| v.is_finite() && (low..=high).contains(&v))
        };
        if !within(self.temperature, 0.0, 2.0) {
            return Err("The temperature must be between 0 and 2.");
        }
        if self.top_k.is_some_and(|k| k > MAX_TOP_K) {
            return Err("Top-k must be between 0 and 1000.");
        }
        if !within(self.top_p, 0.0, 1.0) {
            return Err("Top-p must be between 0 and 1.");
        }
        if !within(self.min_p, 0.0, 1.0) {
            return Err("Min-p must be between 0 and 1.");
        }
        if !within(self.repetition_penalty, 0.0, 2.0) || self.repetition_penalty == Some(0.0) {
            return Err("The repetition penalty must be above 0, up to 2.");
        }
        Ok(())
    }

    /// Puts the settings into a chat request for `runner`'s model, in the names it reads, where
    /// the request doesn't set them itself. A penalty the request gives by the other name is
    /// renamed first.
    pub fn fill(&self, request: &mut Map<String, Value>, runner: Runner) {
        let (penalty, other) = match runner {
            Runner::Llama => ("repeat_penalty", "repetition_penalty"),
            Runner::Flm | Runner::Remote => ("repetition_penalty", "repeat_penalty"),
        };
        if let Some(asked) = request.remove(other) {
            request.entry(penalty).or_insert(asked);
        }
        let fields = [
            ("temperature", self.temperature.map(Value::from)),
            ("top_k", self.top_k.map(Value::from)),
            ("top_p", self.top_p.map(Value::from)),
            ("min_p", self.min_p.map(Value::from)),
            (penalty, self.repetition_penalty.map(Value::from)),
        ];
        for (field, value) in fields {
            if let Some(value) = value {
                request.entry(field).or_insert(value);
            }
        }
    }
}

/// Every model's settings, by its id.
pub type ByModel = BTreeMap<String, Sampling>;

/// The settings, as the store has them.
#[derive(Default)]
pub struct ModelSampling {
    by_model: RwLock<ByModel>,
    /// held while a change is saved, so changes go into the store one at a time
    saving: tokio::sync::Mutex<()>,
}

impl ModelSampling {
    pub fn new(by_model: ByModel) -> Self {
        Self {
            by_model: RwLock::new(by_model),
            saving: tokio::sync::Mutex::default(),
        }
    }

    /// `model`'s settings; none set when it has none.
    pub fn of(&self, model: &str) -> Sampling {
        self.by_model.read().get(model).copied().unwrap_or_default()
    }

    fn all(&self) -> ByModel {
        self.by_model.read().clone()
    }
}

fn listing(app: &App) -> Value {
    json!({"models": app.sampling.all()})
}

/// `GET /models/sampling`
pub async fn list(State(app): State<Arc<App>>) -> Response {
    reply(StatusCode::OK, listing(&app))
}

/// A change's model and its settings, from its body; none when it isn't one.
fn change(body: &[u8]) -> Option<(String, Sampling)> {
    let Ok(Value::Object(mut fields)) = serde_json::from_slice(body) else {
        return None;
    };
    let Some(Value::String(model)) = fields.remove("model") else {
        return None;
    };
    let sampling = serde_json::from_value(Value::Object(fields)).ok()?;
    Some((model.trim().to_owned(), sampling))
}

/// `POST /models/sampling`
pub async fn save(State(app): State<Arc<App>>, body: Bytes) -> Response {
    let Some((model, sampling)) = change(&body) else {
        let why = "Expected {\"model\": ..., \"temperature\", \"top_k\", \"top_p\", \"min_p\", \
                   \"repetition_penalty\"}, each a number or null.";
        return reply(StatusCode::BAD_REQUEST, json!({"error": why}));
    };
    if model.is_empty() || model.len() > 512 {
        return reply(
            StatusCode::BAD_REQUEST,
            json!({"error": "Name the model the settings are for."}),
        );
    }
    if let Err(why) = sampling.check() {
        return reply(StatusCode::BAD_REQUEST, json!({"error": why}));
    }
    let _saving = app.sampling.saving.lock().await;
    let mut next = app.sampling.all();
    if sampling.is_empty() {
        next.remove(&model);
    } else {
        next.insert(model, sampling);
    }
    let saved = next.clone();
    if let Err(error) = app
        .store
        .run(move |store| store.save_sampling(&saved))
        .await
    {
        return crate::store_routes::failure(error);
    }
    *app.sampling.by_model.write() = next;
    reply(StatusCode::OK, listing(&app))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn gemma() -> Sampling {
        Sampling {
            temperature: Some(1.0),
            top_k: Some(64),
            top_p: Some(0.95),
            min_p: None,
            repetition_penalty: Some(1.1),
        }
    }

    #[test]
    fn a_model_s_settings_fill_what_the_request_leaves_out() {
        let mut request = Map::new();
        request.insert("temperature".into(), json!(0.2));
        gemma().fill(&mut request, Runner::Flm);
        assert_eq!(
            Value::Object(request),
            json!({"temperature": 0.2, "top_k": 64, "top_p": 0.95, "repetition_penalty": 1.1})
        );
    }

    #[test]
    fn llama_server_has_its_own_name_for_the_repetition_penalty() {
        let mut request = Map::new();
        gemma().fill(&mut request, Runner::Llama);
        assert_eq!(request["repeat_penalty"], 1.1);
        assert!(!request.contains_key("repetition_penalty"));
        let mut request = Map::new();
        gemma().fill(&mut request, Runner::Remote);
        assert_eq!(request["repetition_penalty"], 1.1);
    }

    #[test]
    fn a_request_s_penalty_by_either_name_is_its_own_in_the_runner_s_name() {
        // the other runners' name, to llama-server: renamed, and the model's isn't added
        let mut request = Map::new();
        request.insert("repetition_penalty".into(), json!(1.3));
        gemma().fill(&mut request, Runner::Llama);
        assert_eq!(request["repeat_penalty"], 1.3);
        assert!(!request.contains_key("repetition_penalty"));
        // llama-server's name, to FLM or an API: the same the other way
        for runner in [Runner::Flm, Runner::Remote] {
            let mut request = Map::new();
            request.insert("repeat_penalty".into(), json!(1.3));
            gemma().fill(&mut request, runner);
            assert_eq!(request["repetition_penalty"], 1.3);
            assert!(!request.contains_key("repeat_penalty"));
        }
        // both: the runner's own name wins
        let mut request = Map::new();
        request.insert("repeat_penalty".into(), json!(1.2));
        request.insert("repetition_penalty".into(), json!(1.3));
        gemma().fill(&mut request, Runner::Llama);
        assert_eq!(request["repeat_penalty"], 1.2);
        assert!(!request.contains_key("repetition_penalty"));
    }

    #[test]
    fn a_change_names_its_model_and_nothing_else_but_settings() {
        let (model, sampling) =
            change(br#"{"model": " gemma ", "top_k": 64, "top_p": null}"#).unwrap();
        assert_eq!(model, "gemma");
        assert_eq!(
            sampling,
            Sampling {
                top_k: Some(64),
                ..Sampling::default()
            }
        );
        assert!(change(br#"{"top_k": 64}"#).is_none());
        assert!(change(br#"{"model": "m", "top_z": 3}"#).is_none());
        assert!(change(br#"{"model": "m", "top_k": -1}"#).is_none());
        assert!(change(br#"{"model": "m", "temperature": "hot"}"#).is_none());
    }

    #[test]
    fn settings_out_of_range_are_refused() {
        let refused = |sampling: Sampling| sampling.check().unwrap_err();
        let none = Sampling::default();
        assert!(none.check().is_ok() && gemma().check().is_ok());
        assert!(
            refused(Sampling {
                temperature: Some(2.5),
                ..none
            })
            .contains("temperature")
        );
        assert!(
            refused(Sampling {
                temperature: Some(f64::NAN),
                ..none
            })
            .contains("temperature")
        );
        assert!(
            refused(Sampling {
                top_k: Some(5000),
                ..none
            })
            .contains("Top-k")
        );
        assert!(
            refused(Sampling {
                top_p: Some(1.5),
                ..none
            })
            .contains("Top-p")
        );
        assert!(
            refused(Sampling {
                min_p: Some(-0.1),
                ..none
            })
            .contains("Min-p")
        );
        assert!(
            refused(Sampling {
                repetition_penalty: Some(0.0),
                ..none
            })
            .contains("repetition penalty")
        );
    }
}
