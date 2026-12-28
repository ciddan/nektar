//! `[runpod]`: how nektar rents GPUs to train LoRAs.

use std::ops::RangeInclusive;
use std::path::Path;

use serde_json::Value;

use super::RunPodLimits;
use super::table::{self, Section, Settings, settings};

/// The GPUs tried when the settings name none, by RunPod's ids: 96 GB each, which the training
/// configs are written for.
const GPUS: [&str; 2] = [
    "NVIDIA RTX PRO 6000 Blackwell Server Edition",
    "NVIDIA RTX PRO 6000 Blackwell Workstation Edition",
];
/// How many GPUs may be named, and how long a name may be.
const MAX_GPUS: usize = 20;
const MAX_ID: usize = 100;
/// What a pod may cost before nektar asks, in dollars.
pub const RUNPOD_CAP: RangeInclusive<u32> = 1..=1000;

settings! {
    /// How nektar rents GPUs from RunPod to train LoRAs. Always from its Secure Cloud, which is
    /// therefore not a setting.
    pub struct RunPodSettings {
        /// the id of the user's pod template, which runs AI Toolkit; none: not chosen yet
        template: Option<String> = None;
        /// the GPUs to rent, by RunPod's ids, the first one tried first
        gpus: Vec<String> = GPUS.map(str::to_owned).to_vec();
        // (the models of one base model take some 36 GB)
        /// the pod's own disk, for the models, in GB
        disk_gb: u32 = 80, 50..=1000, "The disk, in GB, must be {}.";
        /// what a pod may cost before nektar asks, in whole dollars
        cap_usd: u32 = 50, RUNPOD_CAP, "The cap, in dollars, must be {}.";
        /// a pod with nothing to train ends after this many minutes
        idle_minutes: u32 = 10, 1..=240, "The idle minutes must be {}.";
        // (what a pod has at once goes on being trained while nektar is off; the volume disk of
        // 20 GB holds what some 18 trainings make)
        /// how many trainings a pod is given at once: the one that runs, and those next in AI
        /// Toolkit's queue; the others wait in nektar's
        at_once: u32 = 10, 1..=100, "The trainings at once must be {}.";
        /// the chat's model may ask to train LoRAs
        in_chats: bool = true;
        /// a chat is told of each checkpoint of the trainings it asked for, and its model answers
        checkpoint_notes: bool = true;
        /// the folder in ComfyUI's LoRAs where trained ones go to begin with; none: right in it
        lora_folder: Option<String> = None;
        ..limits: RunPodLimits;
    }
}

impl RunPodSettings {
    /// The settings the page sent, checked.
    pub fn from_json(json: &Value) -> Result<Self, String> {
        table::from_json(json)
    }
}

impl Section for RunPodSettings {
    const TABLE: &'static str = "runpod";
    const NAMED: bool = true;

    fn check(&self) -> Result<(), String> {
        // it goes in the address of a request
        if let Some(id) = &self.template
            && (id.len() > MAX_ID
                || !id
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_')))
        {
            return Err(format!(
                "{id:?} is not a template's id, which has only letters and digits."
            ));
        }
        if let Some(folder) = &self.lora_folder {
            crate::training::comfy::check_folder(folder)?;
        }
        self.limits.check()?;
        if self.gpus.len() > MAX_GPUS {
            return Err(format!("At most {MAX_GPUS} GPUs can be named."));
        }
        if let Some(gpu) = self.gpus.iter().find(|gpu| gpu.len() > MAX_ID) {
            return Err(format!("{gpu:?} is not a GPU's id: it is too long."));
        }
        self.check_bounds()
    }
}

/// RunPod's settings in the config file at `path`; the defaults while there are none.
pub fn read_runpod(path: &Path) -> Result<RunPodSettings, String> {
    table::read(path)
}

/// Saves RunPod's settings in the config file at `path`, leaving the rest as it is. What is the
/// default isn't written.
pub fn write_runpod(path: &Path, settings: &RunPodSettings) -> Result<(), String> {
    table::write(path, settings)
}
