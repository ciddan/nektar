//! RunPod's REST API, version 2: what is asked of it and what of its answers is used; and AI
//! Toolkit on a pod, as far as whether it answers, and only to who has its password.
//!
//! The key goes in the `Authorization` header and nowhere else, and never into a message. What
//! an answer says that isn't used here isn't read, a template's variables above all: only their
//! names, and whether they refer to a secret.

use std::collections::HashMap;
use std::time::Duration;

use axum::http::{Method, StatusCode, header};
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::store::iso_time;
use crate::telemetry::http::SendTraced;
use crate::upstream::describe;

/// How long an answer may take.
const TIMEOUT: Duration = Duration::from_secs(20);
/// How long making a pod may take to answer.
const CREATE_TIMEOUT: Duration = Duration::from_secs(90);
/// How long a command run on a pod may take, in seconds.
const EXEC_SECONDS: u32 = 10;
/// The oldest CUDA a machine may have: AI Toolkit's image needs it.
const MIN_CUDA: &str = "13.0";

/// RunPod, with the user's key.
pub struct RunPod {
    http: reqwest::Client,
    /// `https://api.runpod.io/v2`, or a stand-in's
    base: String,
    key: String,
}

/// Why a request came to nothing: the status answered, when there was one, and the reason, for
/// the user.
#[derive(Debug)]
pub struct Failed {
    pub status: Option<StatusCode>,
    pub why: String,
}

impl Failed {
    /// RunPod said no, so nothing was done. Otherwise, its answer lost or an error of its own,
    /// what was asked may have been done all the same.
    pub fn refused(&self) -> bool {
        self.status
            .is_some_and(|status| status.is_client_error() && status != StatusCode::REQUEST_TIMEOUT)
    }

    pub fn is(&self, status: StatusCode) -> bool {
        self.status == Some(status)
    }
}

type Answer<T> = Result<T, Failed>;

/// A pod to be made.
pub struct NewPod<'a> {
    pub name: &'a str,
    pub template: &'a str,
    pub gpu: &'a str,
    pub disk_gb: u32,
    /// the data centers to choose from; none: any
    pub data_centers: &'a [String],
    /// when RunPod stops it by itself, in ms
    pub stop_at: i64,
    /// AI Toolkit's password there
    pub password: &'a str,
}

/// A pod, as RunPod has it.
#[derive(Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RunPodPod {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub status: String,
    /// dollars an hour
    pub cost: Option<f64>,
    pub data_center_id: Option<String>,
}

impl RunPodPod {
    pub fn is_gone(&self) -> bool {
        self.status == "TERMINATED"
    }
}

#[derive(Deserialize)]
struct RawPods {
    pods: Vec<RunPodPod>,
}

/// What a command run on a pod wrote.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Ran {
    #[serde(default)]
    stdout: String,
    exit_code: Option<i32>,
}

/// Whether AI Toolkit answers on a pod.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Toolkit {
    NotYet,
    /// it does, to who has the password
    Up,
    /// it lets anyone in
    Open,
}

/// The account's money.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Balance {
    pub balance_amount: f64,
}

/// A pod template, as RunPod has it.
#[derive(Deserialize)]
pub struct RawTemplate {
    pub name: String,
    pub image: String,
    #[serde(default)]
    pub serverless: bool,
    #[serde(default)]
    pub ports: Vec<String>,
    #[serde(default)]
    pub env: HashMap<String, Value>,
    #[serde(default)]
    pub mounts: Option<Mounts>,
}

#[derive(Deserialize)]
pub struct Mounts {
    #[serde(default)]
    pub persistent: Option<Volume>,
}

/// The volume disk of a pod's own, which outlives a stop.
#[derive(Deserialize)]
pub struct Volume {
    pub size: u32,
    pub path: String,
}

/// How many of a GPU there are to rent now.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, ts_rs::TS)]
#[serde(rename_all = "lowercase")]
#[ts(rename = "RunPodStock", rename_all = "lowercase")]
pub enum Stock {
    High,
    Medium,
    Low,
    None,
    /// RunPod says nothing of it, or something new
    Unknown,
}

impl Stock {
    fn named(name: Option<&str>) -> Self {
        match name {
            Some("HIGH") => Self::High,
            Some("MEDIUM") => Self::Medium,
            Some("LOW") => Self::Low,
            Some("NONE") => Self::None,
            _ => Self::Unknown,
        }
    }
}

/// A GPU to rent in the Secure Cloud.
#[derive(Clone, Debug, PartialEq, Serialize, ts_rs::TS)]
#[ts(rename = "RunPodGpu")]
pub struct Gpu {
    /// RunPod's id, which the settings name it by: `NVIDIA GeForce RTX 5090`
    pub id: String,
    /// its short name: `RTX 5090`
    pub name: String,
    pub memory_gb: u32,
    /// dollars an hour
    pub price: f64,
    pub stock: Stock,
    /// where there are some now
    #[serde(skip)]
    #[ts(skip)]
    pub data_centers: Vec<String>,
}

