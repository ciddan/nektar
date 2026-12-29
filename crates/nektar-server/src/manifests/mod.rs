//! A project's manifests, read from the turn's folder and rebuilt, filtered, for the fetch
//! container (fetch.rs) to install: `package.json`, `deno.json`, `pyproject.toml`,
//! `requirements.txt`, and their lockfiles and workspaces.
//!
//! Neither where a manifest comes from is trusted: a cloned repository is content from the web,
//! and `/work/out` is what the model's code wrote. So nothing of them goes to the fetch
//! container as it was. Each dependency is kept only when it names a package on the public
//! registry by a version range (`dropped` says which weren't, and why), and a new manifest is
//! written from those alone: no scripts, no configuration, no other sources. A lockfile goes as
//! it is, but only when every package in it is on the registry with its hash, and nothing was
//! dropped that it pins; else it is left out, and the install resolves afresh.
//!
//! Workspaces are read too: their members' manifests, filtered alike, found by the globs the
//! project gives, within its own folder alone.
//!
//! What is read here is in the turn's folder on this machine, a file at most [`MAX_FILE`] long.
//! The functions that filter a manifest's text are pure, and tested on hostile input.

mod deno;
pub(crate) mod npm;
mod python;
mod yaml;

pub use self::yaml::read as read_yaml;

use std::path::{Component, Path, PathBuf};

pub use crate::ecosystems::Language;
use crate::fetch::{Installer, Registries};

/// The most of a manifest or lockfile that is read, in bytes.
pub const MAX_FILE: u64 = 16 << 20;
/// The most members a workspace may have.
const MAX_MEMBERS: usize = 200;
/// How deep a workspace's globs look for members.
const MAX_DEPTH: usize = 6;

/// Where the registries keep their packages: what a lockfile's entries may point at.
#[derive(Clone, Debug)]
pub struct Origins {
    /// npm's registry, ending in `/`: its tarballs are under it
    pub npm: String,
    /// JSR's npm-compatible registry, ending in `/`: the `@jsr/` scope's tarballs are under it
    pub jsr_npm: String,
    /// PyPI's simple index
    pub pypi: String,
    /// where PyPI's files are, ending in `/`
    pub pypi_files: String,
}

impl Origins {
    /// The registries' origins: PyPI's files are on files.pythonhosted.org, or on a stand-in
    /// index's own host.
    pub fn of(registries: &Registries) -> Self {
        let slash = |url: &str| format!("{}/", url.trim_end_matches('/'));
        let pypi_files = if registries.pypi.starts_with("https://pypi.org/") {
            "https://files.pythonhosted.org/".to_owned()
        } else {
            url::Url::parse(&registries.pypi)
                .map(|u| u.origin().ascii_serialization() + "/")
                .unwrap_or_else(|_| slash(&registries.pypi))
        };
        Origins {
            npm: slash(&registries.npm),
            jsr_npm: slash(&registries.jsr_npm),
            pypi: registries.pypi.trim_end_matches('/').to_owned(),
            pypi_files,
        }
    }
}

/// Something the filter left out, and why.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Dropped {
    /// what it was: a dependency as written (`tools: github:me/tools`), a field, a file
    pub what: String,
    pub why: String,
}

impl Dropped {
    fn new(what: impl Into<String>, why: impl Into<String>) -> Self {
        Dropped {
            what: what.into(),
            why: why.into(),
        }
    }
}

/// The lockfile, as the filter found it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Lock {
    /// the project has none
    None,
    /// kept, by its name
    Kept(String),
    /// left out, and why: the install resolves afresh
    Dropped { name: String, why: String },
}

impl Lock {
    /// The lockfile `name`, `checked`: its text, which goes among the project's `files` as it
    /// is, or why it is left out. What is checked of it, and when a project has none, is each
    /// format's.
    fn settle(
        name: &str,
        checked: Result<String, String>,
        files: &mut Vec<(String, String)>,
    ) -> Lock {
        match checked {
            Ok(text) => {
                files.push((name.to_owned(), text));
                Lock::Kept(name.to_owned())
            }
            Err(why) => Lock::Dropped {
                name: name.to_owned(),
                why,
            },
        }
    }
}

