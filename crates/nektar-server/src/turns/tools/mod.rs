//! The tools a turn's answer may call between rounds, in families (family.rs), each a struct for
//! what it keeps as the answer goes on: web search (searching.rs, web.rs) and the maps that show
//! where places are (maps.rs, map.rs); the skills' instructions and files (skills.rs); the
//! documents the user keeps (library.rs, documents.rs, proposals.rs); the pictures ComfyUI's
//! workflows make and the LoRAs those may take (making.rs, image.rs, loras.rs), and its nodes
//! (nodes.rs); the sandbox (coding.rs), where the model's code runs (code.rs) with the git
//! repositories it reads (repo.rs), the packages it imports (install.rs) and the files it
//! downloads (download.rs); the pictures the model looks at (looking.rs, view.rs); the LoRAs it
//! trains (training.rs); and the memories it keeps (memories.rs). [`Tools`] holds those an answer
//! has. What more than one family uses is in shared.rs, and what a call comes to in outcome.rs.

mod args;
mod code;
mod coding;
mod documents;
mod download;
mod family;
pub(crate) mod image;
mod image_search;
mod install;
mod library;
mod looking;
mod loras;
mod making;
mod map;
mod maps;
mod memories;
mod nodes;
mod outcome;
mod pictures;
mod proposal_files;
mod proposals;
mod repo;
mod searching;
mod shared;
mod skills;
mod training;
mod view;
mod web;

use std::sync::Arc;

use serde_json::Value;
use tracing::Span;

pub(super) use self::args::Args;
pub use self::code::{Attached, Sandboxed};
pub use self::coding::RUN_TOOL;
pub(crate) use self::documents::{FIND_TOOL, READ_TOOL};
pub use self::download::DOWNLOAD_TOOL;
use self::family::{Family, Named as _, families};
pub use self::image_search::ImageSearching;
pub(crate) use self::image_search::found_then;
pub use self::install::INSTALL_TOOL;
use self::library::Library;
use self::looking::Looking;
pub use self::making::IMAGE_TOOL;
use self::making::Making;
pub(crate) use self::map::place_line;
pub use self::maps::MAP_TOOL;
use self::maps::Maps;
use self::memories::Remembering;
pub(crate) use self::memories::{earlier_memory, settled as memory_settled};
use self::nodes::Nodes;
pub(super) use self::outcome::Outcome;
pub(crate) use self::proposals::{PROPOSE_TOOL, earlier_proposal};
pub use self::proposals::{Settled, settled_notes};
pub use self::repo::CLONE_TOOL;
use self::searching::Searching;
pub(super) use self::shared::Given;
use self::shared::{Calling, Shared};
use self::skills::Skills;
pub use self::skills::{SKILL_FILE_TOOL, SKILL_TOOL};
pub(crate) use self::training::earlier_training;
pub use self::training::told;
pub use self::view::VIEW_TOOL;
pub(crate) use self::view::earlier_view;
pub(super) use self::web::Opened;
use super::answer::{Stop, Stopped};
use super::reply::Reply;
use super::request::{InPaths, branch_pictures};
use crate::App;
use crate::page_limits::RoundLimits;
use crate::sandbox;
use crate::store::{Message, Skill};

families! {
    /// The families there are, in the order the model is told of them.
    struct Families {
        searching: Searching,
        maps: Maps,
        skills: Skills,
        library: Library,
        making: Making,
        nodes: Nodes,
        workbench: coding::Workbench,
        looking: Looking,
        trainings: training::Offer,
        memories: Remembering,
    }
}

/// How many rounds of calls an answer has besides those its tools give it, to load skills in.
/// Settings' fewest rounds has them in it, so it isn't a setting itself.
const OWN_ROUNDS: usize = 3;

