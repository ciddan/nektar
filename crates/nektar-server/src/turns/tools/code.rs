//! The code tool: the model's code run in the sandbox, with the conversation's files and the
//! loaded skills' beside it, and what it writes kept.

use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use serde_json::{Value, json};

use super::Call;
use super::download::DownloadLimits;
use crate::App;
use crate::fetch;
use crate::sandbox::{self, GivenDocument, Language, TurnFolder};
use crate::turns::reply::Reply;
use crate::turns::request::{
    CLONE_TOOL, DOWNLOAD_TOOL, INSTALL_TOOL, Picture, UsedSkill, cut, loadable_picture, size_text,
};
use crate::turns::steps::{RunStep, State, Step};

/// How many times one answer may run code, how much of what a run prints the model is given,
/// and how long a run may take and how much memory it may use: Settings' "Runs in one answer",
/// "Output the model reads", "Time a run may take" and "Memory a run may use", under Running
/// code. Each run's output is kept as the model was given it, on the reply's step. The files
/// the model downloads for its code have limits of their own there too.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CodeLimits {
    /// the runs in one answer, and the rounds they add
    pub runs: usize,
    /// the most of a run's output, and of its errors, in characters
    pub output: usize,
    /// the most a run may take, in seconds
    pub time: u64,
    /// the most memory a run may use, in GB
    pub memory: u64,
    /// the swap it may use besides, in GB
    pub swap: u64,
    /// the most files kept of what the answer's runs write to /work/out
    pub files: usize,
    /// the pictures in the sandbox the model may look at in one answer (view_image), each about
    /// as much of the context as an attached picture
    pub views: usize,
    /// the scratch folder's size, in MB: in the sandbox's memory, as /work/out is
    pub scratch_mb: usize,
    /// the most a git repository cloned for the code may take on disk, its history and its
    /// files, in MB (clone_repo)
    pub clone_mb: u64,
    /// the most a chat's set of packages may take, each language's, in MB (install_packages)
    pub packages_mb: u64,
    /// the most the packages' download cache, which every chat shares, may take, in MB
    pub package_cache_mb: u64,
    pub downloads: DownloadLimits,
}

impl CodeLimits {
    pub const RUNS: usize = 20;
    pub const MOST_RUNS: usize = 1000;
    pub const OUTPUT: usize = 40_000;
    pub const LEAST_OUTPUT: usize = 1000;
    /// the sandbox keeps 64 KB of each output (nektar-run)
    pub const MOST_OUTPUT: usize = 65_536;
    pub const TIME: u64 = 300;
    /// the code stops 2 seconds before the container does, to give back its output and files
    pub const LEAST_TIME: u64 = 5;
    pub const MOST_TIME: u64 = 3600;
    pub const MEMORY: u64 = 2;
    pub const MOST_MEMORY: u64 = 32;
    pub const SWAP: u64 = 1;
    pub const MOST_SWAP: u64 = 32;
    pub const FILES: usize = 100;
    pub const MOST_FILES: usize = 1000;
    pub const VIEWS: usize = 50;
    pub const MOST_VIEWS: usize = 500;
    pub const SCRATCH_MB: usize = 200;
    pub const LEAST_SCRATCH_MB: usize = 10;
    pub const MOST_SCRATCH_MB: usize = 4096;
    pub const CLONE_MB: u64 = 200;
    pub const MOST_CLONE_MB: u64 = 4096;
    pub const PACKAGES_MB: u64 = 2048;
    pub const LEAST_PACKAGES_MB: u64 = 1;
    pub const MOST_PACKAGES_MB: u64 = 16_384;
    pub const PACKAGE_CACHE_MB: u64 = 20_480;
    pub const LEAST_PACKAGE_CACHE_MB: u64 = 512;
    pub const MOST_PACKAGE_CACHE_MB: u64 = 204_800;

