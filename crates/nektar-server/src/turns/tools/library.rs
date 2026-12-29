//! The user's documents: `find_documents` and `read_document` (documents.rs), where there are any,
//! and `propose_document` (proposals.rs), where a skill describes a type of them.

use serde_json::Value;

use super::documents::{self, Documents, FIND_TOOL, READ_TOOL};
use super::family::{Family, Named as _, Stopping, no_tool, tools};
use super::outcome::Outcome;
use super::proposals::{self, Described, PROPOSE_TOOL, Proposing};
use super::shared::{Calling, Given, Shared};
use crate::page_limits::DocumentLimits;
use crate::store::Message;
use crate::turns::answer::Stopped;

tools! {
    pub(super) enum Tool {
        Find = FIND_TOOL,
        Read = READ_TOOL,
        Propose = PROPOSE_TOOL,
    }
}

/// The user's documents in an answer.
pub(super) struct Library {
    /// when there are any to read
    documents: Option<Documents>,
    /// when a skill describes a type of them
    proposing: Option<Proposing>,
    /// the skill the user chose for the message, by name
    chosen: Option<String>,
}

impl Library {
    /// The types of document the answer may propose now; none when it may propose none.
    fn proposable(&self, shared: &Shared) -> Vec<String> {
        let proposing = self.proposing.as_ref();
        proposing.map_or_else(Vec::new, |p| p.types(&shared.loaded))
    }
}

impl Family for Library {
    type Tool = Tool;

    async fn of(given: &Given<'_>, shared: &mut Shared) -> Option<Self> {
        let found = given.app.store.run(|store| {
            let types = store.document_types()?;
            Ok((types, DocumentLimits::from_settings(&store.settings()?)))
        });
        let (types, limits) = match found.await {
            Ok(found) => found,
            Err(error) => {
                tracing::warn!("the documents couldn't be read: {error}");
                return None;
            }
        };
        let described = Described::by(given.skills.iter().chain(given.chosen));
        let documents = (!types.is_empty()).then(|| Documents {
            types: types.into_iter().map(|(name, _)| name).collect(),
            limits,
            used: 0,
        });
        shared.read = documents.is_some().then(Vec::new);
        let proposing = (!described.is_empty()).then_some(Proposing {
            described,
            limits,
            made: 0,
        });
        (documents.is_some() || proposing.is_some()).then(|| Library {
            documents,
            proposing,
            chosen: given.chosen.map(|skill| skill.name.trim().to_owned()),
        })
    }

    fn system(&self, _shared: &Shared) -> Option<String> {
        let documents = self.documents.as_ref();
        let read = documents.map(|d| documents::documents_system(&d.types));
        let described = self.proposing.as_ref().map_or(&[][..], |p| &p.described);
        let written = proposals::writers_system(described, self.chosen.as_deref());
        let parts: Vec<String> = read.into_iter().chain([written]).collect();
        Some(parts.join("\n\n"))
    }

    fn keeps_steps(&self) -> bool {
        true
    }

    fn offers(&self, tool: Tool, shared: &Shared) -> bool {
        match tool {
            Tool::Find | Tool::Read => self.documents.is_some(),
            Tool::Propose => !self.proposable(shared).is_empty(),
        }
    }

    /// A proposal of a type whose skill isn't loaded is told so.
    fn answers_unoffered(&self, tool: Tool, _shared: &Shared) -> bool {
        match tool {
            Tool::Find | Tool::Read => false,
            Tool::Propose => self.proposing.is_some(),
        }
    }

    fn definition(&self, tool: Tool, shared: &Shared) -> Value {
        let types = self.documents.as_ref().map_or(&[][..], |d| &d.types);
        match tool {
            Tool::Find => documents::find_tool(types),
            Tool::Read => documents::read_tool(types, shared.offered, shared.workflows),
            Tool::Propose => proposals::propose_tool(&self.proposable(shared)),
        }
    }

    fn rounds(&self, tool: Tool, _shared: &Shared) -> usize {
        match tool {
            Tool::Find => self.documents.as_ref().map_or(0, |d| d.limits.reads),
            // the same rounds
            Tool::Read => 0,
            Tool::Propose => self.proposing.as_ref().map_or(0, |p| p.limits.proposals),
        }
    }

    fn stopping(tool: Tool) -> Stopping {
        match tool {
            Tool::Find | Tool::Read | Tool::Propose => Stopping::Finishes,
        }
    }

    async fn call(&mut self, tool: Tool, at: Calling<'_>) -> Result<Outcome, Stopped> {
        let (documents, proposing) = (&mut self.documents, &mut self.proposing);
        Ok(match (tool, documents, proposing) {
            (Tool::Find, Some(documents), _) => documents::find_documents(at, documents).await,
            (Tool::Read, Some(documents), _) => documents::read_document(at, documents).await,
            (Tool::Propose, _, Some(proposing)) => proposals::propose_document(at, proposing).await,
            (Tool::Find | Tool::Read, None, _) | (Tool::Propose, _, None) => no_tool(tool.name()),
        })
    }

    fn steered(&mut self, _ended: &Message) {}
}
