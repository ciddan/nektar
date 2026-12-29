//! A stand-in for RunPod's REST API, version 2, for tests and for working on the page without an
//! account or a bill:
//!
//! - `GET /v2/billing/balance`: a prepaid account with $42.18
//! - `GET /v2/templates/{id}`: [`RUNPOD_TEMPLATE`], as the user's own is, or a 404
//! - `GET /v2/catalog/gpus`: a few GPUs, in the shapes RunPod's list gives: one of AMD's and one
//!   that is only in the Community Cloud among them
//! - `/v2/pods`, `/v2/pods/{id}`, its `exec` and its `action`: pods made, listed, given another
//!   `stopAt`, stopped, started again and terminated. They cost nothing and run nothing. One that
//!   stops keeps what is under `/workspace`, and nothing else.
//! - `/v2/proxy/{id}/api/...`: AI Toolkit on a pod, for which RunPod has an address of its own
//!   (`https://{id}-8675.proxy.runpod.net`): its settings, datasets, jobs and queue. It trains
//!   nothing: a job runs, and goes a tenth of its steps on each time it is asked after when
//!   [`FakeRunPod::train`] is on, and otherwise as [`FakeRunPod::set_job`] says. As it goes, it
//!   leaves the checkpoints and samples its config asks for, small ones, to be fetched.
//!
//! What goes wrong with them is up to the test: [`FakeRunPod::creates`],
//! [`FakeRunPod::toolkit`], [`FakeRunPod::downloaded`] and the rest.
//!
//! Every request to RunPod needs `Authorization: Bearer` [`RUNPOD_KEY`]. [`FakeRunPod::refuse`] takes a
//! permission away, and each request's method and path are kept.

use std::collections::{BTreeMap, VecDeque};
use std::sync::{Arc, Mutex};

use axum::Router;
use axum::extract::{DefaultBodyLimit, Multipart, Path, Request, State};
use axum::http::{HeaderMap, StatusCode, header};
use axum::middleware::{self, Next};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use serde_json::{Value, json};

use crate::serve::{Record, Served, serve};

/// The key it takes.
pub const RUNPOD_KEY: &str = "rpa_fake_key";
/// The id of the template it has.
pub const RUNPOD_TEMPLATE: &str = "fake1template";

#[derive(Default)]
struct Account {
    /// the beginnings of the paths the key may not ask for
    refused: Vec<String>,
    pods: Vec<FakePod>,
    /// the pod each `Idempotency-Key` made, by its id
    keys: BTreeMap<String, String>,
    /// how many were ever made, for their ids
    made: usize,
    creates: VecDeque<Create>,
    toolkit: FakeToolkit,
    /// the bytes of the model on every pod, and whether it is whole
    downloaded: (u64, bool),
    undying: bool,
    /// in how many looks a training is done; none: it stays where it is
    training: Option<u64>,
    /// what the next requests to AI Toolkit are answered with, whatever they ask
    toolkit_answers: VecDeque<u16>,
    /// the size of each checkpoint, when it isn't [`CHECKPOINT`]
    checkpoint: Option<usize>,
    /// what the Server Edition costs an hour, when it isn't [`SERVER_PRICE`]
    price: Option<f64>,
}

/// What an RTX PRO 6000 Server Edition costs an hour, in dollars.
const SERVER_PRICE: f64 = 2.69;
/// A checkpoint's size, in bytes.
const CHECKPOINT: usize = 40_000;
const SERVER: &str = "NVIDIA RTX PRO 6000 Blackwell Server Edition";
const WORKSTATION: &str = "NVIDIA RTX PRO 6000 Blackwell Workstation Edition";

/// A pod it has.
#[derive(Clone, Debug)]
pub struct FakePod {
    pub id: String,
    pub name: String,
    /// RunPod's: `RUNNING`, `EXITED`...
    pub status: String,
    pub data_center: String,
    pub cost: f64,
    pub stop_at: String,
    /// the request that made it
    pub request: Value,
    /// AI Toolkit's folder for its trainings there
    pub training_folder: String,
    /// its datasets, by name, with the files of each
    pub datasets: BTreeMap<String, Vec<String>>,
    /// its jobs, the oldest first
    pub jobs: Vec<FakeJob>,
    /// what its trainings made, by path
    pub files: BTreeMap<String, Vec<u8>>,
    /// how often it was started again
    pub starts: usize,
    /// how many jobs it was given, those deleted since among them
    jobs_made: usize,
    queue_runs: bool,
}

