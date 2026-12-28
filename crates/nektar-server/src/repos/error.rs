//! Why a repository wasn't cloned.

/// Why a clone failed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CloneError {
    /// it takes more on disk than the most Settings lets one take, in MB
    TooLarge(u64),
    /// anything else, in words for the model
    Failed(String),
}

impl std::fmt::Display for CloneError {
    fn fmt(&self, out: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::TooLarge(most_mb) => write!(
                out,
                "The repository is larger than {most_mb} MB, the most that can be cloned."
            ),
            Self::Failed(why) => out.write_str(why),
        }
    }
}

impl std::error::Error for CloneError {}

impl From<String> for CloneError {
    fn from(why: String) -> Self {
        Self::Failed(why)
    }
}
