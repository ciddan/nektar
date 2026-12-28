//! `[kokoro_server]`: how nektar starts Kokoro, and speaks with it.

use std::ops::RangeInclusive;
use std::path::Path;

use serde_json::Value;

use super::checks::check_address;
use super::table::{self, Section, Settings, settings};

/// The voice when neither a request nor the settings name one (chosen 19 December 2026, from
/// Phase 0's samples).
pub const KOKORO_VOICE: &str = "af_nicole";
/// The speed when neither a request nor the settings give one, chosen with the voice.
pub const SPEECH_SPEED: f64 = 1.2;
/// The speeds OpenAI's API takes, and Kokoro.
pub const SPEEDS: RangeInclusive<f64> = 0.25..=4.0;

settings! {
    /// The settings nektar starts Kokoro with, and speaks with.
    #[ts(rename = "KokoroServeSettings")]
    pub struct KokoroSettings {
        /// start Kokoro with nektar
        start: bool = true;
        /// its command line, as a shell would split it, with `{port}` and `{threads}` filled in;
        /// none: nektar starts none
        command: Option<String> = None;
        /// a Kokoro started elsewhere, which nektar uses and leaves alone; read at start
        url: Option<String> = None;
        // (2 threads cost Gemma about 11% of its writing speed on the workstation while Kokoro
        // read without a break: Phase 0, December 2026)
        /// the CPU threads it may use: `OMP_NUM_THREADS` in its environment, and `{threads}`
        threads: u32 = 2, 1..=64, "Kokoro's threads must be {}.";
        /// the voice when a request names none; none: nektar's default
        voice: Option<String> = None;
        /// the speed when a request gives none: 1 is Kokoro's own pace
        speed: f64 = SPEECH_SPEED, SPEEDS, "The speed must be {}.";
        /// how many seconds of a text's audio Kokoro makes ahead of the listener, at most
        ahead_seconds: u32 = 10, 2..=600, "The audio made ahead must be {}.";
        /// the longest text `/v1/audio/speech` takes, in characters
        max_chars: u32 = 20_000, 100..=1_000_000, "The longest text must be {}.";
    }
}

impl Section for KokoroSettings {
    const TABLE: &'static str = "kokoro_server";

    fn check(&self) -> Result<(), String> {
        if let Some(url) = &self.url {
            check_address(url)?;
        }
        self.check_bounds()?;
        if let Some(voice) = &self.voice {
            check_voice(voice)?;
        }
        self.command_words()?;
        Ok(())
    }
}

impl KokoroSettings {
    /// The settings the page sent, checked.
    pub fn from_json(json: &Value) -> Result<Self, String> {
        table::from_json(json)
    }

    /// The voice when a request names none.
    pub fn voice(&self) -> &str {
        self.voice.as_deref().unwrap_or(KOKORO_VOICE)
    }

    /// The command line's words, as a shell would split it; empty when there is none.
    fn command_words(&self) -> Result<Vec<String>, String> {
        let Some(command) = &self.command else {
            return Ok(Vec::new());
        };
        let words = shell_words::split(command)
            .map_err(|_| "Kokoro's command has an unclosed quote.".to_owned())?;
        if words.is_empty() {
            return Err("Kokoro's command is empty.".into());
        }
        if !words.iter().any(|word| word.contains("{port}")) {
            return Err(
                "Kokoro's command must say where it answers with {port}: Nektar picks the port."
                    .into(),
            );
        }
        Ok(words)
    }

    /// The program and its arguments, with the port and the thread count filled in; None when
    /// there is no command.
    pub fn command_line(&self, port: u16) -> Option<(String, Vec<String>)> {
        let words = self.command_words().ok()?;
        let mut words = words.into_iter().map(|word| {
            word.replace("{port}", &port.to_string())
                .replace("{threads}", &self.threads.to_string())
        });
        let program = words.next()?;
        Some((program, words.collect()))
    }

    /// The program the command runs, as written.
    pub fn program(&self) -> Option<String> {
        self.command_words().ok()?.into_iter().next()
    }
}

/// Whether `voice` could name a voice or a blend of them, in either server's way of writing
/// one: `af_heart`, `af_bella(2)+af_sky(1)`, `af_sarah.4+af_nicole.6`.
pub fn check_voice(voice: &str) -> Result<(), String> {
    let fits = !voice.is_empty()
        && voice.len() <= 200
        && voice
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '+' | '(' | ')' | '.'));
    if fits {
        Ok(())
    } else {
        Err(format!(
            "{voice:?} isn't a voice: letters, digits and _ - + ( ) . only, as in af_heart or \
             af_bella(2)+af_sky(1)."
        ))
    }
}

/// Kokoro's settings in the config file at `path`; the defaults while there are none.
pub fn read_kokoro(path: &Path) -> Result<KokoroSettings, String> {
    table::read(path)
}

/// Saves Kokoro's settings in the config file at `path`, leaving the rest as it is.
pub fn write_kokoro(path: &Path, settings: &KokoroSettings) -> Result<(), String> {
    table::write(path, settings)
}
