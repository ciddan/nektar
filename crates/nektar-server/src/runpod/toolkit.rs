//! AI Toolkit on a pod, by the routes of its own page: how Nektar gives it something to train and
//! sees how far it is. They are no documented API, so the pod template names a version of it.
//!
//! It isn't steady right after it starts: it may answer 401 or 404 for a moment, or not keep a
//! setting. Such an answer counts as none ([`refused`]), and what was set is read back.

use std::time::Duration;

use axum::http::{Method, StatusCode, header};
use serde::Deserialize;
use serde::de::DeserializeOwned;
use serde_json::{Value, json};

use super::client::{Answer, Failed, JsonBody};
use crate::telemetry::http::SendTraced;
use crate::training::TRAINING_FOLDER;
use crate::upstream::describe;

const TIMEOUT: Duration = Duration::from_secs(20);
/// RunPod's proxy cuts a request off at 100 seconds.
const UPLOAD_TIMEOUT: Duration = Duration::from_secs(95);
/// How much of a set goes in one request, but for a file larger than that: a slow line's worth
/// of those seconds.
const UPLOAD_BYTES: usize = 8 << 20;
const UPLOAD_FILES: usize = 40;
/// The one GPU's queue.
const GPU: &str = "0";
/// How much of a log's end is kept.
const LOG_TAIL: usize = 4000;

pub struct Toolkit {
    http: reqwest::Client,
    address: String,
    password: String,
}

/// Whether AI Toolkit answers on a pod.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Answers {
    NotYet,
    /// it does, to who has the password
    Yes,
    /// it lets anyone in
    Anyone,
}

/// A training there.
#[derive(Clone, Debug, Deserialize)]
pub struct Job {
    pub id: String,
    pub name: String,
    /// `stopped` before it is started, then `queued`, `running`, and `completed`, `error` or
    /// `stopped`
    #[serde(default)]
    pub status: String,
    #[serde(default)]
    pub step: u32,
    #[serde(default)]
    pub info: String,
}

#[derive(Deserialize)]
struct Jobs {
    jobs: Vec<Job>,
}

#[derive(Deserialize)]
struct Log {
    #[serde(default)]
    log: String,
}

/// Whether AI Toolkit won't do what was asked, however often: none of the answers it may give
/// while it, or RunPod's proxy, isn't ready.
pub fn refused(failed: &Failed) -> bool {
    failed.refused()
        && !matches!(
            failed.status,
            Some(StatusCode::UNAUTHORIZED | StatusCode::NOT_FOUND | StatusCode::TOO_MANY_REQUESTS)
        )
}

impl Toolkit {
    pub fn new(address: String, password: String) -> Result<Self, String> {
        let http = reqwest::Client::builder()
            .redirect(reqwest::redirect::Policy::none())
            .timeout(TIMEOUT)
            .build()
            .map_err(|e| describe(&e))?;
        Ok(Self {
            http,
            address,
            password,
        })
    }

    /// Whether it answers, first asked without the password.
    pub async fn answers(&self) -> Answers {
        let url = format!("{}/api/settings", self.address);
        // the proxy has pages of its own: AI Toolkit's settings are JSON
        let open = async |request: reqwest::RequestBuilder| {
            let response = request.send_traced().await.ok()?;
            let status = response.status();
            let body = response.bytes().await.ok()?;
            let settings = serde_json::from_slice::<Value>(&body).is_ok_and(|b| b.is_object());
            Some((status, settings))
        };
        match open(self.http.get(&url)).await {
            Some((StatusCode::OK, true)) => Answers::Anyone,
            Some((StatusCode::UNAUTHORIZED, _)) => {
                match open(self.http.get(&url).bearer_auth(&self.password)).await {
                    Some((StatusCode::OK, true)) => Answers::Yes,
                    _ => Answers::NotYet,
                }
            }
            _ => Answers::NotYet,
        }
    }

    /// Has it keep its trainings on the volume disk, and answers where it keeps its datasets.
    pub async fn set_up(&self) -> Answer<String> {
        let mut settings: Value = self.get("/api/settings").await?;
        if settings["TRAINING_FOLDER"] != TRAINING_FOLDER {
            let new = json!({
                // empty, for the pod's own to be used: one kept here is given to whoever asks
                "HF_TOKEN": "",
                "TRAINING_FOLDER": TRAINING_FOLDER,
                "DATASETS_FOLDER": settings["DATASETS_FOLDER"],
                "MODELS_PATH": settings["MODELS_PATH"],
            });
            let request = self.request(Method::POST, "/api/settings").json_body(&new);
            self.answer(request).await?;
            settings = self.get("/api/settings").await?;
        }
        match settings["DATASETS_FOLDER"].as_str() {
            Some(datasets) if settings["TRAINING_FOLDER"] == TRAINING_FOLDER => {
                Ok(datasets.to_owned())
            }
            _ => Err(not_ready("AI Toolkit didn't keep its training folder.")),
        }
    }

