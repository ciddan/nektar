//! ComfyUI workflows that a skill carries, and running them. The model never writes or edits a
//! workflow: it names a skill's workflow file and gives values for its slots, and Nektar sets
//! those values in a copy of the graph (workflow.rs, and lora.rs for a slot that is a list of
//! LoRAs). The graph is then queued with ComfyUI (client.rs) and waited for (wait.rs), while its
//! websocket tells what the job is doing (progress.rs). Before a chat's model takes the GPU,
//! ComfyUI is asked what it has there (room.rs).

pub mod answers;
mod client;
mod lora;
mod lora_manager;
pub mod nodes;
mod progress;
mod room;
mod wait;
mod workflow;

pub use self::client::{Comfy, JobState, Made};
pub(crate) use self::lora::alike;
pub use self::lora::{
    LoraInfo, NO_BASE_MODEL, Others, allow_loras, base_models, installed_loras, other_loras,
    search_names, wanted_loras,
};
pub use self::progress::{Following, KJ_PREVIEW_NODE, PreviewFrom, Progress};
pub use self::room::POLL as COMFY_POLL;
pub use self::workflow::{Filled, Kind, Workflow, kind_text, node_name, recognize};
