//! RunPod, which rents GPUs by the hour, to train LoRAs on with Ostris' AI Toolkit.
//!
//! So far this is its settings, what the account has to say of them, and renting: a pod is
//! rented when the user approves it, tended (`watch.rs`), given what waits to be trained
//! (`train.rs`, `toolkit.rs`) and ended.
//!
//! The settings are in nektar's config file, and the key in a file beside it that only its owner can read; the page reads and
//! saves them, but never the key, only whether there is one:
//!
//! - `GET /runpod`: the settings and whether there is a key, without asking RunPod
//! - `GET /runpod/account`: what RunPod says with that key: the balance, the template and what
//!   it lacks, and the GPUs with their prices. Each on its own: a key that may not read one of
//!   them still gets the others.
//! - `POST /runpod/settings {"template", "gpus", "disk_gb", "cap_usd", "idle_minutes", "at_once",
//!   "in_chats", "checkpoint_notes", "lora_folder", "limits", "key"}`: saves them. A `key` left out keeps the one there is; null or `""` takes it away.
//! - `GET /runpod/pods`: the latest approval, its pods and what they cost; null without one
//! - `POST /runpod/pods {"gpus": [{"id", "price"}], "cap_usd"}`: the user approves
//!   renting one of these GPUs, tried in order, each at no more than that price an hour, for no
//!   more than the cap in all. It costs money. A pod trains what waits (`training/`). A 409 while another is open.
//! - `POST /runpod/pods/{id}/cap {"cap_usd"}`: the user lets that approval cost more
//! - `POST /runpod/pods/{id}/end {"without_files"}`: ends that approval, and its pod once what was
//!   trained is fetched, or without it
//! - `POST /runpod/pods/{id}/fetch {"cap_usd"}`: starts a stopped pod again for what is on it, for
//!   no more than that cap in all, when one is given
//!
//! All of them are for the page only: neither the model nor another app can approve or end one.

use std::sync::Arc;
use std::time::Duration;

use axum::body::Bytes;
use axum::extract::{Path, Request, State};
use axum::http::StatusCode;
use axum::response::Response;
use serde::Deserialize;
use serde_json::{Value, json};

use crate::App;
use crate::Config;
use crate::json::reply;
use crate::serve_settings::{self, RUNPOD_CAP, RunPodSettings};
use crate::store::{Approved, Error, NewRental, Pod, PodState, Rental};
use crate::store_routes::{failure, json_body, parse, result};
use client::{Gpu, RawTemplate, RunPod};

pub mod client;
mod fetch;
mod room;
mod tell;
mod toolkit;
mod train;
pub mod watch;

pub use room::{More, Room, outlook, room_for};
pub use tell::{log_end, time_text, told_of_pod, up_key};

/// RunPod's API.
pub const RUNPOD: &str = "https://api.runpod.io/v2";
/// How often a rented pod is looked at.
pub const EVERY: Duration = Duration::from_secs(10);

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
    /// pods there with a name as Nektar gives, that this Nektar doesn't know: another's, or left
    /// from a data folder since lost
    strays: Vec<String>,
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
        Ok((settings, runpod)) => {
            let (mut account, strays) =
                tokio::join!(account_of(&runpod, &settings), strays(&app, &runpod));
            match strays {
                Ok(strays) => account.strays = strays,
                Err(why) if !account.problems.contains(&why) => account.problems.push(why),
                Err(_) => {}
            }
            account
        }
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
    if let Some(key) = key
        && let Err(why) = may_change_key(&app, key).await
    {
        return error(StatusCode::CONFLICT, why);
    }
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

/// The settings as they are now, for what is under way; the defaults while they can't be read.
pub fn settings(config: &Config) -> RunPodSettings {
    let settings = config
        .config_file
        .as_deref()
        .map(serve_settings::read_runpod);
    settings.and_then(Result::ok).unwrap_or_default()
}

/// Where AI Toolkit answers on the pod `id`: RunPod's proxy, or the stand-in's own.
fn toolkit_address(config: &Config, id: &str) -> String {
    if config.runpod_url == RUNPOD {
        format!("https://{id}-8675.proxy.runpod.net")
    } else {
        format!("{}/proxy/{id}", config.runpod_url)
    }
}

