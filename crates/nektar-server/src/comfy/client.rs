//! ComfyUI as the server asks it: what its nodes take, a job queued, waited for and stopped,
//! and the pictures it made; and LoraManager, in ComfyUI, for what its LoRAs are.

use std::sync::Arc;
use std::time::{Duration, Instant};

use parking_lot::Mutex;
use serde_json::{Map, Value, json};

use super::lora::LoraInfo;
use super::workflow::UPLOAD_FOLDER;
use crate::telemetry::http::SendTraced;

/// How long ComfyUI's `/object_info` is kept before it is asked again.
const INFO_KEPT: Duration = Duration::from_secs(10 * 60);

/// Where LoraManager lists the LoRAs it knows, a page at a time.
const LORA_LIST: &str = "/api/lm/loras/list";

/// The most LoRAs LoraManager gives in a page, and the most pages read.
const LORA_PAGE: usize = 100;
const MAX_LORA_PAGES: usize = 50;

/// How long a question to ComfyUI may take; `/object_info` is large.
const ASK_TIMEOUT: Duration = Duration::from_secs(20);

/// How often a job's state is asked while it waits or runs.
const POLL: Duration = Duration::from_secs(1);

/// Most of ComfyUI's errors the model is given, in characters.
const MAX_ERROR: usize = 2000;

/// Something asked of ComfyUI, kept: the address it came from, and when.
type Kept<T> = Mutex<Option<(String, Instant, Arc<T>)>>;

/// Forgets what's `kept`, if it came from `base`.
fn forget<T>(kept: &Kept<T>, base: &str) {
    let mut kept = kept.lock();
    if kept.as_ref().is_some_and(|(from, _, _)| from == base) {
        *kept = None;
    }
}

/// Where a job is: waiting behind others, running, or done.
#[derive(Debug, Clone, PartialEq)]
pub enum JobState {
    Queued { ahead: usize },
    Running,
    Done,
}

/// A picture a job made, as ComfyUI keeps it.
#[derive(Debug, Clone, PartialEq)]
pub struct Made {
    pub filename: String,
    pub bytes: Vec<u8>,
}

/// ComfyUI, as the server asks it: what it has, and the jobs it runs. Only these paths are asked:
/// `/object_info`, `/prompt`, `/queue`, `/history/{id}`, `/view`, `/interrupt`, the websocket
/// `/ws`, and LoraManager's `/api/lm/loras/list`, with what a LoRA is added by in
/// lora_manager.rs; the address is the one in the settings, never the model's.
pub struct Comfy {
    pub(super) client: reqwest::Client,
    /// `/object_info`, by the address it came from, and when
    info: Kept<Value>,
    /// LoraManager's LoRAs, by the address they came from, and when
    loras: Kept<Vec<LoraInfo>>,
    /// how often a job's state is asked
    poll: Duration,
}

impl Default for Comfy {
    fn default() -> Self {
        Comfy {
            client: reqwest::Client::default(),
            info: Mutex::default(),
            loras: Mutex::default(),
            poll: POLL,
        }
    }
}

/// What a prompt of `graph` tells ComfyUI beside it: the preview method it asks for, unless the
/// workflow has KJNodes' Model Preview Override, which sends its own (ComfyUI previews with its
/// `--preview-method`, none by default, unless a prompt asks); and the trace it is in, for the
/// GPU's hand-over to join (deploy/comfyui/nektar_gpu).
fn extra_data(
    graph: &Map<String, Value>,
    previews: Option<&str>,
    traceparent: Option<&str>,
) -> Map<String, Value> {
    let mut extra = Map::new();
    if let Some(method) = previews
        && !graph
            .values()
            .any(|node| node["class_type"] == super::KJ_PREVIEW_NODE)
    {
        extra.insert("preview_method".into(), json!(method));
    }
    if let Some(traceparent) = traceparent {
        extra.insert("nektar_traceparent".into(), json!(traceparent));
    }
    extra
}

impl Comfy {
    /// What ComfyUI's nodes take, kept for a while.
    pub async fn object_info(&self, base: &str) -> Result<Arc<Value>, String> {
        if let Some((from, at, info)) = self.info.lock().as_ref()
            && from == base
            && at.elapsed() < INFO_KEPT
        {
            return Ok(info.clone());
        }
        let info = Arc::new(self.get(base, "/object_info").await?);
        *self.info.lock() = Some((base.to_owned(), Instant::now(), info.clone()));
        Ok(info)
    }

    /// Forgets what's kept of `base`'s `/object_info` and LoRAs, so they're asked again: a LoRA
    /// added since then is in neither.
    pub fn forget(&self, base: &str) {
        forget(&self.info, base);
        forget(&self.loras, base);
    }

    /// Every LoRA LoraManager knows, kept for a while as `/object_info` is; or why it didn't
    /// say, as when ComfyUI hasn't LoraManager.
    pub async fn loras(&self, base: &str) -> Result<Arc<Vec<LoraInfo>>, String> {
        if let Some((from, at, loras)) = self.loras.lock().as_ref()
            && from == base
            && at.elapsed() < INFO_KEPT
        {
            return Ok(loras.clone());
        }
        let mut loras = Vec::new();
        for page in 1..=MAX_LORA_PAGES {
            let params = [
                ("page", page.to_string()),
                ("page_size", LORA_PAGE.to_string()),
            ];
            let params = params.each_ref().map(|(k, v)| (*k, v.as_str()));
            let answer = self.lora_list(base, &params).await?;
            loras.extend(lora_items(&answer));
            if answer["total_pages"].as_u64().unwrap_or(1) <= page as u64 {
                break;
            }
        }
        let loras = Arc::new(loras);
        *self.loras.lock() = Some((base.to_owned(), Instant::now(), loras.clone()));
        Ok(loras)
    }

