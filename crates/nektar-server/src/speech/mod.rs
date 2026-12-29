//! Speech: text read aloud by Kokoro, on the CPU.
//!
//! A text is cut into pieces ([`text`]), and Kokoro makes each into audio in turn. The audio
//! goes out as one long response, raw 16-bit mono PCM at 24 kHz (or a WAV file of it), written
//! as each piece is made.
//!
//! A chat reply can be spoken as it's written, in a session of its own ([`session`]).
//!
//! Kokoro keeps just ahead of the listener: a text's next piece is made only while the audio
//! made so far plays for less than `ahead_seconds` (Settings) past the time since the listener
//! got its first audio, as if it plays it as it comes. The connection can't set the pace
//! itself: a receiving computer's buffers can hold many minutes of audio unread. Hanging up stops
//! it, the piece being made too. (A player that pauses without hanging up isn't seen: its audio
//! is made at the pace it would have played.)
//!
//! Kokoro makes one piece at a time, across every text being spoken: a text waits its turn
//! behind the others, so two listeners can't double its share of the CPU. A text waiting for
//! its listener doesn't hold a turn.

mod routes;
mod session;
pub mod text;

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, OnceLock};
use std::time::{Duration, Instant};

use axum::body::Bytes;
use serde_json::{Value, json};
use tokio::sync::{Semaphore, mpsc};
use tokio::time::sleep;
use tracing::Instrument;

/// for the page's types (page_types.rs)
#[cfg(test)]
pub use routes::{ListedVoice, Voices};
pub use routes::{listen, restart_serve, save_serve_settings, serve_status, speak, voices};
pub use session::{Feed, Sessions, begin, read_speak};

use crate::serve_settings::KokoroSettings;
use crate::telemetry;

/// Kokoro's sample rate, and the audio's.
pub const SAMPLE_RATE: u32 = 24_000;
/// Raw audio's bytes a second: 16-bit samples, one channel.
const BYTES_PER_SECOND: u32 = SAMPLE_RATE * 2;
/// How long Kokoro may take over one piece. A piece is a sentence or a few, which takes it
/// seconds; this only stops a Kokoro that hangs from holding every text's turn, so it is a
/// fixed safety bound, not a setting.
const PIECE_TIMEOUT: Duration = Duration::from_secs(120);
/// The largest `/v1/audio/speech` body: room for the longest text Settings allows, in any
/// script, as JSON.
pub const MAX_BODY: usize = 8 << 20;
/// How long the voice list may take.
const VOICES_TIMEOUT: Duration = Duration::from_secs(10);

/// What a text is spoken with.
#[derive(Clone, Debug)]
pub struct Voice {
    /// a voice, or a blend of them in the server's own way of writing one
    pub name: String,
    pub speed: f64,
}

/// Kokoro's turns, and its client.
pub struct Speech {
    /// one piece made at a time; tokio's semaphore serves the waiting in turn
    turn: Semaphore,
    client: reqwest::Client,
    /// the chat replies spoken whose audio isn't open yet
    pub sessions: Sessions,
}

impl Default for Speech {
    fn default() -> Self {
        Self {
            turn: Semaphore::new(1),
            client: reqwest::Client::new(),
            sessions: Sessions::default(),
        }
    }
}

impl Speech {
    /// Kokoro's audio for one piece, raw: the whole of it, once made.
    async fn synthesize(&self, url: &str, piece: &str, voice: &Voice) -> Result<Bytes, String> {
        let body = json!({
            "model": "kokoro",
            "input": piece,
            "voice": voice.name,
            "speed": voice.speed,
            "response_format": "pcm",
            // Kokoros sends raw audio only when it streams; Kokoro-FastAPI either way
            "stream": true,
        });
        let response = self
            .client
            .post(format!("{url}/v1/audio/speech"))
            .timeout(PIECE_TIMEOUT)
            .header(reqwest::header::CONTENT_TYPE, "application/json")
            .body(body.to_string())
            .send()
            .await
            .map_err(|e| format!("Kokoro didn't answer: {e}"))?;
        let status = response.status();
        if !status.is_success() {
            let detail = refusal(&response.text().await.unwrap_or_default());
            return Err(if detail.is_empty() {
                format!("Kokoro refused the text ({status}).")
            } else {
                format!("Kokoro refused the text ({status}): {detail}")
            });
        }
        let audio = response
            .bytes()
            .await
            .map_err(|e| format!("Kokoro's audio broke off: {e}"))?;
        // whole samples only
        Ok(audio.slice(..audio.len() - audio.len() % 2))
    }

    /// The voices Kokoro has, as it lists them.
    async fn voices(&self, url: &str) -> Result<Vec<String>, String> {
        let response = self
            .client
            .get(format!("{url}/v1/audio/voices"))
            .timeout(VOICES_TIMEOUT)
            .send()
            .await
            .map_err(|e| format!("Kokoro didn't answer: {e}"))?;
        if !response.status().is_success() {
            return Err(format!(
                "Kokoro didn't list its voices ({}).",
                response.status()
            ));
        }
        let listed = response
            .bytes()
            .await
            .map_err(|e| format!("Kokoro's voice list broke off: {e}"))?;
        let listed: Value = serde_json::from_slice(&listed)
            .map_err(|e| format!("Kokoro's voice list isn't JSON: {e}"))?;
        Ok(voice_names(&listed))
    }
}