    /// The limits Settings has, each kept within its bounds; the defaults where it has none.
    pub fn from_settings(settings: &serde_json::Map<String, Value>) -> Self {
        let whole = |key: &str| settings.get(key).and_then(Value::as_u64);
        let number = |key: &str| whole(key).and_then(|n| usize::try_from(n).ok());
        CodeLimits {
            runs: number("codeRuns").map_or(Self::RUNS, |n| n.clamp(1, Self::MOST_RUNS)),
            output: number("codeOutput").map_or(Self::OUTPUT, |n| {
                n.clamp(Self::LEAST_OUTPUT, Self::MOST_OUTPUT)
            }),
            time: whole("codeTime")
                .map_or(Self::TIME, |n| n.clamp(Self::LEAST_TIME, Self::MOST_TIME)),
            memory: whole("codeMemory").map_or(Self::MEMORY, |n| n.clamp(1, Self::MOST_MEMORY)),
            swap: whole("codeSwap").map_or(Self::SWAP, |n| n.min(Self::MOST_SWAP)),
            files: number("codeFiles").map_or(Self::FILES, |n| n.clamp(1, Self::MOST_FILES)),
            views: number("codeViews").map_or(Self::VIEWS, |n| n.clamp(1, Self::MOST_VIEWS)),
            scratch_mb: number("codeScratchMb").map_or(Self::SCRATCH_MB, |n| {
                n.clamp(Self::LEAST_SCRATCH_MB, Self::MOST_SCRATCH_MB)
            }),
            clone_mb: whole("cloneMb").map_or(Self::CLONE_MB, |n| n.clamp(1, Self::MOST_CLONE_MB)),
            packages_mb: whole("packagesMb").map_or(Self::PACKAGES_MB, |n| {
                n.clamp(Self::LEAST_PACKAGES_MB, Self::MOST_PACKAGES_MB)
            }),
            package_cache_mb: whole("packageCacheMb").map_or(Self::PACKAGE_CACHE_MB, |n| {
                n.clamp(Self::LEAST_PACKAGE_CACHE_MB, Self::MOST_PACKAGE_CACHE_MB)
            }),
            downloads: DownloadLimits::from_settings(settings),
        }
    }

    /// What an install of packages may take.
    pub fn packages(self) -> fetch::Room {
        fetch::Room {
            set: self.packages_mb << 20,
            cache: self.package_cache_mb << 20,
        }
    }

    /// What each run in the sandbox may take.
    pub fn sandbox(self) -> sandbox::Limits {
        sandbox::Limits {
            time: Duration::from_secs(self.time),
            memory: self.memory,
            swap: self.swap,
            files: self.files,
            scratch_mb: self.scratch_mb,
        }
    }
}

impl Default for CodeLimits {
    fn default() -> Self {
        CodeLimits {
            runs: Self::RUNS,
            output: Self::OUTPUT,
            time: Self::TIME,
            memory: Self::MEMORY,
            swap: Self::SWAP,
            files: Self::FILES,
            views: Self::VIEWS,
            scratch_mb: Self::SCRATCH_MB,
            clone_mb: Self::CLONE_MB,
            packages_mb: Self::PACKAGES_MB,
            package_cache_mb: Self::PACKAGE_CACHE_MB,
            downloads: DownloadLimits::default(),
        }
    }
}

/// The original of a file attached in the conversation.
pub struct Attached {
    /// its name as attached
    pub name: String,
    pub hash: String,
    /// where the store keeps it
    pub path: PathBuf,
    /// written by code in an earlier answer, not attached
    pub written: bool,
}

/// The sandbox, ready for a turn: what it has, and the files it is given.
pub struct Sandboxed {
    pub inventory: String,
    pub originals: Vec<Attached>,
    /// the conversation's repositories when the turn began, by their folders' names
    pub repos: Vec<String>,
    /// the git hosts of the user's own that repositories may be cloned from, besides GitHub
    /// and GitLab
    pub git_hosts: Vec<String>,
    /// the languages the conversation had packages of when the turn began: `node`, `deno`,
    /// `python`
    pub packages: Vec<String>,
    pub limits: CodeLimits,
}

/// The sandbox in a turn: its folder, made at the first run and removed with the turn.
pub(super) struct Coding {
    pub(super) sandboxed: Sandboxed,
    pub(super) folder: Option<TurnFolder>,
    pub(super) runs: usize,
    /// the repositories cloned in the answer
    pub(super) clones: usize,
    /// the folder has the conversation's repositories as they are now: none cloned since
    pub(super) repos_given: bool,
    /// the packages installed in the answer
    pub(super) installs: usize,
    /// the folder has the conversation's packages as they are now: none installed since
    pub(super) packages_given: bool,
    /// the files downloaded in the answer
    pub(super) downloads: usize,
    /// the downloads that failed in the answer, which have a limit of their own
    pub(super) failed_downloads: usize,
    /// the documents read in the answer, whose files each run is given
    pub(super) documents: Vec<super::documents::ReadDocument>,
}