    /// The LoRAs of `base_models` that LoraManager finds for `query`, by their names, titles and
    /// tags, words a little off included; every one of them for no query. Answers a page of them,
    /// and how many it found in all.
    pub async fn find_loras(
        &self,
        base: &str,
        query: &str,
        base_models: &[String],
    ) -> Result<(Vec<LoraInfo>, usize), String> {
        let size = LORA_PAGE.to_string();
        let mut params = vec![("page_size", size.as_str())];
        if !query.trim().is_empty() {
            params.extend([
                ("search", query.trim()),
                ("fuzzy_search", "true"),
                ("search_tags", "true"),
            ]);
        }
        params.extend(base_models.iter().map(|b| ("base_model", b.as_str())));
        let answer = self.lora_list(base, &params).await?;
        let found = lora_items(&answer);
        let total = answer["total"]
            .as_u64()
            .map_or(found.len(), |n| usize::try_from(n).unwrap_or(usize::MAX));
        Ok((found, total))
    }

    /// A page of LoraManager's list, as `params` ask.
    pub(super) async fn lora_list(
        &self,
        base: &str,
        params: &[(&str, &str)],
    ) -> Result<Value, String> {
        let address = reqwest::Url::parse_with_params(&url(base, LORA_LIST), params)
            .map_err(|e| e.to_string())?;
        let didnt = |why: String| format!("LoraManager didn't answer: {why}");
        let response = self
            .client
            .get(address)
            .timeout(ASK_TIMEOUT)
            .send_traced()
            .await
            .and_then(reqwest::Response::error_for_status)
            .map_err(|e| didnt(e.without_url().to_string()))?;
        let bytes = response
            .bytes()
            .await
            .map_err(|e| didnt(e.without_url().to_string()))?;
        serde_json::from_slice::<Value>(&bytes)
            .ok()
            .filter(|answer| answer["items"].is_array())
            .ok_or_else(|| didnt("its answer isn't a list of LoRAs".to_owned()))
    }

    /// Queues `graph`; answers the job's id, or ComfyUI's reasons for refusing it. The job asks
    /// for `previews`, a preview method, unless the workflow has KJNodes' Model Preview Override,
    /// which sends its own.
    pub async fn submit(
        &self,
        base: &str,
        graph: &Map<String, Value>,
        client_id: &str,
        previews: Option<String>,
    ) -> Result<String, String> {
        let mut prompt = json!({"prompt": graph, "client_id": client_id});
        let traceparent = crate::telemetry::http::traceparent();
        let extra = extra_data(graph, previews.as_deref(), traceparent.as_deref());
        if !extra.is_empty() {
            prompt["extra_data"] = Value::Object(extra);
        }
        let response = self
            .post(base, "/prompt", &prompt)
            .await
            .map_err(unreachable)?;
        let ok = response.status().is_success();
        let body: Value = serde_json::from_slice(&response.bytes().await.map_err(unreachable)?)
            .unwrap_or(Value::Null);
        match body["prompt_id"].as_str() {
            Some(id) if ok => Ok(id.to_owned()),
            _ => Err(refusal(&body)),
        }
    }

    /// Puts a picture in ComfyUI's input folder, in [`UPLOAD_FOLDER`], as `name`; answers the
    /// name a Load Image node takes, "nektar/name". The same name again replaces the file, which
    /// is the same picture: Nektar names an upload by its hash.
    pub async fn upload(
        &self,
        base: &str,
        name: &str,
        mime: &str,
        bytes: Vec<u8>,
    ) -> Result<String, String> {
        let part = reqwest::multipart::Part::bytes(bytes)
            .file_name(name.to_owned())
            .mime_str(mime)
            .map_err(|error| {
                format!("The picture's type {mime} is not one ComfyUI takes: {error}")
            })?;
        let form = reqwest::multipart::Form::new()
            .part("image", part)
            .text("type", "input")
            .text("subfolder", UPLOAD_FOLDER)
            .text("overwrite", "true");
        let response = self
            .client
            .post(url(base, "/upload/image"))
            .multipart(form)
            .timeout(ASK_TIMEOUT)
            .send_traced()
            .await
            .map_err(unreachable)?;
        let ok = response.status().is_success();
        let body: Value = serde_json::from_slice(&response.bytes().await.map_err(unreachable)?)
            .unwrap_or(Value::Null);
        match (ok, body["name"].as_str()) {
            (true, Some(stored)) => {
                let folder = body["subfolder"].as_str().unwrap_or(UPLOAD_FOLDER);
                Ok(if folder.is_empty() {
                    stored.to_owned()
                } else {
                    format!("{folder}/{stored}")
                })
            }
            _ => Err(format!(
                "ComfyUI didn't take the picture: {}",
                refusal(&body)
            )),
        }
    }