#[derive(Deserialize)]
struct RawGpus {
    gpus: Vec<RawGpu>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct RawGpu {
    id: String,
    name: String,
    #[serde(default)]
    manufacturer: String,
    memory: u32,
    #[serde(default)]
    secure: bool,
    #[serde(default)]
    price: Prices,
    availability: Option<String>,
    data_centers: Option<Vec<RawDataCenter>>,
}

#[derive(Deserialize)]
struct RawDataCenter {
    id: String,
    availability: Option<String>,
}

#[derive(Default, Deserialize)]
struct Prices {
    secure: Option<f64>,
}

impl RunPod {
    pub fn new(base: &str, key: String) -> Result<Self, String> {
        let http = reqwest::Client::builder()
            // the key is for this address alone
            .redirect(reqwest::redirect::Policy::none())
            .timeout(TIMEOUT)
            .build()
            .map_err(|e| describe(&e))?;
        Ok(Self {
            http,
            base: base.trim_end_matches('/').to_owned(),
            key,
        })
    }

    pub async fn balance(&self) -> Answer<Balance> {
        self.get("/billing/balance", "billing:read").await
    }

    /// The template `id`, which has only letters, digits, `-` and `_`.
    pub async fn template(&self, id: &str) -> Answer<RawTemplate> {
        self.get(&format!("/templates/{id}"), "templates:read")
            .await
    }

    /// The NVIDIA GPUs the Secure Cloud rents out, the cheapest first, with how many there are on
    /// machines that can run AI Toolkit's image.
    pub async fn gpus(&self) -> Answer<Vec<Gpu>> {
        let path = format!(
            "/catalog/gpus?include=AVAILABILITY&product=POD&cloud=SECURE&count=1\
             &minCudaVersion={MIN_CUDA}"
        );
        let RawGpus { gpus } = self.get(&path, "catalog:read").await?;
        let mut gpus: Vec<Gpu> = gpus
            .into_iter()
            .filter(|gpu| gpu.secure && gpu.manufacturer == "NVIDIA")
            .filter_map(|gpu| {
                Some(Gpu {
                    price: gpu.price.secure?,
                    id: gpu.id,
                    name: gpu.name,
                    memory_gb: gpu.memory,
                    stock: Stock::named(gpu.availability.as_deref()),
                    data_centers: gpu
                        .data_centers
                        .unwrap_or_default()
                        .into_iter()
                        .filter(|at| Stock::named(at.availability.as_deref()) != Stock::None)
                        .map(|at| at.id)
                        .collect(),
                })
            })
            .collect();
        gpus.sort_by(|a, b| a.price.total_cmp(&b.price));
        Ok(gpus)
    }

    /// Rents a pod, in the Secure Cloud and nowhere else.
    pub async fn create(&self, new: &NewPod<'_>) -> Answer<RunPodPod> {
        let mut body = json!({
            "name": new.name,
            "templateId": new.template,
            "cloud": "SECURE",
            "gpu": {"id": new.gpu, "count": 1, "minCudaVersion": MIN_CUDA},
            "disk": new.disk_gb,
            "stopAt": iso_time(new.stop_at),
            // put beside the template's own
            "env": {"AI_TOOLKIT_AUTH": new.password},
        });
        if !new.data_centers.is_empty() {
            body["dataCenterIds"] = json!(new.data_centers);
        }
        let request = self
            .request(Method::POST, "/pods")
            .timeout(CREATE_TIMEOUT)
            // the same pod, should the request arrive twice
            .header("Idempotency-Key", new.name)
            .json_body(&body);
        read(self.answer(request, "pods:write").await?)
    }

    pub async fn pod(&self, id: &str) -> Answer<RunPodPod> {
        self.get(&format!("/pods/{id}"), "pods:read").await
    }

    /// The account's pods, the newest first: more than anyone has at a time.
    pub async fn pods(&self) -> Answer<Vec<RunPodPod>> {
        let RawPods { pods } = self.get("/pods", "pods:read").await?;
        Ok(pods)
    }

    /// Has RunPod stop the pod by itself at `stop_at`, in ms, and no sooner.
    pub async fn lease(&self, id: &str, stop_at: i64) -> Answer<()> {
        let request = self
            .request(Method::PATCH, &format!("/pods/{id}"))
            .json_body(&json!({"stopAt": iso_time(stop_at)}));
        self.answer(request, "pods:write").await.map(drop)
    }

    /// Terminates the pod, its volume disk with it.
    pub async fn terminate(&self, id: &str) -> Answer<()> {
        let request = self.request(Method::DELETE, &format!("/pods/{id}"));
        self.answer(request, "pods:write").await.map(drop)
    }

    /// What a shell script writes, run on the pod; none when it couldn't be run, or failed.
    pub async fn run(&self, id: &str, script: &str) -> Option<String> {
        let body = json!({"command": ["sh", "-c", script], "timeoutSeconds": EXEC_SECONDS});
        let request = self
            .request(Method::POST, &format!("/pods/{id}/exec"))
            .json_body(&body);
        let answer = self.answer(request, "pods:write").await.ok()?;
        let ran: Ran = read(answer).ok()?;
        (ran.exit_code == Some(0)).then_some(ran.stdout)
    }

