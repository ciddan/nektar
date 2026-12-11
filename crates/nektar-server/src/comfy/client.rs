//! ComfyUI as the server asks it: what its nodes take, a job queued, waited for and stopped,
//! and the pictures it made.

use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use serde_json::{Map, Value, json};

use super::workflow::UPLOAD_FOLDER;

/// How long ComfyUI's `/object_info` is kept before it is asked again.
const INFO_KEPT: Duration = Duration::from_secs(10 * 60);

/// How long a question to ComfyUI may take; `/object_info` is large.
const ASK_TIMEOUT: Duration = Duration::from_secs(20);

/// How often a job's state is asked while it waits or runs.
const POLL: Duration = Duration::from_secs(1);

/// Most of ComfyUI's errors the model is given, in characters.
const MAX_ERROR: usize = 2000;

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
/// `/object_info`, `/prompt`, `/queue`, `/history/{id}`, `/view`, `/interrupt` and the websocket
/// `/ws`; the address is the one in the settings, never the model's.
pub struct Comfy {
    client: reqwest::Client,
    /// `/object_info`, by the address it came from, and when
    info: Mutex<Option<(String, Instant, Arc<Value>)>>,
    /// how often a job's state is asked
    poll: Duration,
}

impl Default for Comfy {
    fn default() -> Self {
        Comfy {
            client: reqwest::Client::default(),
            info: Mutex::default(),
            poll: POLL,
        }
    }
}

impl Comfy {
    /// What ComfyUI's nodes take, kept for a while.
    pub async fn object_info(&self, base: &str) -> Result<Arc<Value>, String> {
        if let Some((from, at, info)) = self.info.lock().unwrap().as_ref()
            && from == base
            && at.elapsed() < INFO_KEPT
        {
            return Ok(info.clone());
        }
        let info = Arc::new(self.get(base, "/object_info").await?);
        *self.info.lock().unwrap() = Some((base.to_owned(), Instant::now(), info.clone()));
        Ok(info)
    }

    /// Queues `graph`; answers the job's id, or ComfyUI's reasons for refusing it.
    pub async fn submit(
        &self,
        base: &str,
        graph: &Map<String, Value>,
        client_id: &str,
    ) -> Result<String, String> {
        let response = self
            .post(
                base,
                "/prompt",
                &json!({"prompt": graph, "client_id": client_id}),
            )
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
            .send()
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
        let history = self.get(base, &format!("/history/{id}")).await?;
        // in the history once it has ended, done or failed
        if history.get(id).is_some() {
            return Ok(JobState::Done);
        }
        let queue = self.get(base, "/queue").await?;
        let has = |list: &Value| {
            list.as_array()
                .map(|jobs| jobs.iter().position(|job| job[1] == id))
        };
        if has(&queue["queue_running"]).flatten().is_some() {
            return Ok(JobState::Running);
        }
        if let Some(Some(at)) = has(&queue["queue_pending"]) {
            let running = queue["queue_running"].as_array().map_or(0, Vec::len);
            return Ok(JobState::Queued {
                ahead: at + running,
            });
        }
        // between the queue and the history: ask again
        Ok(JobState::Running)
    }

