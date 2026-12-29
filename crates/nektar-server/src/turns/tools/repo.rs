//! The clone tool: a public git repository the server clones for the model's code, kept with
//! the conversation and given to its runs in `/work/in/repos` (see repos.rs).

use std::sync::Arc;

use serde::Deserialize;
use serde_json::{Value, json};

use super::args::{text, text_if_any};
use super::family::no_tool;
use super::outcome::{Outcome, failed};
use super::shared::Calling;
use super::{DOWNLOAD_TOOL, Offered};
use crate::App;
use crate::repos::{self, At, CloneError, Cloned, RepoPage, Source};
use crate::sandbox::REPOS_FOLDER;
use crate::turns::request::size_text;
use crate::turns::steps::{CloneStep, State, Step};

pub const CLONE_TOOL: &str = "clone_repo";

/// The tool that clones a git repository for the code, at most `most_mb` large, from GitHub,
/// GitLab or the user's `own_hosts`.
pub fn clone_tool(most_mb: u64, own_hosts: &[String]) -> Value {
    let mut hosts: Vec<&str> = crate::repos::HOSTS.to_vec();
    hosts.extend(own_hosts.iter().map(String::as_str));
    let last = hosts.pop().unwrap_or_default();
    let description = format!(
        "Clone a public git repository for the code you run: the server fetches its last commit, \
         without history, submodules or LFS files, and your runs in this conversation, now and \
         in later answers, find it read-only in /work/in/repos/<name>. Copy it to /tmp to change \
         or build it. Only https URLs on {} and {last}, at most {most_mb} MB. Cloning the same \
         URL again fetches it afresh.",
        hosts.join(", ")
    );
    json!({
        "type": "function",
        "function": {
            "name": CLONE_TOOL,
            "description": description,
            "parameters": {
                "type": "object",
                "properties": {
                    "url": {"type": "string", "description": "the repository's https URL, as https://github.com/owner/repo"},
                    "ref": {"type": "string", "description": "a branch or tag to clone; its default branch when left out"},
                },
                "required": ["url"],
            },
        },
    })
}

/// What a call of the clone tool gives.
#[derive(Default, Deserialize)]
#[serde(default)]
struct CloneArgs {
    #[serde(deserialize_with = "text")]
    url: String,
    /// a branch, a tag or a commit
    #[serde(rename = "ref", deserialize_with = "text_if_any")]
    reference: Option<String>,
}