impl Coding {
    /// A file that came in the turn, `name` as the reply has it (a picture made, a file
    /// downloaded), given to the code that runs after it beside the conversation's files.
    /// Answers its name in `/work/in`.
    pub(super) fn add_original(&mut self, name: &str, hash: &str, path: PathBuf) -> String {
        let originals = &mut self.sandboxed.originals;
        if !originals.iter().any(|o| o.hash == hash) {
            originals.push(Attached {
                name: name.to_owned(),
                hash: hash.to_owned(),
                path,
                written: true,
            });
        }
        let at = originals
            .iter()
            .position(|o| o.hash == hash)
            .expect("there");
        let names = sandbox::in_names(originals.iter().map(|o| o.name.as_str()));
        names[at].clone()
    }
}

/// Gives the code that runs after them the pictures `made` (their hashes) by the reply, as it
/// names them in its files. Answers where the code finds them, as the model is told of the
/// user's files, or nothing when none are there.
pub(super) fn give_pictures(
    app: &App,
    reply: &Reply,
    coding: &mut Coding,
    made: &[String],
) -> Option<String> {
    let files = reply.field("files");
    let names: Vec<String> = made
        .iter()
        .filter_map(|hash| {
            let file = files.iter().find(|f| f["hash"] == hash.as_str())?;
            let path = app.store.attachment_path(hash)?;
            Some(coding.add_original(file["name"].as_str()?, hash, path))
        })
        .collect();
    (!names.is_empty()).then(|| format!("(In /work/in: {}.)", names.join(", ")))
}

/// Runs the code a call gives in the sandbox, with a step in the reply for it; the files it writes
/// are kept in the store and named on the reply (`files`). Answers what the model is given.
pub(super) async fn run_code(
    app: &Arc<App>,
    call: &Call,
    reply: &mut Reply,
    coding: &mut Coding,
    loaded: &[UsedSkill],
    // the pictures a workflow may be handed, where the conversation runs workflows: the
    // pictures the code writes join them
    pictures: Option<&mut Vec<Picture>>,
) -> String {
    let limits = coding.sandboxed.limits;
    if coding.runs >= limits.runs {
        let told = "Run limit reached for this answer: answer now with what you have.";
        return reply.past_limit(told.to_owned());
    }
    coding.runs += 1;
    let args: Value = serde_json::from_str(if call.args.is_empty() {
        "{}"
    } else {
        &call.args
    })
    .unwrap_or(Value::Null);
    let code = args["code"].as_str().unwrap_or_default();
    // a new sandbox for this run, without the state the answer's earlier runs left
    let fresh = args["fresh"].as_bool().unwrap_or(false);
    let language = match args["language"].as_str() {
        Some("bash" | "sh" | "shell") => Some(Language::Bash),
        Some("python" | "python3") | None => Some(Language::Python),
        Some("node" | "nodejs" | "javascript" | "js") => Some(Language::Node),
        Some("bun") => Some(Language::Bun),
        // TypeScript of any kind, which Deno runs whole: Node only strips erasable types
        Some("deno" | "typescript" | "ts") => Some(Language::Deno),
        Some(_) => None,
    };
    let mut step = RunStep {
        language: language.map_or("python", Language::as_str),
        code: code.to_owned(),
        state: State::Run,
        err: None,
        exit: None,
        timed_out: None,
        stdout: None,
        stderr: None,
        files: None,
        notes: None,
    };
    let at = reply.add_step(Step::Run(&step));

    let ran = match language {
        None => Err("The language must be python, bash, node, bun or deno.".to_owned()),
        Some(_) if code.trim().is_empty() => Err("There is no code to run.".to_owned()),
        Some(language) => match folder(app, reply, coding, loaded).await {
            Ok(folder) => app.sandbox.run_with(folder, language, code, fresh).await,
            Err(why) => Err(why),
        },
    };
    let answer = match ran {
        Ok(run) => {
            let out = coding.folder.as_ref().map(TurnFolder::out);
            let (outs, written): (Vec<String>, Vec<Written>) =
                keep_written(app, reply, out, &run.files)
                    .await
                    .into_iter()
                    .unzip();
            let slotted = match pictures {
                Some(pictures) => slot_pictures(pictures, &written),
                None => Vec::new(),
            };
            let given: Vec<String> = written.into_iter().map(|w| w.name).collect();
            step.state = if run.exit == Some(0) && !run.timed_out {
                State::Ok
            } else {
                State::Err
            };
            let mut answer = run_answer(&run, &outs, &given, &slotted, limits);
            if reached_for_network(&run.stdout) || reached_for_network(&run.stderr) {
                answer.push_str(&no_network());
            }
            answer.push_str(&format!(
                "\n\n{} of {} runs left in this answer.",
                limits.runs.saturating_sub(coding.runs),
                limits.runs
            ));
            step.exit = Some(run.exit);
            step.timed_out = Some(run.timed_out);
            step.stdout = Some(cut(&run.stdout, limits.output));
            step.stderr = Some(cut(&run.stderr, limits.output));
            step.files = Some(given);
            step.notes = Some(run.notes);
            answer
        }
        Err(why) => {
            let answer = format!("Error: {why}");
            step.state = State::Err;
            step.err = Some(why);
            answer
        }
    };
    reply.set_step(at, Step::Run(&step));
    reply.save().await;
    answer
}