/// A training AI Toolkit has.
#[derive(Clone, Debug)]
pub struct FakeJob {
    pub id: String,
    pub name: String,
    pub status: String,
    pub step: u64,
    pub info: String,
    pub log: String,
    pub config: Value,
    /// it is asked to leave a checkpoint now
    pub save_now: bool,
    /// the step up to which it has left what it is to; none before the first
    left: Option<u64>,
}

/// What comes of a request to make a pod.
#[derive(Clone, Copy, Debug)]
pub enum Create {
    Made,
    /// refused, with this status and these words
    Refused(u16, &'static str),
    /// made, but the answer is an error of RunPod's own
    MadeButLost,
    /// not made, with the same answer
    Lost,
    /// made, and never answered
    MadeAndSilent,
}

/// AI Toolkit on the pods.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum FakeToolkit {
    /// up, to who has its password
    #[default]
    Up,
    Down,
    /// up, to anyone
    Open,
}

type Shared = Arc<Mutex<Account>>;

/// The stand-in, answering in the background until dropped.
pub struct FakeRunPod {
    state: Shared,
    requests: Record,
    served: Served,
}

impl FakeRunPod {
    /// Starts on `port` (0: a free one).
    pub async fn start(port: u16) -> std::io::Result<Self> {
        let state = Shared::default();
        let requests = Record::default();
        let app = Router::new()
            .route("/v2/billing/balance", get(balance))
            .route("/v2/templates/{id}", get(template))
            .route("/v2/catalog/gpus", get(gpus))
            .route("/v2/pods", get(pods).post(create))
            .route("/v2/pods/{id}", get(pod).patch(lease).delete(terminate))
            .route("/v2/pods/{id}/exec", post(exec))
            .route("/v2/pods/{id}/action", post(action))
            .nest("/v2/proxy/{id}/api", toolkit_routes(&state))
            .fallback(|| async { problem(StatusCode::NOT_FOUND, "Not Found", "no such route") })
            .layer(middleware::from_fn_with_state(state.clone(), check))
            .with_state(state.clone());
        let served = serve(port, requests.of(app)).await?;
        Ok(Self {
            state,
            requests,
            served,
        })
    }

    /// Its address, as RunPod's own is given.
    pub fn url(&self) -> String {
        format!("{}/v2", self.served.url())
    }

    /// The requests received, in order: `GET /v2/billing/balance`.
    pub fn requests(&self) -> Vec<String> {
        self.requests
            .each(|asked| Some(format!("{} {}", asked.method, asked.path)))
    }

    /// Answers 403 from now on to requests whose path begins with `path`: `/templates/`.
    pub fn refuse(&self, path: &str) {
        let path = format!("/v2{path}");
        self.state.lock().unwrap().refused.push(path);
    }

    /// The pods there are, the oldest first.
    pub fn pods(&self) -> Vec<FakePod> {
        self.state.lock().unwrap().pods.clone()
    }

    /// What comes of the next requests to make a pod; of those after them, a pod.
    pub fn creates(&self, next: impl IntoIterator<Item = Create>) {
        self.state.lock().unwrap().creates.extend(next);
    }

    /// AI Toolkit on every pod, from now on.
    pub fn toolkit(&self, toolkit: FakeToolkit) {
        self.state.lock().unwrap().toolkit = toolkit;
    }

    /// The bytes of the base model on every pod, from now on, and whether it is all there.
    pub fn downloaded(&self, bytes: u64, whole: bool) {
        self.state.lock().unwrap().downloaded = (bytes, whole);
    }

    /// Whether the jobs go on by themselves.
    pub fn train(&self, on: bool) {
        self.state.lock().unwrap().training = on.then_some(10);
    }

    /// Has each job be done after it was looked at this often.
    pub fn train_in(&self, looks: u64) {
        self.state.lock().unwrap().training = Some(looks.max(1));
    }

    /// Changes the job `name`, on whichever pod has it.
    pub fn set_job(&self, name: &str, change: impl FnOnce(&mut FakeJob)) {
        let mut account = self.state.lock().unwrap();
        let size = account.checkpoint.unwrap_or(CHECKPOINT);
        let mut pods = account.pods.iter_mut();
        let pod = pods.find(|pod| pod.jobs.iter().any(|job| job.name == name));
        let pod = pod.expect("such a job");
        let mut jobs = pod.jobs.iter_mut();
        change(jobs.find(|job| job.name == name).expect("such a job"));
        pod.leave_files(size);
    }

    /// The size of the checkpoints made from now on.
    pub fn checkpoint_size(&self, bytes: usize) {
        self.state.lock().unwrap().checkpoint = Some(bytes);
    }

