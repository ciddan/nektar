//! The pictures the skills' ComfyUI workflows make: `generate_image`, which runs one (image.rs), and
//! `find_loras`, which searches the LoRAs it may take (loras.rs).

use serde_json::{Value, json};

use super::code;
use super::family::{Family, Stopping, tools};
use super::image::{self, ImageArgs, ImageRuns};
use super::loras::{self, LORAS_TOOL, loras_tool, with_lora_notes};
use super::outcome::Outcome;
use super::shared::{Calling, Given, Shared};
use crate::store::Message;
use crate::turns::answer::Stopped;

/// The tool that runs a loaded skill's ComfyUI workflow.
pub const IMAGE_TOOL: &str = "generate_image";

tools! {
    pub(super) enum Tool {
        Make = IMAGE_TOOL,
        Loras = LORAS_TOOL,
    }
}

/// The skills' workflows in an answer, where ComfyUI is set.
pub(super) struct Making {
    images: ImageRuns,
    /// how many more rounds searching LoRAs gives the answer
    lora_rounds: usize,
}

impl Family for Making {
    type Tool = Tool;

    async fn of(given: &Given<'_>, shared: &mut Shared) -> Option<Self> {
        shared.comfy.as_ref()?;
        Some(Making {
            images: ImageRuns {
                runs: 0,
                limits: given.limits.images,
                background: given.app.comfy_side_by_side(),
                settings: given.settings.clone(),
                looking: given.looking,
            },
            lora_rounds: given.limits.rounds.loras,
        })
    }

    fn system(&self, _shared: &Shared) -> Option<String> {
        None
    }

    fn keeps_steps(&self) -> bool {
        false
    }

    fn offers(&self, tool: Tool, shared: &Shared) -> bool {
        match tool {
            Tool::Make | Tool::Loras => shared.workflows,
        }
    }

    /// A workflow is asked for though no skill carries one: the call says which skill isn't
    /// loaded.
    fn answers_unoffered(&self, tool: Tool, _shared: &Shared) -> bool {
        match tool {
            Tool::Make => true,
            Tool::Loras => false,
        }
    }

    fn definition(&self, tool: Tool, _shared: &Shared) -> Value {
        match tool {
            Tool::Make => image_tool(self.images.background, self.images.limits.runs),
            Tool::Loras => loras_tool(),
        }
    }

    fn rounds(&self, tool: Tool, shared: &Shared) -> usize {
        match tool {
            Tool::Make | Tool::Loras if !shared.workflows => 0,
            Tool::Make => self.images.limits.runs,
            Tool::Loras => self.lora_rounds,
        }
    }

    fn stopping(tool: Tool) -> Stopping {
        match tool {
            // it stops ComfyUI's job itself
            Tool::Make => Stopping::Finishes,
            Tool::Loras => Stopping::Dropped,
        }
    }

    async fn call(&mut self, tool: Tool, at: Calling<'_>) -> Result<Outcome, Stopped> {
        match tool {
            Tool::Make => self.make(at).await,
            Tool::Loras => Ok(loras::find_loras(at).await),
        }
    }

    fn steered(&mut self, _ended: &Message) {}
}

impl Making {
    /// Runs a skill's workflow; the pictures it makes are there for the code that runs after it,
    /// and shown to the model when the round is over.
    async fn make(&mut self, mut at: Calling<'_>) -> Result<Outcome, Stopped> {
        let asked: ImageArgs = at.args.read();
        let (mut answer, made) = image::generate_image(&mut at, &asked, &mut self.images).await?;
        let (app, reply, shared) = (at.app, at.reply, at.shared);
        let switched_on = image::loras_switched_on(&asked.slots);
        answer = with_lora_notes(app, answer, &switched_on, shared.read.as_deref()).await;
        if let Some(coding) = &mut shared.coding
            && let Some(given) = code::give_pictures(app, reply, coding, &made)
        {
            answer = answer.and(&format!("\n\n{given}"));
        }
        shared.showing.made.extend(made);
        Ok(answer)
    }
}