/// What Kokoro said when it refused: Kokoro-FastAPI's `detail` (its `message`, when it has one)
/// or an OpenAI-shaped `error.message`, else the body as it is; never more than 300 characters.
fn refusal(body: &str) -> String {
    let said = serde_json::from_str::<Value>(body).ok().and_then(|json| {
        let detail = json.get("detail");
        [
            detail.and_then(|d| d.get("message")),
            detail,
            json.pointer("/error/message"),
        ]
        .into_iter()
        .flatten()
        .find_map(|v| v.as_str().map(str::to_owned))
    });
    let said = said.unwrap_or_else(|| body.trim().to_owned());
    let mut cut: String = said.chars().take(300).collect();
    if cut.len() < said.len() {
        cut.push('…');
    }
    cut
}

/// The names in a voice list: `{"voices": [...]}`, each a name or an object with an `id` (or a
/// `name`).
fn voice_names(listed: &Value) -> Vec<String> {
    let items = listed["voices"].as_array().cloned().unwrap_or_default();
    items
        .iter()
        .filter_map(|item| match item {
            Value::String(name) => Some(name.clone()),
            Value::Object(voice) => voice
                .get("id")
                .or_else(|| voice.get("name"))
                .and_then(Value::as_str)
                .map(str::to_owned),
            _ => None,
        })
        .collect()
}

/// How long raw audio plays.
fn playing_time(audio: &Bytes) -> Duration {
    Duration::from_secs_f64(audio.len() as f64 / f64::from(BYTES_PER_SECOND))
}

/// When the listener got its first audio: the clock Kokoro keeps ahead of.
#[derive(Default)]
pub struct Pace {
    started: OnceLock<Instant>,
}

impl Pace {
    /// The listener has its first audio: it plays from now.
    pub fn start(&self) {
        let _ = self.started.set(Instant::now());
    }

    /// How much the listener has played, as if it plays the audio as it comes; none before its
    /// first audio.
    fn played(&self) -> Option<Duration> {
        self.started.get().map(Instant::elapsed)
    }
}

/// How often a text whose listener hasn't started looks again.
const UNSTARTED_POLL: Duration = Duration::from_millis(250);

/// What a text's making came to, for its span.
#[derive(Default, Debug)]
pub struct Made {
    pub pieces: usize,
    pub characters: usize,
    pub audio: Duration,
    /// done, stopped (the listener hung up, or the text was stopped) or failed
    pub outcome: &'static str,
}

/// A text to be made into audio: what [`make`] is given of it.
pub struct Text {
    pieces: mpsc::UnboundedReceiver<String>,
    voice: Voice,
    /// how far ahead of its listener it is made
    ahead: Duration,
    out: mpsc::Sender<Result<Bytes, String>>,
    pace: Arc<Pace>,
    stop: Arc<AtomicBool>,
}

/// The other end of a [`Text`], for the one who writes it and the one who listens.
pub struct Spoken {
    /// the text's pieces, until it is dropped
    pub text: mpsc::UnboundedSender<String>,
    pub audio: mpsc::Receiver<Result<Bytes, String>>,
    pub pace: Arc<Pace>,
    /// set: nothing more of it is made
    pub stop: Arc<AtomicBool>,
}

impl Text {
    /// A text not written yet, to be spoken in `voice`.
    pub fn new(voice: Voice, settings: &KokoroSettings) -> (Self, Spoken) {
        let (text, pieces) = mpsc::unbounded_channel();
        // a piece waiting while the last goes out: the pace is make's to keep
        let (out, audio) = mpsc::channel(1);
        let (pace, stop) = (Arc::<Pace>::default(), Arc::<AtomicBool>::default());
        let spoken = Spoken {
            text,
            audio,
            pace: pace.clone(),
            stop: stop.clone(),
        };
        let text = Text {
            pieces,
            voice,
            ahead: Duration::from_secs(u64::from(settings.ahead_seconds)),
            out,
            pace,
            stop,
        };
        (text, spoken)
    }

    /// Tells the listener why none of it is made.
    pub async fn fail(self, why: String) {
        let _ = self.out.send(Err(why)).await;
    }
}

