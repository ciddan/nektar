//! The settings nektar starts the model runners' servers with, `flm serve` and llama.cpp's
//! `llama-server`. They live in nektar's config file (`~/.config/nektar/config.toml`):
//!
//! ```toml
//! [flm_serve]
//! start = true                       # start flm serve with nektar, when it isn't running
//! model = "qwen3:0.6b"               # load this model at start; absent: FLM loads one on the first chat
//! ctx_len = 32768                    # --ctx-len; absent: the model's own
//! power_mode = "balanced"            # --pmode; absent: FLM's default, performance
//! extra_args = "--prefix-slots 16"   # any other options, as a shell would split them
//!
//! [llama_server]
//! start = true                       # start llama-server with nektar
//! command = "/opt/llama/llama-server"  # absent: llama-server, on PATH or in ~/.local/bin
//! models_dir = "/data/llama-models"  # nektar's llama.cpp models; absent: models in the data folder
//! idle_minutes = 30                  # free a model's memory after this long unused; absent: never
//! extra_args = "-ngl 99"             # any other options, as a shell would split them
//! url = "http://127.0.0.1:18080"     # a llama-server started elsewhere, which nektar leaves alone
//! comfyui = "http://127.0.0.1:8188"  # ComfyUI, which the chat's models share the GPU with
//! comfyui_previews = "latent2rgb"    # how ComfyUI previews a picture being made: taesd (the
//!                                    # default), latent2rgb, none, or comfyui for its own setting
//!
//! [remote_api]
//! url = "https://openrouter.ai/api/v1"  # an OpenAI-compatible API elsewhere
//! name = "OpenRouter"                # the heading of its models; absent: its host
//! models = ["openai/gpt-4.1"]        # the models to offer; absent: all that can chat
//! context = 131072                   # the context of a model its list says nothing of
//! pictures = true                    # whether such a model reads pictures
//!
//! [runpod]
//! template = "abc123"                # the user's pod template, which runs AI Toolkit
//! gpus = ["NVIDIA RTX PRO 6000 Blackwell Server Edition"]  # RunPod's ids, the first one tried
//!                                    # first; absent: both RTX PRO 6000s
//! disk_gb = 80                       # the pod's own disk, for the models
//! cap_usd = 50                       # what a pod may cost before nektar asks
//! idle_minutes = 10                  # a pod with nothing to train ends after this long
//!
//! [kokoro_server]
//! start = true                       # start Kokoro with nektar
//! command = "koko openai --ip 127.0.0.1 --port {port}"  # its command line; {port} and
//!                                    # {threads} are filled in; absent: nektar starts none
//! url = "http://127.0.0.1:8880"      # a Kokoro started elsewhere, which nektar leaves alone
//! threads = 2                        # the CPU threads it may use (OMP_NUM_THREADS, {threads})
//! voice = "af_nicole"                # the voice when a request names none
//! speed = 1.2                        # the speed when a request gives none, 0.25 to 4
//! ahead_seconds = 10                 # audio made ahead of the listener, at most
//! max_chars = 20000                  # the longest text /v1/audio/speech takes
//!
//! [telemetry]
//! enabled = true                     # send traces, logs and metrics; absent: nothing is sent
//! address = "http://192.168.50.10"   # the stores' machine on the LAN: Tempo at :4318,
//!                                    # VictoriaMetrics at :8428, VictoriaLogs at :9428
//! traces_url = "http://nuc:4318/v1/traces"  # any of the three in full, in place of the above
//! span_queue = 2048                  # spans waiting to go, at most; more are dropped
//! log_queue = 2048                   # log records waiting to go, at most
//! export_timeout_s = 5               # how long one export may take before it's dropped
//! metric_interval_s = 30             # how often metrics go
//! sampling_percent = 100             # the share of new traces kept
//! ```
//!
//! The telemetry settings are read once, at start (see `telemetry.rs`): the page shows them, and
//! a change takes a restart.
//!
//! The remote API's key isn't in the file, which is easily shared, but in `remote-api-key`
//! beside it, which only its owner can read; RunPod's is in `runpod-api-key`, the same way.
//!
//! Saving rewrites only the one table, so the file's other tables and comments stay.
//!
//! The llama-server and Kokoro commands, and the extra arguments that could have a runner start
//! programs or write somewhere, are set in the file alone: what the page saves leaves them as they are
//! (`config_only.rs`).

mod runpod_limits;

use std::fs;
use std::io;
use std::path::Path;

use serde::Serialize;
use serde_json::{Map, Value};
use toml_edit::{DocumentMut, Item, TableLike, value};

pub use self::runpod_limits::RunPodLimits;

/// FLM's power modes (`--pmode`).
pub const POWER_MODES: [&str; 4] = ["powersaver", "balanced", "performance", "turbo"];
/// The largest context length nektar passes on.
const MAX_CTX_LEN: u32 = 1 << 20;
const TABLE: &str = "flm_serve";
const KEYS: [&str; 5] = ["start", "model", "ctx_len", "power_mode", "extra_args"];
const LLAMA_TABLE: &str = "llama_server";
const LLAMA_KEYS: [&str; 11] = [
    "start",
    "command",
    "models_dir",
    "idle_minutes",
    "extra_args",
    "url",
    "comfyui",
    "comfyui_previews",
    "hand_over",
    "keep_cache",
    "keep_cache_from",
];
const KOKORO_TABLE: &str = "kokoro_server";
const KOKORO_KEYS: [&str; 8] = [
    "start",
    "command",
    "url",
    "threads",
    "voice",
    "speed",
    "ahead_seconds",
    "max_chars",
];
const TELEMETRY_TABLE: &str = "telemetry";
const REMOTE_TABLE: &str = "remote_api";
const REMOTE_KEYS: [&str; 5] = ["url", "name", "models", "context", "pictures"];
/// The remote API's key file, beside the config file.
const REMOTE_KEY_FILE: &str = "remote-api-key";
const RUNPOD_TABLE: &str = "runpod";
const RUNPOD_KEYS: [&str; 9] = [
    "template",
    "gpus",
    "disk_gb",
    "cap_usd",
    "idle_minutes",
    "at_once",
    "in_chats",
    "checkpoint_notes",
    "lora_folder",
];
/// RunPod's key file, beside the config file.
const RUNPOD_KEY_FILE: &str = "runpod-api-key";
/// The GPUs tried when the settings name none, by RunPod's ids: 96 GB each, which the training
/// configs are written for.
const RUNPOD_GPUS: [&str; 2] = [
    "NVIDIA RTX PRO 6000 Blackwell Server Edition",
    "NVIDIA RTX PRO 6000 Blackwell Workstation Edition",
];
/// How many GPUs may be named, and how long a name may be.
const MAX_RUNPOD_GPUS: usize = 20;
const MAX_RUNPOD_ID: usize = 100;
/// The longest idle time, in minutes: a week.
const MAX_IDLE_MINUTES: u32 = 7 * 24 * 60;
/// How many recent chat requests the prompt cache kept at a hand-over is chosen from, at first,
/// and at most.
pub const KEEP_CACHE_FROM: u32 = 16;
const MAX_KEEP_CACHE_FROM: u32 = 64;
/// How ComfyUI may preview a picture being made, for a workflow without KJNodes' Model Preview
/// Override (which sends its own): ComfyUI's preview methods, which a prompt asks for in its
/// extra_data, or "comfyui" to ask for none and leave it to ComfyUI's `--preview-method`.
pub const COMFYUI_PREVIEWS: [&str; 4] = ["taesd", "latent2rgb", "none", "comfyui"];
/// The tiny VAE's previews, sharp, where ComfyUI has one for the model in `models/vae_approx`;
/// ComfyUI falls back to latent2rgb's where it hasn't.
pub const COMFYUI_PREVIEWS_DEFAULT: &str = "taesd";

/// The settings nektar starts `flm serve` with.
#[derive(Clone, Debug, PartialEq, Serialize, ts_rs::TS)]
pub struct ServeSettings {
    /// start flm serve with nektar, when it isn't running
    pub start: bool,
    /// the model to load at start; none: FLM loads one on the first chat
    pub model: Option<String>,
    /// `--ctx-len`; none: the model's own
    pub ctx_len: Option<u32>,
    /// `--pmode`; none: FLM's default
    pub power_mode: Option<String>,
    /// any other options for flm serve, as a shell would split them
    pub extra_args: String,
}

impl Default for ServeSettings {
    fn default() -> Self {
        Self {
            start: true,
            model: None,
            ctx_len: None,
            power_mode: None,
            extra_args: String::new(),
        }
    }
}

