//! `[remote_api]`: an OpenAI-compatible API elsewhere, whose models are offered beside the others.

use std::path::Path;

use serde_json::Value;

use super::MAX_CTX_LEN;
use super::checks::check_address;
use super::table::{self, Section, Settings, settings};

settings! {
    /// An OpenAI-compatible API elsewhere, such as OpenAI's, OpenRouter's, or a vLLM server's.
    pub struct RemoteSettings {
        /// its address, as its documentation gives it: `https://api.openai.com/v1`
        url: Option<String> = None;
        /// the heading of its models; none: its host
        name: Option<String> = None;
        /// the models to offer; empty: all it lists that can chat
        models: Vec<String> = Vec::new();
        /// the context of a model its list gives none for
        context: Option<u32> = None, 1..=MAX_CTX_LEN, "The context must be {}.";
        /// whether a model its list says nothing of reads pictures
        pictures: bool = false;
    }
}

impl Section for RemoteSettings {
    const TABLE: &'static str = "remote_api";

    fn check(&self) -> Result<(), String> {
        if let Some(url) = &self.url {
            check_address(url)?;
        }
        self.check_bounds()
    }
}

impl RemoteSettings {
    /// The settings the page sent, checked.
    pub fn from_json(json: &Value) -> Result<Self, String> {
        table::from_json(json)
    }
}

/// The remote API's settings in the config file at `path`; none while there are none.
pub fn read_remote(path: &Path) -> Result<RemoteSettings, String> {
    table::read(path)
}

/// Saves the remote API's settings in the config file at `path`, leaving the rest as it is.
pub fn write_remote(path: &Path, settings: &RemoteSettings) -> Result<(), String> {
    table::write(path, settings)
}
