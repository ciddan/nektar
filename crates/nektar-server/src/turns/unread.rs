//! Tool calls whose arguments can't be read: cut off as the model's output reached its limit, or
//! not the JSON object a call's arguments are. Such a call isn't run, and counts against none of
//! the tool's limits: the model is told what was wrong with it, and the reply shows a step for
//! it, as writing it may have taken a while.

use serde_json::{Map, Value};

use super::reply::Reply;
use super::request::RUN_TOOL;
use super::steps::{State, Step, UnreadStep};
use super::tools::Call;

/// Why a call can't be read.
#[derive(Debug, PartialEq, Eq)]
pub(super) enum Unread {
    /// the model's output reached its limit in the middle of it
    CutOff,
    /// its arguments aren't a JSON object: what is wrong with them
    Malformed(String),
}

/// Why `call` can't be read, if it can't; `last_written`: it was the last thing written when the
/// output reached its limit. A call without arguments is one, as a tool may need none, but not
/// when it was cut off there.
pub(super) fn unread(call: &Call, last_written: bool) -> Option<Unread> {
    let args = call.args.trim();
    if !last_written && matches!(args, "" | "null") {
        return None;
    }
    let error = serde_json::from_str::<Map<String, Value>>(args).err()?;
    Some(if last_written {
        Unread::CutOff
    } else {
        Unread::Malformed(error.to_string())
    })
}

/// A call's arguments as they go back to the model with its result: as it wrote them, or none
/// when they can't be read, as a chat template may read them as JSON and refuse the request.
pub(super) fn sent_args(args: &str) -> &str {
    match serde_json::from_str::<Map<String, Value>>(args) {
        Ok(_) => args,
        Err(_) => "{}",
    }
}

/// Answers a call that can't be read, with a step in the reply for it.
pub(super) fn refuse(call: &Call, why: &Unread, reply: &mut Reply) -> String {
    let chars = call.args.chars().count();
    let step = UnreadStep {
        tool: call.name.clone(),
        chars,
        cut_off: *why == Unread::CutOff,
        state: State::Err,
        err: match why {
            Unread::CutOff => None,
            Unread::Malformed(error) => Some(error.clone()),
        },
    };
    reply.add_step(Step::Unread(step.clone()));
    told(&call.name, chars, why)
}

/// What the model is told of a call to `tool` that can't be read, `chars` characters long.
fn told(tool: &str, chars: usize, why: &Unread) -> String {
    match why {
        Unread::CutOff => {
            let smaller = if tool == RUN_TOOL {
                "Do it in smaller pieces: write long files in several runs."
            } else {
                "Make it shorter, or do it in several calls."
            };
            format!(
                "Not run: your output reached its limit in the middle of this call, after {chars} \
                 characters of its arguments. Nothing was done. {smaller}"
            )
        }
        Unread::Malformed(error) => format!(
            "Not run: this call's arguments aren't a JSON object ({error}). Nothing was done. \
             Call it again with valid JSON."
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::{Unread, sent_args, told, unread};
    use crate::turns::tools::Call;

    fn call(args: &str) -> Call {
        Call {
            id: "call_1".into(),
            name: "run".into(),
            args: args.into(),
        }
    }

    #[test]
    fn a_call_is_read_when_its_arguments_are_an_object_or_there_are_none() {
        for args in ["", " \n", "null", "{}", r#"{"code": "print(1)"}"#] {
            assert_eq!(unread(&call(args), false), None, "{args}");
        }
        // whole, though the output ended right after it
        assert_eq!(unread(&call(r#"{"code": "print(1)"}"#), true), None);
    }

    #[test]
    fn a_call_cut_off_is_told_from_one_written_wrong() {
        let half = call(r#"{"code": "print("#);
        assert_eq!(unread(&half, true), Some(Unread::CutOff));
        // cut off before its arguments began
        assert_eq!(unread(&call(""), true), Some(Unread::CutOff));
        for wrong in [half.args.as_str(), "[1]", "\"code\"", "{code: 1}", "{} {}"] {
            assert!(
                matches!(unread(&call(wrong), false), Some(Unread::Malformed(_))),
                "{wrong}"
            );
        }
    }

    #[test]
    fn what_cannot_be_read_goes_back_as_no_arguments() {
        assert_eq!(
            sent_args(r#"{"code": "print(1)"}"#),
            r#"{"code": "print(1)"}"#
        );
        for args in ["", "null", r#"{"code": "print("#, "[1]"] {
            assert_eq!(sent_args(args), "{}", "{args}");
        }
    }

    #[test]
    fn the_model_is_told_what_to_do_instead() {
        let code = told("run", 31_000, &Unread::CutOff);
        assert!(code.contains("after 31000 characters"), "{code}");
        assert!(
            code.ends_with("write long files in several runs."),
            "{code}"
        );
        let search = told("search", 12, &Unread::CutOff);
        assert!(search.ends_with("in several calls."), "{search}");
        let wrong = told("run", 3, &Unread::Malformed("expected value".into()));
        assert!(wrong.contains("(expected value)"), "{wrong}");
    }
}