impl ServeSettings {
    /// The settings the page sent, checked. A field left out keeps its default; `null` or an
    /// empty string means none.
    pub fn from_json(json: &Value) -> Result<Self, String> {
        let fields = JsonFields::of(json)?;
        let settings = Self {
            start: fields.flag("start", true)?,
            model: fields.text("model")?,
            ctx_len: fields.number("ctx_len")?,
            power_mode: fields.text("power_mode")?,
            extra_args: fields.text("extra_args")?.unwrap_or_default(),
        };
        settings.check()?;
        Ok(settings)
    }

    /// Whether the settings make sense; if not, why not.
    pub fn check(&self) -> Result<(), String> {
        if let Some(model) = &self.model
            && (model.starts_with('-') || model.contains(char::is_whitespace))
        {
            return Err(format!("{model:?} is not a model name"));
        }
        if let Some(ctx_len) = self.ctx_len
            && !(1..=MAX_CTX_LEN).contains(&ctx_len)
        {
            return Err(format!(
                "The context length must be between 1 and {MAX_CTX_LEN}."
            ));
        }
        if let Some(mode) = &self.power_mode
            && !POWER_MODES.contains(&mode.as_str())
        {
            return Err(format!(
                "{mode:?} is not a power mode: {}",
                POWER_MODES.join(", ")
            ));
        }
        self.extra_words()?;
        Ok(())
    }

    /// The extra arguments, split as a shell would. Options nektar sets itself (the port, and
    /// those the settings have fields for) aren't allowed.
    fn extra_words(&self) -> Result<Vec<String>, String> {
        extra_words(&self.extra_args, |option| match option {
            "-p" | "--port" => Some("Nektar sets the port, from FLM's address"),
            "-c" | "--ctx-len" => Some("Set the context length above instead"),
            "--pmode" => Some("Set the power mode above instead"),
            _ => None,
        })
    }

    /// The extra arguments as words; none when they don't split.
    pub fn extra(&self) -> Vec<String> {
        shell_words::split(&self.extra_args).unwrap_or_default()
    }

    /// The `flm` command's arguments for flm serve on `port`.
    pub fn args(&self, port: u16) -> Vec<String> {
        let mut args = vec!["serve".to_owned()];
        args.extend(self.model.clone());
        args.extend(["--port".to_owned(), port.to_string()]);
        if let Some(ctx_len) = self.ctx_len {
            args.extend(["--ctx-len".to_owned(), ctx_len.to_string()]);
        }
        if let Some(mode) = &self.power_mode {
            args.extend(["--pmode".to_owned(), mode.clone()]);
        }
        // checked when the settings were read
        args.extend(self.extra_words().unwrap_or_default());
        args
    }
}

/// The settings in the config file at `path`; the defaults while there is none.
pub fn read(path: &Path) -> Result<ServeSettings, String> {
    let settings = read_table(path, TABLE, |fields| {
        Ok(ServeSettings {
            start: fields.flag("start", true)?,
            model: fields.text("model")?,
            ctx_len: fields.number("ctx_len")?,
            power_mode: fields.text("power_mode")?,
            extra_args: fields.text("extra_args")?.unwrap_or_default(),
        })
    })?
    .unwrap_or_default();
    settings
        .check()
        .map_err(|why| format!("{}: {why}", path.display()))?;
    Ok(settings)
}

/// Saves the settings in the config file at `path`, leaving the rest of the file as it is.
pub fn write(path: &Path, settings: &ServeSettings) -> Result<(), String> {
    write_table(
        path,
        TABLE,
        &KEYS,
        vec![
            ("start", Some(value(settings.start))),
            ("model", settings.model.as_deref().map(value)),
            ("ctx_len", settings.ctx_len.map(|n| value(i64::from(n)))),
            ("power_mode", settings.power_mode.as_deref().map(value)),
            ("extra_args", non_empty(&settings.extra_args).map(value)),
        ],
    )
}

/// The settings nektar starts llama.cpp's `llama-server` with, as a router.
#[derive(Clone, Debug, PartialEq, Serialize, ts_rs::TS)]
#[ts(rename = "LlamaServeSettings")]
pub struct LlamaSettings {
    /// start llama-server with nektar
    pub start: bool,
    /// the `llama-server` command; none: llama-server, on PATH or in ~/.local/bin (commands.rs)
    pub command: Option<String>,
    /// where nektar keeps its llama.cpp models; none: the default folder
    pub models_dir: Option<String>,
    /// `--sleep-idle-seconds`, in minutes: a model unused this long leaves memory; none: never
    pub idle_minutes: Option<u32>,
    /// any other options for llama-server, as a shell would split them
    pub extra_args: String,
    /// a llama-server started elsewhere, which nektar uses and leaves alone; read at start
    pub url: Option<String>,
    /// ComfyUI on this machine, which llama.cpp's models share the GPU with
    pub comfyui: Option<String>,
    /// how ComfyUI previews a picture being made, one of [`COMFYUI_PREVIEWS`]
    pub comfyui_previews: String,
    /// how they share it: hand it over, one at a time (see [`crate::gpu`]), or side by side,
    /// each keeping its models on the card
    pub hand_over: bool,
    /// handing it over, the chat's prompt cache waits on disk meanwhile (see [`crate::runner`])
    pub keep_cache: bool,
    /// the cache kept is the chat's among this many of the model's latest requests: the newest
    /// round of a turn, or with none, the newest nearly as long as the longest
    pub keep_cache_from: u32,
}

impl Default for LlamaSettings {
    fn default() -> Self {
        Self {
            start: true,
            command: None,
            models_dir: None,
            idle_minutes: None,
            extra_args: String::new(),
            url: None,
            comfyui: None,
            comfyui_previews: COMFYUI_PREVIEWS_DEFAULT.to_owned(),
            hand_over: false,
            keep_cache: true,
            keep_cache_from: KEEP_CACHE_FROM,
        }
    }
}

/// The command when the settings name none.
pub const LLAMA_SERVER: &str = "llama-server";

impl LlamaSettings {
    /// The settings the page sent, checked, as [`ServeSettings::from_json`] reads them.
    pub fn from_json(json: &Value) -> Result<Self, String> {
        let fields = JsonFields::of(json)?;
        let settings = Self {
            start: fields.flag("start", true)?,
            command: fields.text("command")?,
            models_dir: fields.text("models_dir")?,
            idle_minutes: fields.number("idle_minutes")?,
            extra_args: fields.text("extra_args")?.unwrap_or_default(),
            url: fields.text("url")?,
            comfyui: fields.text("comfyui")?,
            comfyui_previews: fields
                .text("comfyui_previews")?
                .unwrap_or_else(|| COMFYUI_PREVIEWS_DEFAULT.to_owned()),
            hand_over: fields.flag("hand_over", false)?,
            keep_cache: fields.flag("keep_cache", true)?,
            keep_cache_from: fields.number("keep_cache_from")?.unwrap_or(KEEP_CACHE_FROM),
        };
        settings.check()?;
        Ok(settings)
    }

    /// Whether the settings make sense; if not, why not.
    pub fn check(&self) -> Result<(), String> {
        if let Some(dir) = &self.models_dir
            && !Path::new(dir).is_absolute()
        {
            return Err(format!(
                "The models folder must be a full path, from /: {dir:?}"
            ));
        }
        if let Some(minutes) = self.idle_minutes
            && !(1..=MAX_IDLE_MINUTES).contains(&minutes)
        {
            return Err(format!(
                "The idle time must be between 1 and {MAX_IDLE_MINUTES} minutes."
            ));
        }
        for url in [&self.url, &self.comfyui].into_iter().flatten() {
            let parsed = url::Url::parse(url).map_err(|e| format!("{url:?} is not a URL: {e}"))?;
            if !matches!(parsed.scheme(), "http" | "https") {
                return Err(format!("{url:?} is not an http:// or https:// address"));
            }
        }
        if !COMFYUI_PREVIEWS.contains(&self.comfyui_previews.as_str()) {
            return Err(format!(
                "{:?} is not a way for ComfyUI to preview: {}",
                self.comfyui_previews,
                COMFYUI_PREVIEWS.join(", ")
            ));
        }
        if !(1..=MAX_KEEP_CACHE_FROM).contains(&self.keep_cache_from) {
            return Err(format!(
                "The prompt cache must be chosen from between 1 and {MAX_KEEP_CACHE_FROM} requests."
            ));
        }
        if self.hand_over && self.comfyui.is_none() {
            return Err("Handing the GPU over needs ComfyUI's address.".into());
        }
        self.extra_words()?;
        Ok(())
    }

    /// The preview method a ComfyUI prompt asks for; none to leave it to ComfyUI.
    pub fn comfyui_preview_method(&self) -> Option<&str> {
        Some(self.comfyui_previews.as_str()).filter(|method| *method != "comfyui")
    }

