//! Why the sandbox didn't run code.

/// Why code wasn't run. One that ran and failed is a [`super::Run`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RunError {
    /// there was no room to write the code, for this reason; the container is as it was
    NoRoom(String),
    /// anything else, in words for the model
    Failed(String),
}

impl std::fmt::Display for RunError {
    fn fmt(&self, out: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::NoRoom(why) => write!(
                out,
                "The sandbox had no room for the code: {why}. Run with fresh: true to start a new \
                 sandbox, with the files kept in /work/out."
            ),
            Self::Failed(why) => out.write_str(why),
        }
    }
}

impl std::error::Error for RunError {}

impl From<String> for RunError {
    fn from(why: String) -> Self {
        Self::Failed(why)
    }
}
