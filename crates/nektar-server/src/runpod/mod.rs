//! RunPod, which rents GPUs by the hour, to train LoRAs on with Ostris' AI Toolkit.
//!
//! So far this is its settings, and what the account has to say of them. They are in nektar's
//! config file, and the key in a file beside it that only its owner can read; the page reads and
//! saves them, but never the key, only whether there is one:
//!
//! - `GET /runpod`: the settings and whether there is a key, without asking RunPod
//! - `GET /runpod/account`: what RunPod says with that key: the balance, the template and what
//!   it lacks, and the GPUs with their prices. Each on its own: a key that may not read one of
//!   them still gets the others.
//! - `POST /runpod/settings {"template", "gpus", "disk_gb", "cap_usd", "idle_minutes", "key"}`:
//!   saves them. A `key` left out keeps the one there is; null or `""` takes it away.
//!
//! None of it rents anything.

use std::sync::Arc;

use axum::body::Bytes;
use axum::extract::State;
use axum::http::StatusCode;
use axum::response::Response;
use serde_json::{Value, json};

use crate::App;
use crate::json::reply;
use crate::serve_settings::{self, RunPodSettings};
use client::{Gpu, RawTemplate, RunPod};

pub mod client;

/// RunPod's API.
pub const RUNPOD: &str = "https://api.runpod.io/v2";

/// AI Toolkit's port, as a template opens it.
const AI_TOOLKIT_PORT: &str = "8675/http";
/// The variable AI Toolkit reads the Hugging Face token from.
const HF_TOKEN: &str = "HF_TOKEN";
/// How a template's variable refers to one of the account's secrets.
const SECRET: &str = "RUNPOD_SECRET_";

/// The settings as saved, for Settings.
#[derive(serde::Serialize, ts_rs::TS)]
#[ts(rename = "RunPodStatus")]
pub(crate) struct Status {
    settings: RunPodSettings,
    /// a key is saved
    has_key: bool,
    /// nektar has a config file to save the settings in
    can_save: bool,
    /// why the settings can't be read
    error: Option<String>,
}

/// What RunPod says of the account, for Settings. Each part is there, or its problem is.
#[derive(Default, serde::Serialize, ts_rs::TS)]
#[ts(rename = "RunPodAccount")]
pub(crate) struct Account {
    /// the account's money, in dollars
    balance: Option<f64>,
    /// the template the settings name
    template: Option<Template>,
    /// the GPUs there are to rent, the cheapest first
    gpus: Option<Vec<Gpu>>,
    /// why something couldn't be read, or what stands in the way
    problems: Vec<String>,
}

/// The user's template, without the values of its variables.
#[derive(serde::Serialize, ts_rs::TS)]
#[ts(rename = "RunPodTemplate")]
pub(crate) struct Template {
    name: String,
    image: String,
    /// the size of its volume disk, which outlives a stop, in GB
    volume_gb: Option<u32>,
}

/// `GET /runpod`.
pub async fn status(State(app): State<Arc<App>>) -> Response {
    reply(StatusCode::OK, status_of(&app))
}

/// `GET /runpod/account`.
pub async fn account(State(app): State<Arc<App>>) -> Response {
    let file = app.config.config_file.as_deref();
    let Some(key) = file.and_then(serve_settings::read_runpod_key) else {
        return reply(StatusCode::OK, json!(Account::default()));
    };
    let asked = file
        .map_or_else(
            || Ok(RunPodSettings::default()),
            serve_settings::read_runpod,
        )
        .and_then(|settings| Ok((settings, RunPod::new(&app.config.runpod_url, key)?)));
    let account = match asked {
        Ok((settings, runpod)) => account_of(&runpod, &settings).await,
        Err(why) => Account {
            problems: vec![why],
            ..Account::default()
        },
    };
    reply(StatusCode::OK, json!(account))
}

/// `POST /runpod/settings`.
pub async fn save(State(app): State<Arc<App>>, body: Bytes) -> Response {
    let error = |status, why: String| reply(status, json!({"error": why}));
    let Some(file) = app.config.config_file.as_deref() else {
        let why = "Nektar has no config file to keep the settings in.".to_owned();
        return error(StatusCode::CONFLICT, why);
    };
    let Ok(json) = serde_json::from_slice::<Value>(&body) else {
        let why = "Expected the settings as JSON.".to_owned();
        return error(StatusCode::BAD_REQUEST, why);
    };
    let settings = match RunPodSettings::from_json(&json) {
        Ok(settings) => settings,
        Err(why) => return error(StatusCode::BAD_REQUEST, why),
    };
    let key = match json.get("key") {
        None => None,
        Some(Value::Null) => Some(None),
        // it goes in a header: one that can't would fail every request, without saying why
        Some(Value::String(key)) if key.trim().chars().all(|c| c.is_ascii_graphic()) => {
            Some(Some(key.as_str()))
        }
        Some(_) => {
            let why = "The API key must be one word, without spaces.".to_owned();
            return error(StatusCode::BAD_REQUEST, why);
        }
    };
    let saved = serve_settings::write_runpod(file, &settings).and_then(|()| match key {
        Some(key) => serve_settings::write_runpod_key(file, key),
        None => Ok(()),
    });
    if let Err(why) = saved {
        return error(StatusCode::INTERNAL_SERVER_ERROR, why);
    }
    reply(StatusCode::OK, status_of(&app))
}

