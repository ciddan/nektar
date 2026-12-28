//! What ComfyUI answers of its jobs and its memory, read into types: its queue, a job's history,
//! and what its devices hold.
//!
//! A part Nektar doesn't know is left out and said in the log (`answers`), and a job goes on
//! being waited for: it is the history that says it has ended. What couldn't be read is named in
//! the error that follows, if one does.

use serde::Deserialize;
use serde_json::{Map, Value};

use crate::answers::{known, note, quoted};

const PROGRAM: &str = "ComfyUI";

/// `GET /queue`.
#[derive(Debug, Default)]
pub struct Queue {
    running: Option<Vec<Option<String>>>,
    pending: Option<Vec<Option<String>>>,
}

impl Queue {
    pub fn read(answer: &Value) -> Self {
        Self {
            running: jobs(answer, "queue_running"),
            pending: jobs(answer, "queue_pending"),
        }
    }

    /// How many jobs it has, waiting or running; one of its lists that can't be read has none.
    pub fn len(&self) -> usize {
        let count = |jobs: &Option<Vec<_>>| jobs.as_ref().map_or(0, Vec::len);
        count(&self.running) + count(&self.pending)
    }

    pub fn is_running(&self, id: &str) -> bool {
        position(self.running.as_ref(), id).is_some()
    }

    /// How many jobs go before job `id`, if it waits.
    pub fn ahead_of(&self, id: &str) -> Option<usize> {
        let at = position(self.pending.as_ref(), id)?;
        Some(at + self.running.as_ref().map_or(0, Vec::len))
    }

    /// Whether each list could be read, with every job's id: only then is a job in neither
    /// known not to be there.
    pub fn is_whole(&self) -> bool {
        [&self.running, &self.pending].into_iter().all(|jobs| {
            jobs.as_ref()
                .is_some_and(|jobs| jobs.iter().all(Option::is_some))
        })
    }
}

fn position(jobs: Option<&Vec<Option<String>>>, id: &str) -> Option<usize> {
    jobs?.iter().position(|job| job.as_deref() == Some(id))
}

/// The ids of the jobs in one of the queue's lists; none for the list when it isn't there or
/// isn't one, and for a job without an id.
fn jobs(answer: &Value, list: &str) -> Option<Vec<Option<String>>> {
    let Some(jobs) = answer.get(list).and_then(Value::as_array) else {
        note(PROGRAM, &format!("its queue has no list {list}"));
        return None;
    };
    // a job is [number, id, workflow, extra data, the nodes with results]
    let id = |job: &Value| {
        let id = known(PROGRAM, "a queued job's id", job.get(1));
        if id.is_none() {
            note(PROGRAM, "a queued job has no id");
        }
        id
    };
    Some(jobs.iter().map(id).collect())
}

/// How a job ended, as its history says.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Outcome {
    Success,
    Error,
    /// a word Nektar doesn't know
    Unknown(String),
}

/// A job that has ended (`GET /history/{id}`).
#[derive(Debug)]
pub struct Ended {
    /// none when the history doesn't say
    pub outcome: Option<Outcome>,
    /// where it failed, when it did and the history says
    pub failure: Option<Failure>,
    /// the pictures each node reported, by the node's id; none when the history has no outputs
    pub pictures: Option<Pictures>,
}

/// Each node's pictures, in the order ComfyUI reports the nodes.
pub type Pictures = Vec<(String, Vec<Picture>)>;

/// A picture as ComfyUI names it: `/view` is asked for it by all three.
#[derive(Clone, Debug, Default, PartialEq, Eq, Deserialize)]
pub struct Picture {
    #[serde(default)]
    pub filename: String,
    #[serde(default)]
    pub subfolder: String,
    /// which of ComfyUI's folders it is in: `output` when it was saved, `temp` for a preview
    #[serde(default, rename = "type")]
    pub folder: String,
}

/// Where a job failed, and why.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Failure {
    pub node_id: Option<String>,
    pub node_type: Option<String>,
    pub message: Option<String>,
}

impl Ended {
    /// Job `id` in the answer; none when it isn't there, as while it waits or runs.
    pub fn read(answer: &Value, id: &str) -> Option<Self> {
        if !answer.is_object() {
            note(PROGRAM, "a job's history isn't an object");
        }
        let job = answer.get(id)?;
        let part = |path: &str| job.pointer(path);
        let word = known::<String>(PROGRAM, "a job's status_str", part("/status/status_str"));
        let outcome = word.map(|word| match word.as_str() {
            "success" => Outcome::Success,
            "error" => Outcome::Error,
            _ => {
                note(PROGRAM, &format!("a job's status is {}", quoted(&word)));
                Outcome::Unknown(word)
            }
        });
        let messages = known::<Vec<Value>>(PROGRAM, "a job's messages", part("/status/messages"));
        let outputs = known::<Map<String, Value>>(PROGRAM, "a job's outputs", job.get("outputs"));
        if outputs.is_none() {
            note(PROGRAM, "a job's history has no outputs");
        }
        Some(Self {
            outcome,
            failure: messages.and_then(|messages| failure(&messages)),
            pictures: outputs.map(|outputs| outputs.iter().map(pictures).collect()),
        })
    }