    /// The command: the settings', else llama-server.
    pub fn command(&self) -> &str {
        self.command.as_deref().unwrap_or(LLAMA_SERVER)
    }

    /// The extra arguments, split as a shell would. Options nektar sets itself, which make the
    /// server the router nektar talks to, aren't allowed.
    fn extra_words(&self) -> Result<Vec<String>, String> {
        extra_words(&self.extra_args, |option| match option {
            "--port" | "--host" => Some("Nektar sets the address it answers on"),
            "-m" | "--model" | "-hf" | "-hfr" | "--hf-repo" | "--no-models-autoload" => {
                Some("Nektar gives llama-server its models")
            }
            "--api-key" | "--api-key-file" => Some("Nektar talks to llama-server without a key"),
            "--sleep-idle-seconds" => Some("Set the idle time above instead"),
            _ if option.starts_with("--models-") => Some("Nektar gives llama-server its models"),
            _ => None,
        })
    }

    /// The extra arguments as words; none when they don't split.
    pub fn extra(&self) -> Vec<String> {
        shell_words::split(&self.extra_args).unwrap_or_default()
    }

    /// llama-server's arguments for a router on `port`, with nektar's presets.
    pub fn args(&self, port: u16, presets: &Path) -> Vec<String> {
        let mut args: Vec<String> = [
            "--models-preset",
            &presets.to_string_lossy(),
            "--models-max",
            "1",
            "--no-models-autoload",
            "--host",
            "127.0.0.1",
            "--port",
            &port.to_string(),
        ]
        .map(str::to_owned)
        .into();
        if let Some(minutes) = self.idle_minutes {
            let seconds = u64::from(minutes) * 60;
            args.extend(["--sleep-idle-seconds".to_owned(), seconds.to_string()]);
        }
        // checked when the settings were read
        args.extend(self.extra_words().unwrap_or_default());
        args
    }
}

/// llama-server's settings in the config file at `path`; the defaults while there are none.
pub fn read_llama(path: &Path) -> Result<LlamaSettings, String> {
    let settings = read_table(path, LLAMA_TABLE, |fields| {
        Ok(LlamaSettings {
            start: fields.flag("start", true)?,
            command: fields.text("command")?,
            models_dir: fields.text("models_dir")?,
            idle_minutes: fields.number("idle_minutes")?,
            extra_args: fields.text("extra_args")?.unwrap_or_default(),
            url: fields.text("url")?,
            comfyui: fields.text("comfyui")?,
            comfyui_previews: fields
                .text("comfyui_previews")?
                .unwrap_or_else(|| COMFYUI_PREVIEWS_DEFAULT.to_owned()),
            hand_over: fields.flag("hand_over", false)?,
            keep_cache: fields.flag("keep_cache", true)?,
            keep_cache_from: fields.number("keep_cache_from")?.unwrap_or(KEEP_CACHE_FROM),
        })
    })?
    .unwrap_or_default();
    settings
        .check()
        .map_err(|why| format!("{}: {why}", path.display()))?;
    Ok(settings)
}

/// Saves llama-server's settings in the config file at `path`, leaving the rest as it is.
pub fn write_llama(path: &Path, settings: &LlamaSettings) -> Result<(), String> {
    write_table(
        path,
        LLAMA_TABLE,
        &LLAMA_KEYS,
        vec![
            ("start", Some(value(settings.start))),
            ("command", settings.command.as_deref().map(value)),
            ("models_dir", settings.models_dir.as_deref().map(value)),
            (
                "idle_minutes",
                settings.idle_minutes.map(|n| value(i64::from(n))),
            ),
            ("extra_args", non_empty(&settings.extra_args).map(value)),
            ("url", settings.url.as_deref().map(value)),
            ("comfyui", settings.comfyui.as_deref().map(value)),
            (
                "comfyui_previews",
                (settings.comfyui_previews != COMFYUI_PREVIEWS_DEFAULT)
                    .then(|| value(settings.comfyui_previews.as_str())),
            ),
            // side by side unless it says so
            ("hand_over", settings.hand_over.then(|| value(true))),
            // kept unless it says not to
            ("keep_cache", (!settings.keep_cache).then(|| value(false))),
            (
                "keep_cache_from",
                (settings.keep_cache_from != KEEP_CACHE_FROM)
                    .then(|| value(i64::from(settings.keep_cache_from))),
            ),
        ],
    )
}

/// The voice when neither a request nor the settings name one (chosen 19 December 2026, from
/// Phase 0's samples).
pub const KOKORO_VOICE: &str = "af_nicole";
/// The speed when neither a request nor the settings give one, chosen with the voice.
pub const SPEECH_SPEED: f64 = 1.2;
/// The speeds OpenAI's API takes, and Kokoro.
pub const SPEEDS: std::ops::RangeInclusive<f64> = 0.25..=4.0;
/// The CPU threads Kokoro may use: 2 by default, which cost Gemma about 11% of its writing
/// speed on the workstation while Kokoro read without a break (Phase 0, December 2026).
pub const KOKORO_THREADS: Bounded = Bounded {
    default: 2,
    min: 1,
    max: 64,
};
/// How many seconds of a text's audio Kokoro makes ahead of the listener, at most.
pub const SPEECH_AHEAD: Bounded = Bounded {
    default: 10,
    min: 2,
    max: 600,
};
/// The longest text `/v1/audio/speech` takes, in characters.
pub const SPEECH_MAX_CHARS: Bounded = Bounded {
    default: 20_000,
    min: 100,
    max: 1_000_000,
};

/// The settings nektar starts Kokoro with, and speaks with.
#[derive(Clone, Debug, PartialEq, Serialize, ts_rs::TS)]
#[ts(rename = "KokoroServeSettings")]
pub struct KokoroSettings {
    /// start Kokoro with nektar
    pub start: bool,
    /// its command line, as a shell would split it, with `{port}` and `{threads}` filled in;
    /// none: nektar starts none
    pub command: Option<String>,
    /// a Kokoro started elsewhere, which nektar uses and leaves alone; read at start
    pub url: Option<String>,
    /// the CPU threads it may use: `OMP_NUM_THREADS` in its environment, and `{threads}`
    pub threads: u32,
    /// the voice when a request names none; none: nektar's default
    pub voice: Option<String>,
    /// the speed when a request gives none: 1 is Kokoro's own pace
    pub speed: f64,
    /// how many seconds of a text's audio Kokoro makes ahead of the listener, at most
    pub ahead_seconds: u32,
    /// the longest text `/v1/audio/speech` takes, in characters
    pub max_chars: u32,
}

impl Default for KokoroSettings {
    fn default() -> Self {
        Self {
            start: true,
            command: None,
            url: None,
            threads: KOKORO_THREADS.default,
            voice: None,
            speed: SPEECH_SPEED,
            ahead_seconds: SPEECH_AHEAD.default,
            max_chars: SPEECH_MAX_CHARS.default,
        }
    }
}

impl KokoroSettings {
    /// The settings the page sent, checked, as [`ServeSettings::from_json`] reads them.
    pub fn from_json(json: &Value) -> Result<Self, String> {
        let fields = JsonFields::of(json)?;
        let settings = Self {
            start: fields.flag("start", true)?,
            command: fields.text("command")?,
            url: fields.text("url")?,
            threads: fields.number("threads")?.unwrap_or(KOKORO_THREADS.default),
            voice: fields.text("voice")?,
            speed: fields.decimal("speed")?.unwrap_or(SPEECH_SPEED),
            ahead_seconds: fields
                .number("ahead_seconds")?
                .unwrap_or(SPEECH_AHEAD.default),
            max_chars: fields
                .number("max_chars")?
                .unwrap_or(SPEECH_MAX_CHARS.default),
        };
        settings.check()?;
        Ok(settings)
    }

