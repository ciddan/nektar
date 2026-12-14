//! An OpenAI-compatible API elsewhere, the third runner: OpenAI's own, OpenRouter's, or a vLLM,
//! Ollama or LM Studio server on another machine. It needs no loading or freeing; its models are
//! the ones its `/v1/models` lists (or the settings name), and a chat for one of them goes there.
//!
//! Its list says less than the local runners' do. Some lists give a model's context and whether
//! it reads pictures (OpenRouter's, vLLM's); for the rest, the settings say.
//!
//! Its settings are in nektar's config file, and its key in a file beside it that only its owner
//! can read; the page reads and saves them, but never the key, only whether there is one:
//!
//! - `GET /remote`: the settings, whether there is a key, what the environment sets in their
//!   place, and whether the API answers, with its models or why not
//! - `POST /remote/settings {"url", "name", "models", "context", "pictures", "key"}`: saves them
//!   and uses the API they name from then on. A `key` left out keeps the one there is; null or
//!   `""` takes it away.
//!
//! APIs differ in the request fields they take. One that refuses a field by name (OpenAI's
//! reasoning models refuse `temperature`) gets the request again without it, and that model's
//! requests go without it from then on.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::time::{Duration, Instant};

use axum::body::Bytes;
use axum::extract::State;
use axum::http::StatusCode;
use axum::response::Response;
use parking_lot::Mutex;
use serde_json::{Map, Value, json};

use crate::json::reply;
use crate::reasoning::{Caps, Effort};
use crate::serve_settings::{self, RemoteSettings};
use crate::upstream::Upstream;
use crate::{App, Config};

/// How long its model list may take.
const LIST_TIMEOUT: Duration = Duration::from_secs(15);
/// How long a list stays fresh: the page asks every few seconds, and the API is elsewhere.
const FRESH: Duration = Duration::from_secs(30);
/// The context of a model neither its list nor the settings give one for.
const DEFAULT_CONTEXT: u64 = 32768;
/// Request fields an API may refuse, which a request can do without.
const DROPPABLE: [&str; 11] = [
    "temperature",
    "top_p",
    "top_k",
    "min_p",
    "repetition_penalty",
    "max_completion_tokens",
    "max_tokens",
    "stream_options",
    "presence_penalty",
    "frequency_penalty",
    "reasoning_effort",
];
/// Words in the names of models that don't chat: embeddings, speech, pictures, moderation.
const NOT_CHAT: [&str; 10] = [
    "embed",
    "whisper",
    "tts",
    "dall-e",
    "moderation",
    "transcribe",
    "realtime",
    "davinci",
    "babbage",
    "sora",
];

/// A model list, as the page sees it, or why there is none.
type Listed = Result<Vec<Value>, String>;

pub struct Remote {
    pub upstream: Arc<Upstream>,
    settings: RemoteSettings,
    /// the heading of its models
    name: String,
    /// its models as last listed, for the page, and when
    listed: Mutex<Option<(Instant, Listed)>>,
    /// per model, the request fields it refused
    refused: Mutex<HashMap<String, HashSet<String>>>,
    /// per model, the reasoning levels it refused, while it takes others
    refused_levels: Mutex<HashMap<String, HashSet<Effort>>>,
}

impl Remote {
    /// The API the config file names, or the environment or command line in its place, with
    /// its key; none when nothing names one.
    pub fn from_config(config: &Config) -> Result<Option<Self>, String> {
        let file = config.config_file.as_deref();
        let mut settings = match file {
            Some(file) => serve_settings::read_remote(file)?,
            None => RemoteSettings::default(),
        };
        if let Some(url) = &config.remote_url {
            settings.url = Some(url.clone());
        }
        let key = config
            .remote_key
            .clone()
            .or_else(|| file.and_then(serve_settings::read_remote_key));
        Self::new(settings, key)
    }

    /// The API the settings name, with `key`; none when they name none.
    pub fn new(settings: RemoteSettings, key: Option<String>) -> Result<Option<Self>, String> {
        let Some(url) = settings.url.clone() else {
            return Ok(None);
        };
        let host = url::Url::parse(&url)
            .ok()
            .and_then(|u| u.host_str().map(str::to_owned))
            .unwrap_or_else(|| url.clone());
        let name = settings.name.clone().unwrap_or(host);
        let upstream = Upstream::outside(&url, name.clone(), key)?;
        Ok(Some(Self {
            upstream: Arc::new(upstream),
            settings,
            name,
            listed: Mutex::default(),
            refused: Mutex::default(),
            refused_levels: Mutex::default(),
        }))
    }