/// A project rebuilt for the fetch container.
#[derive(Debug)]
pub struct Rebuilt {
    pub installer: Installer,
    /// the files the fetch container is given: each its path in the project, and its text
    pub files: Vec<(String, String)>,
    pub dropped: Vec<Dropped>,
    pub lock: Lock,
    /// every Python requirement has its hash, and is installed only with it
    pub hashes: bool,
    /// what was asked for at the top, for the reply: each a name and its version range
    pub asked: Vec<(String, String)>,
    /// how many workspace members it has, besides the root
    pub members: usize,
}

impl Rebuilt {
    fn new(installer: Installer) -> Self {
        Rebuilt {
            installer,
            files: Vec::new(),
            dropped: Vec::new(),
            lock: Lock::None,
            hashes: false,
            asked: Vec::new(),
            members: 0,
        }
    }

    pub fn language(&self) -> Language {
        self.installer.language()
    }

    /// Each package asked for once, as it was first: one may be in two lists, or on two lines.
    fn asked_once(mut self) -> Self {
        let mut seen = std::collections::HashSet::new();
        self.asked.retain(|(name, _)| seen.insert(name.clone()));
        self
    }
}

/// The manifest at `manifest`, a file in the turn's folder, rebuilt with its lockfile and its
/// workspace's members, or why it can't be. Which manifest it is decides how it installs.
pub fn read(manifest: &Path, origins: &Origins) -> Result<Rebuilt, String> {
    let name = manifest
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or_default();
    let project = manifest.parent().ok_or("The manifest has no folder.")?;
    let rebuilt = match name {
        "package.json" => npm::read(project, origins),
        "deno.json" | "deno.jsonc" => deno::read(project, name, origins),
        "pyproject.toml" | "uv.lock" => python::read_project(project, origins),
        "requirements.txt" => python::read_requirements(manifest),
        _ if name.ends_with(".txt") => python::read_requirements(manifest),
        _ => Err(format!(
            "{name} isn't a manifest that can be installed: give a package.json, deno.json, \
             pyproject.toml, uv.lock or requirements.txt."
        )),
    };
    rebuilt.map(Rebuilt::asked_once)
}

/// A list of packages for a script without a project, as a manifest of `language`'s, rebuilt
/// as one would be: each `name`, `name@range`, or for Deno `jsr:@scope/name@range` or
/// `npm:name@range`; for Python a requirement (`name>=1.2`).
pub fn from_packages(language: Language, packages: &[String]) -> Result<Rebuilt, String> {
    let packages: Vec<&str> = packages
        .iter()
        .map(|p| p.trim())
        .filter(|p| !p.is_empty())
        .collect();
    if packages.is_empty() {
        return Err("Name the packages to install.".to_owned());
    }
    let rebuilt = match language {
        Language::Node => npm::from_packages(&packages),
        Language::Deno => deno::from_packages(&packages),
        Language::Python => python::from_packages(&packages),
    };
    rebuilt.map(Rebuilt::asked_once)
}

/// Whether a lockfile's `text` says nothing: blank, or comments alone.
fn blank(text: &str) -> bool {
    text.lines().map(str::trim).all(|line| {
        line.is_empty() || line.starts_with('#') || line.starts_with("//") || line == "\u{feff}"
    })
}

/// A file of the project's, read: none when it isn't there, an error when it is too large or
/// can't be read.
fn read_file(path: &Path) -> Result<Option<String>, String> {
    let meta = match std::fs::symlink_metadata(path) {
        Ok(meta) => meta,
        Err(_) => return Ok(None),
    };
    let name = path
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    if !meta.is_file() {
        return Ok(None);
    }
    if meta.len() > MAX_FILE {
        return Err(format!(
            "{name} is larger than {} MB, the most read.",
            MAX_FILE >> 20
        ));
    }
    std::fs::read_to_string(path)
        .map(Some)
        .map_err(|e| format!("Couldn't read {name}: {e}"))
}