    /// Changes the file `name` that a training made, on whichever pod has it.
    pub fn set_file(&self, name: &str, change: impl FnOnce(&mut Vec<u8>)) {
        let mut account = self.state.lock().unwrap();
        let mut files = account.pods.iter_mut().flat_map(|pod| &mut pod.files);
        let end = format!("/{name}");
        let file = files.find(|(path, _)| path.ends_with(&end));
        change(file.expect("such a file").1);
    }

    /// Answers the next requests to AI Toolkit with these statuses.
    pub fn toolkit_answers(&self, next: impl IntoIterator<Item = u16>) {
        self.state.lock().unwrap().toolkit_answers.extend(next);
    }

    /// Gives every pod this status. One that isn't running has lost what isn't on its volume disk.
    pub fn set_status(&self, status: &str) {
        for pod in &mut self.state.lock().unwrap().pods {
            if status != "RUNNING" {
                pod.wipe();
            }
            status.clone_into(&mut pod.status);
        }
    }

    /// Every pod is gone, without having been terminated.
    pub fn lose_pods(&self) {
        self.state.lock().unwrap().pods.clear();
    }

    /// While on, a request to terminate a pod fails.
    pub fn undying(&self, on: bool) {
        self.state.lock().unwrap().undying = on;
    }

    /// What an RTX PRO 6000 Server Edition costs an hour from now on.
    pub fn set_price(&self, price: f64) {
        self.state.lock().unwrap().price = Some(price);
    }

    /// Adds a pod Nektar didn't ask for.
    pub fn add_pod(&self, name: &str) {
        self.state.lock().unwrap().make(&json!({"name": name}));
    }
}

/// An error, as RunPod words one.
fn problem(status: StatusCode, title: &str, detail: &str) -> Response {
    let error = json!({"title": title, "status": status.as_u16(), "detail": detail});
    (status, axum::Json(error)).into_response()
}

/// Refuses a request without the key, or without the permission.
async fn check(State(state): State<Shared>, request: Request, next: Next) -> Response {
    let path = request.uri().path().to_owned();
    let refused = {
        let account = state.lock().unwrap();
        account.refused.iter().any(|start| path.starts_with(start))
    };
    let given = request
        .headers()
        .get(header::AUTHORIZATION)
        .and_then(|v| v.to_str().ok());
    let at_pod = path.starts_with("/v2/proxy/");
    if !at_pod && given != Some(&format!("Bearer {RUNPOD_KEY}")) {
        return problem(StatusCode::UNAUTHORIZED, "Unauthorized", "invalid API key");
    }
    if refused {
        return problem(StatusCode::FORBIDDEN, "Forbidden", "missing scope");
    }
    next.run(request).await
}

async fn balance() -> axum::Json<Value> {
    axum::Json(json!({"balanceAmount": 42.18, "billingMode": "PREPAID"}))
}

async fn template(Path(id): Path<String>) -> Response {
    if id != RUNPOD_TEMPLATE {
        return problem(StatusCode::NOT_FOUND, "Not Found", "template not found");
    }
    axum::Json(json!({
        "id": id, "name": "AI Toolkit", "image": "ostris/aitoolkit:0.14.8", "args": "",
        "disk": 80, "mounts": {"persistent": {"size": 20, "path": "/workspace"}},
        "ports": ["8675/http"], "env": {"HF_TOKEN": "{{ RUNPOD_SECRET_HF_TOKEN }}"},
        "registry": null, "serverless": false, "public": false, "category": "NVIDIA",
        "startSsh": false, "startJupyter": false, "allowedCudaVersions": [],
    }))
    .into_response()
}

async fn gpus(State(state): State<Shared>) -> axum::Json<Value> {
    let price = state.lock().unwrap().price.unwrap_or(SERVER_PRICE);
    let gpu = |id: &str, name: &str, memory: u32, secure: Option<f64>, availability: &str| {
        json!({
            "id": id, "name": name, "pool": null, "memory": memory,
            "manufacturer": id.split(' ').next(), "secure": secure.is_some(), "community": true,
            "price": {"secure": secure, "community": 0.5}, "maxCount": {"secure": 8, "community": 1},
            "availability": availability,
            "dataCenters": [
                {"id": "US-NC-1", "name": "US North Carolina 1", "availability": availability},
                {"id": "EU-RO-1", "name": "EU Romania 1", "availability": availability},
                {"id": "EU-SE-1", "name": "EU Sweden 1", "availability": "NONE"},
            ],
        })
    };
    axum::Json(json!({"gpus": [
        gpu("AMD Instinct MI300X OAM", "MI300X", 192, Some(2.39), "NONE"),
        gpu("NVIDIA GeForce RTX 3080", "RTX 3080", 10, None, "NONE"),
        gpu(WORKSTATION, "RTX PRO 6000 WK", 96, Some(2.79), "HIGH"),
        gpu(SERVER, "RTX PRO 6000", 96, Some(price), "LOW"),
        gpu("NVIDIA GeForce RTX 5090", "RTX 5090", 32, Some(1.39), "NONE"),
    ]}))
}