    /// Where job `id` is now.
    pub async fn state(&self, base: &str, id: &str) -> Result<JobState, String> {
        // between the queue and the history: ask again
        Ok(self.place(base, id).await?.unwrap_or(JobState::Running))
    }

    /// Where job `id` is now, or `None` when ComfyUI has it neither queued, running nor in its
    /// history: between the queue and the history, or taken off the queue.
    async fn place(&self, base: &str, id: &str) -> Result<Option<JobState>, String> {
        // asked each poll: too often to be worth a span each time
        let history = self.read(base, &format!("/history/{id}"), false).await?;
        // in the history once it has ended, done or failed
        if history.get(id).is_some() {
            return Ok(Some(JobState::Done));
        }
        let queue = self.read(base, "/queue", false).await?;
        let has = |list: &Value| {
            list.as_array()
                .map(|jobs| jobs.iter().position(|job| job[1] == id))
        };
        if has(&queue["queue_running"]).flatten().is_some() {
            return Ok(Some(JobState::Running));
        }
        if let Some(Some(at)) = has(&queue["queue_pending"]) {
            let running = queue["queue_running"].as_array().map_or(0, Vec::len);
            return Ok(Some(JobState::Queued {
                ahead: at + running,
            }));
        }
        Ok(None)
    }

    /// Waits for job `id` to end, telling `progress` where it is as that changes, for at most
    /// `limit`. Answers its pictures, or why it made none. `graph` is the workflow it runs, for
    /// the node marked `@output` ([`chosen`]).
    pub async fn wait(
        &self,
        base: &str,
        id: &str,
        graph: &Map<String, Value>,
        limit: Duration,
        mut progress: impl FnMut(&JobState),
    ) -> Result<Vec<Made>, String> {
        let start = Instant::now();
        let mut last = None;
        loop {
            let state = self.state(base, id).await?;
            if state == JobState::Done {
                let span = tracing::info_span!("collect pictures");
                let pictures = self.pictures(base, id, graph);
                return tracing::Instrument::instrument(pictures, span).await;
            }
            if last.as_ref() != Some(&state) {
                progress(&state);
                last = Some(state);
            }
            if start.elapsed() > limit {
                self.cancel(base, id).await;
                return Err(format!(
                    "The picture took longer than {} minutes and was stopped.",
                    limit.as_secs() / 60
                ));
            }
            tokio::time::sleep(self.poll).await;
        }
    }

    /// The pictures job `id` made, or why it made none.
    async fn pictures(
        &self,
        base: &str,
        id: &str,
        graph: &Map<String, Value>,
    ) -> Result<Vec<Made>, String> {
        let history = self.get(base, &format!("/history/{id}")).await?;
        let job = &history[id];
        if job["status"]["status_str"] == "error" {
            return Err(failure(&job["status"]["messages"]));
        }
        let none = Map::new();
        let outputs = job["outputs"].as_object().unwrap_or(&none);
        let mut made = Vec::new();
        for image in chosen(outputs, graph) {
            let filename = image["filename"].as_str().unwrap_or_default();
            let subfolder = image["subfolder"].as_str().unwrap_or_default();
            let folder = image["type"].as_str().unwrap_or_default();
            let view = reqwest::Url::parse_with_params(
                &url(base, "/view"),
                [
                    ("filename", filename),
                    ("subfolder", subfolder),
                    ("type", folder),
                ],
            )
            .map_err(|e| e.to_string())?;
            let response = self
                .client
                .get(view)
                .timeout(ASK_TIMEOUT)
                .send_traced()
                .await
                .and_then(reqwest::Response::error_for_status)
                .map_err(unreachable)?;
            let bytes = response.bytes().await.map_err(unreachable)?;
            made.push(Made {
                filename: filename.to_owned(),
                bytes: bytes.to_vec(),
            });
        }
        if made.is_empty() {
            return Err(
                "The workflow ran but ComfyUI reported no picture: it needs a Save Image or \
                 Preview Image node, or a save node that shows what it saved (as Image Saver's \
                 show_preview)."
                    .into(),
            );
        }
        Ok(made)
    }

    /// Stops job `id`: takes it off the queue if it waits, stops it if it runs, and says so again
    /// each poll while ComfyUI still has it, for as long as a question to it may take. A stop
    /// can be lost: ComfyUI lists a job as running a moment before the job can be stopped, and
    /// a job taken off the queue may have started meanwhile. ComfyUI's own answers don't
    /// matter: the job is let go either way.
    pub async fn cancel(&self, base: &str, id: &str) {
        let start = Instant::now();
        loop {
            let (path, body) = match self.place(base, id).await {
                Ok(Some(JobState::Running)) => ("/interrupt", json!({"prompt_id": id})),
                Ok(Some(JobState::Queued { .. })) => ("/queue", json!({"delete": [id]})),
                Ok(Some(JobState::Done) | None) | Err(_) => return,
            };
            let _ = self.post(base, path, &body).await;
            if start.elapsed() > ASK_TIMEOUT {
                return;
            }
            tokio::time::sleep(self.poll).await;
        }
    }

    async fn post(
        &self,
        base: &str,
        path: &str,
        body: &Value,
    ) -> Result<reqwest::Response, reqwest::Error> {
        self.client
            .post(url(base, path))
            .header(reqwest::header::CONTENT_TYPE, "application/json")
            .body(body.to_string())
            .timeout(ASK_TIMEOUT)
            .send_traced()
            .await
    }

