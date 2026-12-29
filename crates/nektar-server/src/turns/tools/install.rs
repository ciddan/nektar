//! The install tool: packages the server installs for the model's code, from a manifest of the
//! turn's files or a list, kept with the conversation and given to its runs read-only (see
//! packages.rs, and manifests/ for what of a manifest is kept).

use std::path::{Component, Path, PathBuf};
use std::sync::Arc;

use serde::{Deserialize, Deserializer};
use serde_json::{Value, json};

use super::args::{self, text_if_any};
use super::code::{self, Coding};
use super::family::no_tool;
use super::outcome::{CanFail, Outcome, failed};
use super::shared::Calling;
use super::{CLONE_TOOL, DOWNLOAD_TOOL, Offered};
use crate::App;
use crate::fetch::{blocked_lines, blocked_note};
use crate::manifests::{self, Dropped, Language, Lock, Rebuilt};
use crate::packages::Installed;
use crate::repos;
use crate::sandbox::TurnFolder;
use crate::turns::reply::Reply;
use crate::turns::request::{UsedSkill, size_text};
use crate::turns::steps::{InstallStep, State, Step};

/// The most of what a failed installer printed that the model is given, in characters: its
/// end, where it says what failed.
const MODEL_OUTPUT: usize = 3000;
/// The most of it kept on the reply's step.
const STEP_OUTPUT: usize = 16_000;
pub const INSTALL_TOOL: &str = "install_packages";

/// The tool that installs packages for the code, each language's at most `most` bytes.
pub fn install_tool(most: u64) -> Value {
    let description = format!(
        "Install packages for the code you run: npm's for node and bun, JSR's and npm's for \
         deno, PyPI's for python. The server installs them outside the sandbox, from the public \
         registries alone, without running any package's install scripts, and Python's from \
         wheels alone; your runs in this conversation, now and in later answers, find them \
         read-only. Give manifest, the path of a project's package.json, deno.json, \
         pyproject.toml, uv.lock or requirements.txt in /work/in, /work/scratch or /work/out: \
         its lockfile and \
         workspace come with it, and a dependency that isn't on the registry by a version (git, \
         a URL, a path) is left out. Or, for a script, give packages and their language: node \
         takes name or name@range, deno jsr:@scope/name@range or npm:name@range, python \
         requirements such as pandas>=2. Installing a language's packages again replaces them. \
         At most {} of packages a language.",
        crate::fetch::limit_text(most)
    );
    json!({
        "type": "function",
        "function": {
            "name": INSTALL_TOOL,
            "description": description,
            "parameters": {
                "type": "object",
                "properties": {
                    "manifest": {"type": "string", "description": "the project's manifest, as /work/in/repos/<name>/package.json"},
                    "packages": {"type": "array", "items": {"type": "string"}, "description": "packages for a script, without a manifest"},
                    "language": {"type": "string", "enum": Language::ALL.map(|language| language.ecosystem().name), "description": "whose packages they are, with packages"},
                },
            },
        },
    })
}

/// Installs the packages a call asks for, with a step in the reply for it. Answers what the
/// model is given: what was installed and where the code finds it, what the filter left out,
/// or why nothing was installed.
pub(super) async fn install_packages(at: Calling<'_>) -> Outcome {
    let (app, call, reply, offered, shared) = (at.app, at.call, at.reply, at.offered, at.shared);
    let Some(coding) = &mut shared.coding else {
        return no_tool(&call.name);
    };
    let loaded = &shared.loaded;
    let Asked {
        manifest,
        packages,
        language,
    } = at.args.read();
    let manifest = manifest.as_deref();
    let mut step = InstallStep {
        manifest: manifest.map(str::to_owned),
        packages: manifest.is_none().then(|| packages.clone()),
        language: language.map(|language| language.ecosystem().name.to_owned()),
        project: manifest.map(project_name),
        installer: None,
        state: State::Run,
        err: None,
        output: None,
        dropped: None,
        lock: None,
        installed: None,
        count: None,
        size: None,
        path: None,
    };
    let at = reply.add_step(Step::Install(step.clone()));

    let rebuilt = match (manifest, language) {
        (Some(manifest), _) => read_manifest(app, reply, coding, loaded, manifest).await,
        (None, Some(language)) => manifests::from_packages(language, &packages),
        (None, None) if packages.is_empty() => Err(
            "Give a manifest's path, as /work/in/repos/<name>/package.json, or packages with \
             their language."
                .to_owned(),
        ),
        (None, None) => {
            let [others @ .., last] = &Language::ALL.map(|language| language.ecosystem().name);
            Err(format!(
                "Say which language the packages are: {} or {last}.",
                others.join(", ")
            ))
        }
    };
    let most = coding.limits.code.installs;
    let answer = match rebuilt {
        Err(why) => failed(&mut step, why),
        // (calls refused before anything is asked of the network, for no manifest there or nothing
        // to install, don't count)
        Ok(_) if coding.installs >= most => {
            step.fail("Install limit reached for this answer.".to_owned());
            let told = "Install limit reached for this answer: go on with the packages you have.";
            Outcome::past_limit(told)
        }
        Ok(rebuilt) => {
            coding.installs += 1;
            reply.set_step(at, Step::Install(step.clone()));
            let answer = install(app, reply, coding, &rebuilt, &mut step, offered).await;
            answer.and(&format!(
                "\n\n{} of {most} installs left in this answer.",
                most.saturating_sub(coding.installs)
            ))
        }
    };
    reply.set_step(at, Step::Install(step.clone()));
    reply.save().await;
    answer
}

