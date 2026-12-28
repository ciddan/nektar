//! `[flm_serve]`: what nektar starts `flm serve` with.

use std::path::Path;

use serde_json::Value;

use super::MAX_CTX_LEN;
use super::checks::extra_words;
use super::table::{self, Section, Settings, settings};

/// FLM's power modes (`--pmode`).
pub const POWER_MODES: [&str; 4] = ["powersaver", "balanced", "performance", "turbo"];

settings! {
    /// The settings nektar starts `flm serve` with.
    pub struct ServeSettings {
        /// start flm serve with nektar, when it isn't running
        start: bool = true;
        /// the model to load at start; none: FLM loads one on the first chat
        model: Option<String> = None;
        /// `--ctx-len`; none: the model's own
        ctx_len: Option<u32> = None, 1..=MAX_CTX_LEN, "The context length must be {}.";
        /// `--pmode`; none: FLM's default
        power_mode: Option<String> = None;
        /// any other options for flm serve, as a shell would split them
        extra_args: String = String::new();
    }
}

impl Section for ServeSettings {
    const TABLE: &'static str = "flm_serve";
    const ALWAYS: &'static [&'static str] = &["start"];

    fn check(&self) -> Result<(), String> {
        if let Some(model) = &self.model
            && (model.starts_with('-') || model.contains(char::is_whitespace))
        {
            return Err(format!("{model:?} is not a model name"));
        }
        self.check_bounds()?;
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
}

impl ServeSettings {
    /// The settings the page sent, checked. A field left out keeps its default; `null` or an
    /// empty string means none.
    pub fn from_json(json: &Value) -> Result<Self, String> {
        table::from_json(json)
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
    table::read(path)
}

/// Saves the settings in the config file at `path`, leaving the rest of the file as it is.
pub fn write(path: &Path, settings: &ServeSettings) -> Result<(), String> {
    table::write(path, settings)
}
