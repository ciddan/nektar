//! llama.cpp models from Hugging Face: a repository's GGUF files, grouped for picking
//! (files.rs), read from Hugging Face's API (hub.rs), and downloading the ones picked into
//! Nektar's models folder (pull.rs).
//!
//! A gated or private repository needs `HF_TOKEN` in Nektar's environment; there's no field for
//! it.

mod files;
mod hub;
mod pull;

pub use self::files::{Grouped, group, repo_name, suggested_id_base};
/// for the page's types (page_types.rs)
#[cfg(test)]
pub use self::files::{HfFile, Quantization};
pub use self::hub::Hub;
pub use self::pull::{HfPull, PullRequest, disk_free, start};
// what a download tells the page, named where the page's types are listed
#[cfg(test)]
pub(crate) use self::pull::{Phase, Snapshot};

/// Hugging Face's address when nothing names another.
pub const HUGGING_FACE: &str = "https://huggingface.co";