    /// Whether the settings make sense; if not, why not.
    pub fn check(&self) -> Result<(), String> {
        if let Some(url) = &self.url {
            let parsed = url::Url::parse(url).map_err(|e| format!("{url:?} is not a URL: {e}"))?;
            if !matches!(parsed.scheme(), "http" | "https") {
                return Err(format!("{url:?} is not an http:// or https:// address"));
            }
        }
        for (value, bounds, what) in [
            (self.threads, KOKORO_THREADS, "Kokoro's threads"),
            (self.ahead_seconds, SPEECH_AHEAD, "The audio made ahead"),
            (self.max_chars, SPEECH_MAX_CHARS, "The longest text"),
        ] {
            if !(bounds.min..=bounds.max).contains(&value) {
                return Err(format!(
                    "{what} must be between {} and {}.",
                    bounds.min, bounds.max
                ));
            }
        }
        if !SPEEDS.contains(&self.speed) {
            return Err(format!(
                "The speed must be between {} and {}.",
                SPEEDS.start(),
                SPEEDS.end()
            ));
        }
        if let Some(voice) = &self.voice {
            check_voice(voice)?;
        }
        self.command_words()?;
        Ok(())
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
    let settings = read_table(path, KOKORO_TABLE, |fields| {
        Ok(KokoroSettings {
            start: fields.flag("start", true)?,
            command: fields.text("command")?,
            url: fields.text("url")?,
            threads: fields.number("threads")?.unwrap_or(KOKORO_THREADS.default),
            voice: fields.text("voice")?,
            speed: fields.decimal("speed")?.unwrap_or(SPEECH_SPEED),
            ahead_seconds: fields
                .number("ahead_seconds")?
                .unwrap_or(SPEECH_AHEAD.default),
            max_chars: fields
                .number("max_chars")?
                .unwrap_or(SPEECH_MAX_CHARS.default),
        })
    })?
    .unwrap_or_default();
    settings
        .check()
        .map_err(|why| format!("{}: {why}", path.display()))?;
    Ok(settings)
}

/// Saves Kokoro's settings in the config file at `path`, leaving the rest as it is.
pub fn write_kokoro(path: &Path, settings: &KokoroSettings) -> Result<(), String> {
    let number = |n: u32, bounds: Bounded| (n != bounds.default).then(|| value(i64::from(n)));
    write_table(
        path,
        KOKORO_TABLE,
        &KOKORO_KEYS,
        vec![
            // started unless it says not to
            ("start", (!settings.start).then(|| value(false))),
            ("command", settings.command.as_deref().map(value)),
            ("url", settings.url.as_deref().map(value)),
            ("threads", number(settings.threads, KOKORO_THREADS)),
            ("voice", settings.voice.as_deref().map(value)),
            (
                "speed",
                (settings.speed != SPEECH_SPEED).then(|| value(settings.speed)),
            ),
            (
                "ahead_seconds",
                number(settings.ahead_seconds, SPEECH_AHEAD),
            ),
            ("max_chars", number(settings.max_chars, SPEECH_MAX_CHARS)),
        ],
    )
}

/// An OpenAI-compatible API elsewhere, such as OpenAI's, OpenRouter's, or a vLLM server's.
#[derive(Clone, Debug, Default, PartialEq, Serialize, ts_rs::TS)]
pub struct RemoteSettings {
    /// its address, as its documentation gives it: `https://api.openai.com/v1`
    pub url: Option<String>,
    /// the heading of its models; none: its host
    pub name: Option<String>,
    /// the models to offer; empty: all it lists that can chat
    pub models: Vec<String>,
    /// the context of a model its list gives none for
    pub context: Option<u32>,
    /// whether a model its list says nothing of reads pictures
    pub pictures: bool,
}

impl RemoteSettings {
    /// The settings the page sent, checked, as [`ServeSettings::from_json`] reads them.
    pub fn from_json(json: &Value) -> Result<Self, String> {
        let fields = JsonFields::of(json)?;
        let settings = Self {
            url: fields.text("url")?,
            name: fields.text("name")?,
            models: fields.list("models")?,
            context: fields.number("context")?,
            pictures: fields.flag("pictures", false)?,
        };
        settings.check()?;
        Ok(settings)
    }

    /// Whether the settings make sense; if not, why not.
    pub fn check(&self) -> Result<(), String> {
        if let Some(url) = &self.url {
            let parsed = url::Url::parse(url).map_err(|e| format!("{url:?} is not a URL: {e}"))?;
            if !matches!(parsed.scheme(), "http" | "https") {
                return Err(format!("{url:?} is not an http:// or https:// address"));
            }
        }
        if let Some(context) = self.context
            && !(1..=MAX_CTX_LEN).contains(&context)
        {
            return Err(format!("The context must be between 1 and {MAX_CTX_LEN}."));
        }
        Ok(())
    }
}

/// The remote API's settings in the config file at `path`; none while there are none.
pub fn read_remote(path: &Path) -> Result<RemoteSettings, String> {
    let settings = read_table(path, REMOTE_TABLE, |fields| {
        Ok(RemoteSettings {
            url: fields.text("url")?,
            name: fields.text("name")?,
            models: fields.list("models")?,
            context: fields.number("context")?,
            pictures: fields.flag("pictures", false)?,
        })
    })?
    .unwrap_or_default();
    settings
        .check()
        .map_err(|why| format!("{}: {why}", path.display()))?;
    Ok(settings)
}

/// Saves the remote API's settings in the config file at `path`, leaving the rest as it is.
pub fn write_remote(path: &Path, settings: &RemoteSettings) -> Result<(), String> {
    let models = (!settings.models.is_empty()).then(|| {
        let mut list = toml_edit::Array::new();
        list.extend(settings.models.iter().map(String::as_str));
        value(list)
    });
    write_table(
        path,
        REMOTE_TABLE,
        &REMOTE_KEYS,
        vec![
            ("url", settings.url.as_deref().map(value)),
            ("name", settings.name.as_deref().map(value)),
            ("models", models),
            ("context", settings.context.map(|n| value(i64::from(n)))),
            ("pictures", settings.pictures.then(|| value(true))),
        ],
    )
}

/// How nektar rents GPUs from RunPod to train LoRAs. Always from its Secure Cloud, which is
/// therefore not a setting.
#[derive(Clone, Debug, PartialEq, Serialize, ts_rs::TS)]
pub struct RunPodSettings {
    /// the id of the user's pod template, which runs AI Toolkit; none: not chosen yet
    pub template: Option<String>,
    /// the GPUs to rent, by RunPod's ids, the first one tried first
    pub gpus: Vec<String>,
    /// the pod's own disk, for the models, in GB
    pub disk_gb: u32,
    /// what a pod may cost before nektar asks, in whole dollars
    pub cap_usd: u32,
    /// a pod with nothing to train ends after this many minutes
    pub idle_minutes: u32,
    /// how many trainings a pod is given at once: the one that runs, and those next in AI Toolkit's
    /// queue; the others wait in nektar's
    pub at_once: u32,
    /// the chat's model may ask to train LoRAs
    pub in_chats: bool,
    /// a chat is told of each checkpoint of the trainings it asked for, and its model answers
    pub checkpoint_notes: bool,
    /// the folder in ComfyUI's LoRAs where trained ones go to begin with; none: right in it
    pub lora_folder: Option<String>,
    pub limits: RunPodLimits,
}

/// The pod's disk: the models of one base model take some 36 GB.
pub const RUNPOD_DISK: Bounded = Bounded {
    default: 80,
    min: 50,
    max: 1000,
};
pub const RUNPOD_CAP: Bounded = Bounded {
    default: 50,
    min: 1,
    max: 1000,
};
pub const RUNPOD_IDLE: Bounded = Bounded {
    default: 10,
    min: 1,
    max: 240,
};

/// What a pod has at once goes on being trained while nektar is off. The volume disk of 20 GB holds
/// what some 18 trainings make.
pub const RUNPOD_AT_ONCE: Bounded = Bounded {
    default: 10,
    min: 1,
    max: 100,
};

impl Default for RunPodSettings {
    fn default() -> Self {
        Self {
            template: None,
            gpus: RUNPOD_GPUS.map(str::to_owned).to_vec(),
            disk_gb: RUNPOD_DISK.default,
            cap_usd: RUNPOD_CAP.default,
            idle_minutes: RUNPOD_IDLE.default,
            at_once: RUNPOD_AT_ONCE.default,
            in_chats: true,
            checkpoint_notes: true,
            lora_folder: None,
            limits: RunPodLimits::default(),
        }
    }
}

impl RunPodSettings {
    /// The settings the page sent, checked, as [`ServeSettings::from_json`] reads them.
    pub fn from_json(json: &Value) -> Result<Self, String> {
        let fields = JsonFields::of(json)?;
        Self::checked(
            fields.text("template")?,
            fields.list("gpus")?,
            [
                fields.number("disk_gb")?,
                fields.number("cap_usd")?,
                fields.number("idle_minutes")?,
                fields.number("at_once")?,
            ],
            fields.flag("in_chats", true)?,
            fields.flag("checkpoint_notes", true)?,
            fields.text("lora_folder")?,
            match json.get("limits") {
                None => RunPodLimits::default(),
                Some(limits) => {
                    let fields = JsonFields::of(limits)?;
                    RunPodLimits::read(|key| fields.number(key))?
                }
            },
        )
    }

