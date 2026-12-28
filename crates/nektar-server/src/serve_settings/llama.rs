//! `[llama_server]`: what nektar starts llama.cpp's `llama-server` with, and how its models share
//! the GPU with ComfyUI.

use std::path::Path;

use serde_json::Value;

use super::checks::{check_address, extra_words};
use super::table::{self, Section, Settings, settings};

/// The command when the settings name none.
const LLAMA_SERVER: &str = "llama-server";
/// The longest idle time, in minutes: a week.
const MAX_IDLE_MINUTES: u32 = 7 * 24 * 60;
/// How ComfyUI may preview a picture being made, for a workflow without KJNodes' Model Preview
/// Override (which sends its own): ComfyUI's preview methods, which a prompt asks for in its
/// extra_data, or "comfyui" to ask for none and leave it to ComfyUI's `--preview-method`.
const COMFYUI_PREVIEWS: [&str; 4] = ["taesd", "latent2rgb", "none", "comfyui"];

settings! {
    /// The settings nektar starts llama.cpp's `llama-server` with, as a router.
    #[ts(rename = "LlamaServeSettings")]
    pub struct LlamaSettings {
        /// start llama-server with nektar
        start: bool = true;
        /// the `llama-server` command; none: llama-server, on PATH or in ~/.local/bin (commands.rs)
        command: Option<String> = None;
        /// where nektar keeps its llama.cpp models; none: the default folder
        models_dir: Option<String> = None;
        /// `--sleep-idle-seconds`, in minutes: a model unused this long leaves memory; none: never
        idle_minutes: Option<u32> = None, 1..=MAX_IDLE_MINUTES, "The idle time must be {} minutes.";
        /// any other options for llama-server, as a shell would split them
        extra_args: String = String::new();
        /// a llama-server started elsewhere, which nektar uses and leaves alone; read at start
        url: Option<String> = None;
        /// ComfyUI on this machine, which llama.cpp's models share the GPU with
        comfyui: Option<String> = None;
        // (the tiny VAE's are sharp, where ComfyUI has one for the model in `models/vae_approx`; it
        // falls back to latent2rgb's where it hasn't)
        /// how ComfyUI previews a picture being made, one of [`COMFYUI_PREVIEWS`]
        comfyui_previews: String = "taesd".to_owned();
        /// how they share it: hand it over, one at a time (see [`crate::gpu`]), or side by side,
        /// each keeping its models on the card
        hand_over: bool = false;
        /// handing it over, the chat's prompt cache waits on disk meanwhile (see [`crate::runner`])
        keep_cache: bool = true;
        /// the cache kept is the chat's among this many of the model's latest requests: the newest
        /// round of a turn, or with none, the newest nearly as long as the longest
        keep_cache_from: u32 = 16, 1..=64,
            "The prompt cache must be chosen from {} requests.";
    }
}

impl Section for LlamaSettings {
    const TABLE: &'static str = "llama_server";
    const ALWAYS: &'static [&'static str] = &["start"];

    fn check(&self) -> Result<(), String> {
        if let Some(dir) = &self.models_dir
            && !Path::new(dir).is_absolute()
        {
            return Err(format!(
                "The models folder must be a full path, from /: {dir:?}"
            ));
        }
        self.check_bounds()?;
        for url in [&self.url, &self.comfyui].into_iter().flatten() {
            check_address(url)?;
        }
        if !COMFYUI_PREVIEWS.contains(&self.comfyui_previews.as_str()) {
            return Err(format!(
                "{:?} is not a way for ComfyUI to preview: {}",
                self.comfyui_previews,
                COMFYUI_PREVIEWS.join(", ")
            ));
        }
        if self.hand_over && self.comfyui.is_none() {
            return Err("Handing the GPU over needs ComfyUI's address.".into());
        }
        self.extra_words()?;
        Ok(())
    }
}

impl LlamaSettings {
    /// The settings the page sent, checked.
    pub fn from_json(json: &Value) -> Result<Self, String> {
        table::from_json(json)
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
    table::read(path)
}

/// Saves llama-server's settings in the config file at `path`, leaving the rest as it is.
pub fn write_llama(path: &Path, settings: &LlamaSettings) -> Result<(), String> {
    table::write(path, settings)
}
