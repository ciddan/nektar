//! Where RunPod says a pod is, and where AI Toolkit says a training is. A word Nektar doesn't
//! know is kept, and said in the log: a pod is then one that starts or runs, and a training one
//! that waits, until something else says more.

use serde::Deserialize;

use crate::answers::{note, quoted};

/// Where a pod is, as RunPod has it.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
#[serde(from = "String")]
pub enum PodStatus {
    Running,
    /// it was stopped, its disk kept
    Exited,
    Error,
    /// it is gone, and its disk with it
    Terminated,
    /// a word Nektar doesn't know, or none
    Unknown(String),
}

impl Default for PodStatus {
    fn default() -> Self {
        Self::Unknown(String::new())
    }
}

impl From<String> for PodStatus {
    fn from(word: String) -> Self {
        match word.as_str() {
            "RUNNING" => Self::Running,
            "EXITED" => Self::Exited,
            "ERROR" => Self::Error,
            "TERMINATED" => Self::Terminated,
            _ => {
                note("RunPod", &format!("a pod's status is {}", quoted(&word)));
                Self::Unknown(word)
            }
        }
    }
}

impl PodStatus {
    /// What an error that follows says of a status Nektar doesn't know; nothing for the others.
    pub fn unknown(&self) -> String {
        match self {
            Self::Unknown(word) => unknown("RunPod", word),
            Self::Running | Self::Exited | Self::Error | Self::Terminated => String::new(),
        }
    }
}

/// Where a training is, as AI Toolkit has it.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
#[serde(from = "String")]
pub enum JobStatus {
    /// not started yet, or stopped
    Stopped,
    Queued,
    Running,
    /// it runs until it has stopped
    Stopping,
    Completed,
    Error,
    /// a word Nektar doesn't know, or none
    Unknown(String),
}

impl Default for JobStatus {
    fn default() -> Self {
        Self::Unknown(String::new())
    }
}

impl From<String> for JobStatus {
    fn from(word: String) -> Self {
        match word.as_str() {
            "stopped" => Self::Stopped,
            "queued" => Self::Queued,
            "running" => Self::Running,
            "stopping" => Self::Stopping,
            "completed" => Self::Completed,
            "error" => Self::Error,
            _ => {
                let shown = quoted(&word);
                note("AI Toolkit", &format!("a training's status is {shown}"));
                Self::Unknown(word)
            }
        }
    }
}

impl JobStatus {
    /// Whether the training has the GPU.
    pub fn runs(&self) -> bool {
        match self {
            Self::Running | Self::Stopping => true,
            Self::Stopped | Self::Queued | Self::Completed | Self::Error | Self::Unknown(_) => {
                false
            }
        }
    }

    /// What an error that follows says of a status Nektar doesn't know; nothing for the others.
    pub fn unknown(&self) -> String {
        match self {
            Self::Unknown(word) => unknown("AI Toolkit", word),
            _ => String::new(),
        }
    }
}

/// That `program` gave a status as `word`; nothing when it gave none.
fn unknown(program: &str, word: &str) -> String {
    if word.is_empty() {
        return String::new();
    }
    let word = quoted(word);
    format!(" {program} gave its status as {word}, which Nektar doesn't know.")
}

#[cfg(test)]
mod tests {
    use serde_json::{Value, json};

    use super::*;

    #[test]
    fn a_pod_s_status() {
        let read = |word: &str| serde_json::from_value::<PodStatus>(json!(word)).unwrap();
        for (word, status) in [
            ("RUNNING", PodStatus::Running),
            ("EXITED", PodStatus::Exited),
            ("ERROR", PodStatus::Error),
            ("TERMINATED", PodStatus::Terminated),
        ] {
            assert_eq!(read(word), status);
            assert_eq!(status.unknown(), "");
        }
        let paused = read("PAUSED");
        assert_eq!(paused, PodStatus::Unknown("PAUSED".into()));
        assert_eq!(
            paused.unknown(),
            " RunPod gave its status as \"PAUSED\", which Nektar doesn't know."
        );
        assert_eq!(PodStatus::default().unknown(), "");
    }

    #[test]
    fn a_training_s_status() {
        let read = |word: Value| serde_json::from_value::<JobStatus>(word).unwrap();
        let running: Vec<bool> = [
            "stopped",
            "queued",
            "running",
            "stopping",
            "completed",
            "error",
            "resting",
        ]
        .map(|word| read(json!(word)).runs())
        .to_vec();
        assert_eq!(running, [false, false, true, true, false, false, false]);
        assert_eq!(read(json!("stopped")), JobStatus::Stopped);
        assert_eq!(read(json!("queued")), JobStatus::Queued);
        assert_eq!(read(json!("completed")), JobStatus::Completed);
        assert_eq!(read(json!("error")), JobStatus::Error);
        let resting = read(json!("resting"));
        assert_eq!(resting, JobStatus::Unknown("resting".into()));
        assert_eq!(
            resting.unknown(),
            " AI Toolkit gave its status as \"resting\", which Nektar doesn't know."
        );
        assert_eq!(read(json!("queued")).unknown(), "");
    }
}
