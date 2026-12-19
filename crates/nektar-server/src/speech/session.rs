//! Speech sessions: a chat reply spoken as it's written.
//!
//! A streamed chat request with `"speak": {"voice"?, "speed"?}` opens a session: the reply's
//! stream says where its audio is (`{"object": "nektar.speech", "id": "sp_…"}`) before its first
//! token, and [`Feed`] reads the reply's text from its events as they pass, cutting it into
//! pieces for Kokoro. `GET /v1/audio/speech/{id}` plays the session's audio, paced as
//! `POST /v1/audio/speech`'s is.
//!
//! The reply doesn't wait for its audio: its stream ends when its text ends, and the session goes
//! on. A reply that fails or is stopped ends the session's text: what's made stays playable, and
//! nothing more is made. A session's audio is the app's that asked for it, and is listened to
//! once. A session never opened ends [`UNOPENED`] after it began, having made at most
//! `ahead_seconds` of audio.

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Weak};
use std::time::Duration;

use axum::body::Bytes;
use opentelemetry::trace::TraceContextExt;
use parking_lot::Mutex;
use serde_json::Value;
use tokio::sync::mpsc;
use tracing_opentelemetry::OpenTelemetrySpanExt;

use super::text::Cutter;
use super::{Pace, Voice, make};
use crate::App;
use crate::serve_settings::{KokoroSettings, SPEEDS, check_voice};

/// How long a session's audio waits to be opened.
pub const UNOPENED: Duration = Duration::from_secs(2 * 60);

/// A session's audio, waiting to be opened.
pub struct Waiting {
    pub audio: mpsc::Receiver<Result<Bytes, String>>,
    pub pace: Arc<Pace>,
    /// the app that asked for it, by its id; none for a caller without a key
    owner: Option<String>,
}

/// The sessions whose audio hasn't been opened yet, by id.
#[derive(Default)]
pub struct Sessions {
    waiting: Mutex<HashMap<String, Waiting>>,
}

impl Sessions {
    /// Session `id`'s audio, for the app `caller` (none: a caller without a key): taken, as it's
    /// listened to once. None when there's no such session, or it's another app's.
    pub fn open(&self, id: &str, caller: Option<&str>) -> Option<Waiting> {
        let mut waiting = self.waiting.lock();
        if waiting.get(id)?.owner.as_deref() != caller {
            return None;
        }
        waiting.remove(id)
    }
}

/// Reads a chat request's `speak`: `{}`, or a voice and a speed, each the settings' when left
/// out.
pub fn read_speak(speak: &Value, settings: &KokoroSettings) -> Result<Voice, String> {
    let Value::Object(speak) = speak else {
        return Err(
            "speak must be an object: {}, or {\"voice\": \"af_nicole\", \"speed\": 1.2}.".into(),
        );
    };
    let name = match speak.get("voice") {
        None | Some(Value::Null) => settings.voice().to_owned(),
        Some(Value::String(voice)) => {
            check_voice(voice)?;
            voice.clone()
        }
        Some(_) => return Err("speak's voice must be text, such as af_nicole.".into()),
    };
    let speed = match speak.get("speed") {
        None | Some(Value::Null) => settings.speed,
        Some(speed) => speed
            .as_f64()
            .filter(|speed| SPEEDS.contains(speed))
            .ok_or("speak's speed must be a number from 0.25 to 4.")?,
    };
    Ok(Voice { name, speed })
}