/// Clones the repository a call names, with a step in the reply for it. Answers what the model
/// is given: where the code finds it, and what is in it. A file's or folder's page in a
/// repository is cloned at the branch its address names, and the answer says where the file
/// is. A refusal names the tool that can do instead, among those `offered`.
pub(super) async fn clone_repo(at: Calling<'_>) -> Outcome {
    let (app, call, reply, offered, shared) = (at.app, at.call, at.reply, at.offered, at.shared);
    let Some(coding) = &mut shared.coding else {
        return no_tool(&call.name);
    };
    let asked: CloneArgs = at.args.read();
    let url = asked.url.as_str();
    let own_hosts = &coding.sandboxed.git_hosts;
    let mut page = repos::repo_page(url, own_hosts);
    let given = asked.reference;
    let reference = given
        .as_deref()
        .or(page.as_ref().map(|p| p.reference.as_str()));
    let repository = page.as_ref().map_or(url, |p| p.repo.as_str());
    let source = repos::source(repository, own_hosts).and_then(|source| {
        reference.map_or(Ok(()), repos::check_ref)?;
        Ok(source)
    });
    if source.is_ok() {
        // (a call refused before anything is asked of the network, for a URL that can't be cloned
        // or a host not allowed, doesn't count)
        if coding.clones >= coding.sandboxed.limits.clones {
            let told = "Clone limit reached for this answer: go on with the repositories you have.";
            return Outcome::past_limit(told);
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
    let at = reply.add_step(Step::Clone(step.clone()));

    // the next step after a refusal, for this answer alone: the step keeps the reason
    let mut next = String::new();
    // what the answer says of the branch a page's address named, when it isn't one
    let mut note = String::new();
    let mut place = At::Default;
    let cloned = match source {
        Err(why) => {
            if !url.is_empty() && !repos::host_allowed(url, own_hosts) {
                next = elsewhere();
            }
            Err(CloneError::Failed(why))
        }
        Ok(source) => {
            place = match (&given, page.as_mut()) {
                (Some(given), _) => At::Named(given.clone()),
                (None, None) => At::Default,
                (None, Some(page)) => {
                    let (place, said) = page_at(app, &source, page).await;
                    note = said;
                    place
                }
            };
            step.reference = place.name().map(str::to_owned);
            reply.set_step(at, Step::Clone(step.clone()));
            let most_mb = coding.sandboxed.limits.clone_mb;
            app.repos
                .clone(&reply.conversation, &source, &place, most_mb)
                .await
                .inspect_err(|why| {
                    if matches!(why, CloneError::TooLarge(_)) {
                        next = too_large(page.as_ref(), offered);
                    }
                })
        }
    };
    let left = clones_left(coding.clones, coding.sandboxed.limits.clones);
    let answer = match cloned {
        Ok(cloned) => {
            // the runs after it are given it
            coding.repos_given = false;
            let path = format!("/work/in/{REPOS_FOLDER}/{}", cloned.name);
            let mut answer = clone_answer(&step.repo, step.reference.as_deref(), &path, &cloned);
            answer.push_str(&note);
            if let Some(page) = page.as_ref().filter(|p| !p.path.is_empty()) {
                let file = page.file_path();
                let found = app
                    .repos
                    .path_in(&reply.conversation, &cloned.name, &file)
                    .is_some_and(|kept| kept.exists());
                answer.push_str(&page_found(page, &file, &path, found, &place));
            }
            step.state = State::Ok;
            step.path = Some(path);
            step.commit = cloned.commit;
            step.size = Some(cloned.size);
            format!("{answer}\n\n{left}").into()
        }
        Err(why) => failed(&mut step, why.to_string()).and(&format!("{next}\n\n{left}")),
    };
    reply.set_step(at, Step::Clone(step.clone()));
    reply.save().await;
    answer
}

/// Where a clone of the repository a `page` is in is at: the commit the page's address names,
/// or its branch or tag, told from the path that follows by the repository's own (so
/// `release/1.0` is one, and the page is changed to say so). Else its default branch, with a
/// note that says so for the answer.
async fn page_at(app: &Arc<App>, source: &Source, page: &mut RepoPage) -> (At, String) {
    if repos::is_commit(&page.reference) {
        return (At::Commit(page.reference.clone()), String::new());
    }
    // branches it can't list, git won't clone: it says why
    let Ok(refs) = app.repos.refs(source).await else {
        return (At::Named(page.reference.clone()), String::new());
    };
    match page
        .with_refs(&refs)
        .filter(|told| repos::check_ref(&told.reference).is_ok())
    {
        Some(told) => {
            *page = told;
            (At::Named(page.reference.clone()), String::new())
        }
        None => (
            At::Default,
            format!(
                "\n\n{} in the address isn't a branch or tag of the repository, nor a whole \
                 commit hash: its default branch was cloned.",
                page.reference
            ),
        ),
    }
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

/// What's left of the answer's clones.
fn clones_left(used: usize, most: usize) -> String {
    format!(
        "{} of {most} clones left in this answer.",
        most.saturating_sub(used)
    )
}

/// Where a file or folder a page's address named is in the clone, or that it isn't there (at
/// the `place` cloned); for one file, that downloading it alone is lighter.
fn page_found(page: &RepoPage, file: &str, path: &str, found: bool, place: &At) -> String {
    let what = if page.file { "file" } else { "folder" };
    if !found {
        let at = place.name().unwrap_or("its default branch");
        return format!(
            "\n\nThe {what} {file} the address named isn't in it at {at}: look for it in its top \
             level above."
        );
    }
    let mut answer = format!("\n\nThe {what} the address named is {path}/{file}.");
    // the default branch, cloned in place of a name that isn't one, has no address of its own
    if let Some(raw) = page.raw().filter(|_| *place != At::Default) {
        answer.push_str(&format!(
            " For one file, {DOWNLOAD_TOOL} with its own address, {raw}, is lighter than a clone."
        ));
    }
    answer
}

/// What can do instead when a repository is too large to clone: its files one at a time, by
/// their own addresses, which its pages list.
fn too_large(page: Option<&RepoPage>, offered: Offered) -> String {
    let example = page
        .and_then(RepoPage::raw)
        .map(|raw| format!(" (this one's is {raw})"))
        .unwrap_or_default();
    let listed = if offered.web {
        " open on the repository's page, or a folder's, lists its files."
    } else {
        ""
    };
    format!(
        " {DOWNLOAD_TOOL} fetches single files by their own addresses: on GitHub \
         https://raw.githubusercontent.com/<owner>/<repo>/<branch>/<path>, on GitLab \
         https://gitlab.com/<project>/-/raw/<branch>/<path>{example}.{listed}"
    )
}

/// What can do instead when a repository's host isn't one to clone from (download_file comes
/// with clone_repo).
fn elsewhere() -> String {
    format!(
        " {DOWNLOAD_TOOL} fetches its files, or an archive of the repository, from any public \
         address."
    )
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

    #[test]
    fn a_repository_too_large_points_to_its_files_and_to_open_only_with_web_search() {
        let page = repos::repo_page("https://github.com/a/b/blob/main/data.csv", &[]).unwrap();
        let web = |web| Offered {
            web,
            code: true,
            images: false,
        };
        let with_web = too_large(Some(&page), web(true));
        assert!(
            with_web
                .contains("(this one's is https://raw.githubusercontent.com/a/b/main/data.csv)")
                && with_web
                    .ends_with("open on the repository's page, or a folder's, lists its files."),
            "{with_web}"
        );
        let without = too_large(None, web(false));
        assert!(!without.contains("open"), "{without}");
        // the default branch, cloned in place of a name that isn't one, has no address to give
        let found = page_found(&page, "data.csv", "/work/in/repos/b", true, &At::Default);
        assert_eq!(
            found,
            "\n\nThe file the address named is /work/in/repos/b/data.csv."
        );
        let at_main = At::Named("main".into());
        let found = page_found(&page, "data.csv", "/work/in/repos/b", true, &at_main);
        assert!(
            found.contains("download_file with its own address"),
            "{found}"
        );
        let missing = page_found(&page, "data.csv", "/work/in/repos/b", false, &At::Default);
        assert!(
            missing.contains("isn't in it at its default branch"),
            "{missing}"
        );
    }
}
