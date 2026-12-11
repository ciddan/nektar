//! The steps of a reply: what the model did on the way to its answer, each kept on the reply
//! (`steps`) as the page shows it. The page's side of them is `Step` in `convs.svelte.ts`.
//!
//! A step is written here as it is made and as it goes on. One read back from a saved reply is
//! read as JSON, by the fields it has: a reply saved by an older Nektar may have fewer.

use serde::Serialize;
use serde_json::{Map, Value};

/// A step of a reply, of any kind.
pub trait Step: Serialize {}

impl Step for WebStep {}
impl Step for RunStep {}
impl Step for ReadStep {}
impl Step for ImageStep {}

/// How far a step is.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum State {
    /// begun
    Run,
    /// a workflow's job, waiting in ComfyUI's queue
    Queued,
    /// a workflow's job, on a node
    Running,
    Ok,
    Err,
    /// the user stopped the turn while a workflow ran
    Stopped,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum WebKind {
    Search,
    Open,
}

/// A web search, or a page of the web read.
#[derive(Serialize)]
pub struct WebStep {
    pub kind: WebKind,
    /// what was searched for
    pub q: String,
    /// the page opened
    pub url: String,
    /// the page's title
    #[serde(skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    pub state: State,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub err: Option<String>,
    /// what it found, as numbers of the reply's `sources`, from 1
    pub results: Vec<usize>,
}

/// Code the model ran in the sandbox.
#[derive(Serialize)]
#[serde(tag = "kind", rename = "run")]
pub struct RunStep {
    pub language: &'static str,
    pub code: String,
    pub state: State,
    /// why the sandbox couldn't run it
    #[serde(skip_serializing_if = "Option::is_none")]
    pub err: Option<String>,
    #[serde(flatten)]
    pub ran: Option<Ran>,
}

/// What code that ran gave.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Ran {
    pub exit: Option<i32>,
    /// stopped at the time limit
    pub timed_out: bool,
    pub stdout: String,
    pub stderr: String,
    /// the files it wrote, by name, which the reply's `files` has
    pub files: Vec<String>,
    pub notes: Vec<String>,
}

/// A text file of a loaded skill that the model read.
#[derive(Serialize)]
#[serde(tag = "kind", rename = "read")]
pub struct ReadStep {
    pub skill: String,
    pub file: String,
    pub state: State,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub err: Option<String>,
    /// how long the file's text is, in characters
    #[serde(skip_serializing_if = "Option::is_none")]
    pub chars: Option<usize>,
}

/// Pictures the model made with a ComfyUI workflow a loaded skill carries.
#[derive(Serialize)]
#[serde(tag = "kind", rename = "image")]
pub struct ImageStep {
    pub skill: String,
    pub file: String,
    /// the slots as the model sent them; once ComfyUI has the job, as they were set, seed
    /// included
    pub slots: Map<String, Value>,
    pub state: State,
    /// jobs ahead of it in ComfyUI's queue
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ahead: Option<usize>,
    /// while it runs, the node it is on
    #[serde(skip_serializing_if = "Option::is_none")]
    pub node: Option<String>,
    /// that node's steps: so many done, of so many
    #[serde(skip_serializing_if = "Option::is_none")]
    pub progress: Option<[u64; 2]>,
    /// when ComfyUI was given the job, in milliseconds
    #[serde(skip_serializing_if = "Option::is_none")]
    pub started: Option<i64>,
    /// how long it took from then, to a tenth
    #[serde(skip_serializing_if = "Option::is_none")]
    pub seconds: Option<f64>,
    /// the pictures' hashes, which the reply's `files` has
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pictures: Option<Vec<String>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub err: Option<String>,
}

impl ImageStep {
    /// Takes off what only holds while the job runs.
    pub fn no_longer_running(&mut self) {
        (self.ahead, self.node, self.progress) = (None, None, None);
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn kept(step: &impl Step) -> Value {
        serde_json::to_value(step).unwrap()
    }

    #[test]
    fn a_web_step_is_kept_as_the_page_reads_it() {
        let mut step = WebStep {
            kind: WebKind::Search,
            q: "hummingbirds".into(),
            url: String::new(),
            title: None,
            state: State::Run,
            err: None,
            results: Vec::new(),
        };
        assert_eq!(
            kept(&step),
            json!({"kind": "search", "q": "hummingbirds", "url": "", "state": "run", "results": []})
        );
        step.kind = WebKind::Open;
        step.title = Some("Birds".into());
        step.state = State::Err;
        step.err = Some("no answer".into());
        step.results = vec![2];
        assert_eq!(
            kept(&step),
            json!({"kind": "open", "q": "hummingbirds", "url": "", "title": "Birds",
                   "state": "err", "err": "no answer", "results": [2]})
        );
    }

    #[test]
    fn a_run_step_has_what_the_run_gave_once_it_ran() {
        let mut step = RunStep {
            language: "python",
            code: "print(1)".into(),
            state: State::Run,
            err: None,
            ran: None,
        };
        assert_eq!(
            kept(&step),
            json!({"kind": "run", "language": "python", "code": "print(1)", "state": "run"})
        );
        step.state = State::Err;
        step.ran = Some(Ran {
            exit: None,
            timed_out: true,
            stdout: "1\n".into(),
            stderr: String::new(),
            files: vec!["a.txt".into()],
            notes: Vec::new(),
        });
        assert_eq!(
            kept(&step),
            json!({"kind": "run", "language": "python", "code": "print(1)", "state": "err",
                   "exit": null, "timedOut": true, "stdout": "1\n", "stderr": "",
                   "files": ["a.txt"], "notes": []})
        );
    }

    #[test]
    fn a_read_step_says_how_long_the_file_is() {
        let step = ReadStep {
            skill: "Charts".into(),
            file: "notes.md".into(),
            state: State::Ok,
            err: None,
            chars: Some(120),
        };
        assert_eq!(
            kept(&step),
            json!({"kind": "read", "skill": "Charts", "file": "notes.md", "state": "ok",
                   "chars": 120})
        );
    }

    #[test]
    fn an_image_step_has_only_what_holds_now() {
        let mut step = ImageStep {
            skill: "Portraits".into(),
            file: "portrait.json".into(),
            slots: Map::from_iter([("prompt".to_owned(), json!("a fox"))]),
            state: State::Run,
            ahead: None,
            node: None,
            progress: None,
            started: None,
            seconds: None,
            pictures: None,
            err: None,
        };
        assert_eq!(
            kept(&step),
            json!({"kind": "image", "skill": "Portraits", "file": "portrait.json",
                   "slots": {"prompt": "a fox"}, "state": "run"})
        );
        step.state = State::Running;
        step.started = Some(5);
        step.node = Some("KSampler".into());
        step.progress = Some([3, 20]);
        assert_eq!(
            kept(&step),
            json!({"kind": "image", "skill": "Portraits", "file": "portrait.json",
                   "slots": {"prompt": "a fox"}, "state": "running", "started": 5,
                   "node": "KSampler", "progress": [3, 20]})
        );
        (step.node, step.progress) = (None, None);
        step.state = State::Ok;
        step.pictures = Some(vec!["abc".into()]);
        step.seconds = Some(1.5);
        assert_eq!(
            kept(&step),
            json!({"kind": "image", "skill": "Portraits", "file": "portrait.json",
                   "slots": {"prompt": "a fox"}, "state": "ok", "started": 5,
                   "pictures": ["abc"], "seconds": 1.5})
        );
    }
}