    /// The heading of its models.
    pub fn name(&self) -> &str {
        &self.name
    }

    /// Its models, as the page sees them: the list of a moment ago, or a new one.
    pub async fn list(&self) -> Result<Vec<Value>, String> {
        if let Some((when, list)) = &*self.listed.lock()
            && when.elapsed() < FRESH
        {
            return list.clone();
        }
        let list = self.fetch().await;
        *self.listed.lock() = Some((Instant::now(), list.clone()));
        list
    }

    /// One of its models, as last listed.
    pub fn model(&self, id: &str) -> Option<Value> {
        let listed = self.listed.lock();
        let (_, Ok(models)) = listed.as_ref()? else {
            return None;
        };
        models.iter().find(|m| m["id"] == id).cloned()
    }

    /// Takes away the fields `model` refused before, and a reasoning level it refused.
    pub fn without_refused(&self, model: &str, request: &mut Map<String, Value>) {
        if let Some(fields) = self.refused.lock().get(model) {
            for field in fields {
                request.remove(field);
            }
        }
        let level = request
            .get("reasoning_effort")
            .and_then(Value::as_str)
            .and_then(Effort::named);
        if let Some(level) = level
            && self
                .refused_levels
                .lock()
                .get(model)
                .is_some_and(|refused| refused.contains(&level))
        {
            request.remove("reasoning_effort");
        }
    }

    /// What `model` can do about reasoning, as far as is known: the common levels, but those
    /// it refused; none once it refused the field, or every level.
    pub fn caps(&self, model: &str) -> Caps {
        let refused_field = self
            .refused
            .lock()
            .get(model)
            .is_some_and(|fields| fields.contains("reasoning_effort"));
        if refused_field {
            return Caps::none();
        }
        let refused = self.refused_levels.lock();
        Caps::remote_without(refused.get(model).into_iter().flatten().copied())
    }

    /// The field an error answer says `model` refused, when the request can do without it, now
    /// left out of its requests.
    pub fn refusal(
        &self,
        model: &str,
        request: &Map<String, Value>,
        answer: &Value,
    ) -> Option<String> {
        let field = refused_field(answer)?;
        if !request.contains_key(&field) {
            return None;
        }
        // a level it doesn't take isn't the field refused: others may be taken (some models
        // refuse none, and take low)
        if field == "reasoning_effort"
            && refuses_value(answer)
            && let Some(level) = request[&field].as_str().and_then(Effort::named)
        {
            self.refused_levels
                .lock()
                .entry(model.to_owned())
                .or_default()
                .insert(level);
            return Some(field);
        }
        self.refused
            .lock()
            .entry(model.to_owned())
            .or_default()
            .insert(field.clone());
        Some(field)
    }

    async fn fetch(&self) -> Result<Vec<Value>, String> {
        let (status, list) = self
            .upstream
            .get_json("/v1/models", LIST_TIMEOUT, None)
            .await
            .map_err(|why| self.upstream.unreachable_message(why))?;
        if status != StatusCode::OK {
            let why = list["error"]["message"]
                .as_str()
                .map_or_else(|| format!("HTTP {status}"), str::to_owned);
            return Err(format!("{} answered: {why}", self.name));
        }
        let listed = list["data"].as_array().cloned().unwrap_or_default();
        Ok(offered(&listed, &self.settings, &self.name))
    }
}

/// `GET /remote`.
pub async fn status(State(app): State<Arc<App>>) -> Response {
    reply(StatusCode::OK, status_of(&app).await)
}