    async fn get(&self, base: &str, path: &str) -> Result<Value, String> {
        self.read(base, path, true).await
    }

    /// The JSON at `path`; with `traced`, the call has its span and carries the trace on.
    async fn read(&self, base: &str, path: &str, traced: bool) -> Result<Value, String> {
        let request = self.client.get(url(base, path)).timeout(ASK_TIMEOUT);
        let sent = if traced {
            request.send_traced().await
        } else {
            request.send().await
        };
        let response = sent
            .and_then(reqwest::Response::error_for_status)
            .map_err(unreachable)?;
        let bytes = response.bytes().await.map_err(unreachable)?;
        serde_json::from_slice(&bytes)
            .map_err(|_| format!("ComfyUI's answer to {path} isn't JSON."))
    }
}

/// The LoRAs a page of LoraManager's list has.
fn lora_items(answer: &Value) -> Vec<LoraInfo> {
    answer["items"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(LoraInfo::from_item)
        .collect()
}

pub(super) fn url(base: &str, path: &str) -> String {
    format!("{}{path}", base.trim_end_matches('/'))
}

fn unreachable(error: reqwest::Error) -> String {
    format!("ComfyUI didn't answer: {error}")
}

/// Why ComfyUI refused a job: its error, and each node's.
fn refusal(body: &Value) -> String {
    let mut lines = Vec::new();
    if let Some(message) = body["error"]["message"].as_str() {
        let details = body["error"]["details"].as_str().unwrap_or_default();
        lines.push(if details.is_empty() {
            message.to_owned()
        } else {
            format!("{message}: {details}")
        });
    }
    for (node, errors) in body["node_errors"].as_object().into_iter().flatten() {
        let class = errors["class_type"].as_str().unwrap_or_default();
        for error in errors["errors"].as_array().into_iter().flatten() {
            let message = error["message"].as_str().unwrap_or_default();
            let details = error["details"].as_str().unwrap_or_default();
            lines.push(
                format!("Node {node} ({class}): {message} {details}")
                    .trim_end()
                    .to_owned(),
            );
        }
    }
    if lines.is_empty() {
        lines.push("ComfyUI refused the workflow.".to_owned());
    }
    crate::turns::request::cut(&lines.join("\n"), MAX_ERROR)
}

/// Why a job failed, from its history's messages.
fn failure(messages: &Value) -> String {
    let error = messages
        .as_array()
        .into_iter()
        .flatten()
        .find(|m| m[0] == "execution_error")
        .map(|m| &m[1]);
    let text = match error {
        Some(error) => format!(
            "The workflow failed in node {} ({}): {}",
            error["node_id"].as_str().unwrap_or("?"),
            error["node_type"].as_str().unwrap_or("?"),
            error["exception_message"].as_str().unwrap_or("").trim()
        ),
        None => "The workflow failed.".to_owned(),
    };
    crate::turns::request::cut(&text, MAX_ERROR)
}

/// The pictures of a finished job to fetch, from what its nodes reported (`outputs`, by node
/// id), in this order:
///
/// 1. those ComfyUI saved, to its output folder (Save Image's), all of them;
/// 2. else those previewed (Preview Image's, in its temp folder, which it empties when it
///    starts) by the nodes `graph` marks `@output`;
/// 3. else one node's previews: when several nodes made some, the one furthest along the graph,
///    with a warning. ComfyUI doesn't report them in the order they ran.
fn chosen<'a>(outputs: &'a Map<String, Value>, graph: &Map<String, Value>) -> Vec<&'a Value> {
    let reported = |folder: &'static str| {
        outputs.iter().flat_map(move |(node, output)| {
            let images = output["images"].as_array().into_iter().flatten();
            images
                .filter(move |image| image["type"] == folder)
                .map(move |image| (node.as_str(), image))
        })
    };
    let saved: Vec<&Value> = reported("output").map(|(_, image)| image).collect();
    if !saved.is_empty() {
        return saved;
    }
    let previews: Vec<(&str, &Value)> = reported("temp").collect();
    let marked = |node: &str| graph.get(node).is_some_and(super::workflow::marks_output);
    let tagged: Vec<&Value> = previews
        .iter()
        .filter(|(node, _)| marked(node))
        .map(|(_, image)| *image)
        .collect();
    if !tagged.is_empty() {
        return tagged;
    }
    let mut nodes: Vec<&str> = previews.iter().map(|(node, _)| *node).collect();
    nodes.dedup();
    let Some(last) = nodes
        .iter()
        .copied()
        .max_by_key(|node| (upstream(graph, node), node.len(), *node))
    else {
        return Vec::new();
    };
    if nodes.len() > 1 {
        tracing::warn!(
            "{} nodes previewed pictures and none is marked @output: took those of node {last} \
             ({}), the furthest along. Add @output to the title of the node with the result.",
            nodes.len(),
            super::workflow::node_name(graph, last)
        );
    }
    previews
        .into_iter()
        .filter(|(node, _)| *node == last)
        .map(|(_, image)| image)
        .collect()
}