fn status_of(app: &App) -> Value {
    let file = app.config.config_file.as_deref();
    let (settings, error) = match file.map(serve_settings::read_runpod).transpose() {
        Ok(settings) => (settings.unwrap_or_default(), None),
        Err(why) => (RunPodSettings::default(), Some(why)),
    };
    json!(Status {
        settings,
        has_key: file.and_then(serve_settings::read_runpod_key).is_some(),
        can_save: file.is_some(),
        error,
    })
}

/// Asks RunPod for the account's parts, all at once.
async fn account_of(runpod: &RunPod, settings: &RunPodSettings) -> Account {
    let template = async {
        match &settings.template {
            Some(id) => Some(runpod.template(id).await),
            None => None,
        }
    };
    let (balance, template, gpus) = tokio::join!(runpod.balance(), template, runpod.gpus());

    let mut account = Account::default();
    let mut problem = |why: String| {
        // a refused key is refused for each
        if !account.problems.contains(&why) {
            account.problems.push(why);
        }
    };
    match balance {
        Ok(balance) => account.balance = Some(balance.balance_amount),
        Err(why) => problem(why),
    }
    match template {
        Some(Ok(raw)) => {
            lacks(&raw).into_iter().for_each(&mut problem);
            account.template = Some(Template {
                name: raw.name,
                image: raw.image,
                volume_gb: raw.mounts.and_then(|m| m.persistent).map(|v| v.size),
            });
        }
        Some(Err(why)) => problem(why),
        None => {}
    }
    match gpus {
        Ok(gpus) => account.gpus = Some(gpus),
        Err(why) => problem(why),
    }
    account
}

/// What a template lacks for training with AI Toolkit, or has that it shouldn't.
fn lacks(template: &RawTemplate) -> Vec<String> {
    let mut lacks = Vec::new();
    if template.serverless {
        lacks.push("The template is for serverless workers, not for pods.".to_owned());
    }
    if !template.ports.iter().any(|port| port == AI_TOOLKIT_PORT) {
        lacks.push(format!(
            "The template doesn't open AI Toolkit's port. Add {AI_TOOLKIT_PORT} to its ports."
        ));
    }
    match template.env.get(HF_TOKEN).and_then(Value::as_str) {
        None | Some("") => lacks.push(format!(
            "The template has no {HF_TOKEN}, which the gated Krea 2 Raw needs."
        )),
        Some(token) if !token.contains(SECRET) => lacks.push(format!(
            "The template has the Hugging Face token itself in {HF_TOKEN}. Keep it in a RunPod \
             secret, and name that there."
        )),
        Some(_) => {}
    }
    let volume = template
        .mounts
        .as_ref()
        .and_then(|mounts| mounts.persistent.as_ref());
    if volume.is_none_or(|volume| volume.size == 0 || volume.path.is_empty()) {
        lacks.push(
            "The template has no volume disk, so a pod that stops loses what it trained."
                .to_owned(),
        );
    }
    // AI Toolkit's routes are its own page's, and change with it
    let tag = template
        .image
        .rsplit('/')
        .next()
        .and_then(|name| name.split_once([':', '@']))
        .map(|(_, tag)| tag);
    if matches!(tag, None | Some("latest")) {
        lacks.push(format!(
            "The template's image, {}, names no version, so it may change between two pods.",
            template.image
        ));
    }
    lacks
}

#[cfg(test)]
mod tests {
    use super::*;

    fn template(change: impl FnOnce(&mut Value)) -> RawTemplate {
        let mut json = json!({
            "name": "AI Toolkit", "image": "ostris/aitoolkit:0.14.8", "serverless": false,
            "ports": ["8675/http"], "env": {"HF_TOKEN": "{{ RUNPOD_SECRET_HF_TOKEN }}"},
            "mounts": {"persistent": {"size": 20, "path": "/workspace"}},
        });
        change(&mut json);
        serde_json::from_value(json).unwrap()
    }

    #[test]
    fn a_template_is_told_what_it_lacks() {
        assert_eq!(lacks(&template(|_| ())), Vec::<String>::new());
        let one = |change: fn(&mut Value)| {
            let lacks = lacks(&template(change));
            assert_eq!(lacks.len(), 1, "{lacks:?}");
            lacks[0].clone()
        };
        assert!(one(|t| t["serverless"] = json!(true)).contains("serverless"));
        assert!(one(|t| t["ports"] = json!(["8888/http"])).contains("8675/http"));
        assert!(one(|t| t["env"] = json!({})).contains("no HF_TOKEN"));
        assert!(one(|t| t["mounts"] = Value::Null).contains("volume disk"));
        for image in [
            "ostris/aitoolkit",
            "ostris/aitoolkit:latest",
            "registry:5000/aitoolkit",
        ] {
            let lacks = lacks(&template(|t| t["image"] = json!(image)));
            assert!(lacks[0].contains("names no version"), "{image}: {lacks:?}");
        }
    }

    #[test]
    fn a_token_in_the_template_itself_is_told_without_showing_it() {
        let lacks = lacks(&template(|t| t["env"]["HF_TOKEN"] = json!("hf_abcdef")));
        assert!(lacks[0].contains("the Hugging Face token itself"));
        assert!(!lacks[0].contains("hf_abcdef"));
    }
}