impl Account {
    fn make(&mut self, request: &Value) -> FakePod {
        self.made += 1;
        let text = |value: &Value| value.as_str().unwrap_or_default().to_owned();
        let pod = FakePod {
            id: format!("fakepod{}", self.made),
            name: text(&request["name"]),
            status: "RUNNING".to_owned(),
            data_center: request["dataCenterIds"][0]
                .as_str()
                .unwrap_or("US-NC-1")
                .to_owned(),
            cost: match request["gpu"]["id"].as_str() {
                Some(WORKSTATION) => 2.79,
                _ => self.price.unwrap_or(SERVER_PRICE),
            },
            stop_at: text(&request["stopAt"]),
            request: request.clone(),
            training_folder: OWN_FOLDER.to_owned(),
            datasets: BTreeMap::new(),
            jobs: Vec::new(),
            files: BTreeMap::new(),
            starts: 0,
            jobs_made: 0,
            queue_runs: false,
        };
        self.pods.push(pod.clone());
        pod
    }

    fn pod(&mut self, id: &str) -> Option<&mut FakePod> {
        self.pods.iter_mut().find(|pod| pod.id == id)
    }
}

/// Where AI Toolkit keeps its trainings before it is told where to.
const OWN_FOLDER: &str = "/app/ai-toolkit/output";

impl FakePod {
    /// The container's disk goes, and the volume disk stays.
    fn wipe(&mut self) {
        self.jobs.clear();
        self.datasets.clear();
        self.files.retain(|path, _| path.starts_with("/workspace/"));
        OWN_FOLDER.clone_into(&mut self.training_folder);
        self.queue_runs = false;
    }

    fn json(&self) -> Value {
        json!({
            "id": self.id, "name": self.name, "status": self.status, "cloud": "SECURE",
            "cost": self.cost, "dataCenterId": self.data_center, "gpu": self.request["gpu"],
            "stopAt": self.stop_at, "template": null, "env": self.request["env"],
        })
    }
}

fn no_pod() -> Response {
    problem(StatusCode::NOT_FOUND, "Not Found", "pod not found")
}

async fn pods(State(state): State<Shared>) -> axum::Json<Value> {
    let account = state.lock().unwrap();
    let pods: Vec<Value> = account.pods.iter().rev().map(FakePod::json).collect();
    axum::Json(json!({"pods": pods, "pagination": {"nextCursor": null, "hasNextPage": false}}))
}

/// Makes a pod, or does what the test said would come of it. A request that comes again, by its
/// `Idempotency-Key`, makes no other. One RunPod itself would take but Nektar must never send is
/// refused: the Community Cloud, no `stopAt`, no password, or no key of its own.
async fn create(
    State(state): State<Shared>,
    headers: HeaderMap,
    body: axum::Json<Value>,
) -> Response {
    let key = headers.get("Idempotency-Key").and_then(|v| v.to_str().ok());
    let key = key.unwrap_or_default().to_owned();
    let sane = !key.is_empty()
        && body["name"] == key
        && body["cloud"] == "SECURE"
        && body["stopAt"].is_string()
        && body["env"]["AI_TOOLKIT_AUTH"].is_string()
        && body["templateId"] == RUNPOD_TEMPLATE;
    if !sane {
        return problem(
            StatusCode::UNPROCESSABLE_ENTITY,
            "Invalid",
            "a pod like that",
        );
    }
    let own_error = || problem(StatusCode::BAD_GATEWAY, "Bad Gateway", "try again");
    let (what, made) = {
        let mut account = state.lock().unwrap();
        if let Some(before) = account.keys.get(&key).cloned() {
            return match account.pod(&before) {
                Some(pod) => (StatusCode::CREATED, axum::Json(pod.json())).into_response(),
                None => no_pod(),
            };
        }
        let what = account.creates.pop_front().unwrap_or(Create::Made);
        let made = !matches!(what, Create::Refused(..) | Create::Lost);
        let made = made.then(|| account.make(&body));
        if let Some(pod) = &made {
            account.keys.insert(key, pod.id.clone());
        }
        (what, made)
    };
    match (what, made) {
        (Create::Made, Some(pod)) => (StatusCode::CREATED, axum::Json(pod.json())).into_response(),
        (Create::MadeAndSilent, _) => std::future::pending().await,
        (Create::Refused(status, detail), _) => problem(
            StatusCode::from_u16(status).expect("a status"),
            "Refused",
            detail,
        ),
        _ => own_error(),
    }
}