/// Which of the tools that hand each other addresses and files an answer is offered: a tool's
/// description and answers name another only when it's offered. They come in two sets: web
/// search's, and running code's.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Offered {
    /// `search` and `open`
    pub web: bool,
    /// `search` for pictures: SearXNG answers
    pub images: bool,
    /// `run`, `clone_repo`, `install_packages` and `download_file`, and `view_image` for a model
    /// that reads pictures
    pub code: bool,
}

/// The tools an answer has, and what they have done in it so far.
pub(super) struct Tools {
    families: Families,
    shared: Shared,
    /// Settings' limits on the answer's rounds
    limits: RoundLimits,
    /// the rounds the answer has besides those its tools give it: more each time the user
    /// steers it
    extra_rounds: usize,
}

impl Tools {
    /// The tools of an answer that is `given` all this, with the sandbox where it may run code.
    /// An answer that goes on has their limits anew.
    pub(super) async fn new(given: Given<'_>, sandboxed: Option<Sandboxed>) -> Self {
        let mut shared = Shared::of(&given, sandboxed).await;
        Tools {
            families: Families::of(&given, &mut shared).await,
            shared,
            limits: given.limits.rounds,
            extra_rounds: 0,
        }
    }

    /// Where the code finds each of the conversation's files, named with the message it came
    /// with, and which of its repositories it finds.
    pub(super) fn in_paths(&self) -> InPaths {
        let Some(coding) = &self.shared.coding else {
            return InPaths::new();
        };
        let originals = &coding.sandboxed.originals;
        let names = sandbox::in_names(originals.iter().map(|o| o.name.as_str()));
        InPaths {
            files: originals
                .iter()
                .map(|o| o.hash.clone())
                .zip(names)
                .collect(),
            repos: Some(coding.sandboxed.repos.iter().cloned().collect()),
            packages: Some(coding.sandboxed.packages.iter().cloned().collect()),
        }
    }

    /// How much of what a run prints its result has, in characters.
    pub(super) fn output(&self) -> usize {
        let limits = self.shared.coding.as_ref().map(|c| c.limits.code);
        limits.unwrap_or_default().output
    }

    /// What the tools add to the system message, each its part.
    pub(super) fn system(&self) -> Vec<String> {
        self.families.system(&self.shared)
    }

    /// Whether the answer's tools show their work as steps in the reply.
    pub(super) fn has_steps(&self) -> bool {
        self.families.keep_steps()
    }

    /// The skills the answer starts with ([`Skills::start_with`]). After this, which tools the
    /// answer has is settled.
    pub(super) fn start_with(
        &mut self,
        chosen: Option<Skill>,
        reply: &mut Reply,
        at: usize,
    ) -> Vec<Value> {
        let skills = self.families.skills.as_mut();
        skills.map_or_else(Vec::new, |skills| {
            skills.start_with(chosen, reply, at, &mut self.shared)
        })
    }

    /// Whether the answer has any tool to call.
    pub(super) fn any(&self) -> bool {
        self.families.any(&self.shared)
    }

    /// The tools as the request describes them to the model.
    pub(super) fn definitions(&self) -> Vec<Value> {
        self.families.definitions(&self.shared)
    }

    /// How many rounds of the answer may call tools.
    pub(super) fn max_rounds(&self) -> usize {
        // the fewest there are has the answer's own and web search's in it, and the other tools'
        // come on top
        let searching = self.families.searching.as_ref();
        let least = OWN_ROUNDS + searching.map_or(0, |s| family::rounds(s, &self.shared));
        let filled_up = self.limits.least.saturating_sub(least);
        OWN_ROUNDS + self.families.rounds(&self.shared) + filled_up + self.extra_rounds
    }

    /// Answers a call of the model's: what it is given back. A tool that takes its time ends
    /// when the user stops the turn, or steers it at once.
    pub(super) async fn call(
        &mut self,
        app: &Arc<App>,
        ReadCall { call, args }: ReadCall<'_>,
        reply: &mut Reply,
        stop: &mut Stop,
    ) -> Result<Outcome, Stopped> {
        let searching = self.families.searching.as_ref();
        let at = Calling {
            app,
            call,
            args,
            reply,
            stop: stop.clone(),
            offered: Offered {
                web: searching.is_some_and(Searching::has_rounds),
                ..self.shared.offered
            },
            shared: &mut self.shared,
        };
        self.families.call(at, stop).await
    }