/// The turn's folder in the sandbox, made the first time with copies of the originals, and given
/// those that came since (the pictures the turn made). Each run gives it the files of the skills
/// loaded and the documents read by then, and the conversation's repositories and packages when
/// some came since.
pub(super) async fn folder<'a>(
    app: &Arc<App>,
    reply: &Reply,
    coding: &'a mut Coding,
    loaded: &[UsedSkill],
) -> Result<&'a TurnFolder, String> {
    let originals: Vec<(String, PathBuf)> = coding
        .sandboxed
        .originals
        .iter()
        .map(|o| (o.name.clone(), o.path.clone()))
        .collect();
    match &mut coding.folder {
        None => {
            let sandbox = app.sandbox.clone();
            let turn = reply.message.id.clone();
            let mut made =
                tokio::task::spawn_blocking(move || sandbox.turn_folder(&turn, &originals))
                    .await
                    .map_err(|e| e.to_string())?
                    .map_err(|e| format!("Couldn't give the sandbox the files: {e}"))?;
            made.set_limits(coding.sandboxed.limits.sandbox());
            // the conversation's scratch folder, which the turn's runs start from and change
            if let Some(kept) = app.scratch.folder(&reply.conversation) {
                let path = made.path().to_owned();
                tokio::task::spawn_blocking(move || TurnFolder::give_scratch(&path, &kept))
                    .await
                    .map_err(|e| e.to_string())?
                    .map_err(|e| format!("Couldn't give the sandbox its scratch folder: {e}"))?;
            }
            coding.folder = Some(made);
        }
        Some(folder) if folder.given() < originals.len() => {
            let (path, given) = (folder.path().to_owned(), folder.given());
            let names = tokio::task::spawn_blocking(move || {
                TurnFolder::give_more(&path, given, &originals)
            })
            .await
            .map_err(|e| e.to_string())?
            .map_err(|e| format!("Couldn't give the sandbox the files that came: {e}"))?;
            folder.now_has(names);
        }
        Some(_) => {}
    }
    if !coding.repos_given {
        let path = coding.folder.as_ref().expect("made").path().to_owned();
        let repos = app.repos.of(&reply.conversation);
        tokio::task::spawn_blocking(move || TurnFolder::give_repos(&path, &repos))
            .await
            .map_err(|e| e.to_string())?
            .map_err(|e| format!("Couldn't give the sandbox the repositories: {e}"))?;
        coding.repos_given = true;
    }
    if !coding.packages_given {
        let (app, conversation) = (app.clone(), reply.conversation.clone());
        let mounts = tokio::task::spawn_blocking(move || app.packages.mounts(&conversation))
            .await
            .map_err(|e| e.to_string())?;
        coding.folder.as_mut().expect("made").give_packages(mounts);
        coding.packages_given = true;
    }
    let folder = coding.folder.as_ref().expect("made");
    let skills: Vec<(String, Vec<(String, PathBuf)>)> = loaded
        .iter()
        .map(|skill| {
            let files = skill
                .files
                .iter()
                .filter_map(|f| Some((f.name.clone(), app.store.attachment_path(&f.hash)?)))
                .filter(|(_, path)| path.is_file())
                .collect();
            (skill.name.clone(), files)
        })
        .collect();
    let path = folder.path().to_owned();
    tokio::task::spawn_blocking(move || TurnFolder::give_skills(&path, &skills))
        .await
        .map_err(|e| e.to_string())?
        .map_err(|e| format!("Couldn't give the sandbox the skills' files: {e}"))?;
    let documents: Vec<GivenDocument> = coding
        .documents
        .iter()
        .map(|read| {
            let files = read
                .files
                .iter()
                .filter_map(|(name, hash)| Some((name.clone(), app.store.attachment_path(hash)?)))
                .filter(|(_, path)| path.is_file())
                .collect();
            (read.document_type.clone(), read.topic.clone(), files)
        })
        .collect();
    let path = folder.path().to_owned();
    tokio::task::spawn_blocking(move || TurnFolder::give_documents(&path, &documents))
        .await
        .map_err(|e| e.to_string())?
        .map_err(|e| format!("Couldn't give the sandbox the documents' files: {e}"))?;
    Ok(folder)
}

