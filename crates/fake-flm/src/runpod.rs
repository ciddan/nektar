//! A stand-in for RunPod's REST API, version 2, for tests and for working on the page without an
//! account or a bill:
//!
//! - `GET /v2/billing/balance`: a prepaid account with $42.18
//! - `GET /v2/templates/{id}`: [`RUNPOD_TEMPLATE`], as the user's own is, or a 404
//! - `GET /v2/catalog/gpus`: a few GPUs, in the shapes RunPod's list gives: one of AMD's and one
//!   that is only in the Community Cloud among them
//!
//! Every request needs `Authorization: Bearer` [`RUNPOD_KEY`]. [`FakeRunPod::refuse`] takes a
//! permission away, and each request's method and path are kept.

use std::net::{Ipv4Addr, SocketAddr};
use std::sync::{Arc, Mutex};

use axum::Router;
use axum::extract::{Path, Request, State};
use axum::http::{StatusCode, header};
use axum::middleware::{self, Next};
use axum::response::{IntoResponse, Response};
use axum::routing::get;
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
            .fallback(|| async { problem(StatusCode::NOT_FOUND, "Not Found", "no such route") })
            .layer(middleware::from_fn_with_state(state.clone(), check));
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
    if given != Some(&format!("Bearer {RUNPOD_KEY}")) {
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

async fn gpus() -> axum::Json<Value> {
    let gpu = |id: &str, name: &str, memory: u32, secure: Option<f64>, availability: &str| {
        json!({
            "id": id, "name": name, "pool": null, "memory": memory,
            "manufacturer": id.split(' ').next(), "secure": secure.is_some(), "community": true,
            "price": {"secure": secure, "community": 0.5}, "maxCount": {"secure": 8, "community": 1},
            "availability": availability,
        })
    };
    axum::Json(json!({"gpus": [
        gpu("AMD Instinct MI300X OAM", "MI300X", 192, Some(2.39), "NONE"),
        gpu("NVIDIA GeForce RTX 3080", "RTX 3080", 10, None, "NONE"),
        gpu("NVIDIA RTX PRO 6000 Blackwell Workstation Edition", "RTX PRO 6000 WK", 96, Some(2.79), "HIGH"),
        gpu("NVIDIA RTX PRO 6000 Blackwell Server Edition", "RTX PRO 6000", 96, Some(2.69), "LOW"),
        gpu("NVIDIA GeForce RTX 5090", "RTX 5090", 32, Some(1.39), "NONE"),
    ]}))
}
