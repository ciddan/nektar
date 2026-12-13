//! The nodes tool: what ComfyUI's nodes are, as ComfyUI's `/object_info` says, searched or one
//! by one (comfy/nodes.rs).

use std::sync::Arc;

use serde_json::Value;

use super::Call;
use crate::App;
use crate::comfy::nodes;

/// Answers a call of the nodes tool: a search, or one node in full.
pub(super) async fn comfy_nodes(app: &Arc<App>, call: &Call, base: &str) -> String {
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
        Err(why) => return format!("Error: ComfyUI didn't say what its nodes are: {why}"),
    };
    if node.is_empty() {
        nodes::search(&info, search)
    } else {
        nodes::describe(&info, node).unwrap_or_else(|why| format!("Error: {why}"))
    }
}
