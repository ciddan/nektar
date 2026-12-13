//! The clone tool: a public git repository the server clones for the model's code, kept with
//! the conversation and given to its runs in `/work/in/repos` (see repos.rs).

use std::sync::Arc;

use serde_json::Value;

use super::Call;
use super::code::Coding;
use crate::App;
use crate::repos::{self, Cloned};
use crate::sandbox::REPOS_FOLDER;
use crate::turns::reply::Reply;
use crate::turns::request::size_text;
use crate::turns::steps::{CloneStep, State, Step};

/// How many repositories one answer may clone, and the rounds it adds when it may: calls
/// refused before anything is asked of the network (a URL that can't be cloned, a host not
/// allowed) don't count.
pub(super) const CLONES: usize = 3;

/// Clones the repository a call names, with a step in the reply for it. Answers what the model
/// is given: where the code finds it, and what is in it.
pub(super) async fn clone_repo(
    app: &Arc<App>,
    call: &Call,
    reply: &mut Reply,
    coding: &mut Coding,
) -> String {
    let args: Value = serde_json::from_str(&call.args).unwrap_or(Value::Null);
    let url = args["url"].as_str().unwrap_or_default().trim();
    let reference = args["ref"]
        .as_str()
        .map(str::trim)
        .filter(|r| !r.is_empty());
    let source = repos::source(url, &coding.sandboxed.git_hosts).and_then(|source| {
        reference.map_or(Ok(()), repos::check_ref)?;
        Ok(source)
    });
    if source.is_ok() {
        if coding.clones >= CLONES {
            return "Clone limit reached for this answer: go on with the repositories you have."
                .to_owned();
        }
        coding.clones += 1;
    }
    let mut step = CloneStep {
        url: url.to_owned(),
        repo: source.as_ref().map_or(url, |s| &s.label).to_owned(),
        reference: reference.map(str::to_owned),
        state: State::Run,
        err: None,
        path: None,
        commit: None,
        size: None,
    };
    let at = reply.add_step(Step::Clone(&step));

    let cloned = match source {
        Err(why) => Err(why),
        Ok(source) => {
            app.repos
                .clone(&reply.conversation, &source, reference)
                .await
        }
    };
    let answer = match cloned {
        Ok(cloned) => {
            // the runs after it are given it
            coding.repos_given = false;
            let path = format!("/work/in/{REPOS_FOLDER}/{}", cloned.name);
            let answer = clone_answer(&step.repo, reference, &path, &cloned);
            step.state = State::Ok;
            step.path = Some(path);
            step.commit = cloned.commit;
            step.size = Some(cloned.size);
            answer
        }
        Err(why) => {
            let answer = format!("Error: {why}");
            step.state = State::Err;
            step.err = Some(why);
            answer
        }
    };
    reply.set_step(at, Step::Clone(&step));
    reply.save().await;
    answer
}

/// What the model is told of a repository cloned: where it is, at what commit, and its top
/// level.
fn clone_answer(repo: &str, reference: Option<&str>, path: &str, cloned: &Cloned) -> String {
    let at = reference.map_or_else(String::new, |r| format!(" ({r})"));
    let Some(commit) = &cloned.commit else {
        return format!(
            "Cloned {repo}{at}, but it is empty: it has no commits, and no files. Code finds it \
             in {path}."
        );
    };
    let mut answer = format!(
        "Cloned {repo}{at} at commit {commit}: that commit only, no history, {} in all. Code \
         finds it read-only in {path}: copy it to /tmp to change or build it.",
        size_text(cloned.size),
    );
    if cloned.top.is_empty() {
        answer.push_str("\n\nIt has no files.");
    } else {
        answer.push_str(&format!("\n\nIts top level:\n{}", cloned.top.join("\n")));
    }
    answer
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_model_is_told_where_the_repository_is_and_what_it_has() {
        let cloned = Cloned {
            name: "tools".into(),
            commit: Some("abc1234def".into()),
            size: 4_200_000,
            top: vec!["src/".into(), "README.md".into()],
        };
        assert_eq!(
            clone_answer("me/tools", Some("v1"), "/work/in/repos/tools", &cloned),
            "Cloned me/tools (v1) at commit abc1234def: that commit only, no history, 4.2 MB in \
             all. Code finds it read-only in /work/in/repos/tools: copy it to /tmp to change or \
             build it.\n\nIts top level:\nsrc/\nREADME.md"
        );
        let empty = Cloned {
            commit: None,
            top: Vec::new(),
            ..cloned
        };
        assert_eq!(
            clone_answer("me/tools", None, "/work/in/repos/tools", &empty),
            "Cloned me/tools, but it is empty: it has no commits, and no files. Code finds it in \
             /work/in/repos/tools."
        );
    }
}
