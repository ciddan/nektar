//! What a tool's call came to: what the model is told, and whether the call was past its tool's
//! limit. A call that fails has why on its step in the reply, and tells the model the same.

use crate::turns::steps::{
    CloneStep, DocumentStep, DownloadStep, ImageSearchStep, ImageStep, InstallStep, MapStep,
    MemoryStep, ProposalStep, ReadStep, RunStep, State, TrainingStep, ViewStep, WebStep,
};

/// What a call of the model's came to.
#[derive(Debug, PartialEq, Eq)]
pub(in crate::turns) struct Outcome {
    /// what the model is given back
    pub(in crate::turns) told: String,
    /// the call did nothing, being past its tool's limit: rounds of such calls alone get an
    /// answer nowhere, and end its calls (last_round.rs)
    pub(in crate::turns) past_limit: bool,
}

impl Outcome {
    /// A call refused, as the answer has used up what the tool may do in it.
    pub(super) fn past_limit(told: impl Into<String>) -> Self {
        Self {
            told: told.into(),
            past_limit: true,
        }
    }

    /// The same, the model told `more` after it.
    pub(super) fn and(mut self, more: &str) -> Self {
        self.told.push_str(more);
        self
    }
}

impl From<String> for Outcome {
    fn from(told: String) -> Self {
        Self {
            told,
            past_limit: false,
        }
    }
}

/// Why a call didn't do what it asked for.
#[derive(Debug, PartialEq, Eq)]
pub(super) struct Failure {
    why: String,
    past_limit: bool,
}

impl Failure {
    /// The answer has used up what the tool may do in it.
    pub(super) fn past_limit(why: impl Into<String>) -> Self {
        Self {
            why: why.into(),
            past_limit: true,
        }
    }
}

impl From<String> for Failure {
    fn from(why: String) -> Self {
        Self {
            why,
            past_limit: false,
        }
    }
}

impl From<&str> for Failure {
    fn from(why: &str) -> Self {
        why.to_owned().into()
    }
}

impl From<Failure> for Outcome {
    fn from(Failure { why, past_limit }: Failure) -> Self {
        Self {
            told: format!("Error: {why}"),
            past_limit,
        }
    }
}

/// A step that keeps why its call failed.
pub(super) trait CanFail {
    fn fail(&mut self, why: String);
}

macro_rules! can_fail {
    ($($step:ty),* $(,)?) => {$(
        impl CanFail for $step {
            fn fail(&mut self, why: String) {
                self.state = State::Err;
                self.err = Some(why);
            }
        }
    )*};
}

can_fail!(
    CloneStep,
    DocumentStep,
    DownloadStep,
    ImageSearchStep,
    ImageStep,
    InstallStep,
    MapStep,
    MemoryStep,
    ProposalStep,
    ReadStep,
    RunStep,
    TrainingStep,
    ViewStep,
    WebStep,
);

/// The call of `step` failed: the step keeps why, and the model is told it.
pub(super) fn failed(step: &mut impl CanFail, failure: impl Into<Failure>) -> Outcome {
    let failure = failure.into();
    step.fail(failure.why.clone());
    failure.into()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_call_past_its_limit_is_still_one_when_its_step_failed_and_more_is_said() {
        let mut step = InstallStep {
            state: State::Run,
            ..InstallStep::default()
        };
        let outcome = failed(&mut step, Failure::past_limit("no more")).and("\n\n0 left.");
        assert_eq!(outcome.told, "Error: no more\n\n0 left.");
        assert!(outcome.past_limit);
        assert_eq!(step.state, State::Err);
        assert_eq!(step.err.as_deref(), Some("no more"));

        let outcome = failed(&mut step, "not found");
        assert_eq!(outcome.told, "Error: not found");
        assert!(!outcome.past_limit);
    }
}