/// The account's pods that Nektar should know and doesn't. One it took for gone is taken up
/// again, to end.
async fn strays(app: &Arc<App>, runpod: &RunPod) -> Result<Vec<String>, String> {
    let pods = runpod.pods().await.map_err(|failed| failed.why)?;
    let found: Vec<(String, String)> = pods
        .into_iter()
        .filter(|pod| !pod.is_gone())
        .map(|pod| (pod.name, pod.id))
        .collect();
    let strays = app
        .store
        .run(move |store| store.stray_pods(&found))
        .await
        .map_err(|error| error.to_string())?;
    app.pods.nudge();
    Ok(strays)
}

/// Whether the key may be replaced by `key`, or taken away: not while a pod is left that only
/// the old one can end. To a key of another account that pod would look gone.
async fn may_change_key(app: &Arc<App>, key: Option<&str>) -> Result<(), String> {
    let live = app
        .store
        .run(|store| store.live_pods())
        .await
        .map_err(|error| error.to_string())?;
    let Some(pod) = live.first() else {
        return Ok(());
    };
    let Some(key) = key.map(str::trim).filter(|key| !key.is_empty()) else {
        return Err("A pod is still rented, and ending it takes the key. End it first.".to_owned());
    };
    let runpod = RunPod::new(&app.config.runpod_url, key.to_owned())?;
    let pods = runpod.pods().await.map_err(|failed| failed.why)?;
    if pods.iter().any(|found| found.name == pod.name) {
        Ok(())
    } else {
        Err(format!(
            "A pod is still rented, {}, and this key doesn't find it. End the pod first.",
            pod.name
        ))
    }
}

/// An approval to rent, and what came of it, for the page.
#[derive(serde::Serialize, ts_rs::TS)]
#[ts(rename = "RunPodRental")]
pub(crate) struct RentalView {
    id: String,
    /// it may rent, or has a pod
    open: bool,
    cap_usd: u32,
    /// dollars so far, by the hourly prices
    spent: f64,
    /// how it ended
    why: Option<String>,
    /// what stands in the way now
    trouble: Option<String>,
    /// the pod is stopped with files on it that aren't fetched: the user has them fetched, or ends
    /// it without them
    stuck: bool,
    /// the first one first: more than one when some were too slow
    pods: Vec<PodView>,
    /// how many may be tried
    pods_tried: u32,
}

/// AI Toolkit's own page on a pod, for the user to open.
#[derive(serde::Serialize, ts_rs::TS)]
#[ts(rename = "RunPodToolkit")]
pub(crate) struct ToolkitView {
    address: String,
    /// that Nektar chose, for this pod alone
    password: String,
}

/// A rented pod, for the page.
#[derive(serde::Serialize, ts_rs::TS)]
#[ts(rename = "RunPodPod")]
pub(crate) struct PodView {
    /// its name at RunPod
    name: String,
    state: PodState,
    /// RunPod's id for its GPU
    gpu: String,
    /// dollars an hour
    price: f64,
    data_center: Option<String>,
    created: i64,
    ended: Option<i64>,
    /// why it ended, or is to
    why: Option<String>,
    /// the base model on its way there
    download: Option<PodDownload>,
    /// what was trained, on its way here
    fetching: Option<PodFetching>,
    /// while RunPod has the pod; it takes a moment to answer
    toolkit: Option<ToolkitView>,
}

#[derive(serde::Serialize, ts_rs::TS)]
#[ts(rename = "RunPodFetching")]
pub(crate) struct PodFetching {
    /// the training the file is of
    training: String,
    done_bytes: u64,
    total_bytes: u64,
}

#[derive(serde::Serialize, ts_rs::TS)]
#[ts(rename = "RunPodDownload")]
pub(crate) struct PodDownload {
    done_bytes: u64,
    total_bytes: u64,
    /// over the last minute; none before that can be said
    bytes_per_second: Option<f64>,
}