    /// Whether AI Toolkit answers at `address`, first asked without the password.
    pub async fn toolkit(&self, address: &str, password: &str) -> Toolkit {
        let url = format!("{address}/api/settings");
        let ask = async |password: Option<&str>| {
            let mut request = self.http.get(&url);
            if let Some(password) = password {
                request = request.bearer_auth(password);
            }
            let response = request.send_traced().await.ok()?;
            let status = response.status();
            // the proxy has pages of its own: AI Toolkit's settings are JSON
            let json = response.json_body().await.is_some_and(|b| b.is_object());
            Some((status, json))
        };
        match ask(None).await {
            Some((StatusCode::OK, true)) => Toolkit::Open,
            Some((StatusCode::UNAUTHORIZED, _)) => match ask(Some(password)).await {
                Some((StatusCode::OK, true)) => Toolkit::Up,
                _ => Toolkit::NotYet,
            },
            _ => Toolkit::NotYet,
        }
    }

    fn request(&self, method: Method, path: &str) -> reqwest::RequestBuilder {
        self.http
            .request(method, format!("{}{path}", self.base))
            .header(header::ACCEPT, "application/json")
            .bearer_auth(&self.key)
    }

    /// GETs a path; `scope` is the permission the key needs for it.
    async fn get<T: DeserializeOwned>(&self, path: &str, scope: &str) -> Answer<T> {
        read(self.answer(self.request(Method::GET, path), scope).await?)
    }

    /// Sends a request to RunPod, and gives the body of its answer when it did what was asked.
    async fn answer(&self, request: reqwest::RequestBuilder, scope: &str) -> Answer<Vec<u8>> {
        let lost = |why: String| Failed { status: None, why };
        let response = request
            .send_traced()
            .await
            .map_err(|e| lost(format!("RunPod can't be reached: {}", describe(&e))))?;
        let status = response.status();
        let body = response
            .bytes()
            .await
            .map_err(|e| lost(format!("RunPod's answer broke off: {}", describe(&e))))?;
        if status.is_success() {
            return Ok(body.to_vec());
        }
        Err(Failed {
            status: Some(status),
            why: refusal(status, &body, scope),
        })
    }
}

/// RunPod's answer, as `T`. One that can't be read says nothing of whether it was done.
fn read<T: DeserializeOwned>(body: Vec<u8>) -> Answer<T> {
    serde_json::from_slice(&body).map_err(|e| Failed {
        status: None,
        why: format!("RunPod's answer isn't what Nektar expects: {e}"),
    })
}

/// JSON to and from `reqwest`, whose own feature for it isn't built in.
trait JsonBody {
    fn json_body(self, body: &Value) -> Self;
}

impl JsonBody for reqwest::RequestBuilder {
    fn json_body(self, body: &Value) -> Self {
        self.header(header::CONTENT_TYPE, "application/json")
            .body(body.to_string())
    }
}

trait JsonAnswer {
    async fn json_body(self) -> Option<Value>;
}

impl JsonAnswer for reqwest::Response {
    async fn json_body(self) -> Option<Value> {
        serde_json::from_slice(&self.bytes().await.ok()?).ok()
    }
}

/// What an error answer says, for the user.
fn refusal(status: StatusCode, body: &[u8], scope: &str) -> String {
    match status {
        StatusCode::UNAUTHORIZED => "RunPod refused the API key.".to_owned(),
        StatusCode::PAYMENT_REQUIRED => "The RunPod account hasn't enough money.".to_owned(),
        StatusCode::FORBIDDEN => {
            format!("The API key lacks a permission RunPod wants for this: {scope}.")
        }
        _ => {
            let answer: Value = serde_json::from_slice(body).unwrap_or_default();
            let why = answer["detail"].as_str().or(answer["title"].as_str());
            match why {
                Some(why) => {
                    let why: String = why.chars().take(300).collect();
                    format!("RunPod answered: {why}")
                }
                None => format!("RunPod answered: HTTP {status}"),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_stock_runpod_names_anew_is_unknown() {
        assert_eq!(Stock::named(Some("LOW")), Stock::Low);
        assert_eq!(Stock::named(Some("NONE")), Stock::None);
        assert_eq!(Stock::named(Some("PLENTY")), Stock::Unknown);
        assert_eq!(Stock::named(None), Stock::Unknown);
    }

    #[test]
    fn an_error_is_told_by_what_it_means() {
        let told = |status, body: &str| refusal(status, body.as_bytes(), "billing:read");
        assert_eq!(
            told(StatusCode::UNAUTHORIZED, ""),
            "RunPod refused the API key."
        );
        assert!(told(StatusCode::FORBIDDEN, "{}").contains("billing:read"));
        let body = r#"{"title": "Not Found", "status": 404, "detail": "template not found"}"#;
        assert_eq!(
            told(StatusCode::NOT_FOUND, body),
            "RunPod answered: template not found"
        );
        assert_eq!(
            told(StatusCode::BAD_GATEWAY, "<html>"),
            "RunPod answered: HTTP 502 Bad Gateway"
        );
    }
}