/// `POST /remote/settings`.
pub async fn save(State(app): State<Arc<App>>, body: Bytes) -> Response {
    let error = |status, why: String| reply(status, json!({"error": why}));
    let Some(file) = app.config.config_file.as_deref() else {
        let why = "Nektar has no config file to keep the settings in.".to_owned();
        return error(StatusCode::CONFLICT, why);
    };
    let Ok(json) = serde_json::from_slice::<Value>(&body) else {
        return error(
            StatusCode::BAD_REQUEST,
            "Expected the settings as JSON.".to_owned(),
        );
    };
    let settings = match RemoteSettings::from_json(&json) {
        Ok(settings) => settings,
        Err(why) => return error(StatusCode::BAD_REQUEST, why),
    };
    let key = match json.get("key") {
        None => None,
        Some(Value::Null) => Some(None),
        Some(Value::String(key)) => Some(Some(key.as_str())),
        Some(_) => return error(StatusCode::BAD_REQUEST, "key must be text".to_owned()),
    };
    let saved = serve_settings::write_remote(file, &settings).and_then(|()| match key {
        Some(key) => serve_settings::write_remote_key(file, key),
        None => Ok(()),
    });
    if let Err(why) = saved {
        return error(StatusCode::INTERNAL_SERVER_ERROR, why);
    }
    match Remote::from_config(&app.config) {
        Ok(remote) => app.runners.set_remote(remote),
        Err(why) => return error(StatusCode::INTERNAL_SERVER_ERROR, why),
    }
    reply(StatusCode::OK, status_of(&app).await)
}

/// What `GET /remote` answers: the settings as saved (with what the environment sets in their
/// place), and the API's state.
async fn status_of(app: &App) -> Value {
    let file = app.config.config_file.as_deref();
    let (settings, trouble) = match file.map(serve_settings::read_remote).transpose() {
        Ok(settings) => (settings.unwrap_or_default(), None),
        Err(why) => (RemoteSettings::default(), Some(why)),
    };
    let mut status = Status {
        settings,
        has_key: file.and_then(serve_settings::read_remote_key).is_some(),
        url_from_env: app.config.remote_url.clone(),
        key_from_env: app.config.remote_key.is_some(),
        can_save: file.is_some(),
        error: trouble,
        name: None,
        models: None,
    };
    if let Some(remote) = app.runners.remote() {
        status.name = Some(remote.name().to_owned());
        match remote.list().await {
            Ok(models) => status.models = Some(models.iter().map(|m| m["id"].clone()).collect()),
            Err(why) => status.error = Some(why),
        }
    }
    json!(status)
}

/// The API elsewhere as nektar sees it, for Settings: the settings as saved, with what the
/// environment sets in their place, and the API's state.
#[derive(serde::Serialize, ts_rs::TS)]
#[ts(rename = "RemoteStatus")]
pub(crate) struct Status {
    settings: RemoteSettings,
    /// a key is saved
    has_key: bool,
    /// the address NEKTAR_REMOTE_URL or --remote-url sets in place of the saved one
    url_from_env: Option<String>,
    /// NEKTAR_REMOTE_KEY sets the key in place of the saved one
    key_from_env: bool,
    /// nektar has a config file to save the settings in
    can_save: bool,
    /// why the API isn't used or doesn't answer
    error: Option<String>,
    /// the API in use: its heading
    #[serde(skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    name: Option<String>,
    /// and the models it offers, by id
    #[serde(skip_serializing_if = "Option::is_none")]
    #[ts(optional, type = "Array<string>")]
    models: Option<Vec<Value>>,
}

/// The models to offer, as the page sees them: those the settings name (listed or not, as some
/// APIs list few), or else every listed one that can chat.
fn offered(listed: &[Value], settings: &RemoteSettings, name: &str) -> Vec<Value> {
    let entry = |id: &str| {
        let raw = listed.iter().find(|m| m["id"] == id).cloned();
        page_entry(id, raw.as_ref(), settings, name)
    };
    if settings.models.is_empty() {
        listed
            .iter()
            .filter_map(|m| m["id"].as_str())
            .filter(|id| can_chat(id))
            .map(entry)
            .collect()
    } else {
        settings.models.iter().map(|id| entry(id)).collect()
    }
}

/// Whether a model's name says it chats.
fn can_chat(id: &str) -> bool {
    let id = id.to_ascii_lowercase();
    !NOT_CHAT.iter().any(|word| id.contains(word))
}