/// The tool that runs a loaded skill's ComfyUI workflow. Its shape never changes with the skills
/// loaded: a tool list that changed partway through a turn would have the model read its whole
/// prompt again. It changes with how ComfyUI shares the GPU: side by side, the pictures are made
/// in the background unless the model waits for them; handing the GPU over, a call always waits.
fn image_tool(background: bool, most: usize) -> Value {
    const WORKFLOW: &str = "Make pictures with ComfyUI, by running a workflow that a skill you \
                            have loaded carries: its list of files says which files are \
                            workflows, and what each slot takes. Give values only for the slots \
                            you mean to set: the others keep the workflow's own. A seed of -1 \
                            picks a random one. A slot that takes a picture takes one from this \
                            chat by its label, as \"picture 3f9a2c\": the user's, or one you \
                            made; a PNG, JPEG or WebP your code wrote to /work/scratch, by its \
                            path, as \"/work/scratch/crop.png\", which the user isn't given; or \
                            one it wrote to /work/out, by its file name.";
    let mut properties = json!({
        "skill": {"type": "string", "description": "the skill's name"},
        "file": {"type": "string", "description": "the workflow file's name"},
        "slots": {
            "type": "object",
            "description": "a value for each slot to set, by the slot's name",
        },
    });
    let runs = if most == 1 {
        "You may run a workflow once in one answer.".to_owned()
    } else {
        format!("You may run workflows up to {most} times in one answer.")
    };
    let description = if background {
        properties["wait"] = json!({
            "type": "boolean",
            "description": "true: this reply waits for the pictures, only to go on from them",
        });
        format!(
            "{WORKFLOW} {runs} ComfyUI makes them in the background while the chat goes on: the call \
             answers at once, and you finish this reply without them. Later, when they are \
             done, Nektar shows them to the user under this reply, and sends you a message of \
             its own with them, their labels and seed: you answer it as a new turn, and that's \
             when you see them and say how they came out. So you needn't wait to show them, and \
             don't describe them before then. Make several in the same round, as \
             parallel calls. Set wait only when this reply can't go on without them: to make \
             the next picture from one of them, or to hand one to another workflow."
        )
    } else {
        format!(
            "{WORKFLOW} {runs} The call waits for them: they are shown to the user in your \
             reply, and you are told their labels, seed and size."
        )
    };
    json!({
        "type": "function",
        "function": {
            "name": IMAGE_TOOL,
            "description": description,
            "parameters": {
                "type": "object",
                "properties": properties,
                "required": ["skill", "file"],
            },
        },
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pictures_side_by_side_are_offered_in_the_background_and_handed_over_always_wait() {
        let side_by_side = image_tool(true, 4);
        let function = &side_by_side["function"];
        let description = function["description"].as_str().unwrap();
        assert!(
            description.contains("ComfyUI makes them in the background"),
            "{description}"
        );
        assert!(description.contains("Set wait only when"), "{description}");
        assert_eq!(
            function["parameters"]["properties"]["wait"]["type"],
            "boolean"
        );

        assert!(
            description.contains("You may run workflows up to 4 times in one answer."),
            "{description}"
        );

        let handed_over = image_tool(false, 4);
        let function = &handed_over["function"];
        let description = function["description"].as_str().unwrap();
        assert!(description.ends_with("The call waits for them: they are shown to the user in your reply, and you are told their labels, seed and size."), "{description}");
        assert!(!description.contains("background"), "{description}");
        assert_eq!(function["parameters"]["properties"]["wait"], Value::Null);
        // what both make pictures with is described the same
        let start =
            |tool: &Value| tool["function"]["description"].as_str().unwrap()[..200].to_owned();
        assert_eq!(start(&side_by_side), start(&handed_over));
    }
}