async fn pod(State(state): State<Shared>, Path(id): Path<String>) -> Response {
    match state.lock().unwrap().pod(&id) {
        Some(pod) => axum::Json(pod.json()).into_response(),
        None => no_pod(),
    }
}

async fn lease(
    State(state): State<Shared>,
    Path(id): Path<String>,
    body: axum::Json<Value>,
) -> Response {
    match state.lock().unwrap().pod(&id) {
        Some(pod) => {
            body["stopAt"]
                .as_str()
                .unwrap_or_default()
                .clone_into(&mut pod.stop_at);
            axum::Json(pod.json()).into_response()
        }
        None => no_pod(),
    }
}

async fn terminate(State(state): State<Shared>, Path(id): Path<String>) -> Response {
    let mut account = state.lock().unwrap();
    if account.undying {
        return problem(StatusCode::BAD_GATEWAY, "Bad Gateway", "try again");
    }
    if account.pod(&id).is_none() {
        return no_pod();
    }
    account.pods.retain(|pod| pod.id != id);
    StatusCode::NO_CONTENT.into_response()
}

/// Stops a pod, or starts one that is stopped.
async fn action(
    State(state): State<Shared>,
    Path(id): Path<String>,
    body: axum::Json<Value>,
) -> Response {
    let mut account = state.lock().unwrap();
    let Some(pod) = account.pod(&id) else {
        return no_pod();
    };
    match (body["action"].as_str(), pod.status.as_str()) {
        (Some("stop"), _) => {
            pod.wipe();
            "EXITED".clone_into(&mut pod.status);
            pod.stop_at.clear();
        }
        // never without a time to stop at
        (Some("start"), "EXITED") if body["stopAt"].is_string() => {
            "RUNNING".clone_into(&mut pod.status);
            body["stopAt"]
                .as_str()
                .unwrap_or_default()
                .clone_into(&mut pod.stop_at);
            pod.starts += 1;
        }
        _ => return problem(StatusCode::CONFLICT, "Conflict", "not in this state"),
    }
    axum::Json(pod.json()).into_response()
}

/// Answers the one command Nektar runs: how much of the base model is there.
async fn exec(State(state): State<Shared>, Path(id): Path<String>) -> Response {
    let mut account = state.lock().unwrap();
    let (bytes, whole) = account.downloaded;
    if account.pod(&id).is_none() {
        return no_pod();
    }
    let stdout = format!("{bytes}\n{}", if whole { "whole\n" } else { "" });
    axum::Json(json!({
        "stdout": stdout, "stderr": "", "exitCode": 0, "timedOut": false, "truncated": false,
        "durationMs": 40,
    }))
    .into_response()
}

fn toolkit_routes(state: &Shared) -> Router<Shared> {
    Router::new()
        .route("/settings", get(settings).post(save_settings))
        .route("/datasets/upload", post(upload))
        .route("/datasets/delete", post(delete_dataset))
        .route("/files/{*path}", get(file))
        .route("/jobs", get(jobs).post(make_job))
        .route("/jobs/{job}/{what}", get(ask_job))
        .route("/queue/{gpu}/start", get(start_queue))
        .layer(DefaultBodyLimit::disable())
        .layer(middleware::from_fn_with_state(state.clone(), at_toolkit))
}

/// Lets in who has the pod's password, once AI Toolkit is up.
async fn at_toolkit(
    State(state): State<Shared>,
    Path(at): Path<BTreeMap<String, String>>,
    request: Request,
    next: Next,
) -> Response {
    {
        let mut account = state.lock().unwrap();
        let toolkit = account.toolkit;
        let Some(pod) = account
            .pod(&at["id"])
            .filter(|pod| toolkit != FakeToolkit::Down && pod.status == "RUNNING")
        else {
            // as RunPod's proxy has it
            return (StatusCode::NOT_FOUND, "<html>").into_response();
        };
        let password = pod.request["env"]["AI_TOOLKIT_AUTH"].as_str();
        let given = request
            .headers()
            .get(header::AUTHORIZATION)
            .and_then(|v| v.to_str().ok())
            .and_then(|v| v.strip_prefix("Bearer "));
        if toolkit != FakeToolkit::Open && (given.is_none() || given != password) {
            return said(StatusCode::UNAUTHORIZED, "Unauthorized");
        }
        if let Some(status) = account.toolkit_answers.pop_front() {
            return said(StatusCode::from_u16(status).expect("a status"), "as told");
        }
    }
    next.run(request).await
}