    /// What of how it ended Nektar couldn't read, as sentences for the error that it made no
    /// picture; empty when all of it could be.
    pub fn unread(&self) -> String {
        let mut said = String::new();
        if let Some(Outcome::Unknown(word)) = &self.outcome {
            let word = quoted(word);
            said.push_str(&format!(
                " Its status was {word}, which Nektar doesn't know."
            ));
        }
        if self.pictures.is_none() {
            said.push_str(" Its history had no outputs that Nektar can read.");
        }
        said
    }
}

/// The error among a job's messages, each a name and what it says.
fn failure(messages: &[Value]) -> Option<Failure> {
    let error = messages.iter().find(|m| m[0] == "execution_error")?;
    let part = |key: &str| known(PROGRAM, &format!("an error's {key}"), error[1].get(key));
    Some(Failure {
        node_id: part("node_id"),
        node_type: part("node_type"),
        message: part("exception_message"),
    })
}

/// The pictures a node reported. Nodes report other things too, which are passed over.
fn pictures((node, output): (&String, &Value)) -> (String, Vec<Picture>) {
    let images = known::<Vec<Value>>(PROGRAM, "a node's images", output.get("images"));
    let pictures = images
        .iter()
        .flatten()
        .filter_map(|image| known(PROGRAM, "a node's picture", Some(image)))
        .collect();
    (node.clone(), pictures)
}

/// The memory PyTorch holds on all of ComfyUI's devices, in bytes, by `GET /system_stats`; none
/// when the answer doesn't say it of each.
pub fn gpu_bytes(answer: &Value) -> Option<u64> {
    #[derive(Deserialize)]
    struct Device {
        torch_vram_total: u64,
    }
    let devices = known::<Vec<Device>>(PROGRAM, "its list of devices", answer.get("devices"));
    if devices.is_none() {
        note(
            PROGRAM,
            "its /system_stats doesn't say what its devices hold",
        );
    }
    Some(devices?.iter().map(|device| device.torch_vram_total).sum())
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn a_job_is_found_in_the_queue() {
        let job = |id: &str| json!([1, id, {}, {"client_id": "x"}, ["9"]]);
        let queue = Queue::read(&json!({
            "queue_running": [job("a")], "queue_pending": [job("b"), job("c")], "more": 1}));
        assert!(queue.is_running("a") && !queue.is_running("b"));
        assert_eq!((queue.ahead_of("c"), queue.ahead_of("a")), (Some(2), None));
        assert_eq!(queue.len(), 3);
        assert!(queue.is_whole());
    }

    #[test]
    fn a_queue_in_another_shape_keeps_what_can_be_read() {
        let queue = Queue::read(&json!({"queue_pending": [{"id": "a"}, [2, "b"]]}));
        assert_eq!(queue.ahead_of("b"), Some(1));
        assert!(!queue.is_running("b"));
        // a job without an id still has the GPU
        assert_eq!(queue.len(), 2);
        assert!(!queue.is_whole());

        for odd in [json!({"error": "no"}), json!([]), json!("busy")] {
            let queue = Queue::read(&odd);
            assert_eq!(queue.len(), 0, "{odd}");
            assert!(!queue.is_whole(), "{odd}");
        }
        assert!(Queue::read(&json!({"queue_running": [], "queue_pending": []})).is_whole());
    }

    #[test]
    fn a_job_s_history_says_how_it_ended() {
        let read = |job: Value| Ended::read(&json!({"job": job}), "job").unwrap();
        let picture = json!({"filename": "a.png", "subfolder": "x", "type": "output"});
        let job = read(json!({
            "status": {"status_str": "success", "completed": true, "messages": []},
            "outputs": {"9": {"images": [picture, 3], "animated": [true]}, "10": {"text": ["a"]}},
        }));
        assert_eq!(job.outcome, Some(Outcome::Success));
        assert_eq!(job.unread(), "");
        let pictures = job.pictures.unwrap();
        assert_eq!(pictures[0].0, "9");
        let named = Picture {
            filename: "a.png".into(),
            subfolder: "x".into(),
            folder: "output".into(),
        };
        assert_eq!(pictures[0].1, [named]);
        assert_eq!(pictures[1], ("10".to_owned(), Vec::new()));

        let job = read(json!({"status": {"status_str": "error", "messages": [
            ["execution_start", {}],
            ["execution_error", {"node_id": 3, "node_type": "KSampler"}]]}, "outputs": {}}));
        assert_eq!(job.outcome, Some(Outcome::Error));
        let failure = job.failure.unwrap();
        assert_eq!(failure.node_type.as_deref(), Some("KSampler"));
        assert_eq!((failure.node_id, failure.message), (None, None));

        let job = read(json!({"status": {"status_str": "partial"}}));
        assert_eq!(
            job.unread(),
            " Its status was \"partial\", which Nektar doesn't know. Its history had no outputs \
             that Nektar can read."
        );
        // an older ComfyUI may keep no status
        let job = read(json!({"status": null, "outputs": {}}));
        assert_eq!((job.unread(), job.outcome), (String::new(), None));
        assert!(Ended::read(&json!({}), "job").is_none());
    }

    #[test]
    fn what_the_devices_hold_is_added_up_when_each_says() {
        let stats = |devices: Value| gpu_bytes(&json!({"system": {}, "devices": devices}));
        let device = json!({"name": "cuda:0", "torch_vram_total": 3});
        assert_eq!(stats(json!([device, device])), Some(6));
        assert_eq!(stats(json!([])), Some(0));
        assert_eq!(stats(json!([device, {"name": "cpu"}])), None);
        assert_eq!(gpu_bytes(&json!({})), None);
    }
}