    /// The settings given, with the defaults for those that aren't, if they make sense.
    fn checked(
        template: Option<String>,
        gpus: Vec<String>,
        [disk_gb, cap_usd, idle_minutes, at_once]: [Option<u32>; 4],
        in_chats: bool,
        checkpoint_notes: bool,
        lora_folder: Option<String>,
        limits: RunPodLimits,
    ) -> Result<Self, String> {
        let defaults = Self::default();
        let settings = Self {
            template,
            gpus: if gpus.is_empty() { defaults.gpus } else { gpus },
            disk_gb: disk_gb.unwrap_or(defaults.disk_gb),
            cap_usd: cap_usd.unwrap_or(defaults.cap_usd),
            idle_minutes: idle_minutes.unwrap_or(defaults.idle_minutes),
            at_once: at_once.unwrap_or(defaults.at_once),
            in_chats,
            checkpoint_notes,
            lora_folder,
            limits,
        };
        settings.check()?;
        Ok(settings)
    }

    /// Whether the settings make sense; if not, why not.
    fn check(&self) -> Result<(), String> {
        // it goes in the address of a request
        if let Some(id) = &self.template
            && (id.len() > MAX_RUNPOD_ID
                || !id
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_')))
        {
            return Err(format!(
                "{id:?} is not a template's id, which has only letters and digits."
            ));
        }
        if let Some(folder) = &self.lora_folder {
            crate::training::comfy::check_folder(folder)?;
        }
        self.limits.check()?;
        if self.gpus.len() > MAX_RUNPOD_GPUS {
            return Err(format!("At most {MAX_RUNPOD_GPUS} GPUs can be named."));
        }
        if let Some(gpu) = self.gpus.iter().find(|gpu| gpu.len() > MAX_RUNPOD_ID) {
            return Err(format!("{gpu:?} is not a GPU's id: it is too long."));
        }
        for (what, value, bounds) in [
            ("The disk, in GB,", self.disk_gb, RUNPOD_DISK),
            ("The cap, in dollars,", self.cap_usd, RUNPOD_CAP),
            ("The idle minutes", self.idle_minutes, RUNPOD_IDLE),
            ("The trainings at once", self.at_once, RUNPOD_AT_ONCE),
        ] {
            if !(bounds.min..=bounds.max).contains(&value) {
                return Err(format!(
                    "{what} must be between {} and {}.",
                    bounds.min, bounds.max
                ));
            }
        }
        Ok(())
    }
}

/// RunPod's settings in the config file at `path`; the defaults while there are none.
pub fn read_runpod(path: &Path) -> Result<RunPodSettings, String> {
    let settings = read_table(path, RUNPOD_TABLE, |fields| {
        RunPodSettings::checked(
            fields.text("template")?,
            fields.list("gpus")?,
            [
                fields.number("disk_gb")?,
                fields.number("cap_usd")?,
                fields.number("idle_minutes")?,
                fields.number("at_once")?,
            ],
            fields.flag("in_chats", true)?,
            fields.flag("checkpoint_notes", true)?,
            fields.text("lora_folder")?,
            RunPodLimits::read(|key| fields.number(key))?,
        )
        .map_err(|why| format!("{}: {why}", fields.at))
    })?;
    Ok(settings.unwrap_or_default())
}

/// Saves RunPod's settings in the config file at `path`, leaving the rest as it is. What is the
/// default isn't written.
pub fn write_runpod(path: &Path, settings: &RunPodSettings) -> Result<(), String> {
    let number = |n: u32, bounds: Bounded| (n != bounds.default).then(|| value(i64::from(n)));
    let gpus = (settings.gpus != RUNPOD_GPUS).then(|| {
        let mut list = toml_edit::Array::new();
        list.extend(settings.gpus.iter().map(String::as_str));
        value(list)
    });
    let mut values = vec![
        ("template", settings.template.as_deref().map(value)),
        ("gpus", gpus),
        ("disk_gb", number(settings.disk_gb, RUNPOD_DISK)),
        ("cap_usd", number(settings.cap_usd, RUNPOD_CAP)),
        ("idle_minutes", number(settings.idle_minutes, RUNPOD_IDLE)),
        ("at_once", number(settings.at_once, RUNPOD_AT_ONCE)),
        ("in_chats", (!settings.in_chats).then(|| value(false))),
        (
            "checkpoint_notes",
            (!settings.checkpoint_notes).then(|| value(false)),
        ),
        ("lora_folder", settings.lora_folder.as_deref().map(value)),
    ];
    let limits = settings.limits.all().into_iter();
    values.extend(limits.map(|(key, n, bounds, _)| (key, number(n, bounds))));
    let keys = [&RUNPOD_KEYS, RunPodLimits::KEYS].concat();
    write_table(path, RUNPOD_TABLE, &keys, values)
}

/// Where telemetry goes, and how much of it waits: `[telemetry]`, read at start.
#[derive(Clone, Debug, PartialEq, Serialize, ts_rs::TS)]
pub struct TelemetrySettings {
    /// send traces, logs and metrics
    pub enabled: bool,
    /// the stores' machine on the LAN, `http://192.168.50.10`: each store at its usual port there
    pub address: Option<String>,
    /// Tempo's OTLP traces, in full; none: from the address
    pub traces_url: Option<String>,
    /// VictoriaMetrics' OTLP metrics, in full; none: from the address
    pub metrics_url: Option<String>,
    /// VictoriaLogs' OTLP logs, in full; none: from the address
    pub logs_url: Option<String>,
    /// spans waiting to be sent, at most: more are dropped
    pub span_queue: u32,
    /// log records waiting to be sent, at most: more are dropped
    pub log_queue: u32,
    /// how long one export may take, in seconds, before it's given up
    pub export_timeout_s: u32,
    /// how often the metrics are sent, in seconds
    pub metric_interval_s: u32,
    /// the share of new traces kept, in percent; a trace begun elsewhere keeps its caller's choice
    pub sampling_percent: u32,
}

/// A setting's default and bounds.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Bounded {
    pub default: u32,
    pub min: u32,
    pub max: u32,
}

/// The caps on telemetry: their defaults and bounds.
pub const SPAN_QUEUE: Bounded = Bounded {
    default: 2048,
    min: 256,
    max: 65_536,
};
pub const LOG_QUEUE: Bounded = SPAN_QUEUE;
pub const EXPORT_TIMEOUT_S: Bounded = Bounded {
    default: 5,
    min: 1,
    max: 30,
};
pub const METRIC_INTERVAL_S: Bounded = Bounded {
    default: 30,
    min: 10,
    max: 300,
};
pub const SAMPLING_PERCENT: Bounded = Bounded {
    default: 100,
    min: 1,
    max: 100,
};

/// The stores' usual ports and OTLP paths: Tempo's traces, VictoriaMetrics' metrics and
/// VictoriaLogs' logs.
pub const TRACES_AT: (u16, &str) = (4318, "/v1/traces");
pub const METRICS_AT: (u16, &str) = (8428, "/opentelemetry/v1/metrics");
pub const LOGS_AT: (u16, &str) = (9428, "/insert/opentelemetry/v1/logs");

impl Default for TelemetrySettings {
    fn default() -> Self {
        Self {
            enabled: false,
            address: None,
            traces_url: None,
            metrics_url: None,
            logs_url: None,
            span_queue: SPAN_QUEUE.default,
            log_queue: LOG_QUEUE.default,
            export_timeout_s: EXPORT_TIMEOUT_S.default,
            metric_interval_s: METRIC_INTERVAL_S.default,
            sampling_percent: SAMPLING_PERCENT.default,
        }
    }
}

impl TelemetrySettings {
    /// Whether the settings make sense; if not, why not.
    pub fn check(&self) -> Result<(), String> {
        for url in [
            &self.address,
            &self.traces_url,
            &self.metrics_url,
            &self.logs_url,
        ]
        .into_iter()
        .flatten()
        {
            let parsed = url::Url::parse(url).map_err(|e| format!("{url:?} is not a URL: {e}"))?;
            if !matches!(parsed.scheme(), "http" | "https") || parsed.host_str().is_none() {
                return Err(format!("{url:?} is not an http:// or https:// address"));
            }
        }
        for (name, value, bounds) in [
            ("span_queue", self.span_queue, SPAN_QUEUE),
            ("log_queue", self.log_queue, LOG_QUEUE),
            ("export_timeout_s", self.export_timeout_s, EXPORT_TIMEOUT_S),
            (
                "metric_interval_s",
                self.metric_interval_s,
                METRIC_INTERVAL_S,
            ),
            ("sampling_percent", self.sampling_percent, SAMPLING_PERCENT),
        ] {
            if !(bounds.min..=bounds.max).contains(&value) {
                return Err(format!(
                    "{name} must be between {} and {}.",
                    bounds.min, bounds.max
                ));
            }
        }
        if self.enabled
            && self.address.is_none()
            && [&self.traces_url, &self.metrics_url, &self.logs_url]
                .iter()
                .any(|url| url.is_none())
        {
            return Err(
                "Sending telemetry needs the stores' address, or all three of their URLs.".into(),
            );
        }
        Ok(())
    }

