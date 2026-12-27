//! AI Toolkit on a pod, by the routes of its own page: how Nektar gives it something to train and
//! sees how far it is. They are no documented API, so the pod template names a version of it.
//!
//! It isn't steady right after it starts: it may answer 401 or 404 for a moment, or not keep a
//! setting. Such an answer counts as none ([`refused`]), and what was set is read back.

use std::time::Duration;

use axum::http::{Method, StatusCode, header};
use percent_encoding::{NON_ALPHANUMERIC, utf8_percent_encode};
use serde::Deserialize;
use serde::de::DeserializeOwned;
use serde_json::{Value, json};

use super::client::{Answer, Failed, JsonBody};
use crate::store::FileKind;
use crate::telemetry::http::SendTraced;
use crate::training::TRAINING_FOLDER;
use crate::upstream::describe;

const TIMEOUT: Duration = Duration::from_secs(20);
/// For what takes a while to send: RunPod's proxy cuts a request off at 100 seconds.
const LONG_TIMEOUT: Duration = Duration::from_secs(95);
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

pub fn is_running(status: &str) -> bool {
    matches!(status, "running" | "stopping")
}

/// A file a training left there.
#[derive(Clone, Debug, PartialEq)]
pub struct Made {
    pub path: String,
    pub name: String,
    pub kind: FileKind,
    /// the step it is of; none for the last checkpoint, which has no number
    pub step: Option<u32>,
    /// none for a sample, whose size it doesn't say
    pub size: Option<u64>,
}

impl Made {
    /// None for a file Nektar has no use for, or whose name wouldn't do here.
    pub(super) fn new(path: String, size: Option<u64>) -> Option<Self> {
        let name = path.rsplit('/').next()?.to_owned();
        let plain = |c: char| c.is_ascii_alphanumeric() || "._- ".contains(c);
        if name.starts_with('.') || name.len() > 200 || !name.chars().all(plain) {
            return None;
        }
        let (stem, ending) = name.rsplit_once('.')?;
        let number = |digits: &str| {
            let whole = digits.len() == 9 && digits.bytes().all(|b| b.is_ascii_digit());
            whole.then(|| digits.parse().ok()).flatten()
        };
        let (kind, step) = match ending {
            "safetensors" => {
                let number = stem.rsplit_once('_').and_then(|(_, digits)| number(digits));
                (FileKind::Lora, number)
            }
            "pt" if name == "optimizer.pt" => (FileKind::Optimizer, None),
            // <time>__<step>_<prompt>.jpg
            "jpg" | "jpeg" | "png" | "webp" => {
                let (_, of) = stem.rsplit_once("__")?;
                let (step, _) = of.split_once('_')?;
                (FileKind::Sample, Some(number(step)?))
            }
            _ => return None,
        };
        Some(Self {
            path,
            name,
            kind,
            step,
            size,
        })
    }
}

/// Whether a file of this name is a training's last checkpoint, the LoRA itself.
pub fn is_last(name: &str) -> bool {
    Made::new(name.to_owned(), None)
        .is_some_and(|made| made.kind == FileKind::Lora && made.step.is_none())
}

#[derive(Deserialize)]
struct MadeFiles {
    files: Vec<MadeFile>,
}

#[derive(Deserialize)]
struct MadeFile {
    path: String,
    size: u64,
}

#[derive(Deserialize)]
struct Samples {
    samples: Vec<String>,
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
            .timeout(LONG_TIMEOUT)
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

    /// Has a training that runs leave a checkpoint at its next step.
    pub async fn save_now(&self, job: &str) -> Answer<()> {
        self.ask(&format!("/api/jobs/{job}/save_now")).await
    }

    pub async fn delete_dataset(&self, name: &str) -> Answer<()> {
        let request = self.request(Method::POST, "/api/datasets/delete");
        let request = request.json_body(&json!({"name": name}));
        self.answer(request).await.map(drop)
    }

    /// What a training has made so far: its checkpoints, the oldest first, then its samples.
    pub async fn made(&self, job: &str) -> Answer<Vec<Made>> {
        let MadeFiles { files } = self.get(&format!("/api/jobs/{job}/files")).await?;
        let Samples { samples } = self.get(&format!("/api/jobs/{job}/samples")).await?;
        let files = files
            .into_iter()
            .map(|file| (file.path, Some(file.size)))
            .chain(samples.into_iter().map(|path| (path, None)));
        let mut made: Vec<Made> = files.filter_map(|(p, size)| Made::new(p, size)).collect();
        // it deletes its oldest checkpoints as it goes: those come first, and the last, which has
        // no number, after them
        made.sort_by_key(|made| (made.kind != FileKind::Lora, made.step.unwrap_or(u32::MAX)));
        Ok(made)
    }

    /// The bytes of a file from `from` up to `to`.
    pub async fn part(&self, path: &str, from: u64, to: u64) -> Answer<Vec<u8>> {
        let request = self
            .request(Method::GET, &file_route(path))
            .timeout(LONG_TIMEOUT)
            .header(header::RANGE, format!("bytes={from}-{}", to - 1));
        let part = self.answer(request).await?;
        if part.len() as u64 != to - from {
            return Err(not_ready("AI Toolkit sent another part than asked for."));
        }
        Ok(part)
    }

    /// A small file.
    pub async fn file(&self, path: &str) -> Answer<Vec<u8>> {
        let request = self.request(Method::GET, &file_route(path));
        self.answer(request.timeout(LONG_TIMEOUT)).await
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

fn file_route(path: &str) -> String {
    let (folder, name) = path.rsplit_once('/').unwrap_or(("", path));
    let coded = |part| utf8_percent_encode(part, NON_ALPHANUMERIC);
    format!("/api/files/{}/{}", coded(folder), coded(name))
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
    fn what_a_training_made_is_known_by_its_name() {
        let made = |name: &str| {
            let made = Made::new(format!("/workspace/output/mira/{name}"), None);
            made.map(|made| (made.kind, made.step))
        };
        let lora = |step| Some((FileKind::Lora, step));
        assert_eq!(made("mira_000000250.safetensors"), lora(Some(250)));
        assert_eq!(made("mira.safetensors"), lora(None));
        // a name that ends in a number of its own
        assert_eq!(made("mira_2.safetensors"), lora(None));
        assert_eq!(made("optimizer.pt"), Some((FileKind::Optimizer, None)));
        let sample = made("samples/1798327661471__000000250_3.jpg");
        assert_eq!(sample, Some((FileKind::Sample, Some(250))));
        for name in [
            "config.yaml",
            "samples/odd.jpg",
            ".hidden.safetensors",
            "a\\b.safetensors",
        ] {
            assert_eq!(made(name), None, "{name}");
        }
        assert_eq!(
            file_route("/workspace/output/mi ra/mira_2.safetensors"),
            "/api/files/%2Fworkspace%2Foutput%2Fmi%20ra/mira%5F2%2Esafetensors"
        );
    }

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