/// A model as `/v1/models` gives it to the page: its runner, its context, and what it reads.
fn page_entry(id: &str, raw: Option<&Value>, settings: &RemoteSettings, name: &str) -> Value {
    let raw = raw.unwrap_or(&Value::Null);
    let context = [
        "/context_length",
        "/max_model_len",
        "/context_window",
        "/top_provider/context_length",
        // llama-server's: the context it runs with, not the model's trained one (`n_ctx_train`)
        "/meta/n_ctx",
    ]
    .iter()
    .find_map(|at| raw.pointer(at).and_then(Value::as_u64).filter(|&n| n > 0))
    .or(settings.context.map(u64::from))
    .unwrap_or(DEFAULT_CONTEXT);
    let modalities = raw
        .pointer("/architecture/input_modalities")
        .filter(|m| m.is_array())
        .cloned()
        .unwrap_or_else(|| {
            if settings.pictures {
                json!(["text", "image"])
            } else {
                json!(["text"])
            }
        });
    let mut entry = json!({
        "id": id, "object": "model", "owned_by": "remote", "runner": "remote",
        "runner_name": name, "context_length": context, "input_modalities": modalities,
    });
    if let Some(title) = raw["name"].as_str().filter(|t| !t.is_empty() && *t != id) {
        entry["name"] = json!(title);
    }
    entry
}

/// Whether an error answer refuses a field's value rather than the field itself: OpenAI's
/// "Unsupported value: 'reasoning_effort' does not support 'none' with this model".
fn refuses_value(answer: &Value) -> bool {
    let error = &answer["error"];
    let message = error["message"]
        .as_str()
        .unwrap_or_default()
        .to_ascii_lowercase();
    error["code"] == "unsupported_value"
        || message.contains("unsupported value")
        || message.contains("supported values")
}