    /// Waits for job `id` to end, telling `progress` where it is as that changes, for at most
    /// `limit`. Answers its pictures, or why it made none.
    pub async fn wait(
        &self,
        base: &str,
        id: &str,
        limit: Duration,
        mut progress: impl FnMut(&JobState),
    ) -> Result<Vec<Made>, String> {
        let start = Instant::now();
        let mut last = None;
        loop {
            let state = self.state(base, id).await?;
            if state == JobState::Done {
                return self.pictures(base, id).await;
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
    async fn pictures(&self, base: &str, id: &str) -> Result<Vec<Made>, String> {
        let history = self.get(base, &format!("/history/{id}")).await?;
        let job = &history[id];
        if job["status"]["status_str"] == "error" {
            return Err(failure(&job["status"]["messages"]));
        }
        let mut made = Vec::new();
        let outputs = job["outputs"].as_object().into_iter().flatten();
        for (_, output) in outputs {
            let images = output["images"].as_array().into_iter().flatten();
            for image in images.filter(|image| image["type"] == "output") {
                let filename = image["filename"].as_str().unwrap_or_default();
                let subfolder = image["subfolder"].as_str().unwrap_or_default();
                let view = reqwest::Url::parse_with_params(
                    &url(base, "/view"),
                    [
                        ("filename", filename),
                        ("subfolder", subfolder),
                        ("type", "output"),
                    ],
                )
                .map_err(|e| e.to_string())?;
                let response = self
                    .client
                    .get(view)
                    .timeout(ASK_TIMEOUT)
                    .send()
                    .await
                    .and_then(reqwest::Response::error_for_status)
                    .map_err(unreachable)?;
                let bytes = response.bytes().await.map_err(unreachable)?;
                made.push(Made {
                    filename: filename.to_owned(),
                    bytes: bytes.to_vec(),
                });
            }
        }
        if made.is_empty() {
            return Err(
                "The workflow ran but ComfyUI reported no saved picture: it needs a Save Image \
                 node, or a save node that shows what it saved (as Image Saver's show_preview)."
                    .into(),
            );
        }
        Ok(made)
    }

    /// Stops job `id`: takes it off the queue if it waits, stops it if it runs. ComfyUI's own
    /// answer doesn't matter: the job is let go either way.
    pub async fn cancel(&self, base: &str, id: &str) {
        let running = matches!(self.state(base, id).await, Ok(JobState::Running));
        let (path, body) = if running {
            ("/interrupt", json!({"prompt_id": id}))
        } else {
            ("/queue", json!({"delete": [id]}))
        };
        let _ = self.post(base, path, &body).await;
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
            .send()
            .await
    }

    async fn get(&self, base: &str, path: &str) -> Result<Value, String> {
        let response = self
            .client
            .get(url(base, path))
            .timeout(ASK_TIMEOUT)
            .send()
            .await
            .and_then(reqwest::Response::error_for_status)
            .map_err(unreachable)?;
        let bytes = response.bytes().await.map_err(unreachable)?;
        serde_json::from_slice(&bytes)
            .map_err(|_| format!("ComfyUI's answer to {path} isn't JSON."))
    }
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
    }

    impl Fake {
        async fn start(fail: bool) -> (Self, String) {
            use axum::extract::{Path, Query, State};
            use axum::routing::{get, post};
            let fake = Fake::default();
            fake.state.lock().unwrap().fail = fail;
            let app = axum::Router::new()
                .route(
                    "/object_info",
                    get(|State(fake): State<Fake>| async move {
                        fake.state.lock().unwrap().info_asked += 1;
                        axum::Json(info())
                    }),
                )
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
                        fake.state.lock().unwrap().prompts.push(body);
                        (axum::http::StatusCode::OK, axum::Json(json!({"prompt_id": "job-1", "number": 1})))
                    }),
                )
                .route(
                    "/queue",
                    get(|State(fake): State<Fake>| async move {
                        let mut state = fake.state.lock().unwrap();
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
                        fake.state.lock().unwrap().deleted.push(body);
                    }),
                )
                .route(
                    "/history/{id}",
                    get(|State(fake): State<Fake>, Path(id): Path<String>| async move {
                        let state = fake.state.lock().unwrap();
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
                        fake.state.lock().unwrap().interrupted.push(body);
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
        bytes.extend((about.len() as u32).to_be_bytes());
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
        assert_eq!(fake.state.lock().unwrap().info_asked, 1, "kept");

        let values = json!({"prompt": "a fox"});
        let graph = workflow
            .fill(&kinds, values.as_object().unwrap())
            .unwrap()
            .graph;
        let id = comfy.submit(&url, &graph, "turn-1").await.unwrap();
        assert_eq!(id, "job-1");
        let sent = fake.state.lock().unwrap().prompts[0].clone();
        assert_eq!(sent["client_id"], "turn-1");
        assert_eq!(sent["prompt"]["6"]["inputs"]["text"], "a fox");

        let mut seen = Vec::new();
        let made = comfy
            .wait(&url, &id, Duration::from_secs(5), |state| {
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
        let refused = comfy.submit(&url, &graph, "t").await.unwrap_err();
        assert_eq!(
            refused,
            "Prompt outputs failed validation\nNode 4 (CheckpointLoaderSimple): Value not in list \
             ckpt_name: 'x' not in []"
        );

        let graph = workflow.fill(&kinds, &Map::new()).unwrap().graph;
        let id = comfy.submit(&url, &graph, "t").await.unwrap();
        let failed = comfy
            .wait(&url, &id, Duration::from_secs(5), |_| {})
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
        let comfy = fast();
        // waiting: taken off the queue
        comfy.cancel(&url, "job-1").await;
        // running: stopped
        comfy.cancel(&url, "job-1").await;
        let state = fake.state.lock().unwrap();
        assert_eq!(state.deleted, [json!({"delete": ["job-1"]})]);
        assert_eq!(state.interrupted, [json!({"prompt_id": "job-1"})]);
    }

    #[tokio::test]
    async fn comfyui_not_answering_is_said() {
        let comfy = fast();
        let error = comfy.object_info("http://127.0.0.1:9").await.unwrap_err();
        assert!(error.starts_with("ComfyUI didn't answer"), "{error}");
    }
}