/// A file a run wrote or the model downloaded, as the store keeps it.
pub(super) struct Written {
    pub(super) name: String,
    pub(super) hash: String,
    pub(super) mime: &'static str,
}

/// Adds the pictures among `written` that a workflow can take to those it may be handed, by
/// their file names. Answers their names.
pub(super) fn slot_pictures(pictures: &mut Vec<Picture>, written: &[Written]) -> Vec<String> {
    let mut names = Vec::new();
    for w in written.iter().filter(|w| loadable_picture(w.mime)) {
        // the same picture written again under the same name is there already
        if !pictures
            .iter()
            .any(|p| p.hash == w.hash && p.name.as_deref() == Some(&w.name))
        {
            pictures.push(Picture {
                hash: w.hash.clone(),
                name: Some(w.name.clone()),
            });
        }
        names.push(w.name.clone());
    }
    names
}

/// Keeps the files a run wrote or changed in the store, and names them on the reply in place of
/// earlier ones the code wrote under the same name; a file downloaded keeps its name, and the
/// one written takes another, as do two files of the run that would meet ([`reply_name`]).
/// Answers them, each with its name in `/work/out`.
async fn keep_written(
    app: &Arc<App>,
    reply: &mut Reply,
    out: Option<PathBuf>,
    files: &[sandbox::OutFile],
) -> Vec<(String, Written)> {
    let Some(out) = out else {
        return Vec::new();
    };
    let mut kept = reply.field("files");
    let outs: Vec<&str> = files.iter().map(|f| f.name.as_str()).collect();
    let mut given: Vec<String> = Vec::new();
    let mut names = Vec::new();
    for file in files.iter().filter(|f| f.changed) {
        let path = out.join(&file.name);
        let mime = sandbox::mime_for(&file.name);
        let stored = app
            .store
            .run(move |store| {
                let bytes = std::fs::read(&path)?;
                store.upload(mime, &bytes)
            })
            .await;
        let hash = match stored {
            Ok(hash) => hash,
            Err(error) => {
                tracing::warn!(target: crate::telemetry::LOCAL,
                    "keeping {}, written in the sandbox: {error}",
                    file.name
                );
                continue;
            }
        };
        let name = reply_name(&kept, &file.name, &outs, &given);
        let mut entry = json!({"name": name, "hash": hash, "mime": mime, "size": file.size});
        if name != file.name {
            // its name in `/work/out`, so the file written again there replaces it
            entry["out"] = json!(file.name);
        }
        given.push(name.clone());
        match kept.iter().position(|k| k["name"] == name.as_str()) {
            Some(k) => kept[k] = entry,
            None => kept.push(entry),
        }
        names.push((file.name.clone(), Written { name, hash, mime }));
    }
    if !names.is_empty() {
        reply.set("files", json!(kept));
    }
    names
}

/// The name among the reply's files (`kept`) of a file the code wrote as `name` in `/work/out`,
/// where the run wrote `outs` and the files before it were given the names `given`:
/// - the one it was given when it was written before, in place of that file;
/// - else its own, in place of a file the code wrote before under it;
/// - else, when a file downloaded or one renamed has its name, the first after it (`name (2)`
///   and so on) that no file of the reply has, nor another the run wrote, nor one given in it;
///   so a file downloaded is never replaced, nor are two files of one run given one name.
fn reply_name(kept: &[Value], name: &str, outs: &[&str], given: &[String]) -> String {
    let renamed = kept
        .iter()
        .find(|k| k["out"] == name)
        .and_then(|k| k["name"].as_str());
    if let Some(earlier) = renamed {
        return earlier.to_owned();
    }
    let its_own = kept
        .iter()
        .filter(|k| k["name"] == name)
        .all(|k| !k["url"].is_string() && k.get("out").is_none());
    if its_own {
        return name.to_owned();
    }
    let taken: Vec<String> = kept
        .iter()
        .filter_map(|k| k["name"].as_str())
        .chain(outs.iter().copied())
        .map(str::to_owned)
        .chain(given.iter().cloned())
        .collect();
    sandbox::unique_name(name, &taken)
}

