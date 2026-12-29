//! `view_image`: the model looks at a picture itself, one in the sandbox or one an image search
//! found, for a model that reads pictures. How one is read is in view.rs.

use serde_json::Value;

use super::ImageSearching;
use super::family::{Family, Stopping, tools};
use super::outcome::Outcome;
use super::shared::{Calling, Given, Shared};
use super::view::{self, VIEW_TOOL};
use crate::store::Message;
use crate::turns::answer::Stopped;
use crate::turns::steps::{FoundPicture, Step, steps_of};

tools! {
    pub(super) enum Tool {
        View = VIEW_TOOL,
    }
}

/// The pictures an answer may look at.
pub(super) struct Looking {
    /// Settings' image search
    searching: ImageSearching,
    /// the pictures image searches found earlier in the chat
    found: Vec<FoundPicture>,
}

impl Looking {
    /// The most pictures the model may look at in the answer.
    fn most(&self, shared: &Shared) -> usize {
        let coding = shared.coding.as_ref();
        coding.map_or(self.searching.views, |c| c.sandboxed.limits.views)
    }
}

impl Family for Looking {
    type Tool = Tool;

    /// Where there are pictures to look at: the sandbox has them, or an image search finds them.
    async fn of(given: &Given<'_>, shared: &mut Shared) -> Option<Self> {
        let offered = shared.offered;
        (offered.code || offered.images).then(|| Looking {
            searching: given.image_search,
            found: given.known.iter().flat_map(found_in).collect(),
        })
    }

    fn system(&self, _shared: &Shared) -> Option<String> {
        None
    }

    fn keeps_steps(&self) -> bool {
        false
    }

    fn offers(&self, Tool::View: Tool, shared: &Shared) -> bool {
        shared.sees
    }

    /// A model that can't see pictures, and calls it all the same, is told why not.
    fn answers_unoffered(&self, Tool::View: Tool, _shared: &Shared) -> bool {
        true
    }

    fn definition(&self, Tool::View: Tool, shared: &Shared) -> Value {
        let offered = shared.offered;
        view::view_tool(self.most(shared), offered.code, offered.images)
    }

    fn rounds(&self, tool: Tool, shared: &Shared) -> usize {
        if self.offers(tool, shared) {
            self.most(shared)
        } else {
            0
        }
    }

    fn stopping(Tool::View: Tool) -> Stopping {
        Stopping::Finishes
    }

    async fn call(&mut self, Tool::View: Tool, at: Calling<'_>) -> Result<Outcome, Stopped> {
        if !at.shared.sees {
            return Ok(view::cant_see(at.reply, at.args));
        }
        // this answer's searches, then the chat's
        let mut found = found_in(&at.reply.message);
        found.extend(self.found.iter().cloned());
        let most = self.most(at.shared);
        Ok(view::view_image(at, &found, most).await)
    }

    fn steered(&mut self, ended: &Message) {
        self.found.extend(found_in(ended));
    }
}

/// The pictures the image searches of a message found.
fn found_in(message: &Message) -> Vec<FoundPicture> {
    let steps = steps_of(&message.body).into_iter();
    steps
        .filter_map(|step| match step {
            Step::ImageSearch(step) => Some(step.pictures),
            _ => None,
        })
        .flatten()
        .collect()
}