/// How many nodes feed node `id` in `graph`, directly or through others.
fn upstream(graph: &Map<String, Value>, id: &str) -> usize {
    let mut seen = std::collections::HashSet::new();
    let mut next = vec![id];
    while let Some(node) = next.pop() {
        let inputs = graph.get(node).and_then(|n| n["inputs"].as_object());
        for input in inputs.into_iter().flat_map(|inputs| inputs.values()) {
            // a link is [node id, output index]
            if let Some(from) = input.get(0).and_then(Value::as_str)
                && input.as_array().is_some_and(|link| link.len() == 2)
                && seen.insert(from)
            {
                next.push(from);
            }
        }
    }
    seen.len()
}

#[cfg(test)]
mod tests {
    use super::super::progress::{Preview, PreviewFrom, Progress};
    use super::super::workflow::tests::{info, portrait, read};
    use super::*;

    /// A stand-in ComfyUI: a job waits behind another for a poll, runs for a poll, then is done
    /// with a picture, or fails; what it was sent is kept.
    #[derive(Clone, Default)]
    struct Fake {
        state: Arc<Mutex<FakeState>>,
    }

    #[derive(Default)]
    struct FakeState {
        prompts: Vec<Value>,
        polls: usize,
        fail: bool,
        interrupted: Vec<Value>,
        deleted: Vec<Value>,
        info_asked: usize,
        /// what LoraManager's list was asked, each time
        lora_asks: Vec<String>,
    }

    impl Fake {
        /// LoraManager's list, with 150 LoRAs: lora-0 to lora-149.
        async fn lora_list(
            axum::extract::State(fake): axum::extract::State<Fake>,
            axum::extract::RawQuery(query): axum::extract::RawQuery,
        ) -> axum::Json<Value> {
            let query = query.unwrap_or_default();
            fake.state.lock().lora_asks.push(query.clone());
            let asked = |key: &str| {
                query
                    .split('&')
                    .find_map(|pair| pair.strip_prefix(&format!("{key}="))?.parse::<usize>().ok())
            };
            let (page, size) = (asked("page").unwrap_or(1), asked("page_size").unwrap_or(20));
            let items: Vec<Value> = (0..150)
                .skip((page - 1) * size)
                .take(size)
                .map(|n| json!({"file_name": format!("lora-{n}"), "base_model": "Krea 2"}))
                .collect();
            axum::Json(
                json!({"items": items, "total": 150, "page": page, "page_size": size,
                              "total_pages": 150_usize.div_ceil(size)}),
            )
        }

        async fn start(fail: bool) -> (Self, String) {
            use axum::extract::{Path, Query, State};
            use axum::routing::{get, post};
            let fake = Fake::default();
            fake.state.lock().fail = fail;
            let app = axum::Router::new()
                .route(
                    "/object_info",
                    get(|State(fake): State<Fake>| async move {
                        fake.state.lock().info_asked += 1;
                        axum::Json(info())
                    }),
                )
                .route("/api/lm/loras/list", get(Fake::lora_list))
                .route(
                    "/prompt",
                    post(|State(fake): State<Fake>, body: String| async move {
                        let body: Value = serde_json::from_str(&body).unwrap();
                        if body["prompt"]["6"]["inputs"]["text"] == "refuse" {
                            let refused = json!({"error": {"type": "prompt_outputs_failed_validation",
                                "message": "Prompt outputs failed validation", "details": ""},
                                "node_errors": {"4": {"class_type": "CheckpointLoaderSimple",
                                    "errors": [{"message": "Value not in list",
                                                "details": "ckpt_name: 'x' not in []"}]}}});
                            return (axum::http::StatusCode::BAD_REQUEST, axum::Json(refused));
                        }
                        fake.state.lock().prompts.push(body);
                        (axum::http::StatusCode::OK, axum::Json(json!({"prompt_id": "job-1", "number": 1})))
                    }),
                )
                .route(
                    "/queue",
                    get(|State(fake): State<Fake>| async move {
                        let mut state = fake.state.lock();
                        state.polls += 1;
                        let job = json!([2, "job-1", {}, {}, []]);
                        let other = json!([1, "other", {}, {}, []]);
                        axum::Json(match state.polls {
                            1 => json!({"queue_running": [other], "queue_pending": [job]}),
                            2 => json!({"queue_running": [job], "queue_pending": []}),
                            _ => json!({"queue_running": [], "queue_pending": []}),
                        })
                    })
                    .post(|State(fake): State<Fake>, body: String| async move {
                        let body: Value = serde_json::from_str(&body).unwrap();
                        fake.state.lock().deleted.push(body);
                    }),
                )
                .route(
                    "/history/{id}",
                    get(|State(fake): State<Fake>, Path(id): Path<String>| async move {
                        let state = fake.state.lock();
                        if state.polls < 3 {
                            return axum::Json(json!({}));
                        }
                        let status = if state.fail {
                            json!({"status_str": "error", "completed": false, "messages": [
                                ["execution_start", {}],
                                ["execution_error", {"node_id": "3", "node_type": "KSampler",
                                    "exception_message": "CUDA out of memory.\n"}]]})
                        } else {
                            json!({"status_str": "success", "completed": true, "messages": []})
                        };
                        let outputs = json!({"9": {"images": [
                            {"filename": "nektar_00001_.png", "subfolder": "", "type": "output"},
                            {"filename": "preview.png", "subfolder": "", "type": "temp"}]}});
                        let mut history = Map::new();
                        history.insert(id, json!({"status": status, "outputs": outputs}));
                        axum::Json(Value::Object(history))
                    }),
                )
                .route(
                    "/view",
                    get(|Query(query): Query<std::collections::HashMap<String, String>>| async move {
                        format!("png of {}", query["filename"])
                    }),
                )
                .route(
                    "/interrupt",
                    post(|State(fake): State<Fake>, body: String| async move {
                        let body: Value = serde_json::from_str(&body).unwrap();
                        fake.state.lock().interrupted.push(body);
                    }),
                )
                .route(
                    "/ws",
                    get(|ws: axum::extract::ws::WebSocketUpgrade,
                         Query(query): Query<std::collections::HashMap<String, String>>| async move {
                        ws.on_upgrade(move |socket| tell_progress(socket, query["clientId"].clone()))
                    }),
                )
                .with_state(fake.clone());
            let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
            let url = format!("http://{}", listener.local_addr().unwrap());
            tokio::spawn(async move { axum::serve(listener, app).await });
            (fake, url)
        }
    }

