//! A stand-in for Hugging Face, for the tests: repositories from a folder (`ROOT/owner/name/`,
//! its files and subfolders), each at one made-up commit, [`HF_COMMIT`]. It answers what nektar
//! uses:
//!
//! - `GET /api/models/{owner}/{name}`: the repository's commit, or 401 as Hugging Face answers
//!   for one it doesn't have
//! - `GET /api/models/{owner}/{name}/tree/{commit}?recursive=1`: its files and folders, each file
//!   with its size and, as Git LFS gives a GGUF, its SHA-256
//! - `GET /{owner}/{name}/resolve/{commit}/{path}`: a file, from `Range: bytes=N-` on when asked
//!
//! [`FakeHf::break_after`] makes each file's first transfer stop after that many bytes, as a
//! broken connection does; [`FakeHf::corrupt`] serves a file with a byte changed, so it doesn't
//! match its checksum; [`FakeHf::pace`] sends files at a set speed, so a download lasts long
//! enough to watch.

use std::collections::HashSet;
use std::net::{Ipv4Addr, SocketAddr};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use axum::Router;
use axum::body::Body;
use axum::extract::State;
use axum::http::{HeaderMap, StatusCode, Uri, header};
use axum::response::{IntoResponse, Response};
use bytes::Bytes;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use tokio::net::TcpListener;
use tokio::task::JoinHandle;

/// The commit every repository is at.
pub const HF_COMMIT: &str = "0123456789abcdef0123456789abcdef01234567";

struct Shared {
    root: PathBuf,
    break_after: Option<u64>,
    /// bytes a second a file is sent at (`None`: as fast as it goes)
    pace: Option<u64>,
    /// the files whose first transfer was broken
    broken: HashSet<String>,
    corrupt: HashSet<String>,
    /// each file asked for, with the byte its range started at
    downloads: Vec<(String, u64)>,
}

/// The stand-in, answering in the background until dropped.
pub struct FakeHf {
    pub addr: SocketAddr,
    state: Arc<Mutex<Shared>>,
    task: JoinHandle<()>,
}

impl FakeHf {
    /// Starts on `port` (0: a free one), with the repositories in `root`.
    pub async fn start(port: u16, root: PathBuf) -> std::io::Result<Self> {
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, port)).await?;
        let addr = listener.local_addr()?;
        let state = Arc::new(Mutex::new(Shared {
            root,
            break_after: None,
            pace: None,
            broken: HashSet::new(),
            corrupt: HashSet::new(),
            downloads: Vec::new(),
        }));
        let app = Router::new().fallback(answer).with_state(state.clone());
        let task = tokio::spawn(async move {
            axum::serve(listener, app)
                .await
                .expect("the stand-in Hugging Face serves");
        });
        Ok(Self { addr, state, task })
    }

    pub fn url(&self) -> String {
        format!("http://{}", self.addr)
    }

    /// Each file's first transfer stops after `bytes`.
    pub fn break_after(&self, bytes: u64) {
        self.state.lock().unwrap().break_after = Some(bytes);
    }

    /// Sends files at `bytes_per_second`.
    pub fn pace(&self, bytes_per_second: u64) {
        self.state.lock().unwrap().pace = Some(bytes_per_second.max(1));
    }

    /// Serves `path` (`owner/name/file`) with a byte changed.
    pub fn corrupt(&self, path: &str) {
        self.state.lock().unwrap().corrupt.insert(path.to_owned());
    }

    /// The files asked for, as `owner/name/path`, each with the byte its range started at.
    pub fn downloads(&self) -> Vec<(String, u64)> {
        self.state.lock().unwrap().downloads.clone()
    }
}

impl Drop for FakeHf {
    fn drop(&mut self) {
        self.task.abort();
    }
}

type Hf = Arc<Mutex<Shared>>;

fn refuse(status: StatusCode, message: &str) -> Response {
    (status, axum::Json(json!({"error": message}))).into_response()
}

async fn answer(State(state): State<Hf>, uri: Uri, headers: HeaderMap) -> Response {
    let path = decode(uri.path());
    let parts: Vec<&str> = path.trim_start_matches('/').split('/').collect();
    let root = state.lock().unwrap().root.clone();
    let repo_dir = |owner: &str, name: &str| {
        let dir = root.join(owner).join(name);
        let safe = ![owner, name]
            .iter()
            .any(|p| p.is_empty() || p.starts_with('.'));
        (safe && dir.is_dir()).then_some(dir)
    };
    match parts.as_slice() {
        ["api", "models", owner, name] => match repo_dir(owner, name) {
            Some(_) => axum::Json(json!({"id": format!("{owner}/{name}"), "sha": HF_COMMIT}))
                .into_response(),
            None => refuse(StatusCode::UNAUTHORIZED, "Invalid username or password."),
        },
        ["api", "models", owner, name, "tree", commit] => match repo_dir(owner, name) {
            Some(dir) if *commit == HF_COMMIT => axum::Json(tree(&dir)).into_response(),
            Some(_) => refuse(StatusCode::NOT_FOUND, "Invalid rev id"),
            None => refuse(StatusCode::UNAUTHORIZED, "Invalid username or password."),
        },
        [owner, name, "resolve", commit, file @ ..] if *commit == HF_COMMIT => {
            let Some(dir) = repo_dir(owner, name) else {
                return refuse(StatusCode::UNAUTHORIZED, "Invalid username or password.");
            };
            if file.iter().any(|p| p.is_empty() || p.starts_with('.')) {
                return refuse(StatusCode::NOT_FOUND, "Entry not found");
            }
            let key = format!("{owner}/{name}/{}", file.join("/"));
            serve(&state, &dir.join(file.join("/")), &key, &headers)
        }
        _ => refuse(StatusCode::NOT_FOUND, "Not found"),
    }
}

