//! A stand-in for RunPod's REST API, version 2, for tests and for working on the page without an
//! account or a bill:
//!
//! - `GET /v2/billing/balance`: a prepaid account with $42.18
//! - `GET /v2/templates/{id}`: [`RUNPOD_TEMPLATE`], as the user's own is, or a 404
//! - `GET /v2/catalog/gpus`: a few GPUs, in the shapes RunPod's list gives: one of AMD's and one
//!   that is only in the Community Cloud among them
//! - `/v2/pods`, `/v2/pods/{id}` and its `exec`: pods made, listed, given a later `stopAt` and
//!   terminated. They cost nothing and run nothing.
//! - `/v2/proxy/{id}/api/...`: AI Toolkit on a pod, for which RunPod has an address of its own
//!   (`https://{id}-8675.proxy.runpod.net`): its settings, datasets, jobs and queue. It trains
//!   nothing: a job runs, and goes a tenth of its steps on each time it is asked after when
//!   [`FakeRunPod::train`] is on, and otherwise as [`FakeRunPod::set_job`] says.
//!
//! What goes wrong with them is up to the test: [`FakeRunPod::creates`],
//! [`FakeRunPod::toolkit`], [`FakeRunPod::downloaded`] and the rest.
//!
//! Every request to RunPod needs `Authorization: Bearer` [`RUNPOD_KEY`]. [`FakeRunPod::refuse`] takes a
//! permission away, and each request's method and path are kept.

use std::collections::{BTreeMap, VecDeque};
use std::net::{Ipv4Addr, SocketAddr};
use std::sync::{Arc, Mutex};

use axum::Router;
use axum::extract::{DefaultBodyLimit, Multipart, Path, Request, State};
use axum::http::{StatusCode, header};
use axum::middleware::{self, Next};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use serde_json::{Value, json};
use tokio::net::TcpListener;
use tokio::task::JoinHandle;

/// The key it takes.
pub const RUNPOD_KEY: &str = "rpa_fake_key";
/// The id of the template it has.
pub const RUNPOD_TEMPLATE: &str = "fake1template";

#[derive(Default)]
struct Account {
    /// each request's method and path, with its query
    requests: Vec<String>,
    /// the beginnings of the paths the key may not ask for
    refused: Vec<String>,
    pods: Vec<FakePod>,
    /// how many were ever made, for their ids
    made: usize,
    creates: VecDeque<Create>,
    toolkit: FakeToolkit,
    /// the bytes of the model on every pod, and whether it is whole
    downloaded: (u64, bool),
    undying: bool,
    training: bool,
    /// what the next requests to AI Toolkit are answered with, whatever they ask
    toolkit_answers: VecDeque<u16>,
    /// what the Server Edition costs an hour, when it isn't [`SERVER_PRICE`]
    price: Option<f64>,
}

/// What an RTX PRO 6000 Server Edition costs an hour, in dollars.
const SERVER_PRICE: f64 = 2.69;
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
    pub addr: SocketAddr,
    state: Shared,
    task: JoinHandle<()>,
}