/// What a call asks to install: a manifest, or packages and their language.
#[derive(Default, Deserialize)]
#[serde(default)]
struct Asked {
    #[serde(deserialize_with = "text_if_any")]
    manifest: Option<String>,
    #[serde(deserialize_with = "packages")]
    packages: Vec<String>,
    #[serde(deserialize_with = "language")]
    language: Option<Language>,
}

/// The packages, as a list of texts or as one text.
fn packages<'de, D: Deserializer<'de>>(from: D) -> Result<Vec<String>, D::Error> {
    args::with(from, |given| match given {
        Value::Array(list) => list
            .iter()
            .filter_map(Value::as_str)
            .map(str::to_owned)
            .collect(),
        // a model may give them as one string
        Value::String(list) => list
            .split([',', ' ', '\n'])
            .filter(|p| !p.trim().is_empty())
            .map(str::to_owned)
            .collect(),
        _ => Vec::new(),
    })
}

/// The language, by its name or by that of what runs it or installs for it.
fn language<'de, D: Deserializer<'de>>(from: D) -> Result<Option<Language>, D::Error> {
    args::with(from, |given| match given.as_str().map(str::trim) {
        Some("node" | "nodejs" | "javascript" | "js" | "bun" | "npm") => Some(Language::Node),
        Some("deno" | "typescript" | "ts") => Some(Language::Deno),
        Some("python" | "python3" | "pip") => Some(Language::Python),
        _ => None,
    })
}

/// Installs the project `rebuilt` for the conversation, and says so on its `step`. Answers what
/// the model is told.
async fn install(
    app: &Arc<App>,
    reply: &Reply,
    coding: &mut Coding,
    rebuilt: &Rebuilt,
    step: &mut InstallStep,
    offered: Offered,
) -> Outcome {
    let language = rebuilt.language();
    let path = language.ecosystem().path;
    step.language = Some(language.ecosystem().name.to_owned());
    step.installer = Some(rebuilt.installer.as_str().to_owned());
    step.dropped = (!rebuilt.dropped.is_empty()).then(|| {
        rebuilt
            .dropped
            .iter()
            .map(|d| (d.what.clone(), d.why.clone()))
            .collect()
    });
    step.lock = lock_text(&rebuilt.lock);
    let room = coding.limits.code.packages();
    match app
        .packages
        .install(&reply.conversation, rebuilt, room)
        .await
    {
        Ok(installed) => {
            // the runs after it are given it
            coding.packages_given = false;
            let mut answer = install_answer(rebuilt, &installed, path, step.project.as_deref());
            answer.push_str(&blocked_note(&installed.blocked));
            if !installed.blocked.is_empty() {
                step.output = Some(blocked_lines(&installed.blocked));
            }
            step.state = State::Ok;
            step.installed = Some(installed.versions);
            step.count = Some(installed.count);
            step.size = Some(installed.size);
            step.path = Some(path.to_owned());
            answer.into()
        }
        Err(wrong) => {
            let mut more = String::new();
            if wrong.output.as_deref().is_some_and(not_found) {
                more.push_str(not_found_hint(offered));
            }
            more.push_str(&dropped_text(&rebuilt.dropped));
            if let Some(output) = &wrong.output {
                more.push_str(&format!(
                    "\n\nThe end of what it printed:\n{}",
                    tail(output, MODEL_OUTPUT)
                ));
            }
            // the hosts blocked for the user to see, not the model: a package chooses them
            let output = wrong.output.map(|o| tail(&o, STEP_OUTPUT));
            step.output = match (blocked_lines(&wrong.blocked), output) {
                (lines, output) if lines.is_empty() => output,
                (lines, output) => Some(lines + &output.unwrap_or_default()),
            };
            failed(step, wrong.why).and(&more)
        }
    }
}