/// What languages and tools print when code tries the network and can't: Python's, Node's,
/// bun's, Deno's, curl's and wget's, among others.
const NETWORK_ERRORS: [&str; 9] = [
    "Temporary failure in name resolution",
    "Name or service not known",
    "getaddrinfo",
    "ENOTFOUND",
    "EAI_AGAIN",
    "Network is unreachable",
    "Could not resolve host",
    "unable to resolve host address",
    "dns error",
];

/// What the model is told after the output of code that tried the network: the tools that
/// fetch for it, which come with this one.
fn no_network() -> String {
    format!(
        "\n\nThe sandbox has no network, so code can't fetch anything itself: {DOWNLOAD_TOOL} \
         brings a file in, {CLONE_TOOL} a git repository and {INSTALL_TOOL} packages, for code to \
         find in /work/in, /work/in/repos and the packages' folders."
    )
}

/// Whether what a run printed says it tried to reach the network.
fn reached_for_network(printed: &str) -> bool {
    NETWORK_ERRORS.iter().any(|error| printed.contains(error))
}

/// What the model is told of a run: how it ended, what it printed (at most `limits.output`
/// characters of each), the files in `out`, and which of those it wrote a workflow can take.
fn run_answer(
    run: &sandbox::Run,
    // the files it wrote, by their names in `/work/out`, and as the reply's files name them
    outs: &[String],
    given: &[String],
    slotted: &[String],
    limits: CodeLimits,
) -> String {
    let output = limits.output;
    let mut parts = vec![match run.exit {
        _ if run.timed_out => format!(
            "Stopped: it ran out of time ({}).",
            sandbox::spoken(limits.sandbox().time)
        ),
        Some(code) => format!("Exit code {code}."),
        None => "It ended without an exit code.".to_owned(),
    }];
    if !run.stdout.is_empty() {
        parts.push(format!("Output:\n{}", cut(&run.stdout, output)));
    }
    if !run.stderr.is_empty() {
        parts.push(format!("Errors:\n{}", cut(&run.stderr, output)));
    }
    if run.stdout.is_empty() && run.stderr.is_empty() {
        parts.push("It printed nothing.".to_owned());
    }
    if !run.files.is_empty() {
        let listed: Vec<String> = run
            .files
            .iter()
            .map(|f| {
                let given = outs.iter().position(|o| *o == f.name).map(|k| &given[k]);
                let new = match given {
                    Some(name) if *name != f.name => format!(
                        ", written now; the user gets it as {name}, as another file of the \
                         reply has its name"
                    ),
                    Some(_) => ", written now".to_owned(),
                    None => String::new(),
                };
                format!("{} ({}{new})", f.name, size_text(f.size))
            })
            .collect();
        parts.push(format!("Files in /work/out: {}.", listed.join(", ")));
    }
    if !given.is_empty() {
        parts.push(format!("The user can download: {}.", given.join(", ")));
    }
    if !slotted.is_empty() {
        parts.push(format!(
            "generate_image takes {} by file name, in a slot that takes a picture.",
            slotted.join(", ")
        ));
    }
    parts.extend(run.notes.iter().cloned());
    parts.join("\n\n")
}

#[cfg(test)]
mod tests {
    use super::{
        CodeLimits, Written, no_network, reached_for_network, reply_name, run_answer, slot_pictures,
    };
    use crate::sandbox::{OutFile, Run};
    use crate::turns::request::{Picture, cut, run_tool};
    use serde_json::json;

    #[test]
    fn code_that_reached_for_the_network_is_told_which_tools_fetch() {
        for printed in [
            "urllib.error.URLError: <urlopen error [Errno -3] Temporary failure in name resolution>",
            "Error: getaddrinfo ENOTFOUND tile.openstreetmap.org",
            "curl: (6) Could not resolve host: example.com",
            "TypeError: error sending request: dns error: failed to lookup address",
        ] {
            assert!(reached_for_network(printed), "{printed}");
        }
        assert!(!reached_for_network("NameError: name 'x' is not defined"));
        let hint = no_network();
        assert!(hint.contains("download_file") && hint.contains("clone_repo"));
    }