    /// Where traces go: the URL given, else Tempo's at the address.
    pub fn traces(&self) -> Option<String> {
        self.at(self.traces_url.as_ref(), TRACES_AT)
    }

    /// Where metrics go: the URL given, else VictoriaMetrics' at the address.
    pub fn metrics(&self) -> Option<String> {
        self.at(self.metrics_url.as_ref(), METRICS_AT)
    }

    /// Where logs go: the URL given, else VictoriaLogs' at the address.
    pub fn logs(&self) -> Option<String> {
        self.at(self.logs_url.as_ref(), LOGS_AT)
    }

    fn at(&self, given: Option<&String>, (port, path): (u16, &str)) -> Option<String> {
        if let Some(url) = given {
            return Some(url.clone());
        }
        let mut url = url::Url::parse(self.address.as_ref()?).ok()?;
        url.set_port(Some(port)).ok()?;
        url.set_path(path);
        Some(url.to_string())
    }
}

/// The telemetry settings in the config file at `path`; the defaults (off) while there are none.
pub fn read_telemetry(path: &Path) -> Result<TelemetrySettings, String> {
    let settings = read_table(path, TELEMETRY_TABLE, |fields| {
        let number = |key: &str, bounds: Bounded| {
            fields
                .number(key)
                .map(|value| value.unwrap_or(bounds.default))
        };
        Ok(TelemetrySettings {
            enabled: fields.flag("enabled", false)?,
            address: fields.text("address")?,
            traces_url: fields.text("traces_url")?,
            metrics_url: fields.text("metrics_url")?,
            logs_url: fields.text("logs_url")?,
            span_queue: number("span_queue", SPAN_QUEUE)?,
            log_queue: number("log_queue", LOG_QUEUE)?,
            export_timeout_s: number("export_timeout_s", EXPORT_TIMEOUT_S)?,
            metric_interval_s: number("metric_interval_s", METRIC_INTERVAL_S)?,
            sampling_percent: number("sampling_percent", SAMPLING_PERCENT)?,
        })
    })?
    .unwrap_or_default();
    settings
        .check()
        .map_err(|why| format!("{}: {TELEMETRY_TABLE}: {why}", path.display()))?;
    Ok(settings)
}

/// The remote API's key, from its file beside the config file at `config`; none without one.
pub fn read_remote_key(config: &Path) -> Option<String> {
    read_key(&config.with_file_name(REMOTE_KEY_FILE))
}

/// Keeps the remote API's key in its file beside the config file at `config`; none takes the
/// file away.
pub fn write_remote_key(config: &Path, key: Option<&str>) -> Result<(), String> {
    write_key(&config.with_file_name(REMOTE_KEY_FILE), key)
}

/// RunPod's key, from its file beside the config file at `config`; none without one.
pub fn read_runpod_key(config: &Path) -> Option<String> {
    read_key(&config.with_file_name(RUNPOD_KEY_FILE))
}

/// Keeps RunPod's key in its file beside the config file at `config`; none takes the file away.
pub fn write_runpod_key(config: &Path, key: Option<&str>) -> Result<(), String> {
    write_key(&config.with_file_name(RUNPOD_KEY_FILE), key)
}

/// The key in the file at `path`; none without one.
fn read_key(path: &Path) -> Option<String> {
    let text = fs::read_to_string(path).ok()?;
    Some(text.trim().to_owned()).filter(|key| !key.is_empty())
}

/// Keeps a key in the file at `path`, which only its owner can read; none takes the file away.
fn write_key(path: &Path, key: Option<&str>) -> Result<(), String> {
    use std::io::Write;
    use std::os::unix::fs::OpenOptionsExt;

    let shown = path.display();
    let Some(key) = key.map(str::trim).filter(|key| !key.is_empty()) else {
        return match fs::remove_file(path) {
            Err(e) if e.kind() != io::ErrorKind::NotFound => Err(format!("{shown}: {e}")),
            _ => Ok(()),
        };
    };
    let folder = path.parent().unwrap_or(Path::new("."));
    fs::create_dir_all(folder).map_err(|e| format!("{}: {e}", folder.display()))?;
    let mut temporary = path.as_os_str().to_owned();
    temporary.push(".new");
    let mut file = fs::OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(true)
        .mode(0o600)
        .open(&temporary)
        .map_err(|e| format!("{shown}: {e}"))?;
    file.write_all(format!("{key}\n").as_bytes())
        .map_err(|e| format!("{shown}: {e}"))?;
    fs::rename(&temporary, path).map_err(|e| format!("{shown}: {e}"))
}

fn non_empty(text: &str) -> Option<&str> {
    Some(text).filter(|s| !s.is_empty())
}

/// Extra arguments, split as a shell would; `refused` says why an option can't be one.
fn extra_words(
    extra_args: &str,
    refused: impl Fn(&str) -> Option<&'static str>,
) -> Result<Vec<String>, String> {
    let words = shell_words::split(extra_args)
        .map_err(|_| "The extra arguments have an unclosed quote.".to_owned())?;
    for word in &words {
        let option = word.split('=').next().unwrap_or_default();
        if let Some(why) = refused(option) {
            return Err(format!("{option} can't be an extra argument. {why}."));
        }
    }
    Ok(words)
}

/// The settings the page sent: a field left out keeps its default; `null` or an empty string
/// means none.
struct JsonFields<'a>(&'a Map<String, Value>);

impl<'a> JsonFields<'a> {
    fn of(json: &'a Value) -> Result<Self, String> {
        json.as_object()
            .map(Self)
            .ok_or_else(|| "Expected the settings as a JSON object.".to_owned())
    }

    fn text(&self, key: &str) -> Result<Option<String>, String> {
        match self.0.get(key) {
            None | Some(Value::Null) => Ok(None),
            Some(Value::String(s)) => Ok(Some(s.trim().to_owned()).filter(|s| !s.is_empty())),
            Some(_) => Err(format!("{key} must be text")),
        }
    }

    fn flag(&self, key: &str, default: bool) -> Result<bool, String> {
        match self.0.get(key) {
            None => Ok(default),
            Some(Value::Bool(flag)) => Ok(*flag),
            Some(_) => Err(format!("{key} must be true or false")),
        }
    }

    /// A list of texts, or one text of them separated by commas or new lines.
    fn list(&self, key: &str) -> Result<Vec<String>, String> {
        let items: Vec<String> = match self.0.get(key) {
            None | Some(Value::Null) => Vec::new(),
            Some(Value::String(text)) => text.split([',', '\n']).map(str::to_owned).collect(),
            Some(Value::Array(items)) => items
                .iter()
                .map(|item| item.as_str().map(str::to_owned))
                .collect::<Option<_>>()
                .ok_or_else(|| format!("{key} must be a list of texts"))?,
            Some(_) => return Err(format!("{key} must be a list of texts")),
        };
        Ok(tidy(items))
    }

    fn number(&self, key: &str) -> Result<Option<u32>, String> {
        match self.0.get(key) {
            None | Some(Value::Null) => Ok(None),
            Some(number) => number
                .as_u64()
                .and_then(|n| u32::try_from(n).ok())
                .map(Some)
                .ok_or_else(|| format!("{key} must be a whole number")),
        }
    }

    fn decimal(&self, key: &str) -> Result<Option<f64>, String> {
        match self.0.get(key) {
            None | Some(Value::Null) => Ok(None),
            Some(number) => number
                .as_f64()
                .map(Some)
                .ok_or_else(|| format!("{key} must be a number")),
        }
    }
}

/// A list's items trimmed, without empty ones or one twice.
fn tidy(items: Vec<String>) -> Vec<String> {
    let mut kept: Vec<String> = Vec::new();
    for item in items {
        let item = item.trim();
        if !item.is_empty() && !kept.iter().any(|k| k == item) {
            kept.push(item.to_owned());
        }
    }
    kept
}

/// A table of the config file, as it was read.
struct TomlFields<'a> {
    table: &'a dyn TableLike,
    /// `path: table`, for messages
    at: String,
}