    /// What the stand-in's websocket tells a client: another client's job, a preview, then its
    /// own job's nodes and steps, and the end.
    async fn tell_progress(mut socket: axum::extract::ws::WebSocket, client: String) {
        use axum::extract::ws::Message;
        let text = |message: Value| Message::Text(message.to_string().into());
        let messages = [
            text(
                json!({"type": "status", "data": {"status": {"exec_info": {"queue_remaining": 1}}, "sid": client}}),
            ),
            // a preview before any job is named: no one's
            Message::Binary(PREVIEW_JPEG.to_vec().into()),
            text(json!({"type": "executing", "data": {"node": "3", "prompt_id": "other"}})),
            text(json!({"type": "executing", "data": {"node": "6", "prompt_id": "job-1"}})),
            text(json!({"type": "executing", "data": {"node": "3", "prompt_id": "job-1"}})),
            // KJNodes' first message has no picture type
            text(
                json!({"type": "kj_preview_override", "data": {"node_id": "9", "step": 0, "image": "AAAA"}}),
            ),
            text(
                json!({"type": "progress", "data": {"value": 1, "max": 20, "node": "3", "prompt_id": "job-1"}}),
            ),
            text(
                json!({"type": "kj_preview_override", "data": {"node_id": "9", "step": 1,
                        "image": "/9j/kj", "mime": "image/jpeg"}}),
            ),
            Message::Binary(PREVIEW_JPEG.to_vec().into()),
            text(
                json!({"type": "progress", "data": {"value": 2, "max": 20, "node": "3", "prompt_id": "job-1"}}),
            ),
            Message::Binary(preview_with_metadata().into()),
            text(json!({"type": "executing", "data": {"node": null, "prompt_id": "job-1"}})),
        ];
        for message in messages {
            if socket.send(message).await.is_err() {
                return;
            }
        }
        while let Some(Ok(_)) = socket.recv().await {}
    }

    /// ComfyUI's preview: kind 1, a JPEG, its bytes.
    const PREVIEW_JPEG: [u8; 11] = [0, 0, 0, 1, 0, 0, 0, 1, 0xff, 0xd8, 0xff];

    /// ComfyUI's preview with what it is: kind 4, the length of the JSON, the JSON, a PNG's bytes.
    fn preview_with_metadata() -> Vec<u8> {
        let about = br#"{"image_type": "image/png", "prompt_id": "job-1", "node_id": "3"}"#;
        let mut bytes = vec![0, 0, 0, 4];
        bytes.extend(u32::try_from(about.len()).unwrap().to_be_bytes());
        bytes.extend(about);
        bytes.extend([0x89, b'P', b'N', b'G']);
        bytes
    }

    #[tokio::test]
    async fn comfyui_s_websocket_tells_a_job_s_nodes_and_steps() {
        let (_fake, base) = Fake::start(false).await;
        let mut following = fast().follow(&base, "reply-1").await.unwrap();
        let mut events = Vec::new();
        while events.len() < 8 {
            events.push(following.next().await.unwrap());
        }
        let job = |progress| ("job-1".to_owned(), progress);
        let preview = |from, mime: &str, data: &str| {
            job(Progress::Preview(Preview {
                from,
                mime: mime.into(),
                data: data.into(),
            }))
        };
        assert_eq!(
            events,
            [
                ("other".to_owned(), Progress::Node("3".into())),
                job(Progress::Node("6".into())),
                job(Progress::Node("3".into())),
                job(Progress::Steps { done: 1, of: 20 }),
                // the previews, given to the job last named
                preview(PreviewFrom::Kj, "image/jpeg", "/9j/kj"),
                preview(PreviewFrom::Comfy, "image/jpeg", "/9j/"),
                job(Progress::Steps { done: 2, of: 20 }),
                preview(PreviewFrom::Comfy, "image/png", "iVBORw=="),
            ]
        );

        // nothing answers: it says so, and the job is only polled
        let why = fast()
            .follow("http://127.0.0.1:9", "reply-1")
            .await
            .err()
            .unwrap();
        assert!(why.starts_with("ComfyUI's websocket didn't open"), "{why}");
    }

    fn fast() -> Comfy {
        Comfy {
            poll: Duration::from_millis(5),
            ..Comfy::default()
        }
    }

