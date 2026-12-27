//! A stand-in for RunPod's REST API, version 2, for tests and for working on the page without an
//! account or a bill:
//!
//! - `GET /v2/billing/balance`: a prepaid account with $42.18
//! - `GET /v2/templates/{id}`: [`RUNPOD_TEMPLATE`], as the user's own is, or a 404
//! - `GET /v2/catalog/gpus`: a few GPUs, in the shapes RunPod's list gives: one of AMD's and one
//!   that is only in the Community Cloud among them
//! - `/v2/pods`, `/v2/pods/{id}` and its `exec`: pods made, listed, given a later `stopAt` and
//!   terminated. They cost nothing and run nothing.
//! - `/v2/proxy/{id}/api/settings`: AI Toolkit on a pod, for which RunPod has an address of its
//!   own (`https://{id}-8675.proxy.runpod.net`)
//!
//! What goes wrong with them is up to the test: [`FakeRunPod::creates`],
//! [`FakeRunPod::toolkit`], [`FakeRunPod::downloaded`] and the rest.
//!
//! Every request to RunPod needs `Authorization: Bearer` [`RUNPOD_KEY`]. [`FakeRunPod::refuse`] takes a
//! permission away, and each request's method and path are kept.

use std::collections::VecDeque;
use std::net::{Ipv4Addr, SocketAddr};
use std::sync::{Arc, Mutex};

use axum::Router;
use axum::extract::{Path, Request, State};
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
            .route("/v2/proxy/{id}/api/settings", get(toolkit))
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

async fn toolkit(
    State(state): State<Shared>,
    Path(id): Path<String>,
    headers: axum::http::HeaderMap,
) -> Response {
    let mut account = state.lock().unwrap();
    let toolkit = account.toolkit;
    let Some(pod) = account.pod(&id).filter(|_| toolkit != FakeToolkit::Down) else {
        // as RunPod's proxy has it
        return (StatusCode::NOT_FOUND, "<html>").into_response();
    };
    let password = pod.request["env"]["AI_TOOLKIT_AUTH"].as_str();
    let given = headers
        .get(header::AUTHORIZATION)
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.strip_prefix("Bearer "));
    if toolkit == FakeToolkit::Open || (given.is_some() && given == password) {
        return axum::Json(json!({"TRAINING_FOLDER": "/app/ai-toolkit/output"})).into_response();
    }
    let error = json!({"error": "Unauthorized"});
    (StatusCode::UNAUTHORIZED, axum::Json(error)).into_response()
}