/// An error, as AI Toolkit words one.
fn said(status: StatusCode, error: &str) -> Response {
    (status, axum::Json(json!({"error": error}))).into_response()
}

/// Has `with` answer for the pod, which [`at_toolkit`] saw.
fn on_pod(state: &Shared, id: &str, with: impl FnOnce(&mut FakePod) -> Response) -> Response {
    match state.lock().unwrap().pod(id) {
        Some(pod) => with(pod),
        None => no_pod(),
    }
}

async fn settings(State(state): State<Shared>, Path(id): Path<String>) -> Response {
    on_pod(&state, &id, |pod| {
        axum::Json(json!({
            "TRAINING_FOLDER": pod.training_folder, "MODELS_PATH": "/app/ai-toolkit/models",
            "DATASETS_FOLDER": "/app/ai-toolkit/datasets",
        }))
        .into_response()
    })
}

async fn save_settings(
    State(state): State<Shared>,
    Path(id): Path<String>,
    body: axum::Json<Value>,
) -> Response {
    // it saves all four, and gives a token kept here to whoever asks
    let whole = ["TRAINING_FOLDER", "DATASETS_FOLDER", "MODELS_PATH"]
        .iter()
        .all(|key| body[key].is_string());
    if !whole || body["HF_TOKEN"] != "" {
        return said(
            StatusCode::INTERNAL_SERVER_ERROR,
            "Failed to update settings",
        );
    }
    on_pod(&state, &id, |pod| {
        let folder = body["TRAINING_FOLDER"].as_str().unwrap_or_default();
        folder.clone_into(&mut pod.training_folder);
        axum::Json(json!({"success": true})).into_response()
    })
}

async fn upload(
    State(state): State<Shared>,
    Path(id): Path<String>,
    mut form: Multipart,
) -> Response {
    let (mut dataset, mut files) = (String::new(), Vec::new());
    while let Ok(Some(field)) = form.next_field().await {
        match field.file_name().map(str::to_owned) {
            Some(name) => {
                let _ = field.bytes().await;
                files.push(name);
            }
            None => dataset = field.text().await.unwrap_or_default(),
        }
    }
    if dataset.is_empty() || files.is_empty() {
        return said(StatusCode::BAD_REQUEST, "No files provided");
    }
    on_pod(&state, &id, |pod| {
        let kept = pod.datasets.entry(dataset).or_default();
        files.retain(|file| !kept.contains(file));
        kept.append(&mut files);
        axum::Json(json!({"message": "Files uploaded successfully"})).into_response()
    })
}

async fn delete_dataset(
    State(state): State<Shared>,
    Path(id): Path<String>,
    body: axum::Json<Value>,
) -> Response {
    on_pod(&state, &id, |pod| {
        pod.datasets
            .remove(body["name"].as_str().unwrap_or_default());
        axum::Json(json!({"success": true})).into_response()
    })
}

/// A file a training made, or the part of it asked for.
async fn file(
    State(state): State<Shared>,
    Path((id, path)): Path<(String, String)>,
    headers: HeaderMap,
) -> Response {
    let range = headers
        .get(header::RANGE)
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.strip_prefix("bytes=")?.split_once('-'))
        .and_then(|(from, to)| Some((from.parse::<usize>().ok()?, to.parse::<usize>().ok()?)));
    on_pod(&state, &id, |pod| {
        let Some(bytes) = pod.files.get(&path) else {
            return (StatusCode::NOT_FOUND, "File not found").into_response();
        };
        let Some((from, to)) = range else {
            return bytes.clone().into_response();
        };
        if from > to || from >= bytes.len() {
            return StatusCode::RANGE_NOT_SATISFIABLE.into_response();
        }
        let part = bytes[from..bytes.len().min(to + 1)].to_vec();
        (StatusCode::PARTIAL_CONTENT, part).into_response()
    })
}