/// Makes a text's pieces into audio with the Kokoro at `url`, in order, as they come: each once
/// the audio made so far plays for less than the text's `ahead` past what the listener has played
/// (all of it before its first audio), and there is room for it; then once it's Kokoro's turn.
/// Ends when the pieces end; when one fails, whose error goes out last; when the listener hangs
/// up, with the piece being made; or when the text is stopped, before the next piece.
pub async fn make(speech: &Speech, url: String, text: Text, parent: tracing::Span) -> Made {
    let Text {
        mut pieces,
        voice,
        ahead,
        out,
        pace,
        stop,
    } = text;
    let asked = Instant::now();
    let mut made = Made {
        outcome: "stopped",
        ..Made::default()
    };
    loop {
        let piece = tokio::select! {
            piece = pieces.recv() => piece,
            () = out.closed() => return made,
        };
        let Some(piece) = piece else {
            // the text ended, whole or stopped
            if !stop.load(Ordering::Relaxed) {
                made.outcome = "done";
            }
            return made;
        };
        // a text whose listener has enough doesn't wait for a turn
        loop {
            let lead = made.audio.saturating_sub(pace.played().unwrap_or_default());
            if lead <= ahead {
                break;
            }
            let wait = if pace.played().is_some() {
                lead - ahead
            } else {
                UNSTARTED_POLL
            };
            tokio::select! {
                () = sleep(wait) => {}
                () = out.closed() => return made,
            }
        }
        let Ok(room) = out.reserve().await else {
            return made;
        };
        let turn = tokio::select! {
            turn = speech.turn.acquire() => turn,
            () = out.closed() => return made,
        };
        let Ok(_turn) = turn else {
            return made;
        };
        if stop.load(Ordering::Relaxed) {
            return made;
        }
        let characters = piece.chars().count();
        let span = tracing::info_span!(
            parent: &parent,
            "speech",
            otel.name = format!("speech {}", voice.name).as_str(),
            otel.kind = "client",
            nektar.voice = voice.name.as_str(),
            nektar.characters = characters,
            nektar.audio_s = tracing::field::Empty,
            nektar.outcome = tracing::field::Empty,
        );
        let since = Instant::now();
        let audio = tokio::select! {
            audio = speech.synthesize(&url, &piece, &voice).instrument(span.clone()) => audio,
            () = out.closed() => {
                span.record("nektar.outcome", "stopped");
                return made;
            }
        };
        match audio {
            Ok(audio) => {
                let plays = playing_time(&audio);
                span.record("nektar.audio_s", plays.as_secs_f64());
                span.record("nektar.outcome", "done");
                telemetry::metrics::speech_synthesis("done", since.elapsed(), Some(plays));
                if made.pieces == 0 {
                    telemetry::metrics::speech_first_audio(asked.elapsed());
                }
                made.pieces += 1;
                made.characters += characters;
                made.audio += plays;
                room.send(Ok(audio));
            }
            Err(why) => {
                span.record("nektar.outcome", "failed");
                telemetry::fail(&span, "kokoro");
                telemetry::metrics::speech_synthesis("failed", since.elapsed(), None);
                room.send(Err(why));
                made.outcome = "failed";
                return made;
            }
        }
    }
}

/// A WAV file's head for raw audio of a length not known yet: the sizes say "to the end", as
/// players take a streamed file's.
pub fn wav_head() -> Bytes {
    let mut head = Vec::with_capacity(44);
    head.extend(b"RIFF");
    head.extend(u32::MAX.to_le_bytes());
    head.extend(b"WAVEfmt ");
    head.extend(16u32.to_le_bytes()); // the format's size
    head.extend(1u16.to_le_bytes()); // PCM
    head.extend(1u16.to_le_bytes()); // one channel
    head.extend(SAMPLE_RATE.to_le_bytes());
    head.extend(BYTES_PER_SECOND.to_le_bytes());
    head.extend(2u16.to_le_bytes()); // bytes a sample
    head.extend(16u16.to_le_bytes()); // bits a sample
    head.extend(b"data");
    head.extend(u32::MAX.to_le_bytes());
    Bytes::from(head)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn kokoro_s_refusals_are_its_message() {
        let fastapi = r#"{"detail":{"error":"validation_error","message":"Voice 'x' not found"}}"#;
        assert_eq!(refusal(fastapi), "Voice 'x' not found");
        assert_eq!(refusal(r#"{"detail":"Not Found"}"#), "Not Found");
        assert_eq!(refusal(r#"{"error":{"message":"bad voice"}}"#), "bad voice");
        assert_eq!(refusal(" plain words \n"), "plain words");
        assert_eq!(refusal(&"a".repeat(400)).chars().count(), 301);
    }

    #[test]
    fn voice_lists_of_either_server_are_read() {
        // Kokoros, and Kokoro-FastAPI's older and newer lists
        assert_eq!(
            voice_names(&json!({"voices": ["af_heart", "am_michael"]})),
            ["af_heart", "am_michael"]
        );
        assert_eq!(
            voice_names(
                &json!({"voices": [{"id": "af_sky", "name": "Sky"}, {"name": "bm_george"}, 3]})
            ),
            ["af_sky", "bm_george"]
        );
        assert!(voice_names(&json!({"detail": "no"})).is_empty());
    }

    #[test]
    fn a_wav_head_is_44_bytes_of_16_bit_mono() {
        let head = wav_head();
        assert_eq!(head.len(), 44);
        assert_eq!(&head[..4], b"RIFF");
        assert_eq!(&head[36..40], b"data");
        assert_eq!(u32::from_le_bytes(head[24..28].try_into().unwrap()), 24_000);
        assert_eq!(
            playing_time(&Bytes::from(vec![0; 48_000])),
            Duration::from_secs(1)
        );
    }
}
