//! What Nektar asks LoraManager, in ComfyUI, to add a LoRA: where the LoRAs are, to look for new
//! ones, and what a LoRA is.

use std::time::Duration;

use serde_json::{Value, json};

use super::client::{Comfy, url};
use crate::telemetry::http::SendTraced;

const API: &str = "/api/lm/loras";
/// How long LoraManager may take: with many LoRAs, a look through their folders takes a while, and
/// it reads all of a new one.
const TIMEOUT: Duration = Duration::from_secs(120);
/// The most LoRAs whose names have a new one's in them that are looked through.
const LOOKED_AT: &str = "100";

impl Comfy {
    /// The folders LoraManager has its LoRAs in, as full paths.
    pub async fn lora_roots(&self, base: &str) -> Result<Vec<String>, String> {
        let answer = self.lora_get(base, "roots").await?;
        texts(&answer["roots"])
    }

    /// The folders in those that have a LoRA in them; "" for the top one.
    pub async fn lora_folders(&self, base: &str) -> Result<Vec<String>, String> {
        let answer = self.lora_get(base, "folders").await?;
        texts(&answer["folders"])
    }

    /// Has LoraManager look for LoRAs that are new or gone.
    pub async fn scan_loras(&self, base: &str) -> Result<(), String> {
        let answer = self.lora_get(base, "scan").await?;
        match answer["status"].as_str() {
            Some("success") => Ok(()),
            _ => Err(didnt("it stopped looking for new LoRAs")),
        }
    }

    /// The paths of the LoRAs named just `name`: LoraManager's nodes take a LoRA by its name
    /// alone, whatever its folder.
    pub async fn loras_named(&self, base: &str, name: &str) -> Result<Vec<String>, String> {
        let params = [("search", name), ("page_size", LOOKED_AT)];
        let answer = self.lora_list(base, &params).await?;
        let items = answer["items"].as_array().into_iter().flatten();
        Ok(items
            .filter(|item| item["file_name"] == name)
            .filter_map(|item| item["file_path"].as_str().map(str::to_owned))
            .collect())
    }

    /// Tells LoraManager what the LoRA at `path` is, over what it knows of it.
    pub async fn describe_lora(
        &self,
        base: &str,
        path: &str,
        mut what: Value,
    ) -> Result<(), String> {
        what["file_path"] = json!(path);
        let request = self.client.post(url(base, &format!("{API}/save-metadata")));
        let request = request
            .header(reqwest::header::CONTENT_TYPE, "application/json")
            .body(what.to_string());
        self.lora_ask(request).await.map(drop)
    }

    /// Gives the LoRA at `path` another preview.
    pub async fn replace_lora_preview(
        &self,
        base: &str,
        path: &str,
        (name, mime): (&str, &str),
        picture: Vec<u8>,
    ) -> Result<(), String> {
        let part = reqwest::multipart::Part::bytes(picture)
            .file_name(name.to_owned())
            .mime_str(mime)
            .map_err(|error| error.to_string())?;
        // in this order: LoraManager reads them one after the other
        let form = reqwest::multipart::Form::new()
            .part("preview_file", part)
            .text("model_path", path.to_owned());
        let request = self
            .client
            .post(url(base, &format!("{API}/replace-preview")));
        self.lora_ask(request.multipart(form)).await.map(drop)
    }

    async fn lora_get(&self, base: &str, what: &str) -> Result<Value, String> {
        self.lora_ask(self.client.get(url(base, &format!("{API}/{what}"))))
            .await
    }

    async fn lora_ask(&self, request: reqwest::RequestBuilder) -> Result<Value, String> {
        let failed = |error: reqwest::Error| didnt(&error.without_url().to_string());
        let response = request.timeout(TIMEOUT).send_traced().await;
        let response = response
            .and_then(reqwest::Response::error_for_status)
            .map_err(failed)?;
        let bytes = response.bytes().await.map_err(failed)?;
        let answer: Value =
            serde_json::from_slice(&bytes).map_err(|_| didnt("its answer isn't JSON"))?;
        if answer["success"] == false {
            let why = answer["error"].as_str().unwrap_or("it doesn't say why");
            return Err(didnt(why));
        }
        Ok(answer)
    }
}

fn didnt(why: &str) -> String {
    format!("LoraManager, in ComfyUI, didn't do as asked: {why}")
}

fn texts(value: &Value) -> Result<Vec<String>, String> {
    serde_json::from_value(value.clone()).map_err(|_| didnt("its answer isn't a list of folders"))
}
