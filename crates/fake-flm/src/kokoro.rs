//! A stand-in for Kokoro's OpenAI-compatible server (Kokoro-FastAPI or Kokoros), for tests and
//! for working on the page without a speech model:
//!
//! - `GET /v1/audio/voices`: `{"voices": [...]}`, [`KOKORO_VOICES`]; 503 until it's ready, as a
//!   container still loading its model answers
//! - `POST /v1/audio/speech`: silence, raw 16-bit mono at 24 kHz, [`AUDIO_PER_CHAR`] of it for
//!   each character of the input, after [`FakeKokoro::set_delay`]. A voice it doesn't have is
//!   refused with 400, and an input with "kokoro fails" in it with 500.
//!
//! Each request body is kept, with when it came, and how many it was making at once, at most. A
//! test holds what is being made with [`FakeKokoro::hold`].

use std::net::{Ipv4Addr, SocketAddr};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use axum::Router;
use axum::extract::State;
use axum::http::{StatusCode, header};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use bytes::Bytes;
use serde_json::{Value, json};
use tokio::net::TcpListener;
use tokio::task::JoinHandle;

use crate::hold::{Held, Hold, hold};

/// The voices it has.
pub const KOKORO_VOICES: [&str; 4] = ["af_heart", "af_nicole", "am_michael", "bm_george"];
/// The audio made for each character of the input.
pub const AUDIO_PER_CHAR: Duration = Duration::from_millis(10);

#[derive(Default)]
struct Recorded {
    requests: Vec<Value>,
    /// when each of them came
    came: Vec<Instant>,
    /// until when nothing is made (see `FakeKokoro::hold`)
    held: Option<Held>,
    delay: Duration,
    making: usize,
    most_at_once: usize,
    /// its voice list answers from then on
    ready_at: Option<Instant>,
}

pub struct FakeKokoro {
    pub addr: SocketAddr,
    state: Arc<Mutex<Recorded>>,
    task: JoinHandle<()>,
}

impl FakeKokoro {
    /// Starts on `port` (0: a free one), ready at once.
    pub async fn start(port: u16) -> std::io::Result<Self> {
        Self::start_ready_after(port, Duration::ZERO).await
    }

    /// Starts on `port` (0: a free one), its voice list answering after `wait`.
    pub async fn start_ready_after(port: u16, wait: Duration) -> std::io::Result<Self> {
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, port)).await?;
        let addr = listener.local_addr()?;
        let state = Arc::new(Mutex::new(Recorded {
            ready_at: Some(Instant::now() + wait),
            ..Recorded::default()
        }));
        let app = Router::new()
            .route("/v1/audio/voices", get(voices))
            .route("/v1/audio/speech", post(speech))
            .with_state(state.clone());
        let task = tokio::spawn(async move {
            let _ = axum::serve(listener, app).await;
        });
        Ok(Self { addr, state, task })
    }

    pub fn url(&self) -> String {
        format!("http://{}", self.addr)
    }

    /// How long it takes over each piece.
    pub fn set_delay(&self, delay: Duration) {
        self.lock().delay = delay;
    }

    /// The speech requests' bodies, in order.
    pub fn requests(&self) -> Vec<Value> {
        self.lock().requests.clone()
    }

    /// When each speech request came, in order.
    pub fn came(&self) -> Vec<Instant> {
        self.lock().came.clone()
    }

    /// Has it make nothing, whatever it is asked, until what this answers is dropped.
    pub fn hold(&self) -> Hold {
        let (hold, held) = hold();
        self.lock().held = Some(held);
        hold
    }

    /// The speech requests' inputs, in order.
    pub fn inputs(&self) -> Vec<String> {
        self.requests()
            .iter()
            .map(|r| r["input"].as_str().unwrap_or_default().to_owned())
            .collect()
    }

    /// The most pieces it was making at once.
    pub fn most_at_once(&self) -> usize {
        self.lock().most_at_once
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, Recorded> {
        self.state.lock().expect("the fake's state")
    }
}

impl Drop for FakeKokoro {
    fn drop(&mut self) {
        self.task.abort();
    }
}

type Shared = Arc<Mutex<Recorded>>;

async fn voices(State(state): State<Shared>) -> Response {
    let ready = state
        .lock()
        .expect("the fake's state")
        .ready_at
        .is_none_or(|at| Instant::now() >= at);
    if !ready {
        return (StatusCode::SERVICE_UNAVAILABLE, "loading").into_response();
    }
    axum::Json(json!({"voices": KOKORO_VOICES})).into_response()
}

/// Counts a piece being made while it's held.
struct Making(Shared);

impl Making {
    fn new(state: Shared) -> Self {
        {
            let mut recorded = state.lock().expect("the fake's state");
            recorded.making += 1;
            recorded.most_at_once = recorded.most_at_once.max(recorded.making);
        }
        Self(state)
    }
}

impl Drop for Making {
    fn drop(&mut self) {
        self.0.lock().expect("the fake's state").making -= 1;
    }
}

async fn speech(State(state): State<Shared>, body: Bytes) -> Response {
    let Ok(request) = serde_json::from_slice::<Value>(&body) else {
        return (StatusCode::UNPROCESSABLE_ENTITY, "not JSON").into_response();
    };
    let (delay, held) = {
        let mut recorded = state.lock().expect("the fake's state");
        recorded.requests.push(request.clone());
        recorded.came.push(Instant::now());
        (recorded.delay, recorded.held.clone())
    };
    let voice = request["voice"].as_str().unwrap_or("af_heart");
    let known = voice
        .split('+')
        .map(|part| part.split(['(', '.']).next().unwrap_or_default())
        .all(|name| KOKORO_VOICES.contains(&name));
    if !known {
        let detail = json!({"detail": {"error": "validation_error",
                                       "message": format!("Voice '{voice}' not found")}});
        return (StatusCode::BAD_REQUEST, axum::Json(detail)).into_response();
    }
    let input = request["input"].as_str().unwrap_or_default();
    if input.contains("kokoro fails") {
        return StatusCode::INTERNAL_SERVER_ERROR.into_response();
    }
    let _making = Making::new(state.clone());
    if let Some(held) = held {
        held.let_go().await;
    }
    tokio::time::sleep(delay).await;
    let samples = input.chars().count() * 24_000 * AUDIO_PER_CHAR.as_millis() as usize / 1000;
    (
        [(header::CONTENT_TYPE, "audio/pcm")],
        Bytes::from(vec![0u8; samples * 2]),
    )
        .into_response()
}