/// A file of `bytes` as safetensors has them: the header's length, the header, and what it says
/// follows.
fn safetensors(step: u64, bytes: usize) -> Vec<u8> {
    let header = |data: usize| {
        json!({"lora.weight": {"dtype": "U8", "shape": [data], "data_offsets": [0, data]}})
            .to_string()
    };
    let room = bytes.saturating_sub(8 + header(bytes).len());
    let header = header(room);
    let mut file = (header.len() as u64).to_le_bytes().to_vec();
    file.extend(header.as_bytes());
    file.extend(std::iter::repeat_n(step.to_le_bytes()[0], room));
    file
}

/// A sample picture: one color, by the prompt, that grows stronger with the steps.
fn picture(done: u64, of: u64, prompt: usize) -> Vec<u8> {
    let strong = u8::try_from(60 + 180 * done.min(of) / of.max(1)).unwrap_or(u8::MAX);
    let color = match prompt % 4 {
        0 => [strong, 90, 90],
        1 => [90, strong, 90],
        2 => [90, 90, strong],
        _ => [strong, strong, 90],
    };
    let mut jpeg = std::io::Cursor::new(Vec::new());
    image::RgbImage::from_pixel(96, 96, image::Rgb(color))
        .write_to(&mut jpeg, image::ImageFormat::Jpeg)
        .expect("a JPEG");
    jpeg.into_inner()
}

impl FakeJob {
    fn setting(&self, part: &str, name: &str) -> Option<u64> {
        self.config["config"]["process"][0][part][name].as_u64()
    }

    /// The steps at which it is to leave something, as `every` says, of those it hasn't yet.
    fn due(&self, every: u64) -> Vec<u64> {
        let from = self.left.map_or(1, |left| left + 1);
        let done = self.status == "completed";
        let step = if done { u64::MAX } else { self.step };
        (from..=step.min(self.steps() - 1))
            .filter(|step| step % every == 0)
            .collect()
    }

    fn steps(&self) -> u64 {
        self.config["config"]["process"][0]["train"]["steps"]
            .as_u64()
            .unwrap_or(1)
    }

    fn json(&self) -> Value {
        json!({
            "id": self.id, "name": self.name, "gpu_ids": "0", "status": self.status,
            "step": self.step, "total_steps": self.steps(), "info": self.info,
            "speed_string": "", "job_config": self.config.to_string(),
        })
    }
}

impl FakePod {
    /// Has each job leave the files it would have by now, as its config says.
    fn leave_files(&mut self, size: usize) {
        for job in &mut self.jobs {
            let done = job.status == "completed";
            if job.step == 0 && !done {
                continue;
            }
            let folder = format!("{}/{}", self.training_folder, job.name);
            let config = &job.config["config"]["process"][0];
            let prompts = config["sample"]["samples"].as_array().map_or(0, Vec::len);
            let steps = job.steps();
            let numbered = |step: u64| format!("{folder}/{}_{step:09}.safetensors", job.name);
            let mut sample = |step: u64| {
                for prompt in (0..prompts).filter(|_| config["train"]["disable_sampling"] != true) {
                    let at = 1_798_000_000_000 + step * 1000 + prompt as u64;
                    let path = format!("{folder}/samples/{at}__{step:09}_{prompt}.jpg");
                    self.files.insert(path, picture(step, steps, prompt));
                }
            };
            if job.left.is_none() && config["train"]["skip_first_sample"] != true {
                sample(0);
            }
            for step in job.due(job.setting("sample", "sample_every").unwrap_or(250)) {
                sample(step);
            }
            let finished = done && job.left != Some(steps);
            if finished {
                sample(steps);
            }
            for step in job.due(job.setting("save", "save_every").unwrap_or(250)) {
                self.files.insert(numbered(step), safetensors(step, size));
            }
            if finished {
                let last = format!("{folder}/{}.safetensors", job.name);
                self.files.insert(last, safetensors(steps, size));
                self.files
                    .insert(format!("{folder}/optimizer.pt"), vec![7; size / 2]);
            }
            job.left = Some(if done { steps } else { job.step });
            if job.save_now && job.status == "running" {
                self.files
                    .insert(numbered(job.step), safetensors(job.step, size));
                job.save_now = false;
                job.step = (job.step + 1).min(steps - 1);
            }
            // the oldest go once there are more than it keeps
            let start = format!("{folder}/{}_", job.name);
            let saves = self.files.keys().filter(|path| path.starts_with(&start));
            let saves: Vec<String> = saves.cloned().collect();
            let keep = job.setting("save", "max_step_saves_to_keep").unwrap_or(4);
            let keep = usize::try_from(keep).unwrap_or(usize::MAX);
            for path in saves.iter().take(saves.len().saturating_sub(keep)) {
                self.files.remove(path);
            }
        }
    }