/// A repository's files and folders, as Hugging Face lists them.
fn tree(dir: &Path) -> Value {
    let mut entries = Vec::new();
    let mut folders = vec![dir.to_owned()];
    while let Some(folder) = folders.pop() {
        let Ok(listing) = std::fs::read_dir(&folder) else {
            continue;
        };
        for item in listing.flatten() {
            let path = item.path();
            let relative = path
                .strip_prefix(dir)
                .unwrap()
                .to_string_lossy()
                .into_owned();
            if path.is_dir() {
                entries.push(json!({"type": "directory", "oid": "0", "size": 0, "path": relative}));
                folders.push(path);
            } else {
                let bytes = std::fs::read(&path).unwrap_or_default();
                let mut entry =
                    json!({"type": "file", "oid": "0", "size": bytes.len(), "path": relative});
                if relative.ends_with(".gguf") {
                    let sha: String = Sha256::digest(&bytes)
                        .iter()
                        .map(|b| format!("{b:02x}"))
                        .collect();
                    entry["lfs"] = json!({"oid": sha, "size": bytes.len(), "pointerSize": 134});
                }
                entries.push(entry);
            }
        }
    }
    entries.sort_by(|a, b| a["path"].as_str().cmp(&b["path"].as_str()));
    Value::Array(entries)
}

/// A file, from the range asked for; broken off, or with a byte changed, when asked.
fn serve(state: &Hf, path: &Path, key: &str, headers: &HeaderMap) -> Response {
    let Ok(mut bytes) = std::fs::read(path) else {
        return refuse(StatusCode::NOT_FOUND, "Entry not found");
    };
    let start = headers
        .get(header::RANGE)
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.strip_prefix("bytes="))
        .and_then(|v| v.strip_suffix('-'))
        .and_then(|v| v.parse::<u64>().ok());
    let mut state = state.lock().unwrap();
    state.downloads.push((key.to_owned(), start.unwrap_or(0)));
    if state.corrupt.contains(key)
        && let Some(first) = bytes.first_mut()
    {
        *first ^= 0xff;
    }
    let total = bytes.len() as u64;
    let from = start.unwrap_or(0).min(total);
    let body = bytes.split_off(usize::try_from(from).expect("within the file"));
    let length = body.len();
    let break_at = state
        .break_after
        .and_then(|n| usize::try_from(n).ok())
        .filter(|&n| n < length && state.broken.insert(key.to_owned()));
    let pace = state.pace;
    drop(state);

    let status = if start.is_some() {
        StatusCode::PARTIAL_CONTENT
    } else {
        StatusCode::OK
    };
    let mut response = match break_at {
        // the whole length promised, part of it sent, then the connection drops
        Some(n) => {
            use futures_util::StreamExt;
            let sent = Bytes::copy_from_slice(&body[..n]);
            let pieces =
                futures_util::stream::iter([Ok(sent)]).chain(futures_util::stream::once(async {
                    // after what was sent has arrived
                    tokio::time::sleep(std::time::Duration::from_millis(100)).await;
                    Err(std::io::Error::other("broken off"))
                }));
            Response::new(Body::from_stream(pieces))
        }
        None => match pace {
            Some(bytes_per_second) => {
                Response::new(Body::from_stream(paced(body, bytes_per_second)))
            }
            None => Response::new(Body::from(body)),
        },
    };
    *response.status_mut() = status;
    let headers = response.headers_mut();
    headers.insert(header::CONTENT_LENGTH, length.into());
    if start.is_some() {
        let range = format!("bytes {from}-{}/{total}", total.saturating_sub(1));
        headers.insert(header::CONTENT_RANGE, range.parse().unwrap());
    }
    response
}

/// `body` in pieces, each sent when `bytes_per_second` allows.
fn paced(
    body: Vec<u8>,
    bytes_per_second: u64,
) -> impl futures_util::Stream<Item = std::io::Result<Bytes>> {
    use futures_util::StreamExt;
    const PIECE: usize = 8 * 1024;
    let wait = std::time::Duration::from_secs_f64(PIECE as f64 / bytes_per_second as f64);
    let pieces: Vec<Bytes> = body.chunks(PIECE).map(Bytes::copy_from_slice).collect();
    futures_util::stream::iter(pieces).then(move |piece| async move {
        tokio::time::sleep(wait).await;
        Ok(piece)
    })
}

/// A path with its `%XX` escapes decoded.
fn decode(path: &str) -> String {
    let bytes = path.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        let hex = |b: u8| (b as char).to_digit(16);
        if bytes[i] == b'%'
            && i + 2 < bytes.len()
            && let (Some(high), Some(low)) = (hex(bytes[i + 1]), hex(bytes[i + 2]))
        {
            out.push(u8::try_from(high * 16 + low).expect("two hex digits"));
            i += 3;
        } else {
            out.push(bytes[i]);
            i += 1;
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}