    #[test]
    fn pictures_code_writes_can_go_to_a_workflow_by_name_and_the_model_is_told() {
        let written = |name: &str, hash: &str, mime| Written {
            name: name.into(),
            hash: hash.into(),
            mime,
        };
        let mut pictures = vec![Picture {
            hash: "aaaa".into(),
            name: None,
        }];
        let run = [
            written("cropped.png", "bbbb", "image/png"),
            written("table.csv", "cccc", "text/csv"),
            written("chart.svg", "dddd", "image/svg+xml"),
        ];
        assert_eq!(slot_pictures(&mut pictures, &run), ["cropped.png"]);
        // written again the same: one picture; changed: the new one too, found first by name
        slot_pictures(&mut pictures, &run);
        slot_pictures(
            &mut pictures,
            &[written("cropped.png", "eeee", "image/png")],
        );
        let hashes: Vec<&str> = pictures.iter().map(|p| p.hash.as_str()).collect();
        assert_eq!(hashes, ["aaaa", "bbbb", "eeee"]);

        let ran = Run {
            exit: Some(0),
            timed_out: false,
            stdout: String::new(),
            stderr: String::new(),
            files: vec![OutFile {
                name: "cropped.png".into(),
                size: 2400,
                changed: true,
            }],
            notes: Vec::new(),
        };
        let given = ["cropped.png".to_owned()];
        assert_eq!(
            run_answer(&ran, &given, &given, &given, CodeLimits::default()),
            "Exit code 0.\n\nIt printed nothing.\n\n\
             Files in /work/out: cropped.png (2 kB, written now).\n\n\
             The user can download: cropped.png.\n\n\
             generate_image takes cropped.png by file name, in a slot that takes a picture."
        );
    }

    #[test]
    fn long_output_is_cut_saying_how_much() {
        assert_eq!(cut("short", 10), "short");
        assert_eq!(cut("åäöabc", 3), "åäö\n[cut: 3 more characters]");
    }

    #[test]
    fn the_model_is_told_how_a_run_ended() {
        let stopped = Run {
            exit: None,
            timed_out: true,
            stdout: String::new(),
            stderr: String::new(),
            files: vec![OutFile {
                name: "old.csv".into(),
                size: 2400,
                changed: false,
            }],
            notes: vec!["Stopped after 5 minutes; its output and files are lost.".into()],
        };
        assert_eq!(
            run_answer(&stopped, &[], &[], &[], CodeLimits::default()),
            "Stopped: it ran out of time (5 minutes).\n\nIt printed nothing.\n\n\
             Files in /work/out: old.csv (2 kB).\n\n\
             Stopped after 5 minutes; its output and files are lost."
        );
        let failed = Run {
            exit: Some(1),
            timed_out: false,
            stdout: String::new(),
            stderr: "NameError: x\n".into(),
            files: Vec::new(),
            notes: Vec::new(),
        };
        assert_eq!(
            run_answer(&failed, &[], &[], &[], CodeLimits::default()),
            "Exit code 1.\n\nErrors:\nNameError: x\n"
        );
    }