    /// What its queue would have done by now.
    fn go_on(&mut self, training: Option<u64>) {
        if let Some(looks) = training
            && let Some(job) = self.jobs.iter_mut().find(|j| j.status == "running")
        {
            job.step = (job.step + job.steps().div_ceil(looks)).min(job.steps());
            "Training".clone_into(&mut job.info);
            if job.step == job.steps() {
                "completed".clone_into(&mut job.status);
                "Training completed".clone_into(&mut job.info);
            }
        }
        if !self.queue_runs || self.jobs.iter().any(|job| job.status == "running") {
            return;
        }
        match self.jobs.iter_mut().find(|job| job.status == "queued") {
            Some(next) => {
                "running".clone_into(&mut next.status);
                "Starting job...".clone_into(&mut next.info);
            }
            None => self.queue_runs = false,
        }
    }
}

async fn jobs(State(state): State<Shared>, Path(id): Path<String>) -> Response {
    let (training, size) = {
        let account = state.lock().unwrap();
        (account.training, account.checkpoint.unwrap_or(CHECKPOINT))
    };
    on_pod(&state, &id, |pod| {
        pod.go_on(training);
        pod.leave_files(size);
        let jobs: Vec<Value> = pod.jobs.iter().rev().map(FakeJob::json).collect();
        axum::Json(json!({"jobs": jobs})).into_response()
    })
}

async fn make_job(
    State(state): State<Shared>,
    Path(id): Path<String>,
    body: axum::Json<Value>,
) -> Response {
    on_pod(&state, &id, |pod| {
        let name = body["name"].as_str().unwrap_or_default().to_owned();
        if pod.jobs.iter().any(|job| job.name == name) {
            return said(StatusCode::CONFLICT, "Job name already exists");
        }
        pod.jobs_made += 1;
        let job = FakeJob {
            id: format!("{}-job{}", pod.id, pod.jobs_made),
            name,
            status: "stopped".to_owned(),
            step: 0,
            info: String::new(),
            log: String::new(),
            config: body["job_config"].clone(),
            save_now: false,
            left: None,
        };
        pod.jobs.push(job.clone());
        axum::Json(job.json()).into_response()
    })
}

/// What its page asks of a job, each with a GET.
async fn ask_job(
    State(state): State<Shared>,
    Path((id, job, what)): Path<(String, String, String)>,
) -> Response {
    on_pod(&state, &id, |pod| {
        let Some(at) = pod.jobs.iter().position(|j| j.id == job) else {
            return said(StatusCode::NOT_FOUND, "Job not found");
        };
        let job = &mut pod.jobs[at];
        let answer = job.json();
        // whatever is in the folder of its name is a job's
        let folder = format!("{}/{}/", pod.training_folder, job.name);
        let within = |path: &String| path.strip_prefix(&folder).map(str::to_owned);
        match what.as_str() {
            "start" => {
                "queued".clone_into(&mut job.status);
                "Job queued".clone_into(&mut job.info);
            }
            // one in the queue isn't stopped by it
            "stop" if job.status == "running" => "stopped".clone_into(&mut job.status),
            "stop" => {}
            "delete" => {
                pod.files.retain(|path, _| within(path).is_none());
                drop(pod.jobs.remove(at));
            }
            "save_now" => job.save_now = true,
            "files" => {
                let made = pod.files.iter().filter(|(path, _)| {
                    let name = within(path);
                    name.is_some_and(|n| n.ends_with(".safetensors") || n == "optimizer.pt")
                });
                let made = made.map(|(path, bytes)| json!({"path": path, "size": bytes.len()}));
                let made: Vec<Value> = made.collect();
                return axum::Json(json!({"files": made})).into_response();
            }
            "samples" => {
                let made = pod.files.keys();
                let made = made.filter(|p| within(p).is_some_and(|n| n.starts_with("samples/")));
                let made: Vec<&String> = made.collect();
                return axum::Json(json!({"samples": made})).into_response();
            }
            "log" => return axum::Json(json!({"log": job.log})).into_response(),
            _ => return said(StatusCode::NOT_FOUND, "no such route"),
        }
        axum::Json(answer).into_response()
    })
}

async fn start_queue(
    State(state): State<Shared>,
    Path((id, _gpu)): Path<(String, String)>,
) -> Response {
    on_pod(&state, &id, |pod| {
        pod.queue_runs = true;
        axum::Json(json!({"is_running": true})).into_response()
    })
}
