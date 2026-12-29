//! The nodes tool: what ComfyUI's nodes are, as ComfyUI's `/object_info` says, searched or one
//! by one (comfy/nodes.rs).

use std::sync::Arc;

use serde_json::Value;

use super::Call;
use super::outcome::{Failure, Outcome};
use crate::App;
use crate::comfy::nodes;

/// Answers a call of the nodes tool: a search, or one node in full.
pub(super) async fn comfy_nodes(app: &Arc<App>, call: &Call, base: &str) -> Outcome {
    let args: Value = serde_json::from_str(if call.args.is_empty() {
        "{}"
    } else {
        &call.args
    })
    .unwrap_or(Value::Null);
    let node = args["node"].as_str().unwrap_or_default().trim();
    let search = args["search"].as_str().unwrap_or_default().trim();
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