/// The manifest at `given`, a path in the turn's folder, rebuilt: a folder stands for the
/// manifest in it.
async fn read_manifest(
    app: &Arc<App>,
    reply: &Reply,
    coding: &mut Coding,
    loaded: &[UsedSkill],
    given: &str,
) -> Result<Rebuilt, String> {
    let folder = code::folder(app, reply, coding, loaded).await?;
    let path = in_turn_folder(folder, given)?;
    let origins = app.packages.origins();
    let given = given.to_owned();
    tokio::task::spawn_blocking(move || {
        let path = if path.is_dir() {
            // in the languages' order: a project with two languages' is the first's
            let names = Language::ALL.map(|language| language.ecosystem().manifests);
            let names = names.concat();
            names
                .iter()
                .map(|name| path.join(name))
                .find(|p| p.is_file())
                .ok_or_else(|| format!("{given} has no manifest: none of {}.", names.join(", ")))?
        } else if path.is_file() {
            path
        } else {
            return Err(format!("There is no {given}."));
        };
        manifests::read(&path, &origins)
    })
    .await
    .map_err(|e| e.to_string())?
}

/// Where a path the model gave is in the turn's folder: under `/work/in`, `/work/out` for the
/// files the turn's runs wrote for the user (`/work/prev` too), or `/work/scratch` for their own
/// working files. Or why it isn't one.
fn in_turn_folder(folder: &TurnFolder, given: &str) -> Result<PathBuf, String> {
    let path = Path::new(given.trim());
    let (base, rest) = if let Ok(rest) = path.strip_prefix("/work/in") {
        (folder.path().join("in"), rest)
    } else if let Ok(rest) = path
        .strip_prefix("/work/out")
        .or_else(|_| path.strip_prefix("/work/prev"))
    {
        (folder.out(), rest)
    } else if let Ok(rest) = path.strip_prefix("/work/scratch") {
        (folder.scratch(), rest)
    } else {
        return Err(format!(
            "{given} isn't in /work/in, /work/scratch or /work/out: give the manifest's path \
             there, as /work/in/repos/<name>/package.json."
        ));
    };
    if !rest.components().all(|c| matches!(c, Component::Normal(_))) {
        return Err(format!("{given} isn't a path within the turn's files."));
    }
    Ok(base.join(rest))
}

/// What the packages of a manifest at `given` are for, as the reply names them: its folder,
/// or the manifest itself when it is at the top of /work/in or /work/out.
fn project_name(given: &str) -> String {
    let path = Path::new(given.trim().trim_end_matches('/'));
    let name = |p: &Path| p.file_name().map(|n| n.to_string_lossy().into_owned());
    let is_manifest = path
        .extension()
        .is_some_and(|e| matches!(e.to_str(), Some("json" | "jsonc" | "toml" | "txt" | "lock")));
    let folder = if is_manifest {
        path.parent()
    } else {
        Some(path)
    };
    match folder {
        Some(folder)
            if !matches!(
                folder.to_str(),
                Some("/work/in" | "/work/out" | "/work/prev" | "/work/scratch" | "/work" | "/")
            ) =>
        {
            name(folder).unwrap_or_else(|| given.to_owned())
        }
        _ => name(path).unwrap_or_else(|| given.to_owned()),
    }
}

/// The lockfile, as the step says it.
fn lock_text(lock: &Lock) -> Option<String> {
    match lock {
        Lock::None => None,
        Lock::Kept(name) => Some(format!("{name} kept: it pinned the versions")),
        Lock::Dropped { name, why } => Some(format!(
            "{name} left out, as {why}: the versions were resolved afresh"
        )),
    }
}

