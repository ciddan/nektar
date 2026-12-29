//! A run of a workflow, from when ComfyUI is given it until it ends: what its queue and its
//! websocket say of it, put together as one string of news. Whoever started the run shows them
//! where it shows them: a chat's reply, a job in the background, another app.

use std::pin::Pin;
use std::time::Duration;

use serde_json::{Map, Value};
use tokio::sync::mpsc::{UnboundedReceiver, unbounded_channel};

use super::client::{Comfy, JobState, Made};
use super::progress::{Following, KJ_PREVIEW_NODE, PreviewFrom, Progress};
use super::workflow::node_name;

/// A run ComfyUI was given.
pub struct Run {
    /// ComfyUI's address
    base: String,
    /// the job's id there
    pub id: String,
    graph: Map<String, Value>,
    /// how long it may take
    limit: Duration,
    /// what ComfyUI's websocket says as it runs, while that is open
    following: Option<Following>,
}

/// What is new of a run.
#[derive(Debug, PartialEq)]
pub enum News {
    /// it waits in ComfyUI's queue, behind so many
    Queued { ahead: usize },
    /// it runs
    Running,
    /// it runs, and began on the node of this title
    Node(String),
    /// it runs, and its node has done so many steps of so many
    Steps([u64; 2]),
    /// the picture as it is so far, as a data URL
    Preview(String),
    /// it is over: the pictures it made, or why there are none. Nothing comes after this
    Ended(Result<Vec<Made>, String>),
}

/// A run's news, as they come.
pub struct Follower<'a> {
    waiting: Pin<Box<dyn Future<Output = Result<Vec<Made>, String>> + Send + 'a>>,
    states: UnboundedReceiver<JobState>,
    following: Option<Following>,
    id: &'a str,
    graph: &'a Map<String, Value>,
    previews: PreviewFrom,
    /// the websocket named a node of it: it runs
    began: bool,
}

impl Comfy {
    /// Gives ComfyUI the workflow `graph` to run, for at most `limit`, as `client`: a name of the
    /// run's own, by which its websocket tells of it. `previews` as [`Comfy::submit`] has it.
    pub async fn start(
        &self,
        base: &str,
        graph: Map<String, Value>,
        client: &str,
        previews: Option<String>,
        limit: Duration,
    ) -> Result<Run, String> {
        // open before the run is queued, so nothing is missed; without it, all that is known of
        // the run is whether it is queued, runs or is done
        let following = match self.follow(base, client).await {
            Ok(following) => Some(following),
            Err(why) => {
                tracing::warn!("following the picture's progress: {why}");
                None
            }
        };
        let id = self.submit(base, &graph, client, previews).await?;
        Ok(Run {
            base: base.to_owned(),
            id,
            graph,
            limit,
            following,
        })
    }

    /// The news of `run` until it ends. Its websocket is closed when this goes.
    pub fn news<'a>(&'a self, run: &'a mut Run) -> Follower<'a> {
        let following = run.following.take();
        let run = &*run;
        let (tx, states) = unbounded_channel();
        let waiting = self.wait(&run.base, &run.id, &run.graph, run.limit, move |state| {
            let _ = tx.send(state.clone());
        });
        Follower {
            waiting: Box::pin(waiting),
            states,
            following,
            id: &run.id,
            graph: &run.graph,
            previews: previews_from(&run.graph),
            began: false,
        }
    }

    /// Takes a run off ComfyUI's queue, or interrupts it.
    pub async fn stop(&self, run: &Run) {
        self.cancel(&run.base, &run.id).await;
    }
}

impl Follower<'_> {
    /// What is new next. One that isn't waited for to its end loses nothing.
    pub async fn next(&mut self) -> News {
        loop {
            tokio::select! {
                // where the run was is told before its end
                biased;
                Some(state) = self.states.recv() => match state {
                    // (the websocket said it is running: a poll from before can't say otherwise)
                    JobState::Queued { .. } if self.began => {}
                    JobState::Queued { ahead } => return News::Queued { ahead },
                    _ => return News::Running,
                },
                made = &mut self.waiting => return News::Ended(made),
                (job, progress) = next_progress(&mut self.following) => {
                    if job != self.id {
                        continue;
                    }
                    match progress {
                        Progress::Node(node) => {
                            self.began = true;
                            return News::Node(node_name(self.graph, &node));
                        }
                        Progress::Steps { done, of } => return News::Steps([done, of]),
                        Progress::Preview(preview) if preview.from == self.previews => {
                            return News::Preview(format!(
                                "data:{};base64,{}",
                                preview.mime, preview.data
                            ));
                        }
                        Progress::Preview(_) => {}
                    }
                }
            }
        }
    }
}

/// Where the previews of a run of `graph` are taken from: KJNodes' Model Preview Override where
/// the workflow has it, which stops ComfyUI's own while it samples; else ComfyUI.
fn previews_from(graph: &Map<String, Value>) -> PreviewFrom {
    if graph
        .values()
        .any(|node| node["class_type"] == KJ_PREVIEW_NODE)
    {
        PreviewFrom::Kj
    } else {
        PreviewFrom::Comfy
    }
}

/// What ComfyUI's websocket says next, if it is open; never, once it has closed.
async fn next_progress(following: &mut Option<Following>) -> (String, Progress) {
    if let Some(open) = following {
        if let Some(event) = open.next().await {
            return event;
        }
        *following = None;
    }
    std::future::pending().await
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn a_workflow_with_kjnodes_preview_node_has_its_previews_and_another_comfyui_s() {
        let graph = |nodes: Value| nodes.as_object().unwrap().clone();
        let kj = graph(json!({
            "3": {"class_type": "KSampler", "inputs": {}},
            "12": {"class_type": "ModelPreviewOverrideKJ", "inputs": {}},
        }));
        assert_eq!(previews_from(&kj), PreviewFrom::Kj);
        let plain = graph(json!({"3": {"class_type": "KSampler", "inputs": {}}}));
        assert_eq!(previews_from(&plain), PreviewFrom::Comfy);
    }
}
