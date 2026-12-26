//! RunPod's REST API, version 2: what is asked of it and what of its answers is used.
//!
//! The key goes in the `Authorization` header and nowhere else, and never into a message. What
//! an answer says that isn't used here isn't read, a template's variables above all: only their
//! names, and whether they refer to a secret.

use std::collections::HashMap;
use std::time::Duration;

use axum::http::{StatusCode, header};
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::telemetry::http::SendTraced;
use crate::upstream::describe;

/// How long an answer may take.
const TIMEOUT: Duration = Duration::from_secs(20);
/// The oldest CUDA a machine may have: AI Toolkit's image needs it.
const MIN_CUDA: &str = "13.0";

/// RunPod, with the user's key.
pub struct RunPod {
    http: reqwest::Client,
    /// `https://api.runpod.io/v2`, or a stand-in's
    base: String,
    key: String,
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
}

#[derive(Deserialize)]
struct RawGpus {
    gpus: Vec<RawGpu>,
}

#[derive(Deserialize)]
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

    pub async fn balance(&self) -> Result<Balance, String> {
        self.get("/billing/balance", "billing:read").await
    }

    /// The template `id`, which has only letters, digits, `-` and `_`.
    pub async fn template(&self, id: &str) -> Result<RawTemplate, String> {
        self.get(&format!("/templates/{id}"), "templates:read")
            .await
    }

    /// The NVIDIA GPUs the Secure Cloud rents out, the cheapest first, with how many there are on
    /// machines that can run AI Toolkit's image.
    pub async fn gpus(&self) -> Result<Vec<Gpu>, String> {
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
                })
            })
            .collect();
        gpus.sort_by(|a, b| a.price.total_cmp(&b.price));
        Ok(gpus)
    }

    /// GETs a path; `scope` is the permission the key needs for it.
    async fn get<T: DeserializeOwned>(&self, path: &str, scope: &str) -> Result<T, String> {
        let response = self
            .http
            .get(format!("{}{path}", self.base))
            .header(header::ACCEPT, "application/json")
            .bearer_auth(&self.key)
            .send_traced()
            .await
            .map_err(|e| format!("RunPod can't be reached: {}", describe(&e)))?;
        let status = response.status();
        let body = response
            .bytes()
            .await
            .map_err(|e| format!("RunPod's answer broke off: {}", describe(&e)))?;
        if !status.is_success() {
            return Err(refusal(status, &body, scope));
        }
        serde_json::from_slice(&body)
            .map_err(|e| format!("RunPod's answer isn't what Nektar expects: {e}"))
    }
}

/// What an error answer says, for the user.
fn refusal(status: StatusCode, body: &[u8], scope: &str) -> String {
    match status {
        StatusCode::UNAUTHORIZED => "RunPod refused the API key.".to_owned(),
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