/// Opens a session for a reply spoken in `voice`, for the app `owner`: its id, and the [`Feed`]
/// that reads the reply into it. Fails at once when Kokoro is off or has stopped; one that is
/// starting is waited for, while the reply goes on.
pub fn begin(
    app: &Arc<App>,
    voice: Voice,
    owner: Option<String>,
) -> Result<(String, Feed), String> {
    if let Some(why) = app.kokoro_serve.unavailable() {
        return Err(why);
    }
    let id = format!(
        "sp_{:016x}{:016x}",
        rand::random::<u64>(),
        rand::random::<u64>()
    );
    let (text, pieces) = mpsc::unbounded_channel();
    // a piece waiting while the last goes out: the pace is make's to keep
    let (out, audio) = mpsc::channel(1);
    let pace = Arc::new(Pace::default());
    let stop = Arc::new(AtomicBool::new(false));
    let span = session_span(&voice);
    app.speech.sessions.waiting.lock().insert(
        id.clone(),
        Waiting {
            audio,
            pace: pace.clone(),
            owner,
        },
    );
    let ahead = Duration::from_secs(u64::from(app.kokoro_serve.settings().ahead_seconds));
    let making = app.clone();
    let stopped = stop.clone();
    tokio::spawn(async move {
        let url = match making.kokoro_serve.ready().await {
            Ok(url) => url,
            Err(why) => {
                span.record("nektar.outcome", "failed");
                crate::telemetry::fail(&span, "kokoro");
                let _ = out.send(Err(why)).await;
                return;
            }
        };
        let made = make(
            &making.speech,
            url,
            pieces,
            voice,
            ahead,
            out,
            &pace,
            &stopped,
            span.clone(),
        )
        .await;
        span.record("nektar.sentences", made.pieces);
        span.record("nektar.characters", made.characters);
        span.record("nektar.audio_s", made.audio.as_secs_f64());
        span.record("nektar.outcome", made.outcome);
        if made.outcome == "failed" {
            crate::telemetry::fail(&span, "kokoro");
        }
    });
    // an unopened session ends: its audio dropped, its making stops
    let expiring = Arc::downgrade(app);
    let unopened = id.clone();
    tokio::spawn(async move {
        tokio::time::sleep(UNOPENED).await;
        expire(&expiring, &unopened);
    });
    let feed = Feed {
        cutter: Cutter::new(),
        events: Vec::new(),
        thinking: false,
        text: Some(text),
        stop,
    };
    Ok((id, feed))
}

fn expire(app: &Weak<App>, id: &str) {
    if let Some(app) = app.upgrade() {
        app.speech.sessions.waiting.lock().remove(id);
    }
}

/// A session's span: a trace of its own, as it outlives the request that began it, linked to
/// that request's span.
fn session_span(voice: &Voice) -> tracing::Span {
    let asked = tracing::Span::current()
        .context()
        .span()
        .span_context()
        .clone();
    let span = tracing::info_span!(
        parent: None,
        "speech session",
        otel.name = "speech session",
        nektar.voice = voice.name.as_str(),
        nektar.sentences = tracing::field::Empty,
        nektar.characters = tracing::field::Empty,
        nektar.audio_s = tracing::field::Empty,
        nektar.outcome = tracing::field::Empty,
    );
    if asked.is_valid() {
        span.add_link(asked);
    }
    span
}

/// Reads a reply's text into its session, from the reply's server-sent events as they pass:
/// each event's `choices[0].delta.content`, without reasoning (a model's own field for it, or
/// `<think>` in its content) or tool calls.
pub struct Feed {
    cutter: Cutter,
    /// an event not ended yet, without carriage returns
    events: Vec<u8>,
    /// within the content's `<think>`
    thinking: bool,
    /// the session's text, until the reply ends
    text: Option<mpsc::UnboundedSender<String>>,
    stop: Arc<AtomicBool>,
}

impl Feed {
    /// Reads `piece` of the reply's events, split anywhere.
    pub fn read(&mut self, piece: &[u8]) {
        self.events.extend(piece.iter().filter(|&&b| b != b'\r'));
        while let Some(end) = self.events.windows(2).position(|w| w == b"\n\n") {
            let event: Vec<u8> = self.events.drain(..end + 2).collect();
            for line in event.split(|&b| b == b'\n') {
                if let Some(data) = line.strip_prefix(b"data:") {
                    self.read_data(data.trim_ascii());
                }
            }
        }
    }

    fn read_data(&mut self, data: &[u8]) {
        let Ok(event) = serde_json::from_slice::<Value>(data) else {
            return;
        };
        if let Some(content) = event["choices"][0]["delta"]["content"].as_str() {
            self.say(content);
        }
    }

    /// Reads more of the reply's text, as the model wrote it.
    pub fn say(&mut self, content: &str) {
        let said = self.without_thinking(content);
        if said.is_empty() {
            return;
        }
        let pieces = self.cutter.push(&said);
        self.send(pieces);
    }