impl TomlFields<'_> {
    fn wrong(&self, key: &str, kind: &str) -> String {
        format!("{}.{key} must be {kind}", self.at)
    }

    fn text(&self, key: &str) -> Result<Option<String>, String> {
        match self.table.get(key) {
            None => Ok(None),
            Some(item) => item
                .as_str()
                .map(|s| Some(s.trim().to_owned()).filter(|s| !s.is_empty()))
                .ok_or_else(|| self.wrong(key, "text")),
        }
    }

    fn flag(&self, key: &str, default: bool) -> Result<bool, String> {
        match self.table.get(key) {
            None => Ok(default),
            Some(item) => item
                .as_bool()
                .ok_or_else(|| self.wrong(key, "true or false")),
        }
    }

    fn list(&self, key: &str) -> Result<Vec<String>, String> {
        let Some(item) = self.table.get(key) else {
            return Ok(Vec::new());
        };
        let items = item
            .as_array()
            .and_then(|list| list.iter().map(|v| v.as_str().map(str::to_owned)).collect())
            .ok_or_else(|| self.wrong(key, "a list of texts"))?;
        Ok(tidy(items))
    }

    fn number(&self, key: &str) -> Result<Option<u32>, String> {
        match self.table.get(key) {
            None => Ok(None),
            Some(item) => item
                .as_integer()
                .and_then(|n| u32::try_from(n).ok())
                .map(Some)
                .ok_or_else(|| self.wrong(key, "a whole number")),
        }
    }

    /// A number, written with a decimal point or without (`speed = 1` is 1.0).
    fn decimal(&self, key: &str) -> Result<Option<f64>, String> {
        match self.table.get(key) {
            None => Ok(None),
            Some(item) => item
                .as_float()
                .or_else(|| item.as_integer().map(|n| n as f64))
                .map(Some)
                .ok_or_else(|| self.wrong(key, "a number")),
        }
    }
}

/// Reads table `name` of the config file at `path`; None when there is no file or no table.
fn read_table<T>(
    path: &Path,
    name: &str,
    read: impl FnOnce(&TomlFields) -> Result<T, String>,
) -> Result<Option<T>, String> {
    let Some(doc) = read_document(path)? else {
        return Ok(None);
    };
    let Some(table) = doc.get(name) else {
        return Ok(None);
    };
    let table = table
        .as_table_like()
        .ok_or_else(|| format!("{}: {name} must be a table", path.display()))?;
    read(&TomlFields {
        table,
        at: format!("{}: {name}", path.display()),
    })
    .map(Some)
}

/// Sets table `name`'s values in the config file at `path` (None takes a key away), in the
/// order of `keys`, and leaves the rest of the file as it is.
fn write_table(
    path: &Path,
    name: &str,
    keys: &[&str],
    values: Vec<(&str, Option<Item>)>,
) -> Result<(), String> {
    let shown = path.display();
    let mut doc = read_document(path)?.unwrap_or_default();
    let table = doc
        .entry(name)
        .or_insert(toml_edit::table())
        .as_table_mut()
        .ok_or_else(|| format!("{shown}: {name} must be a table"))?;
    for (key, item) in values {
        match item {
            Some(item) => table[key] = item,
            None => drop(table.remove(key)),
        }
    }
    // in the settings' order, whichever was set first (keys nektar doesn't know go last)
    let rank = |key: &toml_edit::Key| keys.iter().position(|k| *k == key.get());
    table.sort_values_by(|a, _, b, _| {
        rank(a)
            .unwrap_or(keys.len())
            .cmp(&rank(b).unwrap_or(keys.len()))
    });

    let folder = path.parent().unwrap_or(Path::new("."));
    fs::create_dir_all(folder).map_err(|e| format!("{}: {e}", folder.display()))?;
    // a new file in place of the old, so a crash can't leave half of one
    let mut temporary = path.as_os_str().to_owned();
    temporary.push(".new");
    fs::write(&temporary, doc.to_string()).map_err(|e| format!("{shown}: {e}"))?;
    fs::rename(&temporary, path).map_err(|e| format!("{shown}: {e}"))
}