    #[tokio::test]
    async fn a_job_is_queued_waited_for_and_its_pictures_fetched() {
        let (fake, url) = Fake::start(false).await;
        let comfy = fast();
        let workflow = read(&portrait()).unwrap();
        let kinds = workflow
            .kinds(&comfy.object_info(&url).await.unwrap())
            .unwrap();
        comfy.object_info(&url).await.unwrap();
        assert_eq!(fake.state.lock().info_asked, 1, "kept");

        let values = json!({"prompt": "a fox"});
        let graph = workflow
            .fill(&kinds, values.as_object().unwrap())
            .unwrap()
            .graph;
        let id = comfy
            .submit(&url, &graph, "turn-1", Some("taesd".into()))
            .await
            .unwrap();
        assert_eq!(id, "job-1");
        let sent = fake.state.lock().prompts[0].clone();
        assert_eq!(sent["client_id"], "turn-1");
        assert_eq!(sent["prompt"]["6"]["inputs"]["text"], "a fox");
        assert_eq!(sent["extra_data"]["preview_method"], "taesd");

        let mut seen = Vec::new();
        let made = comfy
            .wait(&url, &id, &graph, Duration::from_secs(5), |state| {
                seen.push(state.clone())
            })
            .await
            .unwrap();
        assert_eq!(seen, [JobState::Queued { ahead: 1 }, JobState::Running]);
        // the saved picture, not the preview
        assert_eq!(
            made,
            [Made {
                filename: "nektar_00001_.png".into(),
                bytes: b"png of nektar_00001_.png".to_vec()
            }]
        );
    }

    #[test]
    fn a_prompt_asks_for_previews_unless_kjnodes_sends_its_own() {
        let plain = json!({"3": {"class_type": "KSampler", "inputs": {}}});
        let plain = plain.as_object().unwrap();
        assert_eq!(
            Value::Object(super::extra_data(plain, Some("taesd"), Some("00-ab-cd-01"))),
            json!({"preview_method": "taesd", "nektar_traceparent": "00-ab-cd-01"})
        );
        // left to ComfyUI's own, and no trace: nothing
        assert!(super::extra_data(plain, None, None).is_empty());

        let kj = json!({"3": {"class_type": "KSampler", "inputs": {}},
                        "9": {"class_type": "ModelPreviewOverrideKJ", "inputs": {}}});
        assert!(super::extra_data(kj.as_object().unwrap(), Some("taesd"), None).is_empty());
    }

    #[tokio::test]
    async fn a_refused_or_failed_job_says_why() {
        let (_fake, url) = Fake::start(true).await;
        let comfy = fast();
        let workflow = read(&portrait()).unwrap();
        let kinds = workflow.kinds(&info()).unwrap();
        let values = json!({"prompt": "refuse"});
        let graph = workflow
            .fill(&kinds, values.as_object().unwrap())
            .unwrap()
            .graph;
        let refused = comfy.submit(&url, &graph, "t", None).await.unwrap_err();
        assert_eq!(
            refused,
            "Prompt outputs failed validation\nNode 4 (CheckpointLoaderSimple): Value not in list \
             ckpt_name: 'x' not in []"
        );

        let graph = workflow.fill(&kinds, &Map::new()).unwrap().graph;
        let id = comfy.submit(&url, &graph, "t", None).await.unwrap();
        let failed = comfy
            .wait(&url, &id, &graph, Duration::from_secs(5), |_| {})
            .await
            .unwrap_err();
        assert_eq!(
            failed,
            "The workflow failed in node 3 (KSampler): CUDA out of memory."
        );
    }

    #[tokio::test]
    async fn a_job_is_taken_off_the_queue_or_stopped() {
        let (fake, url) = Fake::start(false).await;
        // waiting, it is taken off the queue; it started meanwhile, so it is stopped; then
        // ComfyUI has it no more
        fast().cancel(&url, "job-1").await;
        let state = fake.state.lock();
        assert_eq!(state.deleted, [json!({"delete": ["job-1"]})]);
        assert_eq!(state.interrupted, [json!({"prompt_id": "job-1"})]);
    }

    #[tokio::test]
    async fn a_stop_comfyui_lost_is_sent_again() {
        use axum::routing::{get, post};
        // ComfyUI runs the job until it is told twice: the first stop came too soon
        let stops = Arc::new(Mutex::new(0_usize));
        let app = axum::Router::new()
            .route(
                "/history/{id}",
                get(|axum::extract::State(stops): axum::extract::State<Arc<Mutex<usize>>>| async move {
                    axum::Json(if *stops.lock() >= 2 {
                        json!({"job-1": {"status": {"status_str": "error"}, "outputs": {}}})
                    } else {
                        json!({})
                    })
                }),
            )
            .route(
                "/queue",
                get(|| async {
                    axum::Json(json!({"queue_running": [[1, "job-1", {}, {}, []]], "queue_pending": []}))
                }),
            )
            .route(
                "/interrupt",
                post(|axum::extract::State(stops): axum::extract::State<Arc<Mutex<usize>>>| async move {
                    *stops.lock() += 1;
                }),
            )
            .with_state(stops.clone());
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        tokio::spawn(async move { axum::serve(listener, app).await });

        fast().cancel(&url, "job-1").await;
        assert_eq!(*stops.lock(), 2);
    }