    /// `content` without what's between `<think>` and `</think>`, which may span deltas.
    fn without_thinking(&mut self, content: &str) -> String {
        let mut said = String::new();
        let mut rest = content;
        loop {
            let tag = if self.thinking { "</think>" } else { "<think>" };
            match rest.find(tag) {
                Some(at) => {
                    if !self.thinking {
                        said.push_str(&rest[..at]);
                    }
                    rest = &rest[at + tag.len()..];
                    self.thinking = !self.thinking;
                }
                None => {
                    if !self.thinking {
                        said.push_str(rest);
                    }
                    return said;
                }
            }
        }
    }

    fn send(&self, pieces: Vec<String>) {
        if let Some(text) = &self.text {
            for piece in pieces {
                let _ = text.send(piece);
            }
        }
    }

    /// The reply ended whole: the rest of its text goes.
    pub fn end(mut self) {
        let cutter = std::mem::take(&mut self.cutter);
        self.send(cutter.finish());
        // dropping the sender ends the text, as written
        self.text = None;
    }
}

impl Drop for Feed {
    /// A reply dropped before its end, failed or stopped: nothing more of it is made.
    fn drop(&mut self) {
        if self.text.is_some() {
            self.stop.store(true, Ordering::Relaxed);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn feed() -> (Feed, mpsc::UnboundedReceiver<String>, Arc<AtomicBool>) {
        let (text, pieces) = mpsc::unbounded_channel();
        let stop = Arc::new(AtomicBool::new(false));
        let feed = Feed {
            cutter: Cutter::new(),
            events: Vec::new(),
            thinking: false,
            text: Some(text),
            stop: stop.clone(),
        };
        (feed, pieces, stop)
    }

    fn delta(content: &str) -> String {
        let event = serde_json::json!({"choices": [{"delta": {"content": content}}]});
        format!("data: {event}\r\n\r\n")
    }

    fn said(mut pieces: mpsc::UnboundedReceiver<String>) -> Vec<String> {
        let mut said = Vec::new();
        while let Ok(piece) = pieces.try_recv() {
            said.push(piece);
        }
        said
    }

    #[test]
    fn a_reply_s_content_is_read_from_its_events_split_anywhere() {
        let (mut feed, pieces, stop) = feed();
        let events = [
            "data: {\"choices\":[{\"delta\":{\"role\":\"assistant\"}}]}\n\n".to_owned(),
            "data: {\"choices\":[{\"delta\":{\"reasoning_content\":\"Hmm. Rain.\"}}]}\n\n"
                .to_owned(),
            delta("<think>Let me think. Rain"),
            delta("?</think>The mill stood "),
            delta("where the river bent. Nobody"),
            "data: {\"choices\":[{\"delta\":{\"tool_calls\":[{\"index\":0}]}}]}\n\n".to_owned(),
            delta(" spoke of it."),
            "data: [DONE]\n\n".to_owned(),
        ]
        .concat();
        for byte in events.as_bytes().chunks(7) {
            feed.read(byte);
        }
        feed.end();
        assert_eq!(
            said(pieces),
            [
                "The mill stood where the river bent.",
                "Nobody spoke of it."
            ]
        );
        assert!(!stop.load(Ordering::Relaxed));
    }

    #[test]
    fn a_reply_dropped_before_its_end_stops_its_session() {
        let (mut feed, pieces, stop) = feed();
        feed.read(delta("The mill stood where the river bent. And then").as_bytes());
        drop(feed);
        assert!(stop.load(Ordering::Relaxed));
        // what was cut stays; the unfinished sentence doesn't go
        assert_eq!(said(pieces), ["The mill stood where the river bent."]);
    }

    #[test]
    fn speak_is_read_with_the_settings_for_what_it_leaves_out() {
        let settings = KokoroSettings::default();
        let voice = read_speak(&serde_json::json!({}), &settings).unwrap();
        assert_eq!((voice.name.as_str(), voice.speed), ("af_nicole", 1.2));
        let voice = read_speak(
            &serde_json::json!({"voice": "bm_george", "speed": 0.9}),
            &settings,
        )
        .unwrap();
        assert_eq!((voice.name.as_str(), voice.speed), ("bm_george", 0.9));
        for bad in [
            serde_json::json!(true),
            serde_json::json!({"voice": 3}),
            serde_json::json!({"voice": "a b"}),
            serde_json::json!({"speed": 9}),
        ] {
            assert!(read_speak(&bad, &settings).is_err(), "{bad}");
        }
    }
}