/// What the model is told of what the filter left out, and, for a dependency from a git
/// repository or an address, the tool that fetches it (both come with this one).
fn dropped_text(dropped: &[Dropped]) -> String {
    if dropped.is_empty() {
        return String::new();
    }
    let lines: Vec<String> = dropped
        .iter()
        .map(|d| format!("- {}: {}", d.what, d.why))
        .collect();
    let mut text = format!(
        "\n\nLeft out, as packages are installed from the registries alone:\n{}",
        lines.join("\n")
    );
    let mut repositories = Vec::new();
    let mut files = Vec::new();
    for (tool, address) in dropped.iter().filter_map(|d| fetched_elsewhere(&d.what)) {
        let list = if tool == CLONE_TOOL {
            &mut repositories
        } else {
            &mut files
        };
        if !list.contains(&address) {
            list.push(address);
        }
    }
    if !repositories.is_empty() {
        text.push_str(&format!(
            "\n\n{CLONE_TOOL} fetches a repository left out ({}): code finds it in \
             /work/in/repos, and can use it from there.",
            repositories.join(", ")
        ));
    }
    if !files.is_empty() {
        text.push_str(&format!(
            "\n\n{DOWNLOAD_TOOL} fetches a file left out ({}): code finds it in /work/in.",
            files.join(", ")
        ));
    }
    text
}

/// Where a dependency left out, as written (`tools: github:me/tools`, `x @ https://…/x.whl`),
/// comes from, when it's a git repository or a file at an address: the tool that fetches it,
/// and the address it takes.
fn fetched_elsewhere(what: &str) -> Option<(&'static str, String)> {
    for word in what.split_whitespace() {
        let word = word.trim_matches(|c| matches!(c, '"' | '\'' | ',' | ';'));
        let (git, word) = match word.strip_prefix("git+") {
            Some(rest) => (true, rest),
            None => (false, word),
        };
        for (shorthand, host) in [("github:", "github.com"), ("gitlab:", "gitlab.com")] {
            if let Some(path) = word.strip_prefix(shorthand) {
                let path = path.split(['#', '@']).next().unwrap_or_default();
                return Some((CLONE_TOOL, format!("https://{host}/{path}")));
            }
        }
        let Ok(mut url) = url::Url::parse(word) else {
            continue;
        };
        if !matches!(url.scheme(), "http" | "https") {
            continue;
        }
        url.set_fragment(None);
        // a user name or token is no part of where it is, and isn't passed on
        let _ = url.set_username("");
        let _ = url.set_password(None);
        // the branch or tag after the path, as pip has it: `….git@v1`
        let path = url.path().to_owned();
        if (git || path.contains(".git@"))
            && let Some((before, _)) = path.rsplit_once('@')
        {
            url.set_path(before);
        }
        // a repository's own address, on GitHub or GitLab, in groups or not
        let named = repos::source(url.as_str(), &[]).is_ok_and(|source| {
            url.path().trim_matches('/').trim_end_matches(".git") == source.label
        });
        let tool = if git || url.path().ends_with(".git") || named {
            CLONE_TOOL
        } else {
            DOWNLOAD_TOOL
        };
        return Some((tool, url.to_string()));
    }
    None
}

/// What the model is told when the installer said a package isn't on the registry: to check
/// its name, with search when the answer has it.
fn not_found_hint(offered: Offered) -> &'static str {
    if offered.web {
        " A package wasn't found on the registry: check its name with search."
    } else {
        " A package wasn't found on the registry: check its name."
    }
}

/// What the installers print when a package isn't on the registry, in lower case: npm's,
/// pnpm's, Yarn's, bun's, Deno's and uv's.
const NOT_FOUND: [&str; 7] = [
    "e404",
    "404 not found",
    "err_pnpm_fetch_404",
    "couldn't find package",
    "could not find npm package",
    "could not find jsr package",
    "not found in the package registry",
];

/// Whether an installer's output says a package isn't on the registry.
fn not_found(output: &str) -> bool {
    let output = output.to_lowercase();
    NOT_FOUND.iter().any(|words| output.contains(words))
}

/// The end of `text`, its last `most` characters at most.
fn tail(text: &str, most: usize) -> String {
    let count = text.chars().count();
    if count <= most {
        return text.to_owned();
    }
    let start = text
        .char_indices()
        .nth(count - most)
        .map_or(0, |(at, _)| at);
    format!(
        "[cut: {} characters before]\n{}",
        count - most,
        &text[start..]
    )
}

/// So many packages, as a sentence says it.
fn packages_text(count: usize) -> String {
    match count {
        1 => "1 package".to_owned(),
        n => format!("{n} packages"),
    }
}

