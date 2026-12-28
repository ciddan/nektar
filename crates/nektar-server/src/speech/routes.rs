//! Speech's routes: `POST /v1/audio/speech`, `GET /v1/audio/speech/{id}` and
//! `GET /v1/audio/voices` for any client, and
//! Settings' `/kokoro/serve` for the page.

use std::collections::HashMap;
use std::sync::Arc;
use std::sync::atomic::AtomicBool;
use std::time::Duration;

use axum::Extension;
use axum::body::{Body, Bytes};
use axum::extract::{Path, Query, State};
use axum::http::{StatusCode, header};
use axum::response::Response;
use futures_util::{StreamExt, stream};
use serde::Serialize;
use serde_json::{Value, json};
use tokio::sync::mpsc;

use super::text::Cutter;
use super::{Pace, SAMPLE_RATE, Voice, make, wav_head};
use crate::App;
use crate::config_only;
use crate::guards::CallerApp;
use crate::json::{error, reply};
use crate::serve_settings::{KokoroSettings, SPEEDS, check_voice};
use crate::supervisor::StartError;

/// The parts audio goes out in: a third of a second.
const CHUNK: usize = 16 << 10;

/// How the audio goes out.
#[derive(Clone, Copy, PartialEq, Debug)]
enum Format {
    /// raw 16-bit mono samples at 24 kHz
    Pcm,
    /// the same in a WAV file
    Wav,
}

/// A `POST /v1/audio/speech` body, read.
#[derive(Debug)]
struct Asked {
    input: String,
    voice: Voice,
    format: Format,
}

/// Reads a request in OpenAI's shape: `input`, and `voice`, `speed` and `response_format` if
/// it likes; `model` may be anything, as Kokoro is the one speech model.
fn read(body: &[u8], settings: &KokoroSettings) -> Result<Asked, String> {
    let json: Value = serde_json::from_slice(body)
        .map_err(|_| "Expected a JSON body with the text to say as input.".to_owned())?;
    let Some(input) = json["input"].as_str() else {
        return Err("Expected the text to say as input.".into());
    };
    let length = input.chars().count();
    if length > settings.max_chars as usize {
        return Err(format!(
            "The input is {length} characters; Nektar says at most {} at once (Settings → \
             Speech).",
            settings.max_chars
        ));
    }
    let voice = match &json["voice"] {
        Value::Null => settings.voice().to_owned(),
        Value::String(voice) => {
            check_voice(voice)?;
            voice.clone()
        }
        _ => return Err("voice must be text, such as af_heart.".into()),
    };
    let speed = match &json["speed"] {
        Value::Null => settings.speed,
        speed => speed
            .as_f64()
            .filter(|speed| SPEEDS.contains(speed))
            .ok_or("speed must be a number from 0.25 to 4.")?,
    };
    let format = match json["response_format"].as_str() {
        None | Some("pcm") => Format::Pcm,
        Some("wav") => Format::Wav,
        Some(other) => {
            return Err(format!(
                "Nektar's speech comes as pcm (raw 16-bit mono at 24 kHz) or wav, not {other}."
            ));
        }
    };
    Ok(Asked {
        input: input.to_owned(),
        voice: Voice { name: voice, speed },
        format,
    })
}

/// `POST /v1/audio/speech`: the text read aloud, its audio written as each piece is made.
/// Errors before the first piece have a status of their own; a failure after it breaks the
/// response off.
pub async fn speak(State(app): State<Arc<App>>, body: Bytes) -> Response {
    let settings = app.kokoro_serve.settings();
    let asked = match read(&body, &settings) {
        Ok(asked) => asked,
        Err(why) => return error(StatusCode::BAD_REQUEST, why),
    };
    let mut cutter = Cutter::new();
    let mut pieces = cutter.push(&asked.input);
    pieces.extend(cutter.finish());
    if pieces.is_empty() {
        return error(
            StatusCode::BAD_REQUEST,
            "The input has nothing to say: no words outside code, tables or math.",
        );
    }
    let url = match app.kokoro_serve.ready().await {
        Ok(url) => url,
        Err(why) => return error(StatusCode::SERVICE_UNAVAILABLE, why),
    };
    let (text, cut) = mpsc::unbounded_channel();
    for piece in pieces {
        let _ = text.send(piece);
    }
    drop(text);
    // a piece waiting while the last goes out: the pace is make's to keep
    let (out, mut made) = mpsc::channel(1);
    let ahead = Duration::from_secs(u64::from(settings.ahead_seconds));
    let pace = Arc::new(Pace::default());
    let making = app.clone();
    let voice = asked.voice.clone();
    let parent = tracing::Span::current();
    let paced = pace.clone();
    tokio::spawn(async move {
        let never = AtomicBool::new(false);
        make(
            &making.speech,
            url,
            cut,
            voice,
            ahead,
            out,
            &paced,
            &never,
            parent,
        )
        .await;
    });
    let first = match made.recv().await {
        Some(Ok(audio)) => audio,
        Some(Err(why)) => return error(StatusCode::BAD_GATEWAY, why),
        None => return error(StatusCode::BAD_GATEWAY, "Kokoro made no audio."),
    };
    pace.start();
    audio_response(asked.format, Some(first), made, pace)
}