    /// How many of `calls`, from the first, open pages that are fetched side by side
    /// ([`Searching::opens`]).
    pub(super) fn opens(&self, calls: &[Call]) -> usize {
        let searching = self.families.searching.as_ref();
        searching.map_or(0, |searching| searching.opens(calls))
    }

    /// Opens the pages that `calls` name, as many as [`Tools::opens`] said, each in its span
    /// ([`Searching::open`]).
    pub(super) async fn open(
        &self,
        app: &Arc<App>,
        calls: &[(ReadCall<'_>, Span)],
        reply: &mut Reply,
        stop: &mut Stop,
    ) -> (Vec<Opened>, Option<Stopped>) {
        let Some(searching) = &self.families.searching else {
            return (Vec::new(), None);
        };
        let offered = self.shared.offered;
        searching.open(app, calls, reply, offered, stop).await
    }

    /// The user steered the answer: `ended` is the reply so far, and `messages` what they wrote,
    /// with `attached`, its files. Their files and pictures are there for the tools as the
    /// conversation's are, and so are the pictures the reply so far found.
    pub(super) fn steered(
        &mut self,
        ended: &Message,
        messages: &[Message],
        attached: Vec<Attached>,
    ) {
        self.families.steered(ended);
        for picture in branch_pictures(messages) {
            self.shared.add_picture(picture);
        }
        if let Some(coding) = &mut self.shared.coding {
            let originals = &mut coding.sandboxed.originals;
            for file in attached {
                if !originals.iter().any(|o| o.hash == file.hash) {
                    originals.push(file);
                }
            }
        }
        self.extra_rounds += self.limits.steer;
    }

    /// The answer ended, with `reply`, before another turn may begin.
    pub(super) async fn answered(&mut self, app: &Arc<App>, reply: &Message) {
        if let Some(trainings) = &mut self.families.trainings {
            trainings.answered(app, reply).await;
        }
    }

    /// Ends a round whose `calls` were answered: a round that searched counts against the
    /// answer's searches. Answers the message that shows the model the pictures the round made
    /// and those it looked at, when it `reads_pictures`.
    pub(super) fn round_done(&mut self, calls: &[Call], reads_pictures: bool) -> Option<Value> {
        if let Some(searching) = &mut self.families.searching {
            searching.round_done(calls);
        }
        let showing = std::mem::take(&mut self.shared.showing);
        showing.message().filter(|_| reads_pictures)
    }
}

/// A tool call as the stream gives it, in pieces.
#[derive(Default, Clone)]
pub(super) struct Call {
    pub(super) id: String,
    pub(super) name: String,
    pub(super) args: String,
}

/// A call whose arguments could be read.
#[derive(Clone, Copy)]
pub(super) struct ReadCall<'a> {
    pub(super) call: &'a Call,
    pub(super) args: &'a Args,
}

#[cfg(test)]
mod tests {
    use std::collections::HashSet;

    use super::*;

    #[test]
    fn only_the_tools_that_search_or_read_pages_count_as_web_search_s() {
        let searches = |name: &str| searching::Tool::named(name).is_some();
        assert!(searches("search") && searches("open"));
        // each of the others, and a name no tool has: a round of them uses up no search
        let names = Families::names();
        let others = names
            .iter()
            .filter(|name| !["search", "open"].contains(name));
        for name in others.chain(&["web_search", ""]) {
            assert!(!searches(name), "{name}");
        }
    }

    #[test]
    fn no_two_tools_have_one_name() {
        let names = Families::names();
        assert_eq!(names.iter().collect::<HashSet<_>>().len(), names.len());
    }
}