impl FakeRunPod {
    /// Starts on `port` (0: a free one).
    pub async fn start(port: u16) -> std::io::Result<Self> {
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, port)).await?;
        let addr = listener.local_addr()?;
        let state = Shared::default();
        let app = Router::new()
            .route("/v2/billing/balance", get(balance))
            .route("/v2/templates/{id}", get(template))
            .route("/v2/catalog/gpus", get(gpus))
            .route("/v2/pods", get(pods).post(create))
            .route("/v2/pods/{id}", get(pod).patch(lease).delete(terminate))
            .route("/v2/pods/{id}/exec", post(exec))
            .nest("/v2/proxy/{id}/api", toolkit_routes(&state))
            .fallback(|| async { problem(StatusCode::NOT_FOUND, "Not Found", "no such route") })
            .layer(middleware::from_fn_with_state(state.clone(), check))
            .with_state(state.clone());
        let task = tokio::spawn(async move {
            axum::serve(listener, app)
                .await
                .expect("the stand-in RunPod serves");
        });
        Ok(Self { addr, state, task })
    }

    /// Its address, as RunPod's own is given.
    pub fn url(&self) -> String {
        format!("http://{}/v2", self.addr)
    }

    /// The requests received, in order: `GET /v2/billing/balance`.
    pub fn requests(&self) -> Vec<String> {
        self.state.lock().unwrap().requests.clone()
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
        self.state.lock().unwrap().training = on;
    }

    /// Changes the job `name`, on whichever pod has it.
    pub fn set_job(&self, name: &str, change: impl FnOnce(&mut FakeJob)) {
        let mut account = self.state.lock().unwrap();
        let mut jobs = account.pods.iter_mut().flat_map(|pod| &mut pod.jobs);
        change(jobs.find(|job| job.name == name).expect("such a job"));
    }

    /// Answers the next requests to AI Toolkit with these statuses.
    pub fn toolkit_answers(&self, next: impl IntoIterator<Item = u16>) {
        self.state.lock().unwrap().toolkit_answers.extend(next);
    }

    /// Gives every pod this status.
    pub fn set_status(&self, status: &str) {
        for pod in &mut self.state.lock().unwrap().pods {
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

impl Drop for FakeRunPod {
    fn drop(&mut self) {
        self.task.abort();
    }
}

/// An error, as RunPod words one.
fn problem(status: StatusCode, title: &str, detail: &str) -> Response {
    let error = json!({"title": title, "status": status.as_u16(), "detail": detail});
    (status, axum::Json(error)).into_response()
}

/// Keeps the request, and refuses one without the key, or without the permission.
async fn check(State(state): State<Shared>, request: Request, next: Next) -> Response {
    let path = request.uri().path().to_owned();
    let asked = format!("{} {}", request.method(), request.uri());
    let refused = {
        let mut account = state.lock().unwrap();
        account.requests.push(asked);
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
            training_folder: "/app/ai-toolkit/output".to_owned(),
            datasets: BTreeMap::new(),
            jobs: Vec::new(),
            queue_runs: false,
        };
        self.pods.push(pod.clone());
        pod
    }

    fn pod(&mut self, id: &str) -> Option<&mut FakePod> {
        self.pods.iter_mut().find(|pod| pod.id == id)
    }
}

impl FakePod {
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

/// Makes a pod, or does what the test said would come of it. A request RunPod itself would take
/// but Nektar must never send is refused: the Community Cloud, no `stopAt`, or no password.
async fn create(State(state): State<Shared>, body: axum::Json<Value>) -> Response {
    let sane = body["cloud"] == "SECURE"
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
        let what = account.creates.pop_front().unwrap_or(Create::Made);
        let made = !matches!(what, Create::Refused(..) | Create::Lost);
        (what, made.then(|| account.make(&body)))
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
            .filter(|_| toolkit != FakeToolkit::Down)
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

impl FakeJob {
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
    /// What its queue would have done by now.
    fn go_on(&mut self, training: bool) {
        if training && let Some(job) = self.jobs.iter_mut().find(|j| j.status == "running") {
            job.step = (job.step + job.steps().div_ceil(10)).min(job.steps());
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
    let training = state.lock().unwrap().training;
    on_pod(&state, &id, |pod| {
        pod.go_on(training);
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
        let job = FakeJob {
            id: format!("{}-job{}", pod.id, pod.jobs.len() + 1),
            name,
            status: "stopped".to_owned(),
            step: 0,
            info: String::new(),
            log: String::new(),
            config: body["job_config"].clone(),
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
        match what.as_str() {
            "start" => {
                "queued".clone_into(&mut job.status);
                "Job queued".clone_into(&mut job.info);
            }
            // one in the queue isn't stopped by it
            "stop" if job.status == "running" => "stopped".clone_into(&mut job.status),
            "stop" => {}
            "delete" => drop(pod.jobs.remove(at)),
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