fn read_document(path: &Path) -> Result<Option<DocumentMut>, String> {
    let text = match fs::read_to_string(path) {
        Ok(text) => text,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(format!("{}: {e}", path.display())),
    };
    text.parse()
        .map(Some)
        .map_err(|e| format!("{} is not valid TOML: {e}", path.display()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn kokoro_s_settings_go_to_their_table_and_back() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.toml");
        fs::write(&path, "# mine\n[llama_server]\nstart = false\n").unwrap();
        assert_eq!(read_kokoro(&path).unwrap(), KokoroSettings::default());
        let settings = KokoroSettings {
            start: false,
            command: Some("koko openai --ip 127.0.0.1 --port {port}".into()),
            url: None,
            threads: 3,
            voice: Some("am_michael(2)+bm_george(1)".into()),
            speed: 0.9,
            ahead_seconds: 10,
            max_chars: 5000,
        };
        write_kokoro(&path, &settings).unwrap();
        assert_eq!(read_kokoro(&path).unwrap(), settings);
        let text = fs::read_to_string(&path).unwrap();
        assert!(text.contains("speed = 0.9"), "{text}");
        assert!(
            text.starts_with("# mine\n[llama_server]\nstart = false\n"),
            "{text}"
        );
        // defaults aren't written
        assert!(!text.contains("ahead"), "{text}");
        write_kokoro(&path, &KokoroSettings::default()).unwrap();
        assert!(!fs::read_to_string(&path).unwrap().contains("speed"));
        // a speed written without a decimal point is read all the same
        fs::write(&path, "[kokoro_server]\nspeed = 2\n").unwrap();
        assert!((read_kokoro(&path).unwrap().speed - 2.0).abs() < f64::EPSILON);
        assert_eq!(
            settings.command_line(4321),
            Some((
                "koko".to_owned(),
                ["openai", "--ip", "127.0.0.1", "--port", "4321"]
                    .map(str::to_owned)
                    .into()
            ))
        );
    }

    #[test]
    fn kokoro_s_settings_are_checked() {
        let bad = [
            json!({"threads": 0}),
            json!({"ahead_seconds": 1}),
            json!({"speed": 0.1}),
            json!({"speed": 4.5}),
            json!({"speed": "fast"}),
            json!({"max_chars": 10}),
            json!({"url": "ftp://x"}),
            json!({"voice": "af heart; rm"}),
            json!({"command": "koko openai --port 8880"}),
            json!({"command": "koko 'open"}),
        ];
        for json in bad {
            assert!(KokoroSettings::from_json(&json).is_err(), "{json}");
        }
        let good = KokoroSettings::from_json(&json!({
            "command": "podman run --rm -p 127.0.0.1:{port}:8880 -e OMP_NUM_THREADS kokoro",
            "voice": "af_sarah.4+af_nicole.6",
        }))
        .unwrap();
        assert_eq!(good.voice(), "af_sarah.4+af_nicole.6");
        assert_eq!(KokoroSettings::default().voice(), KOKORO_VOICE);
        assert!((good.speed - SPEECH_SPEED).abs() < f64::EPSILON);
    }

    fn settings() -> ServeSettings {
        ServeSettings {
            start: false,
            model: Some("qwen3:0.6b".into()),
            ctx_len: Some(32768),
            power_mode: Some("balanced".into()),
            extra_args: "--prefix-slots 16 --model-extension 'my ext.json'".into(),
        }
    }

    #[test]
    fn the_defaults_while_there_is_no_file() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("nektar/config.toml");
        assert_eq!(read(&path).unwrap(), ServeSettings::default());
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, "[other]\nx = 1\n").unwrap();
        assert_eq!(read(&path).unwrap(), ServeSettings::default());
    }

    #[test]
    fn saved_settings_read_back_and_the_rest_of_the_file_stays() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("nektar/config.toml");
        write(&path, &settings()).unwrap();
        assert_eq!(read(&path).unwrap(), settings());
        // written in the settings' order, whatever order they were set in
        let mode_only = ServeSettings {
            power_mode: Some("turbo".into()),
            ..ServeSettings::default()
        };
        let other = dir.path().join("other.toml");
        write(&other, &mode_only).unwrap();
        write(
            &other,
            &ServeSettings {
                ctx_len: Some(8),
                ..mode_only
            },
        )
        .unwrap();
        assert_eq!(
            std::fs::read_to_string(&other).unwrap(),
            "[flm_serve]\nstart = true\nctx_len = 8\npower_mode = \"turbo\"\n"
        );

        let mine = "# my notes\n[searx]\nurl = \"http://localhost:8888\" # local\n\n";
        let saved = std::fs::read_to_string(&path).unwrap();
        std::fs::write(&path, format!("{mine}{saved}")).unwrap();
        write(&path, &ServeSettings::default()).unwrap();
        let text = std::fs::read_to_string(&path).unwrap();
        assert_eq!(text, format!("{mine}[flm_serve]\nstart = true\n"));
        assert_eq!(read(&path).unwrap(), ServeSettings::default());
    }

    #[test]
    fn a_broken_file_is_left_alone() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.toml");
        std::fs::write(&path, "[flm_serve\n").unwrap();
        assert!(read(&path).unwrap_err().contains("is not valid TOML"));
        assert!(write(&path, &settings()).is_err());
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "[flm_serve\n");

        std::fs::write(&path, "[flm_serve]\nctx_len = \"big\"\n").unwrap();
        assert!(
            read(&path)
                .unwrap_err()
                .ends_with("flm_serve.ctx_len must be a whole number")
        );
    }

    #[test]
    fn the_page_s_settings_are_checked() {
        let from = |v: Value| ServeSettings::from_json(&v);
        assert_eq!(
            from(
                json!({"start": false, "model": "qwen3:0.6b", "ctx_len": 32768,
                        "power_mode": "balanced",
                        "extra_args": "--prefix-slots 16 --model-extension 'my ext.json'"})
            ),
            Ok(settings())
        );
        assert_eq!(
            from(json!({"model": " ", "power_mode": null})),
            Ok(ServeSettings::default())
        );
        assert!(
            from(json!({"power_mode": "fast"}))
                .unwrap_err()
                .contains("not a power mode")
        );
        assert!(from(json!({"ctx_len": -1})).is_err());
        assert!(from(json!({"ctx_len": 0})).is_err());
        assert!(from(json!({"model": "--port"})).is_err());
        assert!(
            from(json!({"extra_args": "--port=1"}))
                .unwrap_err()
                .contains("sets the port")
        );
        assert!(from(json!({"extra_args": "-c 4096"})).is_err());
        assert!(
            from(json!({"extra_args": "'open"}))
                .unwrap_err()
                .contains("unclosed quote")
        );
    }

    #[test]
    fn flm_serve_s_arguments() {
        assert_eq!(
            settings().args(52625),
            [
                "serve",
                "qwen3:0.6b",
                "--port",
                "52625",
                "--ctx-len",
                "32768",
                "--pmode",
                "balanced",
                "--prefix-slots",
                "16",
                "--model-extension",
                "my ext.json"
            ]
        );
        assert_eq!(
            ServeSettings::default().args(1234),
            ["serve", "--port", "1234"]
        );
    }

    fn llama_settings() -> LlamaSettings {
        LlamaSettings {
            start: false,
            command: Some("/opt/llama/bin/llama-server".into()),
            models_dir: Some("/data/llama models".into()),
            idle_minutes: Some(30),
            extra_args: "-ngl 99 --flash-attn on".into(),
            url: None,
            comfyui: Some("http://127.0.0.1:8188".into()),
            comfyui_previews: "latent2rgb".into(),
            hand_over: true,
            keep_cache: false,
            keep_cache_from: 3,
        }
    }

    #[test]
    fn llama_server_s_settings_read_back_beside_flm_serve_s() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.toml");
        assert_eq!(read_llama(&path).unwrap(), LlamaSettings::default());
        write(&path, &settings()).unwrap();
        write_llama(&path, &llama_settings()).unwrap();
        assert_eq!(read(&path).unwrap(), settings());
        assert_eq!(read_llama(&path).unwrap(), llama_settings());

        write_llama(&path, &LlamaSettings::default()).unwrap();
        let text = std::fs::read_to_string(&path).unwrap();
        assert!(text.ends_with("[llama_server]\nstart = true\n"), "{text}");
        assert_eq!(read(&path).unwrap(), settings());

        std::fs::write(&path, "[llama_server]\nurl = \"http://127.0.0.1:18080\"\n").unwrap();
        let external = read_llama(&path).unwrap();
        assert_eq!(external.url.as_deref(), Some("http://127.0.0.1:18080"));
        std::fs::write(&path, "[llama_server]\nidle_minutes = 0\n").unwrap();
        assert!(read_llama(&path).unwrap_err().contains("idle time"));
        std::fs::write(&path, "[llama_server]\nkeep_cache_from = 0\n").unwrap();
        assert!(
            read_llama(&path)
                .unwrap_err()
                .contains("between 1 and 64 requests")
        );
    }

    #[test]
    fn the_page_s_llama_settings_are_checked() {
        let from = |v: Value| LlamaSettings::from_json(&v);
        assert_eq!(
            from(
                json!({"start": false, "command": "/opt/llama/bin/llama-server",
                        "models_dir": "/data/llama models", "idle_minutes": 30,
                        "extra_args": "-ngl 99 --flash-attn on",
                        "comfyui": "http://127.0.0.1:8188",
                        "comfyui_previews": "latent2rgb", "hand_over": true,
                        "keep_cache": false, "keep_cache_from": 3})
            ),
            Ok(llama_settings())
        );
        assert!(
            from(json!({"hand_over": true}))
                .unwrap_err()
                .contains("ComfyUI's address")
        );
        assert!(
            from(json!({"comfyui": "comfy"}))
                .unwrap_err()
                .contains("not a URL")
        );
        assert_eq!(
            from(json!({"command": "", "models_dir": null})),
            Ok(LlamaSettings::default())
        );
        assert!(
            from(json!({"models_dir": "models"}))
                .unwrap_err()
                .contains("full path")
        );
        assert!(from(json!({"idle_minutes": 0})).is_err());
        assert!(from(json!({"keep_cache_from": 65})).is_err());
        assert!(
            from(json!({"comfyui_previews": "auto"}))
                .unwrap_err()
                .contains("not a way for ComfyUI to preview")
        );
        assert!(from(json!({"url": "ftp://x"})).is_err());
        for refused in [
            "--port 9",
            "--host=0.0.0.0",
            "--models-max 2",
            "--models-preset x.ini",
            "--no-models-autoload",
            "-m model.gguf",
            "--api-key k",
            "--sleep-idle-seconds 5",
        ] {
            let why = from(json!({ "extra_args": refused })).unwrap_err();
            assert!(
                why.contains("can't be an extra argument"),
                "{refused}: {why}"
            );
        }
    }

    #[test]
    fn telemetry_is_off_until_the_file_turns_it_on() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.toml");
        assert_eq!(read_telemetry(&path).unwrap(), TelemetrySettings::default());
        assert!(!read_telemetry(&path).unwrap().enabled);

        std::fs::write(
            &path,
            "[telemetry]\nenabled = true\naddress = \"http://192.168.50.10\"\n\
             logs_url = \"http://logs.lan:9999/insert/opentelemetry/v1/logs\"\n\
             span_queue = 512\nsampling_percent = 25\n",
        )
        .unwrap();
        let settings = read_telemetry(&path).unwrap();
        assert!(settings.enabled);
        assert_eq!(settings.span_queue, 512);
        assert_eq!(settings.log_queue, 2048);
        assert_eq!(settings.export_timeout_s, 5);
        assert_eq!(settings.metric_interval_s, 30);
        assert_eq!(settings.sampling_percent, 25);
        assert_eq!(
            settings.traces().as_deref(),
            Some("http://192.168.50.10:4318/v1/traces")
        );
        assert_eq!(
            settings.metrics().as_deref(),
            Some("http://192.168.50.10:8428/opentelemetry/v1/metrics")
        );
        assert_eq!(
            settings.logs().as_deref(),
            Some("http://logs.lan:9999/insert/opentelemetry/v1/logs")
        );
    }

    #[test]
    fn telemetry_s_caps_keep_to_their_bounds() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.toml");
        for (line, why) in [
            (
                "span_queue = 255",
                "span_queue must be between 256 and 65536",
            ),
            (
                "log_queue = 65537",
                "log_queue must be between 256 and 65536",
            ),
            (
                "export_timeout_s = 0",
                "export_timeout_s must be between 1 and 30",
            ),
            (
                "metric_interval_s = 301",
                "metric_interval_s must be between 10 and 300",
            ),
            (
                "sampling_percent = 0",
                "sampling_percent must be between 1 and 100",
            ),
            ("address = \"nuc\"", "is not a URL"),
            ("address = \"ftp://nuc\"", "not an http"),
            ("enabled = true", "needs the stores' address"),
        ] {
            std::fs::write(&path, format!("[telemetry]\n{line}\n")).unwrap();
            let error = read_telemetry(&path).unwrap_err();
            assert!(error.contains(why), "{line}: {error}");
        }
        std::fs::write(
            &path,
            "[telemetry]\nspan_queue = 65536\nexport_timeout_s = 30\nsampling_percent = 1\n",
        )
        .unwrap();
        assert!(read_telemetry(&path).is_ok());
    }

    #[test]
    fn llama_server_s_arguments() {
        let presets = Path::new("/state/llama-models.ini");
        assert_eq!(
            llama_settings().args(41000, presets),
            [
                "--models-preset",
                "/state/llama-models.ini",
                "--models-max",
                "1",
                "--no-models-autoload",
                "--host",
                "127.0.0.1",
                "--port",
                "41000",
                "--sleep-idle-seconds",
                "1800",
                "-ngl",
                "99",
                "--flash-attn",
                "on"
            ]
        );
        assert_eq!(LlamaSettings::default().args(1, presets).len(), 9);
        assert_eq!(LlamaSettings::default().command(), "llama-server");
        assert_eq!(llama_settings().command(), "/opt/llama/bin/llama-server");
    }
}