fn rental_view(app: &App, rental: Rental) -> RentalView {
    let live = rental.live().is_some();
    let open = live || rental.closed.is_none();
    let seen = app.pods.seen(rental.live().map(|pod| pod.name.as_str()));
    let spent = rental.spent(app.clock.now_ms());
    let download = seen.download.map(|download| PodDownload {
        done_bytes: download.done,
        total_bytes: download.total,
        bytes_per_second: download.speed(),
    });
    let config = &app.config;
    let pods = rental.pods.into_iter();
    let mut pods: Vec<PodView> = pods.map(|pod| pod_view(config, pod)).collect();
    if live && let Some(pod) = pods.last_mut() {
        pod.download = download;
        pod.fetching = seen.fetching.map(|file| PodFetching {
            training: file.training,
            done_bytes: file.done,
            total_bytes: file.total,
        });
    }
    RentalView {
        id: rental.id,
        open,
        cap_usd: rental.approved.cap_usd,
        spent,
        why: rental.why,
        trouble: seen.trouble.filter(|_| open),
        stuck: live && seen.stuck.is_some(),
        pods,
        pods_tried: settings(config).limits.pods_tried,
    }
}

fn pod_view(config: &Config, pod: Pod) -> PodView {
    let id = pod.runpod_id.filter(|_| pod.state != PodState::Gone);
    PodView {
        toolkit: id.map(|id| ToolkitView {
            address: toolkit_address(config, &id),
            password: pod.password,
        }),
        name: pod.name,
        state: pod.state,
        gpu: pod.gpu,
        price: pod.price,
        data_center: pod.data_center,
        created: pod.created,
        ended: pod.ended,
        why: pod.why,
        download: None,
        fetching: None,
    }
}

/// `GET /runpod/pods`.
pub async fn pods(State(app): State<Arc<App>>) -> Response {
    let latest = app.store.run(|store| store.latest_rental()).await;
    result(latest.map(|rental| rental.map(|rental| rental_view(&app, rental))))
}

/// The longest list of GPUs approved, and the highest price an hour.
const MAX_APPROVED: usize = 20;
const MAX_PRICE: f64 = 100.0;

#[derive(Deserialize)]
pub struct Approval {
    gpus: Vec<Approved>,
    cap_usd: u32,
}

impl Approval {
    fn check(&self) -> Result<(), Error> {
        let prices = self.gpus.iter().map(|gpu| gpu.price);
        if self.gpus.is_empty() || self.gpus.len() > MAX_APPROVED {
            return Err(Error::Invalid("Name the GPUs to rent one of."));
        }
        if !prices.into_iter().all(|p| p > 0.0 && p <= MAX_PRICE) {
            return Err(Error::Invalid(
                "Each GPU needs its price an hour, in dollars.",
            ));
        }
        check_cap(self.cap_usd)
    }

    /// What is rented with it, by the settings as they are now.
    pub fn rental(self, app: &App) -> Result<NewRental, Error> {
        let (template, settings) = rental_settings(app)?;
        self.check()?;
        Ok(NewRental {
            gpus: self.gpus,
            template,
            disk_gb: settings.disk_gb,
            idle_minutes: settings.idle_minutes,
            cap_usd: self.cap_usd,
        })
    }
}

pub fn check_cap(cap_usd: u32) -> Result<(), Error> {
    if (RUNPOD_CAP.min..=RUNPOD_CAP.max).contains(&cap_usd) {
        Ok(())
    } else {
        Err(Error::Invalid(
            "The cap must be between 1 and 1000 dollars.",
        ))
    }
}

/// `POST /runpod/pods`.
pub async fn rent(State(app): State<Arc<App>>, request: Request) -> Response {
    let approval: Approval = match json_body(request).await {
        Ok(bytes) => match parse(&bytes) {
            Ok(approval) => approval,
            Err(error) => return failure(error),
        },
        Err(response) => return response,
    };
    let new = match approval.rental(&app) {
        Ok(new) => new,
        Err(error) => return failure(error),
    };
    let now = app.clock.now_ms();
    if let Err(error) = app
        .store
        .run(move |store| store.start_rental(&new, now))
        .await
    {
        return failure(error);
    }
    app.pods.nudge();
    pods(State(app)).await
}