/// The members of a workspace in `root`, by the `patterns` it gives (`packages/*`,
/// `apps/**`, and `!` before one to leave out): each a folder within `root` that has `manifest`,
/// by its path in it. A pattern reaching outside `root` (absolute, or with `..`) is dropped,
/// and so is a folder that is a link to somewhere else.
fn members(root: &Path, patterns: &[String], manifest: &str) -> (Vec<String>, Vec<Dropped>) {
    let mut dropped = Vec::new();
    let mut include: Vec<Vec<String>> = Vec::new();
    let mut exclude: Vec<Vec<String>> = Vec::new();
    for pattern in patterns {
        let (negated, glob) = match pattern.strip_prefix('!') {
            Some(glob) => (true, glob),
            None => (false, pattern.as_str()),
        };
        let glob = glob.trim().trim_start_matches("./").trim_end_matches('/');
        let path = Path::new(glob);
        let inside = !glob.is_empty()
            && path
                .components()
                .all(|c| matches!(c, Component::Normal(_) | Component::CurDir));
        if !inside {
            dropped.push(Dropped::new(
                format!("workspace {pattern}"),
                "it reaches outside the project's folder",
            ));
            continue;
        }
        let parts = glob.split('/').map(str::to_owned).collect();
        if negated {
            exclude.push(parts);
        } else {
            include.push(parts);
        }
    }
    let real_root = std::fs::canonicalize(root).unwrap_or_else(|_| root.to_owned());
    let mut found = Vec::new();
    let mut folders: Vec<(PathBuf, Vec<String>)> = vec![(root.to_owned(), Vec::new())];
    while let Some((folder, parts)) = folders.pop() {
        if parts.len() >= MAX_DEPTH {
            continue;
        }
        let Ok(entries) = std::fs::read_dir(&folder) else {
            continue;
        };
        for entry in entries.flatten() {
            // folders alone, not links to one: a link could lead out of the project
            if !entry.file_type().is_ok_and(|t| t.is_dir()) {
                continue;
            }
            let Ok(name) = entry.file_name().into_string() else {
                continue;
            };
            if name.starts_with('.') || name == "node_modules" {
                continue;
            }
            let mut path = parts.clone();
            path.push(name);
            let matches = |globs: &[Vec<String>]| globs.iter().any(|g| glob_matches(g, &path));
            if matches(&include) && !matches(&exclude) && entry.path().join(manifest).is_file() {
                let real = std::fs::canonicalize(entry.path()).unwrap_or_default();
                if real.starts_with(&real_root) {
                    found.push(path.join("/"));
                }
            }
            folders.push((entry.path(), path));
        }
    }
    found.sort();
    found.dedup();
    if found.len() > MAX_MEMBERS {
        dropped.push(Dropped::new(
            format!("{} workspace members", found.len() - MAX_MEMBERS),
            format!("a workspace is read to {MAX_MEMBERS} members"),
        ));
        found.truncate(MAX_MEMBERS);
    }
    (found, dropped)
}

/// Whether a path, part by part, matches a glob's parts: `*` and `?` within a part, `**` for any
/// number of them.
fn glob_matches(glob: &[String], path: &[String]) -> bool {
    match glob.split_first() {
        None => path.is_empty(),
        Some((first, rest)) if first == "**" => {
            (0..=path.len()).any(|skip| glob_matches(rest, &path[skip..]))
        }
        Some((first, rest)) => path
            .split_first()
            .is_some_and(|(part, path)| part_matches(first, part) && glob_matches(rest, path)),
    }
}

/// Whether a name matches a glob's part, of `*` and `?`.
fn part_matches(glob: &str, name: &str) -> bool {
    let (glob, name): (Vec<char>, Vec<char>) = (glob.chars().collect(), name.chars().collect());
    let (mut g, mut n, mut star, mut mark) = (0, 0, None, 0);
    while n < name.len() {
        if g < glob.len() && (glob[g] == '?' || glob[g] == name[n]) {
            (g, n) = (g + 1, n + 1);
        } else if g < glob.len() && glob[g] == '*' {
            (star, mark, g) = (Some(g), n, g + 1);
        } else if let Some(s) = star {
            (g, mark, n) = (s + 1, mark + 1, mark + 1);
        } else {
            return false;
        }
    }
    glob[g..].iter().all(|&c| c == '*')
}

