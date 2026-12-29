//! What an answer may train LoRAs with, when RunPod is set up, and its tools as the model is told
//! of them.

use serde_json::{Value, json};

use super::{
    SAMPLES_TOOL, SAVE_TOOL, STATUS_TOOL, STOP_TOOL, TRAIN_TOOL, ToldOfPod, at_checkpoint, samples,
    save, training_call,
};
use crate::serve_settings::RunPodLimits;
use crate::store::Message;
use crate::turns::TurnSettings;
use crate::turns::answer::Stopped;
use crate::turns::steps::TrainingAction;
use crate::turns::tools::family::{Family, Stopping, tools};
use crate::turns::tools::outcome::Outcome;
use crate::turns::tools::shared::{Calling, Given, Shared};

tools! {
    pub(in crate::turns::tools) enum Tool {
        Train = TRAIN_TOOL,
        Status = STATUS_TOOL,
        Stop = STOP_TOOL,
        Samples = SAMPLES_TOOL,
        Save = SAVE_TOOL,
    }
}

/// What an answer may train with.
pub(in crate::turns::tools) struct Offer {
    /// the GPUs Settings names, by RunPod's ids
    pub(super) gpus: Vec<String>,
    pub(super) limits: RunPodLimits,
    /// what the reply is written with: the answers to its notes are written with them too
    pub(super) settings: TurnSettings,
    /// the answer is one to a note of Nektar's, which no one asked for: it only looks
    pub(super) looking: bool,
    /// the training the note is of when it tells of a checkpoint: the user may have asked before to
    /// have it stopped there
    pub(super) may_stop: Option<String>,
    /// there is a ComfyUI to save LoRAs in
    pub(super) comfy: bool,
    /// how many more rounds training gives the answer
    rounds: usize,
    /// what a call's answer told the model of the pod, until the reply ends
    pub(super) told_of_pod: Option<ToldOfPod>,
}

impl Family for Offer {
    type Tool = Tool;

    /// When Settings has what renting a pod takes, and there is the sandbox to take the LoRAs'
    /// sets from.
    async fn of(given: &Given<'_>, shared: &mut Shared) -> Option<Self> {
        shared.coding.as_ref()?;
        let offered = crate::runpod::offered_in_chats(given.app)?;
        Some(Offer {
            gpus: offered.gpus,
            limits: offered.limits,
            settings: given.settings.clone(),
            looking: given.looking,
            may_stop: at_checkpoint(given.answered),
            comfy: shared.comfy.is_some(),
            rounds: given.limits.rounds.training,
            told_of_pod: None,
        })
    }

    fn system(&self, _shared: &Shared) -> Option<String> {
        None
    }

    fn keeps_steps(&self) -> bool {
        true
    }

    fn offers(&self, tool: Tool, _shared: &Shared) -> bool {
        match tool {
            Tool::Train | Tool::Status | Tool::Stop | Tool::Samples => true,
            Tool::Save => self.comfy,
        }
    }

    /// Saving a LoRA without a ComfyUI is told so.
    fn answers_unoffered(&self, tool: Tool, _shared: &Shared) -> bool {
        matches!(tool, Tool::Save)
    }

    fn definition(&self, tool: Tool, _shared: &Shared) -> Value {
        match tool {
            Tool::Train => train_tool(self),
            Tool::Status => status_tool(),
            Tool::Stop => stop_tool(),
            Tool::Samples => samples::tool(),
            Tool::Save => save::tool(),
        }
    }

    fn rounds(&self, tool: Tool, _shared: &Shared) -> usize {
        match tool {
            Tool::Train => self.rounds,
            // to look at them in the same rounds
            Tool::Status | Tool::Stop | Tool::Samples | Tool::Save => 0,
        }
    }

    fn stopping(tool: Tool) -> Stopping {
        match tool {
            Tool::Train | Tool::Status | Tool::Stop | Tool::Samples | Tool::Save => {
                Stopping::Finishes
            }
        }
    }

    async fn call(&mut self, tool: Tool, at: Calling<'_>) -> Result<Outcome, Stopped> {
        let action = match tool {
            Tool::Train => TrainingAction::Train,
            Tool::Status => TrainingAction::Status,
            Tool::Stop => TrainingAction::Stop,
            Tool::Save => TrainingAction::Save,
            Tool::Samples => return Ok(samples::training_samples(at).await),
        };
        Ok(training_call(action, at, self).await)
    }

    fn steered(&mut self, ended: &Message) {
        if let Some(told) = &mut self.told_of_pod {
            told.passed_on |= told.is_in(ended);
        }
    }
}

fn train_tool(offer: &Offer) -> Value {
    let overrides = |of: &str| {
        json!({
            "type": "object",
            "description": format!(
                "settings to change in {of}, by their path in config.process[0], as \
                 {{\"train.steps\": 1500, \"train.skip_first_sample\": true}}; only ones the config has"
            ),
        })
    };
    json!({
        "type": "function",
        "function": {
            "name": TRAIN_TOOL,
            "description": "Train LoRAs on a GPU rented from RunPod, with Ostris' AI Toolkit. \
                Each job is a zip in the sandbox with ostris_config.yml, and the pictures \
                with their captions in images/. All jobs of a call are checked first, and what \
                is wrong is answered. Renting costs the user money: the jobs wait on a card in \
                your reply until they approve it, or join the pod that runs already. It answers \
                at once: notes come in the chat later, with the pod's address and password and \
                when a training is over. Nektar fetches the checkpoints and sample pictures \
                itself. Give all the LoRAs of a request in one call.",
            "parameters": {
                "type": "object",
                "properties": {
                    "jobs": {
                        "type": "array",
                        "description": format!("the LoRAs to train, in order, at most {}", offer.limits.trainings_asked),
                        "items": {
                            "type": "object",
                            "properties": {
                                "dataset": {"type": "string", "description": "the zip's path, as /work/out/mira.zip, or /work/in/mira.zip for one the user attached"},
                                "name": {"type": "string", "description": "the LoRA's name; left out, the config's"},
                                "overrides": overrides("this job's config, over those for all"),
                                "keep_optimizer": {"type": "boolean", "description": "true to fetch the optimizer's state too, which takes half as much again as a checkpoint: only when the user asks for it"},
                            },
                            "required": ["dataset"],
                        },
                    },
                    "overrides": overrides("every job's config"),
                    "gpu": {"type": "string", "enum": offer.gpus, "description": "the GPU, when the user asks for one: leave it out otherwise"},
                },
                "required": ["jobs"],
            },
        },
    })
}

fn status_tool() -> Value {
    json!({
        "type": "function",
        "function": {
            "name": STATUS_TOOL,
            "description": "How the LoRA trainings and the pod they run on are doing: steps, time left, \
                cost so far and likely, AI Toolkit's address and password. When the user asks; notes come by \
                themselves. With name, that training alone, with the end of its log if it \
                failed. The user can raise the pod's cap on the card this shows.",
            "parameters": {
                "type": "object",
                "properties": {"name": {"type": "string", "description": "one training's name"}},
            },
        },
    })
}

fn stop_tool() -> Value {
    json!({
        "type": "function",
        "function": {
            "name": STOP_TOOL,
            "description": "Stop a LoRA training, or end the pod. The checkpoints made by then \
                are kept. Only when the user asks for it.",
            "parameters": {
                "type": "object",
                "properties": {
                    "name": {"type": "string", "description": "the training to stop"},
                    "pod": {"type": "boolean", "description": "true to end the pod instead"},
                },
            },
        },
    })
}