/// `GET /v1/audio/speech/{id}`: a spoken chat reply's audio, as it's made; `?response_format=wav`
/// for a WAV file. A session is the app's that asked for it, and is listened to once.
pub async fn listen(
    State(app): State<Arc<App>>,
    Path(id): Path<String>,
    Query(query): Query<HashMap<String, String>>,
    caller: Option<Extension<CallerApp>>,
) -> Response {
    let format = match query.get("response_format").map(String::as_str) {
        None | Some("pcm") => Format::Pcm,
        Some("wav") => Format::Wav,
        Some(other) => {
            return error(
                StatusCode::BAD_REQUEST,
                format!("Nektar's speech comes as pcm or wav, not {other}."),
            );
        }
    };
    let caller = caller.map(|Extension(caller)| caller.id);
    let Some(session) = app.speech.sessions.open(&id, caller.as_deref()) else {
        return error(
            StatusCode::NOT_FOUND,
            format!(
                "No speech session {id} to open: it was never begun, it's being listened to, or \
                 it waited more than two minutes."
            ),
        );
    };
    audio_response(format, None, session.audio, session.pace)
}

/// Audio as it's made, from `made` after `first`: the listener's clock starts with its first
/// audio. A failure breaks the response off.
fn audio_response(
    format: Format,
    first: Option<Bytes>,
    made: mpsc::Receiver<Result<Bytes, String>>,
    pace: Arc<Pace>,
) -> Response {
    let head = (format == Format::Wav).then(wav_head);
    let start = stream::iter(
        head.into_iter()
            .chain(first.into_iter().flat_map(chunks))
            .map(Ok),
    );
    let rest = stream::unfold(Some((made, pace)), |state| async move {
        let (mut made, pace) = state?;
        match made.recv().await {
            Some(Ok(audio)) => {
                pace.start();
                Some((Ok(audio), Some((made, pace))))
            }
            Some(Err(why)) => {
                tracing::warn!("speech broke off: {why}");
                Some((Err(std::io::Error::other(why)), None))
            }
            None => None,
        }
    });
    let content_type = match format {
        Format::Pcm => "audio/pcm",
        Format::Wav => "audio/wav",
    };
    Response::builder()
        .header(header::CONTENT_TYPE, content_type)
        .header(header::CACHE_CONTROL, "no-store")
        .header("X-Sample-Rate", SAMPLE_RATE.to_string())
        .body(Body::from_stream(start.chain(rest.flat_map(|piece| {
            let chunked: Vec<Result<Bytes, std::io::Error>> = match piece {
                Ok(audio) => chunks(audio).map(Ok).collect(),
                Err(e) => vec![Err(e)],
            };
            stream::iter(chunked)
        }))))
        .unwrap_or_else(|_| error(StatusCode::INTERNAL_SERVER_ERROR, "no response"))
}

/// A piece's audio in parts of [`CHUNK`] bytes, so a part goes out as soon as there's room for
/// it, not once a whole piece's room is free.
fn chunks(audio: Bytes) -> impl Iterator<Item = Bytes> {
    (0..audio.len())
        .step_by(CHUNK)
        .map(move |at| audio.slice(at..(at + CHUNK).min(audio.len())))
}

/// `GET /v1/audio/voices`: Kokoro's voices, the default marked.
pub async fn voices(State(app): State<Arc<App>>) -> Response {
    let url = match app.kokoro_serve.ready().await {
        Ok(url) => url,
        Err(why) => return error(StatusCode::SERVICE_UNAVAILABLE, why),
    };
    let names = match app.speech.voices(&url).await {
        Ok(names) => names,
        Err(why) => return error(StatusCode::BAD_GATEWAY, why),
    };
    let default = app.kokoro_serve.settings().voice().to_owned();
    let voices = names
        .into_iter()
        .map(|id| ListedVoice {
            default: id == default,
            id,
        })
        .collect();
    reply(StatusCode::OK, json!(Voices { voices, default }))
}

/// Kokoro's voices, and the one a request without a voice gets.
#[derive(Serialize, ts_rs::TS)]
pub struct Voices {
    voices: Vec<ListedVoice>,
    default: String,
}