#[cfg(test)]
mod tests {
    use std::fs;

    use super::*;

    #[test]
    fn a_package_asked_for_twice_is_listed_once() {
        let dir = tempfile::tempdir().unwrap();
        let manifest = dir.path().join("package.json");
        fs::write(
            &manifest,
            r#"{"dependencies": {"left-pad": "^1"}, "devDependencies": {"left-pad": "^1.1"}}"#,
        )
        .unwrap();
        let rebuilt = read(&manifest, &Origins::of(&Registries::default())).unwrap();
        assert_eq!(rebuilt.asked, [("left-pad".to_owned(), "^1".to_owned())]);
        let listed = ["nektar-hello==1.0".to_owned(), "nektar-hello>=1".to_owned()];
        let rebuilt = from_packages(Language::Python, &listed).unwrap();
        assert_eq!(rebuilt.asked.len(), 1, "{:?}", rebuilt.asked);
    }

    #[test]
    fn globs_match_parts_and_depths() {
        let parts = |s: &str| s.split('/').map(str::to_owned).collect::<Vec<_>>();
        let m = |glob: &str, path: &str| glob_matches(&parts(glob), &parts(path));
        assert!(m("packages/*", "packages/core"));
        assert!(!m("packages/*", "packages/core/inner"));
        assert!(m("apps/**", "apps/web/site"));
        assert!(m("**/lib-?", "a/b/lib-1"));
        assert!(m("libs/core", "libs/core"));
        assert!(m("*-app", "web-app"));
        assert!(!m("*-app", "web-lib"));
    }

    #[test]
    fn members_are_found_within_the_project_alone() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("app");
        for member in [
            "packages/a",
            "packages/b",
            "packages/b/test/fixture",
            "tools/x",
        ] {
            fs::create_dir_all(root.join(member)).unwrap();
            fs::write(root.join(member).join("package.json"), "{}").unwrap();
        }
        fs::create_dir_all(root.join("packages/no-manifest")).unwrap();
        // outside the project, and a link from inside to it
        fs::create_dir_all(dir.path().join("secret")).unwrap();
        fs::write(dir.path().join("secret/package.json"), "{}").unwrap();
        std::os::unix::fs::symlink(dir.path().join("secret"), root.join("packages/link")).unwrap();
        let patterns =
            ["packages/**", "!**/test/**", "../secret", "/etc", "tools/*"].map(str::to_owned);
        let (found, dropped) = members(&root, &patterns, "package.json");
        assert_eq!(found, ["packages/a", "packages/b", "tools/x"]);
        assert_eq!(
            dropped,
            [
                Dropped::new(
                    "workspace ../secret",
                    "it reaches outside the project's folder"
                ),
                Dropped::new("workspace /etc", "it reaches outside the project's folder"),
            ]
        );
    }

    #[test]
    fn a_stand_in_index_s_files_are_on_its_own_host() {
        let public = Origins::of(&Registries::default());
        assert_eq!(public.pypi_files, "https://files.pythonhosted.org/");
        assert_eq!(public.npm, "https://registry.npmjs.org/");
        let stand_in = Origins::of(&Registries {
            npm: "http://127.0.0.1:4000/npm".into(),
            jsr: "http://127.0.0.1:4000/jsr/".into(),
            jsr_npm: "http://127.0.0.1:4000/jsr-npm".into(),
            pypi: "http://127.0.0.1:4000/pypi/simple".into(),
        });
        assert_eq!(stand_in.pypi_files, "http://127.0.0.1:4000/");
        assert_eq!(stand_in.npm, "http://127.0.0.1:4000/npm/");
        assert_eq!(stand_in.jsr_npm, "http://127.0.0.1:4000/jsr-npm/");
    }
}