/// What the model is told of packages installed: how many and how large, the versions of
/// those asked for, where the code finds them, and what was left out.
fn install_answer(
    rebuilt: &Rebuilt,
    installed: &Installed,
    path: &str,
    project: Option<&str>,
) -> String {
    let language = rebuilt.language();
    let what = project.map_or_else(String::new, |p| format!(" for {p}"));
    let mut answer = format!(
        "Installed {}{what} with {}, {} in all.",
        packages_text(installed.count),
        rebuilt.installer.as_str(),
        size_text(installed.size)
    );
    answer.push(' ');
    answer.push_str(&match language {
        Language::Node => format!(
            "Code finds them read-only in {path}: node and bun import them from code anywhere in \
             /work, the run tool's and a repository's in /work/in/repos alike. Their commands are \
             in {path}/.bin."
        ),
        Language::Python => format!(
            "Code finds them read-only in {path}, on Python's path before the sandbox's own \
             packages, this answer's next runs included. Their commands are in {path}/bin. A \
             package Python already imported in this answer keeps its old version until a run \
             with fresh: true."
        ),
        Language::Deno => format!(
            "Deno finds them read-only in its cache, {path}: import them by the specifiers they \
             were asked by, as jsr:@std/path@^1, and only those load. To run a project's own \
             code, copy it to /tmp and run deno there with --cached-only."
        ),
    });
    answer.push_str(&format!(
        " Installing {} packages again replaces these.",
        language.ecosystem().title
    ));
    if !rebuilt.asked.is_empty() {
        let lines: Vec<String> = rebuilt
            .asked
            .iter()
            .map(
                |(name, spec)| match installed.versions.iter().find(|(n, _)| n == name) {
                    Some((_, version)) => format!("- {name} {version} ({spec})"),
                    None => format!("- {name} ({spec})"),
                },
            )
            .collect();
        answer.push_str(&format!("\n\nAsked for:\n{}", lines.join("\n")));
    }
    answer.push_str(&dropped_text(&rebuilt.dropped));
    if let Some(lock) = lock_text(&rebuilt.lock) {
        answer.push_str(&format!("\n\nThe lockfile: {lock}."));
    }
    answer
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fetch_proxy::Blocked;

    #[test]
    fn a_dependency_left_out_from_git_or_an_address_names_the_tool_that_fetches_it() {
        let fetched = |what: &str| fetched_elsewhere(what);
        let clone = |address: &str| Some((CLONE_TOOL, address.to_owned()));
        assert_eq!(
            fetched("tools: github:me/tools#v2"),
            clone("https://github.com/me/tools")
        );
        assert_eq!(
            fetched("lib: gitlab:group/lib"),
            clone("https://gitlab.com/group/lib")
        );
        assert_eq!(
            fetched("x: git+https://github.com/me/x.git#main"),
            clone("https://github.com/me/x.git")
        );
        assert_eq!(
            fetched("git+https://example.org/me/x@v1"),
            clone("https://example.org/me/x")
        );
        assert_eq!(
            fetched("x: https://github.com/me/x"),
            clone("https://github.com/me/x")
        );
        assert_eq!(
            fetched("x @ https://files.example/x-1.0-py3-none-any.whl"),
            Some((
                DOWNLOAD_TOOL,
                "https://files.example/x-1.0-py3-none-any.whl".to_owned()
            ))
        );
        assert_eq!(
            fetched("t: https://github.com/me/t/archive/v1.tar.gz"),
            Some((
                DOWNLOAD_TOOL,
                "https://github.com/me/t/archive/v1.tar.gz".to_owned()
            ))
        );
        assert_eq!(fetched("local: file:../lib"), None);
        // a token is left out, and a branch cut from the path alone
        assert_eq!(
            fetched("x: git+https://user:tok@github.com/me/x.git@v1"),
            clone("https://github.com/me/x.git")
        );
        assert_eq!(
            fetched("x: https://github.com/me/x/"),
            clone("https://github.com/me/x/")
        );
        assert_eq!(
            fetched("p: https://gitlab.com/g/s/p"),
            clone("https://gitlab.com/g/s/p")
        );
        assert_eq!(fetched("packageManager yarn@1"), None);

        let text = dropped_text(&[
            Dropped {
                what: "tools: github:me/tools".into(),
                why: "a git repository".into(),
            },
            Dropped {
                what: "engines".into(),
                why: "a field that isn't kept".into(),
            },
        ]);
        assert!(
            text.ends_with(
                "clone_repo fetches a repository left out (https://github.com/me/tools): code \
                 finds it in /work/in/repos, and can use it from there."
            ),
            "{text}"
        );
    }

    #[test]
    fn an_installer_saying_a_package_isn_t_there_is_heard() {
        assert!(not_found(
            "npm error code E404\nnpm error 404 Not Found - GET https://registry.npmjs.org/nope"
        ));
        assert!(not_found(
            "  × No solution found when resolving dependencies:\n  ╰─▶ Because nope was not found in the package registry"
        ));
        assert!(not_found(
            "error: Could not find npm package 'nope' matching '*'."
        ));
        assert!(!not_found(
            "npm error code ETARGET\nnpm error notarget No matching version"
        ));
    }

    #[test]
    fn a_manifest_s_project_is_named_by_its_folder() {
        assert_eq!(project_name("/work/in/repos/tools/package.json"), "tools");
        assert_eq!(project_name("/work/in/repos/tools"), "tools");
        assert_eq!(project_name("/work/in/repos/tools/"), "tools");
        assert_eq!(
            project_name("/work/out/requirements.txt"),
            "requirements.txt"
        );
        assert_eq!(project_name("/work/in/deno.json"), "deno.json");
    }

    #[test]
    fn the_model_is_told_what_was_installed_left_out_and_where() {
        let mut rebuilt = manifests::from_packages(
            Language::Python,
            &[
                "pandas>=2".to_owned(),
                "nektar-hello".to_owned(),
                "git+https://x/y".to_owned(),
            ],
        )
        .unwrap();
        rebuilt.lock = Lock::Dropped {
            name: "uv.lock".into(),
            why: "it pins what the filter left out".into(),
        };
        let installed = Installed {
            count: 7,
            size: 42_000_000,
            versions: vec![("pandas".into(), "2.2.3".into())],
            blocked: Blocked::default(),
        };
        assert_eq!(
            install_answer(&rebuilt, &installed, "/work/python-packages", None),
            "Installed 7 packages with uv, 42.0 MB in all. Code finds them read-only in \
             /work/python-packages, on Python's path before the sandbox's own packages, this \
             answer's next runs included. Their commands are in /work/python-packages/bin. A \
             package Python already imported in this answer keeps its old version until a run \
             with fresh: true. Installing Python packages again replaces these.\n\n\
             Asked for:\n- pandas 2.2.3 (pandas>=2)\n- nektar-hello (nektar-hello)\n\n\
             Left out, as packages are installed from the registries alone:\n\
             - git+https://x/y: a git repository\n\n\
             clone_repo fetches a repository left out (https://x/y): code finds it in \
             /work/in/repos, and can use it from there.\n\n\
             The lockfile: uv.lock left out, as it pins what the filter left out: the versions \
             were resolved afresh."
        );
    }

    #[test]
    fn the_model_is_told_where_node_s_and_deno_s_packages_are() {
        let told = |language, package: &str, path| {
            let rebuilt = manifests::from_packages(language, &[package.to_owned()]).unwrap();
            let installed = Installed {
                count: 1,
                size: 1000,
                versions: Vec::new(),
                blocked: Blocked::default(),
            };
            install_answer(&rebuilt, &installed, path, None)
        };
        assert_eq!(
            told(Language::Node, "left-pad", "/work/node_modules"),
            "Installed 1 package with pnpm, 1 kB in all. Code finds them read-only in \
             /work/node_modules: node and bun import them from code anywhere in /work, the run \
             tool's and a repository's in /work/in/repos alike. Their commands are in \
             /work/node_modules/.bin. Installing Node packages again replaces these.\n\n\
             Asked for:\n- left-pad (latest)"
        );
        assert_eq!(
            told(Language::Deno, "jsr:@std/path@^1", "/work/deno"),
            "Installed 1 package with deno, 1 kB in all. Deno finds them read-only in its \
             cache, /work/deno: import them by the specifiers they were asked by, as \
             jsr:@std/path@^1, and only those load. To run a project's own code, copy it to /tmp \
             and run deno there with --cached-only. Installing Deno packages again replaces \
             these.\n\nAsked for:\n- @std/path (jsr:@std/path@^1)"
        );
    }

    #[test]
    fn a_failed_install_s_output_is_kept_by_its_end() {
        assert_eq!(tail("abc", 5), "abc");
        assert_eq!(tail("abcdef", 2), "[cut: 4 characters before]\nef");
    }

    #[test]
    fn a_package_not_found_is_checked_with_search_only_when_there_is_search() {
        let web = |web| Offered {
            web,
            code: true,
            images: false,
        };
        assert!(not_found_hint(web(true)).ends_with("check its name with search."));
        assert!(not_found_hint(web(false)).ends_with("check its name."));
    }
}