    /// Sends a set's files, a few at a time, into the dataset `name`. One there already is
    /// written over.
    pub async fn upload(&self, name: &str, files: Vec<(String, Vec<u8>)>) -> Answer<()> {
        let mut form = None;
        let (mut count, mut bytes) = (0, 0);
        for (file, contents) in files {
            if count == UPLOAD_FILES || (count > 0 && bytes + contents.len() > UPLOAD_BYTES) {
                self.send(form.take()).await?;
                (count, bytes) = (0, 0);
            }
            count += 1;
            bytes += contents.len();
            let part = reqwest::multipart::Part::bytes(contents).file_name(file);
            let new = || reqwest::multipart::Form::new().text("datasetName", name.to_owned());
            form = Some(form.unwrap_or_else(new).part("files", part));
        }
        self.send(form).await
    }

    async fn send(&self, form: Option<reqwest::multipart::Form>) -> Answer<()> {
        let Some(form) = form else { return Ok(()) };
        let request = self
            .request(Method::POST, "/api/datasets/upload")
            .timeout(UPLOAD_TIMEOUT)
            .multipart(form);
        self.answer(request).await.map(drop)
    }

    pub async fn jobs(&self) -> Answer<Vec<Job>> {
        let Jobs { jobs } = self.get("/api/jobs").await?;
        Ok(jobs)
    }

    /// Makes a training, which isn't started yet.
    pub async fn make(&self, name: &str, config: &Value) -> Answer<Job> {
        let body = json!({"name": name, "gpu_ids": GPU, "job_config": config});
        let request = self.request(Method::POST, "/api/jobs").json_body(&body);
        read(&self.answer(request).await?)
    }

    /// Puts a training at the end of its queue. Whatever state it is in: only for one that never
    /// was in it.
    pub async fn start(&self, job: &str) -> Answer<()> {
        self.ask(&format!("/api/jobs/{job}/start")).await
    }

    /// Sets the queue going, which stops by itself when it is empty.
    pub async fn start_queue(&self) -> Answer<()> {
        self.ask(&format!("/api/queue/{GPU}/start")).await
    }

    /// Stops a training that runs. One in the queue would still get its turn: [`Self::delete`].
    pub async fn stop(&self, job: &str) -> Answer<()> {
        self.ask(&format!("/api/jobs/{job}/stop")).await
    }

    /// Takes a training away, with all it made.
    pub async fn delete(&self, job: &str) -> Answer<()> {
        self.ask(&format!("/api/jobs/{job}/delete")).await
    }

    /// The end of a training's log.
    pub async fn log(&self, job: &str) -> Answer<String> {
        let Log { log } = self.get(&format!("/api/jobs/{job}/log")).await?;
        Ok(tail(&log))
    }

    fn request(&self, method: Method, path: &str) -> reqwest::RequestBuilder {
        self.http
            .request(method, format!("{}{path}", self.address))
            .header(header::ACCEPT, "application/json")
            .bearer_auth(&self.password)
    }

    /// AI Toolkit's page asks for a change with a GET.
    async fn ask(&self, path: &str) -> Answer<()> {
        self.answer(self.request(Method::GET, path)).await.map(drop)
    }

    async fn get<T: DeserializeOwned>(&self, path: &str) -> Answer<T> {
        read(&self.answer(self.request(Method::GET, path)).await?)
    }

    async fn answer(&self, request: reqwest::RequestBuilder) -> Answer<Vec<u8>> {
        let lost = |e| not_ready(&format!("AI Toolkit can't be reached: {}", describe(&e)));
        let response = request.send_traced().await.map_err(lost)?;
        let status = response.status();
        let body = response.bytes().await.map_err(lost)?;
        if status.is_success() {
            return Ok(body.to_vec());
        }
        let said = serde_json::from_slice::<Value>(&body).ok();
        let said = said.as_ref().and_then(|body| body["error"].as_str());
        Err(Failed {
            status: Some(status),
            why: match said {
                Some(said) => format!("AI Toolkit answered {}: {said}", status.as_u16()),
                None => format!("AI Toolkit answered {}.", status.as_u16()),
            },
        })
    }
}

fn not_ready(why: &str) -> Failed {
    Failed {
        status: None,
        why: why.to_owned(),
    }
}

fn read<T: DeserializeOwned>(body: &[u8]) -> Answer<T> {
    serde_json::from_slice(body).map_err(|e| {
        not_ready(&format!(
            "AI Toolkit's answer isn't what Nektar expects: {e}"
        ))
    })
}

/// The end of a log, from the start of a line, with each progress bar as it last was.
fn tail(log: &str) -> String {
    let lines = log
        .lines()
        .map(|line| line.trim_end().rsplit('\r').next().unwrap_or_default());
    let shown: Vec<&str> = lines.filter(|line| !line.is_empty()).collect();
    let mut from = shown.len();
    let mut size = 0;
    while from > 0 && size + shown[from - 1].len() < LOG_TAIL {
        from -= 1;
        size += shown[from].len() + 1;
    }
    shown[from..].join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_log_is_kept_by_its_end_without_the_bars_that_were_drawn_over() {
        assert_eq!(
            tail("start\n\n 1%|\r 50%|\r100%|done\nlast \n"),
            "start\n100%|done\nlast"
        );
        let long = "a line of the log\n".repeat(1000);
        let kept = tail(&long);
        assert!(kept.len() <= LOG_TAIL && kept.len() > LOG_TAIL - 40);
        assert!(kept.starts_with("a line"));
    }
}