    #[test]
    fn settings_set_the_limits_within_bounds_and_the_tool_says_them() {
        let limits =
            |settings: serde_json::Value| CodeLimits::from_settings(settings.as_object().unwrap());
        assert_eq!(limits(serde_json::json!({})), CodeLimits::default());
        assert_eq!(
            limits(serde_json::json!(
                {"codeRuns": 12, "codeOutput": 20_000, "codeTime": 90, "codeMemory": 4,
                 "codeFiles": 250, "codeViews": 80, "codeScratchMb": 500, "codeSwap": 3,
                 "cloneMb": 1000, "packagesMb": 512, "packageCacheMb": 4096}
            )),
            CodeLimits {
                runs: 12,
                output: 20_000,
                time: 90,
                memory: 4,
                swap: 3,
                files: 250,
                views: 80,
                scratch_mb: 500,
                clone_mb: 1000,
                packages_mb: 512,
                package_cache_mb: 4096,
                ..CodeLimits::default()
            }
        );
        assert_eq!(
            limits(serde_json::json!(
                {"codeRuns": 0, "codeOutput": 5, "codeTime": 0, "codeMemory": 0, "codeFiles": 0,
                 "codeViews": 0, "codeScratchMb": 0, "codeSwap": 0, "cloneMb": 0,
                 "packagesMb": 0, "packageCacheMb": 0}
            )),
            CodeLimits {
                runs: 1,
                output: CodeLimits::LEAST_OUTPUT,
                time: CodeLimits::LEAST_TIME,
                memory: 1,
                swap: 0,
                files: 1,
                views: 1,
                scratch_mb: CodeLimits::LEAST_SCRATCH_MB,
                clone_mb: 1,
                packages_mb: CodeLimits::LEAST_PACKAGES_MB,
                package_cache_mb: CodeLimits::LEAST_PACKAGE_CACHE_MB,
                ..CodeLimits::default()
            }
        );
        assert_eq!(
            limits(serde_json::json!({
                "codeRuns": 1_000_000, "codeOutput": 1_000_000,
                "codeTime": 1_000_000, "codeMemory": 1_000_000, "codeFiles": 1_000_000,
                "codeViews": 1_000_000, "codeScratchMb": 1_000_000, "codeSwap": 1_000_000,
                "cloneMb": 1_000_000, "packagesMb": 1_000_000, "packageCacheMb": 1_000_000
            })),
            CodeLimits {
                runs: CodeLimits::MOST_RUNS,
                output: CodeLimits::MOST_OUTPUT,
                time: CodeLimits::MOST_TIME,
                memory: CodeLimits::MOST_MEMORY,
                swap: CodeLimits::MOST_SWAP,
                files: CodeLimits::MOST_FILES,
                views: CodeLimits::MOST_VIEWS,
                scratch_mb: CodeLimits::MOST_SCRATCH_MB,
                clone_mb: CodeLimits::MOST_CLONE_MB,
                packages_mb: CodeLimits::MOST_PACKAGES_MB,
                package_cache_mb: CodeLimits::MOST_PACKAGE_CACHE_MB,
                ..CodeLimits::default()
            }
        );
        // not a whole number: the default
        assert_eq!(
            limits(serde_json::json!(
                {"codeRuns": "lots", "codeOutput": -3, "codeTime": 1.5, "codeMemory": "2g",
                 "codeFiles": "all", "codeViews": -1, "codeSwap": "none"}
            )),
            CodeLimits::default()
        );

        let tool = run_tool(
            "Python 3.13.",
            CodeLimits {
                runs: 12,
                output: 20_000,
                time: 90,
                memory: 4,
                files: 250,
                ..CodeLimits::default()
            },
        );
        let description = tool["function"]["description"].as_str().unwrap();
        assert!(description.contains("cut at 20000 characters each"));
        assert!(description.contains("up to 12 times in one answer"));
        assert!(description.contains("A run may take at most 90 seconds"));
        assert!(description.contains("the sandbox may use 4 GB of memory"));
        assert!(description.contains("At most 250 files, 50 MB in all."));
        // what lasts through the answer, and how to start over
        assert!(description.contains("Python keeps its variables and imports"));
        let fresh = &tool["function"]["parameters"]["properties"]["fresh"];
        assert_eq!(fresh["type"], "boolean");
    }

    #[test]
    fn the_run_tool_is_the_same_whatever_files_the_conversation_has() {
        // the files are named with their messages: the tools go at the top of the prompt, and a
        // change there has the model read the whole conversation again
        let tool = run_tool("Python 3.13.", CodeLimits::default());
        let description = tool["function"]["description"].as_str().unwrap();
        assert!(description.contains("as \"(In /work/in: photo.png.)\""));
        assert!(description.ends_with("The sandbox has:\nPython 3.13."));
    }

    #[test]
    fn code_writing_a_name_a_download_has_takes_another() {
        let kept = vec![
            json!({"name": "towns.csv", "hash": "a", "url": "https://example.com/towns.csv"}),
            json!({"name": "towns (2).csv", "hash": "b", "url": "https://example.com/2024/towns.csv"}),
            json!({"name": "plot.png", "hash": "c"}),
            json!({"name": "towns (3).csv", "hash": "d"}),
        ];
        let none: &[String] = &[];
        // a file the code wrote before is replaced; a download never is
        assert_eq!(reply_name(&kept, "plot.png", &[], none), "plot.png");
        assert_eq!(reply_name(&kept, "new.txt", &[], none), "new.txt");
        assert_eq!(reply_name(&kept, "towns.csv", &[], none), "towns (4).csv");
        // nor is a name another file of the run has, or one given before it in the run
        let outs = ["towns.csv", "towns (4).csv"];
        assert_eq!(reply_name(&kept, "towns.csv", &outs, none), "towns (5).csv");
        let given = ["towns (4).csv".to_owned()];
        assert_eq!(reply_name(&kept, "towns.csv", &[], &given), "towns (5).csv");
        // a file renamed so, written again, is in its place
        let mut kept = kept;
        kept.push(json!({"name": "towns (5).csv", "hash": "e", "out": "towns.csv"}));
        assert_eq!(reply_name(&kept, "towns.csv", &outs, none), "towns (5).csv");
        // and its name is no longer free for a file of its own
        assert_eq!(
            reply_name(&kept, "towns (5).csv", &["towns (5).csv"], none),
            "towns (5) (2).csv"
        );
    }
}