    #[tokio::test]
    async fn comfyui_not_answering_is_said() {
        let comfy = fast();
        let error = comfy.object_info("http://127.0.0.1:9").await.unwrap_err();
        assert!(error.starts_with("ComfyUI didn't answer"), "{error}");
        let error = comfy.loras("http://127.0.0.1:9").await.unwrap_err();
        assert!(error.starts_with("LoraManager didn't answer"), "{error}");
    }

    #[tokio::test]
    async fn lora_manager_s_list_is_read_page_by_page_and_kept() {
        let (fake, url) = Fake::start(false).await;
        let comfy = fast();
        let loras = comfy.loras(&url).await.unwrap();
        assert_eq!(loras.len(), 150);
        assert_eq!(loras[149].name, "lora-149");
        comfy.loras(&url).await.unwrap();
        assert_eq!(
            fake.state.lock().lora_asks,
            ["page=1&page_size=100", "page=2&page_size=100"],
            "kept"
        );

        // a search asks LoraManager, for the base models given
        let base_models = ["Krea 2".to_owned(), "SDXL 1.0".to_owned()];
        let (found, total) = comfy
            .find_loras(&url, " soft light ", &base_models)
            .await
            .unwrap();
        assert_eq!((found.len(), total), (100, 150));
        assert_eq!(
            fake.state.lock().lora_asks[2],
            "page_size=100&search=soft+light&fuzzy_search=true&search_tags=true\
             &base_model=Krea+2&base_model=SDXL+1.0"
        );
        comfy.find_loras(&url, "", &[]).await.unwrap();
        assert_eq!(fake.state.lock().lora_asks[3], "page_size=100");

        // forgotten, the list is read again, and so is /object_info; another address's isn't
        // forgotten
        comfy.object_info(&url).await.unwrap();
        let infos = fake.state.lock().info_asked;
        comfy.forget("http://127.0.0.1:1");
        comfy.loras(&url).await.unwrap();
        comfy.object_info(&url).await.unwrap();
        assert_eq!(fake.state.lock().lora_asks.len(), 4);
        assert_eq!(fake.state.lock().info_asked, infos);
        comfy.forget(&url);
        comfy.loras(&url).await.unwrap();
        comfy.object_info(&url).await.unwrap();
        assert_eq!(fake.state.lock().lora_asks.len(), 6);
        assert_eq!(fake.state.lock().info_asked, infos + 1);
    }

    /// A graph of a loader, a decoder after it, an upscaler after that, and a preview of each of
    /// the last two, titled as given.
    fn previewing(decoded: &str, upscaled: &str) -> Map<String, Value> {
        let graph = json!({
            "4": {"class_type": "CheckpointLoaderSimple", "inputs": {"ckpt_name": "m"}},
            "8": {"class_type": "VAEDecode", "inputs": {"vae": ["4", 2]}},
            "12": {"class_type": "ImageScaleBy", "inputs": {"image": ["8", 0], "scale_by": 2}},
            "9": {"class_type": "PreviewImage", "_meta": {"title": upscaled},
                  "inputs": {"images": ["12", 0]}},
            "10": {"class_type": "PreviewImage", "_meta": {"title": decoded},
                   "inputs": {"images": ["8", 0]}},
        });
        graph.as_object().unwrap().clone()
    }

    fn image(name: &str, folder: &str) -> Value {
        json!({"filename": name, "subfolder": "", "type": folder})
    }

    fn names(images: Vec<&Value>) -> Vec<&str> {
        images
            .iter()
            .map(|i| i["filename"].as_str().unwrap())
            .collect()
    }

    #[test]
    fn saved_pictures_come_first_then_marked_previews_then_the_last_preview() {
        // the upscaled preview is reported first: ComfyUI's order isn't the order they ran in
        let outputs = json!({
            "9": {"images": [image("up_1.png", "temp"), image("up_2.png", "temp")]},
            "10": {"images": [image("decoded.png", "temp")]},
        });
        let outputs = outputs.as_object().unwrap();

        // 3. none marked: the node furthest along, all its pictures
        let graph = previewing("Decoded", "Upscaled");
        assert_eq!(names(chosen(outputs, &graph)), ["up_1.png", "up_2.png"]);
        let mut swapped = Map::new();
        swapped.insert("10".into(), outputs["10"].clone());
        swapped.insert("9".into(), outputs["9"].clone());
        assert_eq!(names(chosen(&swapped, &graph)), ["up_1.png", "up_2.png"]);

        // 2. the node marked @output, wherever it is
        let graph = previewing("Decoded @output", "Upscaled");
        assert_eq!(names(chosen(outputs, &graph)), ["decoded.png"]);

        // 1. a saved picture, before any preview, marked or not
        let mut saved = outputs.clone();
        saved.insert(
            "11".into(),
            json!({"images": [image("nektar_00001_.png", "output")]}),
        );
        assert_eq!(names(chosen(&saved, &graph)), ["nektar_00001_.png"]);

        // one preview node: its pictures; none at all: nothing
        let mut one = Map::new();
        one.insert("10".into(), outputs["10"].clone());
        assert_eq!(names(chosen(&one, &graph)), ["decoded.png"]);
        assert!(chosen(&Map::new(), &graph).is_empty());
    }
}