#[derive(Serialize, ts_rs::TS)]
#[ts(rename = "Voice")]
pub struct ListedVoice {
    id: String,
    default: bool,
}

/// `GET /kokoro/serve`: Kokoro as Settings shows it.
pub async fn serve_status(State(app): State<Arc<App>>) -> Response {
    reply(StatusCode::OK, json!(app.kokoro_serve.status().await))
}

/// `POST /kokoro/serve/settings`: saves the page's settings, all but the command, which only
/// the config file sets. Turning Kokoro on starts it, and off stops it; a new thread count
/// starts it again.
pub async fn save_serve_settings(State(app): State<Arc<App>>, body: Bytes) -> Response {
    let json = match serde_json::from_slice::<Value>(&body) {
        Ok(json) => json,
        Err(_) => return error(StatusCode::BAD_REQUEST, "Expected the settings as JSON."),
    };
    let mut settings = match KokoroSettings::from_json(&json) {
        Ok(settings) => settings,
        Err(why) => return error(StatusCode::BAD_REQUEST, why),
    };
    // as the file has them now: an edit there since nektar started isn't undone by this save
    let serve = &app.kokoro_serve;
    serve.read_again();
    let saved = serve.settings();
    if json.get("command").is_some() && settings.command != saved.command {
        let config_file = app.config.config_file.as_deref();
        return error(
            StatusCode::BAD_REQUEST,
            format!(
                "Kokoro's command can't be set here: whoever sets it chooses a program for \
                 Nektar to run. Set it in {}.",
                config_only::place("command under [kokoro_server]", config_file)
            ),
        );
    }
    settings.command.clone_from(&saved.command);
    let turned = settings.start != saved.start;
    let start = settings.start;
    let changed = match serve.save(settings) {
        Ok(changed) => changed,
        Err(why) => return error(StatusCode::INTERNAL_SERVER_ERROR, why),
    };
    if serve.is_managed() {
        let started = if turned && !start {
            serve.stop().await;
            Ok(())
        } else if (turned || changed) && start {
            serve.restart().await
        } else {
            Ok(())
        };
        if let Err(StartError::Failed(why)) = started {
            tracing::warn!("{why}");
        }
    }
    reply(StatusCode::OK, json!(serve.status().await))
}

/// `POST /kokoro/serve/restart`: reads the config file again, and starts Kokoro again (or
/// starts it).
pub async fn restart_serve(State(app): State<Arc<App>>) -> Response {
    let serve = &app.kokoro_serve;
    if !serve.is_managed() {
        let why = match serve.status().await.reason {
            Some(why) => why,
            None => "This Kokoro was started outside Nektar, so Nektar leaves it alone.".into(),
        };
        return error(StatusCode::CONFLICT, why);
    }
    serve.read_again();
    if let Err(failed) = serve.restart().await {
        let (status, why) = failed.explain(
            "Something else answers on Kokoro's port, so Nektar can't start it there. Restart \
             Nektar to pick another.",
        );
        return error(status, why);
    }
    reply(StatusCode::OK, json!(serve.status().await))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_request_is_read_in_openai_s_shape() {
        let settings = KokoroSettings::default();
        let asked = read(
            br#"{"model": "tts-1", "input": "Hello.", "voice": "am_michael", "speed": 1.25,
                 "response_format": "wav"}"#,
            &settings,
        )
        .unwrap();
        assert_eq!(asked.input, "Hello.");
        assert_eq!(asked.voice.name, "am_michael");
        assert!((asked.voice.speed - 1.25).abs() < f64::EPSILON);
        assert_eq!(asked.format, Format::Wav);

        let plain = read(br#"{"input": "Hi."}"#, &settings).unwrap();
        assert_eq!(plain.voice.name, "af_nicole");
        assert!((plain.voice.speed - 1.2).abs() < f64::EPSILON);
        assert_eq!(plain.format, Format::Pcm);

        for bad in [
            &br#"{"voice": "af_heart"}"#[..],
            br#"{"input": "Hi.", "response_format": "mp3"}"#,
            br#"{"input": "Hi.", "speed": 9}"#,
            br#"{"input": "Hi.", "voice": "a b"}"#,
            b"not json",
        ] {
            assert!(
                read(bad, &settings).is_err(),
                "{}",
                String::from_utf8_lossy(bad)
            );
        }
        let short = KokoroSettings {
            max_chars: 100,
            ..KokoroSettings::default()
        };
        let long = json!({"input": "a".repeat(101)}).to_string();
        assert!(
            read(long.as_bytes(), &short)
                .unwrap_err()
                .contains("101 characters")
        );
    }
}