/// The request field an OpenAI-style error answer names as refused, when a request can do
/// without it: `{"error": {"param": "temperature", "code": "unsupported_value", ...}}`, or a
/// message that quotes it.
fn refused_field(answer: &Value) -> Option<String> {
    let error = answer.get("error")?;
    if let Some(param) = error["param"].as_str()
        && DROPPABLE.contains(&param)
    {
        return Some(param.to_owned());
    }
    let message = error["message"].as_str()?.to_ascii_lowercase();
    if !message.contains("unsupported")
        && !message.contains("unrecognized")
        && !message.contains("not supported")
    {
        return None;
    }
    // quoted, or after a colon, as OpenAI's "Unrecognized request argument supplied: top_k"
    DROPPABLE
        .iter()
        .find(|field| {
            message.contains(&format!("'{field}'"))
                || message.contains(&format!("\"{field}\""))
                || message.trim_end().ends_with(&format!(": {field}"))
        })
        .map(|field| (*field).to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::reasoning::Kind;

    fn settings() -> RemoteSettings {
        RemoteSettings {
            url: Some("https://api.example.com/v1".into()),
            ..RemoteSettings::default()
        }
    }

    #[test]
    fn every_listed_model_that_chats_is_offered_with_what_its_list_says() {
        let listed = [
            json!({"id": "gpt-4.1", "object": "model"}),
            json!({"id": "text-embedding-3-small", "object": "model"}),
            json!({"id": "vision/m", "name": "Vision M", "context_length": 200000,
                   "architecture": {"input_modalities": ["text", "image"]}}),
            json!({"id": "served", "max_model_len": 8192}),
            json!({"id": "llama", "meta": {"n_ctx": 131072, "n_ctx_train": 1048576}}),
        ];
        let offered = offered(&listed, &settings(), "Example");
        let ids: Vec<&str> = offered.iter().filter_map(|m| m["id"].as_str()).collect();
        assert_eq!(ids, ["gpt-4.1", "vision/m", "served", "llama"]);
        assert_eq!(offered[0]["context_length"], 32768);
        assert_eq!(offered[0]["input_modalities"], json!(["text"]));
        assert_eq!(offered[0]["runner"], "remote");
        assert_eq!(offered[0]["runner_name"], "Example");
        assert_eq!(offered[1]["context_length"], 200000);
        assert_eq!(offered[1]["input_modalities"], json!(["text", "image"]));
        assert_eq!(offered[1]["name"], "Vision M");
        assert_eq!(offered[2]["context_length"], 8192);
        assert_eq!(offered[3]["context_length"], 131072);
    }

    #[test]
    fn the_settings_name_the_models_and_fill_in_what_the_list_lacks() {
        let listed = [
            json!({"id": "a"}),
            json!({"id": "b", "context_length": 1000}),
        ];
        let settings = RemoteSettings {
            models: vec!["b".into(), "unlisted".into()],
            context: Some(128_000),
            pictures: true,
            ..settings()
        };
        let offered = offered(&listed, &settings, "Example");
        let ids: Vec<&str> = offered.iter().filter_map(|m| m["id"].as_str()).collect();
        assert_eq!(ids, ["b", "unlisted"]);
        assert_eq!(offered[0]["context_length"], 1000);
        assert_eq!(offered[1]["context_length"], 128_000);
        assert_eq!(offered[1]["input_modalities"], json!(["text", "image"]));
    }

    #[test]
    fn a_refused_field_is_found_by_its_name_or_in_the_message() {
        let named = json!({"error": {"message": "Unsupported value: 'temperature' does not support 0.7 with this model.",
                                     "type": "invalid_request_error", "param": "temperature", "code": "unsupported_value"}});
        assert_eq!(refused_field(&named).as_deref(), Some("temperature"));
        let quoted = json!({"error": {"message": "Unrecognized request argument supplied: 'stream_options'"}});
        assert_eq!(refused_field(&quoted).as_deref(), Some("stream_options"));
        let bare = json!({"error": {"message": "Unrecognized request argument supplied: top_k",
                                    "type": "invalid_request_error", "param": null}});
        assert_eq!(refused_field(&bare).as_deref(), Some("top_k"));
        // what a request can't do without, or another error, isn't dropped
        let messages =
            json!({"error": {"message": "Unsupported value: 'messages'", "param": "messages"}});
        assert_eq!(refused_field(&messages), None);
        let quota = json!({"error": {"message": "You exceeded your current quota"}});
        assert_eq!(refused_field(&quota), None);
    }

    #[test]
    fn a_model_s_requests_go_without_what_it_refused() {
        let remote = Remote::new(settings(), None).unwrap().unwrap();
        let mut request: Map<String, Value> =
            serde_json::from_value(json!({"model": "o3", "temperature": 0.7, "stream": true}))
                .unwrap();
        let answer = json!({"error": {"param": "temperature", "code": "unsupported_value"}});
        assert_eq!(
            remote.refusal("o3", &request, &answer).as_deref(),
            Some("temperature")
        );
        // a field the request didn't have can't have been the trouble
        let other = json!({"error": {"param": "top_p", "code": "unsupported_value"}});
        assert_eq!(remote.refusal("o3", &request, &other), None);
        remote.without_refused("o3", &mut request);
        assert_eq!(
            Value::Object(request.clone()),
            json!({"model": "o3", "stream": true})
        );
        let mut another: Map<String, Value> =
            serde_json::from_value(json!({"model": "gpt-4.1", "temperature": 0.7})).unwrap();
        remote.without_refused("gpt-4.1", &mut another);
        assert_eq!(another["temperature"], 0.7);
    }

    #[test]
    fn a_refused_reasoning_level_is_dropped_for_that_model_alone() {
        let remote = Remote::new(settings(), None).unwrap().unwrap();
        let asked = |level: &str| -> Map<String, Value> {
            serde_json::from_value(json!({"model": "o3", "reasoning_effort": level})).unwrap()
        };
        let value = json!({"error": {"message": "Unsupported value: 'reasoning_effort' does not support 'none' with this model. Supported values are: 'low', 'medium', and 'high'.",
                                     "param": "reasoning_effort", "code": "unsupported_value"}});
        assert_eq!(
            remote.refusal("o3", &asked("none"), &value).as_deref(),
            Some("reasoning_effort")
        );
        // none goes without a level; low still goes
        let mut none = asked("none");
        remote.without_refused("o3", &mut none);
        assert!(none.get("reasoning_effort").is_none());
        let mut low = asked("low");
        remote.without_refused("o3", &mut low);
        assert_eq!(low["reasoning_effort"], "low");
        let caps = remote.caps("o3");
        assert_eq!(
            (caps.kind, caps.off, caps.levels.len()),
            (Kind::Unknown, false, 3)
        );
        assert_eq!(remote.caps("gpt-4.1"), Caps::remote());
        // every level refused: it doesn't reason, as far as Nektar can tell
        for level in ["low", "medium", "high"] {
            remote.refusal("o3", &asked(level), &value);
        }
        assert_eq!(remote.caps("o3").kind, Kind::None);

        // the field itself refused
        let field = json!({"error": {"message": "Unsupported parameter: 'reasoning_effort' is not supported with this model.",
                                     "param": "reasoning_effort", "code": "unsupported_parameter"}});
        assert_eq!(
            remote.refusal("gpt-4.1", &asked("high"), &field).as_deref(),
            Some("reasoning_effort")
        );
        assert_eq!(remote.caps("gpt-4.1").kind, Kind::None);
    }
}
