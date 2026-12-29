//! The nodes tool: what ComfyUI's nodes are, as ComfyUI's `/object_info` says, searched or one
//! by one (comfy/nodes.rs).

use serde::Deserialize;
use serde_json::{Value, json};

use super::args::text;
use super::family::{Family, Stopping, no_tool, tools};
use super::outcome::{Failure, Outcome};
use super::shared::{Calling, Given, Shared};
use crate::comfy::nodes;
use crate::store::Message;
use crate::turns::answer::Stopped;

/// The tool the model reads what ComfyUI's nodes are with: a search, or one node's inputs.
pub const NODES_TOOL: &str = "comfy_nodes";

tools! {
    pub(super) enum Tool {
        LookUp = NODES_TOOL,
    }
}

/// ComfyUI's nodes in an answer, where ComfyUI is set.
pub(super) struct Nodes {
    /// how many more rounds looking them up gives the answer
    rounds: usize,
}

impl Family for Nodes {
    type Tool = Tool;

    async fn of(given: &Given<'_>, shared: &mut Shared) -> Option<Self> {
        shared.comfy.as_ref()?;
        Some(Nodes {
            rounds: given.limits.rounds.nodes,
        })
    }

    fn system(&self, _shared: &Shared) -> Option<String> {
        None
    }

    fn keeps_steps(&self) -> bool {
        false
    }

    /// With the skills' tools or the sandbox's, which a workflow is made or read with. An answer
    /// that has neither has no tools for this one to join.
    fn offers(&self, Tool::LookUp: Tool, shared: &Shared) -> bool {
        shared.skills || shared.workflows || shared.offered.code
    }

    fn definition(&self, Tool::LookUp: Tool, _shared: &Shared) -> Value {
        nodes_tool()
    }

    fn rounds(&self, tool: Tool, shared: &Shared) -> usize {
        if self.offers(tool, shared) {
            self.rounds
        } else {
            0
        }
    }

    fn stopping(Tool::LookUp: Tool) -> Stopping {
        Stopping::Dropped
    }

    async fn call(&mut self, Tool::LookUp: Tool, at: Calling<'_>) -> Result<Outcome, Stopped> {
        Ok(comfy_nodes(at).await)
    }

    fn steered(&mut self, _ended: &Message) {}
}

/// The tool that answers what ComfyUI's nodes are, from ComfyUI itself (comfy/nodes.rs).
fn nodes_tool() -> Value {
    json!({
        "type": "function",
        "function": {
            "name": NODES_TOOL,
            "description": "Look up the nodes installed in the user's ComfyUI, as ComfyUI \
                            describes them. With search: the nodes whose name, category or \
                            package (a custom node's repository) have every word, a line each. \
                            With node, a class name: that node's inputs, each with its type, \
                            choices, range, step, default and tooltip, and its outputs. Use it \
                            to see what a node takes, whether a custom node is installed, or \
                            what an input of a workflow's node can be set to.",
            "parameters": {
                "type": "object",
                "properties": {
                    "search": {"type": "string", "description": "words of a node's name, category or package; none lists the categories"},
                    "node": {"type": "string", "description": "a node's class name, as \"KSampler\""},
                },
            },
        },
    })
}

/// What a call of the nodes tool gives: a node, or a search.
#[derive(Default, Deserialize)]
#[serde(default)]
struct NodesArgs {
    #[serde(deserialize_with = "text")]
    node: String,
    #[serde(deserialize_with = "text")]
    search: String,
}

/// Answers a call of the nodes tool: a search, or one node in full.
async fn comfy_nodes(at: Calling<'_>) -> Outcome {
    let (app, call, shared) = (at.app, at.call, at.shared);
    let Some(base) = &shared.comfy else {
        return no_tool(&call.name);
    };
    let asked: NodesArgs = at.args.read();
    let (node, search) = (asked.node.as_str(), asked.search.as_str());
    let info = match app.comfy.object_info(base).await {
        Ok(info) => info,
        Err(why) => {
            let why = format!("ComfyUI didn't say what its nodes are: {why}");
            return Failure::from(why).into();
        }
    };
    if node.is_empty() {
        nodes::search(&info, search).into()
    } else {
        nodes::describe(&info, node).map_or_else(|why| Failure::from(why).into(), Outcome::from)
    }
}