/// The settings a pod is rented with, and their template, which there must be, and a key.
fn rental_settings(app: &App) -> Result<(String, RunPodSettings), Error> {
    let lacks = |what: &str| Error::Conflict(format!("Settings has no RunPod {what} yet."));
    let file = app.config.config_file.as_deref();
    let file = file.ok_or_else(|| lacks("API key"))?;
    serve_settings::read_runpod_key(file).ok_or_else(|| lacks("API key"))?;
    let settings = serve_settings::read_runpod(file).map_err(Error::Conflict)?;
    let template = settings.template.clone();
    Ok((template.ok_or_else(|| lacks("pod template"))?, settings))
}

#[derive(Deserialize)]
struct NewCap {
    cap_usd: u32,
}

/// `POST /runpod/pods/{id}/cap`, by the approval's id.
pub async fn raise_cap(
    State(app): State<Arc<App>>,
    Path(id): Path<String>,
    request: Request,
) -> Response {
    let cap = match json_body(request).await {
        Ok(bytes) => parse(&bytes).and_then(|NewCap { cap_usd }| {
            check_cap(cap_usd)?;
            Ok(cap_usd)
        }),
        Err(response) => return response,
    };
    let cap = match cap {
        Ok(cap) => cap,
        Err(error) => return failure(error),
    };
    let raised = app.store.run(move |store| store.raise_cap(&id, cap)).await;
    if let Err(error) = raised {
        return failure(error);
    }
    app.pods.nudge();
    pods(State(app)).await
}

/// The settings the model may be offered to train with. None when they don't have all a pod takes,
/// or say that chats train nothing.
pub fn offered_in_chats(app: &App) -> Option<RunPodSettings> {
    let (_, settings) = rental_settings(app).ok()?;
    settings.in_chats.then_some(settings)
}

#[derive(Deserialize)]
struct Ending {
    #[serde(default)]
    without_files: bool,
}

/// `POST /runpod/pods/{id}/end`, by the approval's id.
pub async fn end(
    State(app): State<Arc<App>>,
    Path(id): Path<String>,
    request: Request,
) -> Response {
    let without_files = match json_body(request).await {
        Ok(bytes) => match parse(&bytes) {
            Ok(Ending { without_files }) => without_files,
            Err(error) => return failure(error),
        },
        Err(response) => return response,
    };
    let now = app.clock.now_ms();
    let ended = app
        .store
        .run(move |store| {
            store.end_rental(&id, "You ended it.", now)?;
            if without_files {
                store.leave_files(&id)?;
            }
            Ok(())
        })
        .await;
    if let Err(error) = ended {
        return failure(error);
    }
    app.pods.nudge();
    pods(State(app)).await
}

#[derive(Deserialize)]
struct FetchingAgain {
    cap_usd: Option<u32>,
}

/// `POST /runpod/pods/{id}/fetch`, by the approval's id.
pub async fn fetch_again(
    State(app): State<Arc<App>>,
    Path(id): Path<String>,
    request: Request,
) -> Response {
    let cap = match json_body(request).await {
        Ok(bytes) => parse(&bytes).and_then(|FetchingAgain { cap_usd }| {
            cap_usd.map_or(Ok(()), check_cap)?;
            Ok(cap_usd)
        }),
        Err(response) => return response,
    };
    let cap = match cap {
        Ok(cap) => cap,
        Err(error) => return failure(error),
    };
    let asked = app.store.run(move |store| store.fetch_again(&id, cap));
    if let Err(error) = asked.await {
        return failure(error);
    }
    app.pods.try_again();
    app.pods.nudge();
    pods(State(app)).await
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
        Err(failed) => problem(failed.why),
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
        Some(Err(failed)) => problem(failed.why),
        None => {}
    }
    match gpus {
        Ok(gpus) => account.gpus = Some(gpus),
        Err(failed) => problem(failed.why),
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
