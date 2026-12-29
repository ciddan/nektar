//! What every tool has: a name, a definition for the request, what it adds to the system message
//! and to the answer's rounds, whether the answer has it, what becomes of a call when the user
//! stops the turn, and the call itself. The tools that keep something together through an answer
//! are a [`Family`], in a file of its own, and the families are listed once (`Families` in
//! mod.rs), in the order the model is told of them.
//!
//! To add a tool: its file, with a struct for what it keeps, its names ([`tools!`]) and its
//! `Family`; and its line in the list. What it leaves out doesn't compile.

use serde_json::Value;

use super::outcome::Outcome;
use super::shared::{Calling, Given, Shared};
use crate::store::Message;
use crate::turns::answer::{Stop, Stopped, until_stopped};
use crate::turns::steps::Step;

/// A family's tools, each with its name.
pub(super) trait Named: Copy + 'static {
    /// in the order the request has them
    const ALL: &'static [Self];

    fn name(self) -> &'static str;

    /// The one of that name.
    fn named(name: &str) -> Option<Self> {
        Self::ALL.iter().copied().find(|tool| tool.name() == name)
    }
}

/// An enum of a family's tools, each with its name, in the order the request has them.
macro_rules! tools {
    ($(#[$about:meta])* $vis:vis enum $of:ident { $($tool:ident = $name:expr),+ $(,)? }) => {
        $(#[$about])*
        #[derive(Debug, Clone, Copy, PartialEq, Eq)]
        $vis enum $of {
            $($tool),+
        }

        impl $crate::turns::tools::family::Named for $of {
            const ALL: &'static [Self] = &[$(Self::$tool),+];

            fn name(self) -> &'static str {
                match self {
                    $(Self::$tool => $name),+
                }
            }
        }
    };
}
pub(super) use tools;

/// What becomes of a call going on when the user stops the turn, or steers it at once.
pub(super) enum Stopping {
    /// it goes on to its end: it takes no time, or looks for the stop itself
    Finishes,
    /// it is dropped where it is: it has no step in the reply
    Dropped,
    /// it is dropped where it is, and the step it was at, one of these, marked stopped
    Marked(fn(&Step) -> bool),
}

/// The tools that share what they keep through an answer, and that.
pub(super) trait Family: Sized {
    type Tool: Named;

    /// What an answer has of it, as its turn begins; none when it has none of its tools.
    async fn of(given: &Given<'_>, shared: &mut Shared) -> Option<Self>;

    /// What it adds to the system message.
    fn system(&self, shared: &Shared) -> Option<String>;

    /// Whether the reply has a list of steps from its start for it, though none is taken.
    fn keeps_steps(&self) -> bool;

    /// Whether the request offers the model `tool`.
    fn offers(&self, tool: Self::Tool, shared: &Shared) -> bool;

    /// Whether a call of `tool` is answered though it isn't offered: any other is told that there
    /// is no such tool.
    fn answers_unoffered(&self, _tool: Self::Tool, _shared: &Shared) -> bool {
        false
    }

    /// `tool` as the request describes it to the model.
    fn definition(&self, tool: Self::Tool, shared: &Shared) -> Value;

    /// How many rounds of calls the answer has for `tool`, offered or not.
    fn rounds(&self, tool: Self::Tool, shared: &Shared) -> usize;

    /// What becomes of a call of `tool` when the user stops the turn.
    fn stopping(tool: Self::Tool) -> Stopping;

    /// Answers a call of `tool`.
    async fn call(&mut self, tool: Self::Tool, at: Calling<'_>) -> Result<Outcome, Stopped>;

    /// The user steered the answer: `ended` is the reply so far.
    fn steered(&mut self, ended: &Message);
}

/// The tools of `family` the request offers.
fn offered<'a, F: Family>(family: &'a F, shared: &'a Shared) -> impl Iterator<Item = F::Tool> + 'a {
    let tools = F::Tool::ALL.iter().copied();
    tools.filter(|&tool| family.offers(tool, shared))
}

/// Whether the request offers any of `family`'s tools.
pub(super) fn offers_any<F: Family>(family: &F, shared: &Shared) -> bool {
    offered(family, shared).next().is_some()
}

/// The tools of `family` the request offers, as it describes them.
pub(super) fn definitions<F: Family>(family: &F, shared: &Shared) -> Vec<Value> {
    let tools = offered(family, shared);
    tools.map(|tool| family.definition(tool, shared)).collect()
}

/// How many rounds of calls the answer has for `family`'s tools.
pub(super) fn rounds<F: Family>(family: &F, shared: &Shared) -> usize {
    let tools = F::Tool::ALL.iter();
    tools.map(|&tool| family.rounds(tool, shared)).sum()
}

/// Answers a call of `family`'s `tool`, which may end before it's done when the user stops the
/// turn, or steers it at once.
pub(super) async fn answer<F: Family>(
    family: &mut F,
    tool: F::Tool,
    at: Calling<'_>,
    stop: &mut Stop,
) -> Result<Outcome, Stopped> {
    if !family.offers(tool, at.shared) && !family.answers_unoffered(tool, at.shared) {
        return Ok(no_tool(&at.call.name));
    }
    let its = match F::stopping(tool) {
        Stopping::Finishes => return family.call(tool, at).await,
        Stopping::Dropped => return until_stopped(stop, family.call(tool, at)).await?,
        Stopping::Marked(its) => its,
    };
    let Calling {
        app,
        call,
        args,
        reply,
        stop: own,
        offered,
        shared,
    } = at;
    let at = Calling {
        app,
        call,
        args,
        reply: &mut *reply,
        stop: own,
        offered,
        shared,
    };
    let done = until_stopped(stop, family.call(tool, at)).await;
    done.unwrap_or_else(Err)
        .inspect_err(|_| reply.stop_step(its))
}

/// What a call of a tool there isn't is answered, or of one the answer doesn't have.
pub(super) fn no_tool(name: &str) -> Outcome {
    format!("There is no tool named {name}.").into()
}

/// The struct that holds an answer's families, each where the answer has it, and goes through
/// them in the order they are listed.
macro_rules! families {
    ($(#[$about:meta])* struct $of:ident { $($(#[$doc:meta])* $family:ident: $kind:ty),+ $(,)? }) => {
        $(#[$about])*
        struct $of {
            $($(#[$doc])* $family: Option<$kind>),+
        }

        impl $of {
            /// Those of an answer, as its turn begins.
            async fn of(given: &Given<'_>, shared: &mut Shared) -> Self {
                $(let $family = <$kind as Family>::of(given, shared).await;)+
                Self { $($family),+ }
            }

            /// What they add to the system message, each its part.
            fn system(&self, shared: &Shared) -> Vec<String> {
                let parts = [$(self.$family.as_ref().and_then(|f| f.system(shared))),+];
                parts.into_iter().flatten().collect()
            }

            /// Whether the reply has a list of steps from its start.
            fn keep_steps(&self) -> bool {
                [$(self.$family.as_ref().is_some_and(Family::keeps_steps)),+].contains(&true)
            }

            /// Whether the answer has any tool to call.
            fn any(&self, shared: &Shared) -> bool {
                false $(|| self.$family.as_ref().is_some_and(|f| family::offers_any(f, shared)))+
            }

            /// The tools as the request describes them to the model.
            fn definitions(&self, shared: &Shared) -> Vec<Value> {
                let mut all = Vec::new();
                $(all.extend(self.$family.iter().flat_map(|f| family::definitions(f, shared)));)+
                all
            }

            /// How many rounds of calls the answer has for its tools.
            fn rounds(&self, shared: &Shared) -> usize {
                0 $(+ self.$family.as_ref().map_or(0, |f| family::rounds(f, shared)))+
            }

            /// Answers a call.
            async fn call(&mut self, at: Calling<'_>, stop: &mut Stop) -> Result<Outcome, Stopped> {
                $(
                    if let Some(tool) = <$kind as Family>::Tool::named(&at.call.name)
                        && let Some(family) = &mut self.$family
                    {
                        return family::answer(family, tool, at, stop).await;
                    }
                )+
                Ok(family::no_tool(&at.call.name))
            }

            /// The user steered the answer: `ended` is the reply so far.
            fn steered(&mut self, ended: &Message) {
                $(
                    if let Some(family) = &mut self.$family {
                        family.steered(ended);
                    }
                )+
            }

            /// Every tool's name, in the order the request has them.
            #[cfg(test)]
            fn names() -> Vec<&'static str> {
                let mut all = Vec::new();
                $(all.extend(<$kind as Family>::Tool::ALL.iter().map(|tool| tool.name()));)+
                all
            }
        }
    };
}
pub(super) use families;
