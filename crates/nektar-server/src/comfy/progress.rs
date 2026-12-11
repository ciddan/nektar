//! What ComfyUI tells of a job as it runs, over its websocket: the node it is on, a sampler's
//! steps, and previews of the picture being made.

use std::time::Duration;

use serde_json::Value;

use super::client::{Comfy, url};

/// What ComfyUI says of a job as it runs, over its websocket.
#[derive(Debug, Clone, PartialEq)]
pub enum Progress {
    /// it started on a node, by its id in the graph
    Node(String),
    /// the node's steps (a sampler's), so many of so many
    Steps { done: u64, of: u64 },
    /// a preview of the picture being made
    Preview(Preview),
}

/// A preview of a picture being made, as a sampler sends it.
#[derive(Debug, Clone, PartialEq)]
pub struct Preview {
    pub from: PreviewFrom,
    /// "image/jpeg" or "image/png"
    pub mime: String,
    /// the picture, in base64
    pub data: String,
}

/// What sent a preview.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PreviewFrom {
    /// KJNodes' Model Preview Override, in a workflow that has it
    Kj,
    /// ComfyUI itself, when it runs with a preview method
    Comfy,
}

/// The node of KJNodes that sends its own previews, and stops ComfyUI's while it does.
pub const KJ_PREVIEW_NODE: &str = "ModelPreviewOverrideKJ";

/// ComfyUI's websocket, as it tells what its jobs are doing: each job's id with what it did.
/// The connection closes when this goes.
pub struct Following {
    events: tokio::sync::mpsc::UnboundedReceiver<(String, Progress)>,
    task: tokio::task::JoinHandle<()>,
}

impl Following {
    /// What a job did next; None once the websocket has closed.
    pub async fn next(&mut self) -> Option<(String, Progress)> {
        self.events.recv().await
    }
}

impl Drop for Following {
    fn drop(&mut self) {
        self.task.abort();
    }
}

/// What a websocket message from ComfyUI says of a job, if it says anything Nektar shows.
fn progress_of(message: &str) -> Option<(String, Progress)> {
    let message: Value = serde_json::from_str(message).ok()?;
    let data = &message["data"];
    let job = data["prompt_id"].as_str()?.to_owned();
    let progress = match message["type"].as_str()? {
        "executing" => Progress::Node(data["node"].as_str()?.to_owned()),
        "progress" => Progress::Steps {
            done: data["value"].as_u64()?,
            of: data["max"].as_u64()?,
        },
        _ => return None,
    };
    Some((job, progress))
}

/// The preview in a websocket message from KJNodes' Model Preview Override: a picture of the
/// sampler's step. Its first message, before the first step, has no picture type and is passed by.
fn kj_preview(message: &str) -> Option<Preview> {
    let message: Value = serde_json::from_str(message).ok()?;
    if message["type"] != "kj_preview_override" {
        return None;
    }
    let data = &message["data"];
    let mime = data["mime"].as_str().filter(|m| m.starts_with("image/"))?;
    let image = data["image"].as_str().filter(|i| !i.is_empty())?;
    Some(Preview {
        from: PreviewFrom::Kj,
        mime: mime.to_owned(),
        data: image.to_owned(),
    })
}

/// The preview in a binary websocket message from ComfyUI, with the job it names, if it names
/// one. Each starts with its kind, a big-endian u32: 1, then the picture's type (1 JPEG, 2 PNG)
/// and the picture; or 4, then the length of a JSON object of what it is, the object, and the
/// picture.
fn comfy_preview(bytes: &[u8]) -> Option<(Option<String>, Preview)> {
    use base64::{Engine as _, engine::general_purpose::STANDARD};
    let word = |at: usize| -> Option<usize> {
        let word: [u8; 4] = bytes.get(at..at + 4)?.try_into().ok()?;
        Some(u32::from_be_bytes(word) as usize)
    };
    let (job, mime, image) = match word(0)? {
        1 => {
            let mime = match word(4)? {
                1 => "image/jpeg",
                2 => "image/png",
                _ => return None,
            };
            (None, mime.to_owned(), bytes.get(8..)?)
        }
        4 => {
            let end = 8usize.checked_add(word(4)?)?;
            let about: Value = serde_json::from_slice(bytes.get(8..end)?).ok()?;
            let mime = about["image_type"]
                .as_str()
                .unwrap_or("image/jpeg")
                .to_owned();
            let job = about["prompt_id"].as_str().map(str::to_owned);
            (job, mime, bytes.get(end..)?)
        }
        _ => return None,
    };
    if image.is_empty() {
        return None;
    }
    let preview = Preview {
        from: PreviewFrom::Comfy,
        mime,
        data: STANDARD.encode(image),
    };
    Some((job, preview))
}

/// How long the websocket may take to open: without it, a job is only polled.
const CONNECT_LIMIT: Duration = Duration::from_secs(5);

impl Comfy {
    /// Follows what ComfyUI tells `client_id` of its jobs, over its websocket: opened before the
    /// job is queued, so nothing is missed.
    pub async fn follow(&self, base: &str, client_id: &str) -> Result<Following, String> {
        use futures_util::StreamExt;
        use tokio_tungstenite::tungstenite::Message;
        let mut address = reqwest::Url::parse(&url(base, "/ws")).map_err(|e| e.to_string())?;
        let scheme = if address.scheme() == "https" {
            "wss"
        } else {
            "ws"
        };
        address
            .set_scheme(scheme)
            .map_err(|()| "ComfyUI's address can't take a websocket".to_owned())?;
        address.query_pairs_mut().append_pair("clientId", client_id);
        let connecting = tokio_tungstenite::connect_async(address.as_str());
        let (mut socket, _) = tokio::time::timeout(CONNECT_LIMIT, connecting)
            .await
            .map_err(|_| "ComfyUI's websocket didn't open".to_owned())?
            .map_err(|e| format!("ComfyUI's websocket didn't open: {e}"))?;
        let (tx, events) = tokio::sync::mpsc::unbounded_channel();
        let task = tokio::spawn(async move {
            // the job last named: previews don't name theirs, and ComfyUI runs one at a time
            let mut job: Option<String> = None;
            while let Some(Ok(message)) = socket.next().await {
                let event = match message {
                    Message::Text(text) => match progress_of(&text) {
                        Some((named, progress)) => {
                            job = Some(named.clone());
                            Some((named, progress))
                        }
                        None => kj_preview(&text)
                            .and_then(|preview| Some((job.clone()?, Progress::Preview(preview)))),
                    },
                    Message::Binary(bytes) => comfy_preview(&bytes).and_then(|(named, preview)| {
                        Some((named.or_else(|| job.clone())?, Progress::Preview(preview)))
                    }),
                    _ => None,
                };
                if let Some(event) = event
                    && tx.send(event).is_err()
                {
                    break;
                }
            }
        });
        Ok(Following { events, task })
    }
}
