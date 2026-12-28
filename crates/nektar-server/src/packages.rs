//! The packages installed for a conversation's code (the `install_packages` tool,
//! turns/tools/install.rs): a set for each language, installed in the fetch container
//! (fetch.rs) from a project rebuilt from the chat's manifests (manifests/), and given to the
//! sandbox's runs read-only.
//!
//! A conversation's sets are kept in a folder of its own (`packages/<conversation>` in the data
//! folder), as its repositories are (repos.rs), so its later replies find them without
//! installing again: `node_modules` (the sandbox's `/work/node_modules`), `deno`
//! (`/work/deno`, Deno's cache) and `python` (`/work/python-packages`). Installing a language
//! again replaces its set, once the new one is whole. They go with the conversation.

use std::io;
use std::path::{Component, Path, PathBuf};

use serde_json::Value;

use crate::fetch::{Fetcher, Installer, Registries, Room, blocked_note};
use crate::fetch_proxy::Blocked;
use crate::manifests::{Language, Origins, Rebuilt};
use crate::sandbox::folder_size;

/// The folders of installs being made, in a conversation's folder: `.installing-<set>`.
const INSTALLING: &str = ".installing-";
/// How deep node_modules folders within each other are counted.
const NODE_DEPTH: usize = 12;

/// A language's set: its folder's name in the conversation's, and where the sandbox has it.
pub fn set_of(language: Language) -> (&'static str, &'static str) {
    match language {
        Language::Node => ("node_modules", "/work/node_modules"),
        Language::Deno => ("deno", "/work/deno"),
        Language::Python => ("python", "/work/python-packages"),
    }
}

/// A language as the step and the tool name it.
pub fn language_name(language: Language) -> &'static str {
    match language {
        Language::Node => "node",
        Language::Deno => "deno",
        Language::Python => "python",
    }
}

const LANGUAGES: [Language; 3] = [Language::Node, Language::Deno, Language::Python];

/// The sets a run is given: the conversation's folder, which the sandbox has whole and read-only
/// at `/work/.packages`, so a set installed while its container runs shows in it (a set is
/// replaced by a rename, which a mount of the set itself wouldn't see); and what Deno is told
/// of the registries, as it keeps its cache by their names.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Mounts {
    /// none for a conversation that can't keep packages
    pub folder: Option<PathBuf>,
    pub env: Vec<(&'static str, String)>,
}

/// Where the conversations' packages are, and how they are installed.
pub struct Packages {
    /// a folder for each conversation that has any
    root: PathBuf,
    fetcher: Fetcher,
    registries: Registries,
}

/// A set installed.
#[derive(Debug)]
pub struct Installed {
    /// how many packages it has, those they depend on included
    pub count: usize,
    /// what it takes on disk, in bytes
    pub size: u64,
    /// the version installed of each package asked for, by its name, as the manifest asked
    pub versions: Vec<(String, String)>,
    /// what it reached for that isn't the registries', which was blocked
    pub blocked: Blocked,
}

/// An install that failed: why, the end of what the installer printed, where it says, and what
/// the proxy refused it.
#[derive(Debug)]
pub struct Failed {
    pub why: String,
    pub output: Option<String>,
    pub blocked: Blocked,
}

impl From<String> for Failed {
    fn from(why: String) -> Self {
        Failed {
            why,
            output: None,
            blocked: Blocked::default(),
        }
    }
}

impl Packages {
    pub fn new(root: PathBuf, fetcher: Fetcher, registries: Registries) -> Self {
        Packages {
            root,
            fetcher,
            registries,
        }
    }

    /// Where the registries keep their packages, which a lockfile is checked against.
    pub fn origins(&self) -> Origins {
        Origins::of(&self.registries)
    }

    /// A conversation's folder, or none for an id that can't be one.
    fn folder(&self, conversation: &str) -> Option<PathBuf> {
        let valid = !conversation.is_empty()
            && conversation
                .bytes()
                .all(|c| c.is_ascii_alphanumeric() || c == b'-' || c == b'_');
        valid.then(|| self.root.join(conversation))
    }

    /// The languages a conversation has a set of.
    pub fn languages(&self, conversation: &str) -> Vec<Language> {
        let Some(folder) = self.folder(conversation) else {
            return Vec::new();
        };
        LANGUAGES
            .into_iter()
            .filter(|&l| real_dir(&folder.join(set_of(l).0)))
            .collect()
    }

    /// A conversation's sets, as a run is given them.
    pub fn mounts(&self, conversation: &str) -> Mounts {
        let Some(folder) = self.folder(conversation) else {
            return Mounts::default();
        };
        let mut mounts = Mounts {
            folder: Some(folder),
            env: Vec::new(),
        };
        for language in self.languages(conversation) {
            if language == Language::Deno {
                mounts.env = vec![
                    ("NPM_CONFIG_REGISTRY", self.registries.npm.clone()),
                    ("JSR_URL", self.registries.jsr.clone()),
                ];
            }
        }
        mounts
    }

    /// Gives conversation `to` the sets of `from`, as a fork of it: each file a hard link to
    /// its original, so a copy costs little. What `to` had goes. A set that couldn't be given
    /// whole is left out, and the fork's replies are told to install it again. Answers the
    /// first error, once the others are given.
    pub fn copy(&self, from: &str, to: &str) -> io::Result<()> {
        let (Some(source), Some(target)) = (self.folder(from), self.folder(to)) else {
            return Ok(());
        };
        let languages = self.languages(from);
        if languages.is_empty() {
            return Ok(());
        }
        match std::fs::remove_dir_all(&target) {
            Err(error) if error.kind() != io::ErrorKind::NotFound => return Err(error),
            _ => {}
        }
        let mut failed = None;
        for language in languages {
            let name = set_of(language).0;
            // named as an install being made, so a server that stops halfway leaves it to be
            // swept
            let staging = Staging(target.join(format!("{INSTALLING}{name}")));
            let from = source.join(name);
            let copied = link_set(&from, &from, &staging.0)
                .and_then(|()| std::fs::rename(&staging.0, target.join(name)));
            if let Err(error) = copied {
                failed.get_or_insert(error);
            }
        }
        failed.map_or(Ok(()), Err)
    }

    /// Removes the installs left half made, as a server that stopped while it installed leaves
    /// them: each conversation's.
    pub fn clean_up(&self) {
        let Ok(conversations) = std::fs::read_dir(&self.root) else {
            return;
        };
        for conversation in conversations.flatten() {
            sweep(&conversation.path());
        }
    }

    /// The conversations that have a folder here.
    pub fn conversations(&self) -> Vec<String> {
        crate::chat_folders::chats_in(&self.root, |id| self.folder(id).is_some())
    }

    /// Removes a conversation's sets, as the conversation goes.
    pub fn forget(&self, conversation: &str) {
        let Some(folder) = self.folder(conversation) else {
            return;
        };
        if let Err(error) = std::fs::remove_dir_all(&folder)
            && error.kind() != io::ErrorKind::NotFound
        {
            tracing::warn!(target: crate::telemetry::LOCAL, "could not remove {}: {error}", folder.display());
        }
    }

    /// Installs the project `rebuilt` for the conversation, within `room` (Settings): its
    /// language's set, in place of the one it had, if any. That stays if this install fails.
    pub async fn install(
        &self,
        conversation: &str,
        rebuilt: &Rebuilt,
        room: Room,
    ) -> Result<Installed, Failed> {
        let span = tracing::info_span!(
            "install packages",
            nektar.installer = rebuilt.installer.as_str(),
            nektar.packages = tracing::field::Empty,
            nektar.size = tracing::field::Empty,
            nektar.outcome = tracing::field::Empty,
        );
        let installed = self.install_now(conversation, rebuilt, room);
        let installed = tracing::Instrument::instrument(installed, span.clone()).await;
        match &installed {
            Ok(installed) => {
                span.record("nektar.packages", installed.count);
                span.record("nektar.size", installed.size);
                span.record("nektar.outcome", "ok");
            }
            Err(_) => {
                span.record("nektar.outcome", "failed");
                crate::telemetry::fail(&span, "the install failed");
            }
        }
        installed
    }

    async fn install_now(
        &self,
        conversation: &str,
        rebuilt: &Rebuilt,
        room: Room,
    ) -> Result<Installed, Failed> {
        let folder = self
            .folder(conversation)
            .ok_or("The conversation can't keep packages.".to_owned())?;
        let name = set_of(rebuilt.language()).0;
        let staging = Staging(folder.join(format!("{INSTALLING}{name}")));
        let (project, out) = (staging.0.join("project"), staging.0.join("out"));
        {
            let (folder, staging, files) =
                (folder.clone(), staging.0.clone(), rebuilt.files.clone());
            let (project, out) = (project.clone(), out.clone());
            tokio::task::spawn_blocking(move || {
                // an install left half made: by one stopped, or a server that stopped
                sweep(&folder);
                std::fs::create_dir_all(&staging)?;
                write_project(&project, &files)?;
                std::fs::create_dir_all(&out)
            })
            .await
            .map_err(|e| e.to_string())?
            .map_err(|e| format!("Couldn't make a folder for the packages: {e}"))?;
        }

        self.fetcher.ready().await?;
        let fetched = self
            .fetcher
            .fetch(rebuilt.installer, &project, &out, room, rebuilt.hashes)
            .await?;
        if !fetched.installed() {
            let exit = fetched.exit.map_or_else(
                || "it was stopped".to_owned(),
                |code| format!("exit code {code}"),
            );
            return Err(Failed {
                why: format!(
                    "{} couldn't install the packages ({exit}).{}{}",
                    rebuilt.installer.as_str(),
                    blocked_note(&fetched.blocked),
                    hint(rebuilt.installer, &fetched.output)
                ),
                output: Some(fetched.output),
                blocked: fetched.blocked,
            });
        }
        let blocked = fetched.blocked;

        let (installer, asked) = (rebuilt.installer, rebuilt.asked.clone());
        let target = folder.join(name);
        let from = out.join(installer.result());
        tokio::task::spawn_blocking(move || {
            checked_set(&from)?;
            let (count, versions) = match installer {
                Installer::Deno => deno_versions(&out, &asked),
                Installer::Uv => python_versions(&from, &asked),
                _ => node_versions(&from, &asked),
            };
            let size = folder_size(&from);
            if target.exists() {
                std::fs::remove_dir_all(&target)?;
            }
            std::fs::rename(&from, &target)?;
            Ok::<_, io::Error>(Installed {
                count,
                size,
                versions,
                blocked,
            })
        })
        .await
        .map_err(|e| e.to_string())?
        .map_err(|e| Failed::from(format!("Couldn't keep the packages: {e}")))
    }
}

/// A word on why an install failed, where the installer's output shows it: what the model
/// could do about it.
fn hint(installer: Installer, output: &str) -> String {
    if installer == Installer::Uv && output.contains("--no-build") {
        " A package has no wheel for this Python (3.13 on Linux), only its source, which would \
         be built: building runs its code, so it isn't done. An older or newer version may have \
         a wheel."
            .to_owned()
    } else {
        String::new()
    }
}

/// Writes the rebuilt project's `files` into `project`: each by its path in it, within it.
fn write_project(project: &Path, files: &[(String, String)]) -> io::Result<()> {
    for (path, text) in files {
        let inside = Path::new(path)
            .components()
            .all(|c| matches!(c, Component::Normal(_)));
        if !inside || path.is_empty() {
            return Err(io::Error::other(format!("{path} isn't within the project")));
        }
        let path = project.join(path);
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        std::fs::write(path, text)?;
    }
    Ok(())
}

/// The Node packages in `modules`, and those within them, counted; and the version of each
/// asked for, by its folder's package.json.
fn node_versions(modules: &Path, asked: &[(String, String)]) -> (usize, Vec<(String, String)>) {
    fn count(modules: &Path, depth: usize) -> usize {
        let Ok(entries) = std::fs::read_dir(modules) else {
            return 0;
        };
        let mut packages = Vec::new();
        for entry in entries.flatten() {
            let name = entry.file_name().to_string_lossy().into_owned();
            if name.starts_with('.') || !entry.file_type().is_ok_and(|t| t.is_dir()) {
                continue;
            }
            if name.starts_with('@') {
                let scoped = std::fs::read_dir(entry.path())
                    .into_iter()
                    .flatten()
                    .flatten();
                packages.extend(
                    scoped
                        .filter(|e| e.file_type().is_ok_and(|t| t.is_dir()))
                        .map(|e| e.path()),
                );
            } else {
                packages.push(entry.path());
            }
        }
        let mut total = packages.len();
        if depth < NODE_DEPTH {
            for package in packages {
                total += count(&package.join("node_modules"), depth + 1);
            }
        }
        total
    }
    let versions = asked
        .iter()
        .filter_map(|(name, _)| {
            let manifest = read_within(modules, &Path::new(name).join("package.json"))?;
            let manifest: Value = serde_json::from_str(&manifest).ok()?;
            Some((name.clone(), manifest["version"].as_str()?.to_owned()))
        })
        .collect();
    (count(modules, 0), versions)
}

/// The Python packages in `target`, by their `.dist-info` folders, counted; and the version of
/// each asked for.
fn python_versions(target: &Path, asked: &[(String, String)]) -> (usize, Vec<(String, String)>) {
    let normal = |name: &str| name.to_ascii_lowercase().replace(['-', '.'], "_");
    let installed: Vec<(String, String)> = std::fs::read_dir(target)
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| {
            let name = e.file_name().into_string().ok()?;
            let (name, version) = name.strip_suffix(".dist-info")?.rsplit_once('-')?;
            Some((normal(name), version.to_owned()))
        })
        .collect();
    let versions = asked
        .iter()
        .filter_map(|(name, _)| {
            let found = installed.iter().find(|(n, _)| *n == normal(name))?;
            Some((name.clone(), found.1.clone()))
        })
        .collect();
    (installed.len(), versions)
}

/// Deno's packages, counted by the lockfile its install wrote in `out`, and the version of each
/// asked for, by the specifier it was asked by.
fn deno_versions(out: &Path, asked: &[(String, String)]) -> (usize, Vec<(String, String)>) {
    let lock: Value = read_within(out, Path::new("deno.lock"))
        .and_then(|text| serde_json::from_str(&text).ok())
        .unwrap_or(Value::Null);
    let count = ["jsr", "npm"]
        .iter()
        .map(|key| lock[key].as_object().map_or(0, serde_json::Map::len))
        .sum();
    // the lockfile writes the specifiers its own way (`^1` as `1`): matched by the package
    let package = |spec: &str| {
        let (registry, rest) = spec.split_once(':')?;
        let rest = rest.trim_start_matches('/');
        // a scope's `@` is the first character; the version's comes after the name
        let name = match rest.char_indices().skip(1).find(|&(_, c)| c == '@') {
            Some((at, _)) => &rest[..at],
            None => rest.split('/').next().unwrap_or(rest),
        };
        Some(format!("{registry}:{name}"))
    };
    let locked: Vec<(String, &str)> = lock["specifiers"]
        .as_object()
        .into_iter()
        .flatten()
        .filter_map(|(spec, version)| Some((package(spec)?, version.as_str()?)))
        .collect();
    let versions = asked
        .iter()
        .filter_map(|(name, spec)| {
            let wanted = package(spec)?;
            let (_, version) = locked.iter().find(|(p, _)| *p == wanted)?;
            // npm's may name what it was resolved with: `5.6.2_peer@1.0.0`
            Some((
                name.clone(),
                version.split('_').next().unwrap_or(version).to_owned(),
            ))
        })
        .collect();
    (count, versions)
}

/// The set an install made at `set`, checked before it is kept: a folder of its own, not a link
/// to one elsewhere on this machine, and none of its links pointing out of it. An install that
/// made none has an empty one.
fn checked_set(set: &Path) -> io::Result<()> {
    match std::fs::symlink_metadata(set) {
        Ok(meta) if !meta.is_dir() => Err(io::Error::other(format!(
            "{} isn't a folder",
            set.file_name().unwrap_or_default().display()
        ))),
        Ok(_) => remove_links_out(set, set),
        Err(_) => std::fs::create_dir_all(set),
    }
}

/// Whether `path` is a folder, and not a link to one.
fn real_dir(path: &Path) -> bool {
    std::fs::symlink_metadata(path).is_ok_and(|meta| meta.is_dir())
}

/// The text of the file at `path` within `root`, read through no link: a package's folder may
/// be a link to a workspace's member, or anywhere else.
fn read_within(root: &Path, path: &Path) -> Option<String> {
    let mut at = root.to_owned();
    for part in path.components() {
        let Component::Normal(name) = part else {
            return None;
        };
        at.push(name);
        if std::fs::symlink_metadata(&at).ok()?.is_symlink() {
            return None;
        }
    }
    std::fs::read_to_string(at).ok()
}

/// Removes the symbolic links in `folder`, within the set at `root`, that point out of it: kept,
/// those that stay within it, as `node_modules/.bin`'s do.
fn remove_links_out(root: &Path, folder: &Path) -> io::Result<()> {
    for entry in std::fs::read_dir(folder)? {
        let entry = entry?;
        let kind = entry.file_type()?;
        if kind.is_dir() {
            remove_links_out(root, &entry.path())?;
        } else if kind.is_symlink() {
            let link = std::fs::read_link(entry.path())?;
            let within = folder
                .strip_prefix(root)
                .is_ok_and(|dir| stays_within(dir, &link));
            if !within {
                std::fs::remove_file(entry.path())?;
            }
        }
    }
    Ok(())
}

/// `to`, made with the folders and files of the set `from`, within the set at `root`: each
/// file a hard link to its original, or a copy where it can't be one. A symbolic link is kept
/// where it is relative and points within the set, as `node_modules/.bin`'s do; any other could
/// point anywhere on this machine.
fn link_set(root: &Path, from: &Path, to: &Path) -> io::Result<()> {
    std::fs::create_dir_all(to)?;
    for entry in std::fs::read_dir(from)? {
        let entry = entry?;
        let (source, target) = (entry.path(), to.join(entry.file_name()));
        let kind = entry.file_type()?;
        if kind.is_dir() {
            link_set(root, &source, &target)?;
        } else if kind.is_file() {
            if std::fs::hard_link(&source, &target).is_err() {
                std::fs::copy(&source, &target)?;
            }
        } else if kind.is_symlink() {
            let link = std::fs::read_link(&source)?;
            let within = source
                .parent()
                .and_then(|dir| dir.strip_prefix(root).ok())
                .is_some_and(|dir| stays_within(dir, &link));
            if within {
                std::os::unix::fs::symlink(&link, &target)?;
            }
        }
    }
    Ok(())
}

/// Whether `link`, read from the folder `dir` of a set, stays within the set.
fn stays_within(dir: &Path, link: &Path) -> bool {
    let mut depth = dir.components().count();
    for part in link.components() {
        match part {
            Component::ParentDir if depth == 0 => return false,
            Component::ParentDir => depth -= 1,
            Component::Normal(_) => depth += 1,
            Component::CurDir => {}
            Component::RootDir | Component::Prefix(_) => return false,
        }
    }
    true
}

/// Removes the installs left half made in a conversation's folder.
fn sweep(folder: &Path) {
    let Ok(entries) = std::fs::read_dir(folder) else {
        return;
    };
    for entry in entries.flatten() {
        if entry.file_name().to_string_lossy().starts_with(INSTALLING)
            && let Err(error) = std::fs::remove_dir_all(entry.path())
        {
            tracing::warn!(target: crate::telemetry::LOCAL,
                "could not remove {}: {error}",
                entry.path().display()
            );
        }
    }
}

/// An install's folder while it is made: removed when it ends, whole or not, or is stopped.
struct Staging(PathBuf);

impl Drop for Staging {
    fn drop(&mut self) {
        if let Err(error) = std::fs::remove_dir_all(&self.0)
            && error.kind() != io::ErrorKind::NotFound
        {
            tracing::warn!(target: crate::telemetry::LOCAL, "could not remove {}: {error}", self.0.display());
        }
    }
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::os::unix::fs::symlink;

    use super::*;
    use crate::fetch::tests::Registry;

    /// 2 GB a set, with a 1 GB cache.
    const ROOM: Room = Room {
        set: 2048 << 20,
        cache: 1024 << 20,
    };

    fn packages(root: &Path) -> Packages {
        let registries = Registries::default();
        let fetcher = Fetcher::new(
            None,
            "nektar-sandbox=test".into(),
            root.join("cache"),
            registries.clone(),
        );
        Packages::new(root.join("packages"), fetcher, registries)
    }

    fn write(path: &Path, text: &str) {
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, text).unwrap();
    }

    #[test]
    fn packages_are_counted_and_their_versions_read_as_each_installer_leaves_them() {
        let dir = tempfile::tempdir().unwrap();
        let modules = dir.path().join("node_modules");
        write(
            &modules.join("left-pad/package.json"),
            r#"{"version": "1.1.0"}"#,
        );
        write(
            &modules.join("@me/greet/package.json"),
            r#"{"version": "2.0.0"}"#,
        );
        write(
            &modules.join("@me/greet/node_modules/left-pad/package.json"),
            r#"{"version": "1.0.0"}"#,
        );
        fs::create_dir_all(modules.join(".bin")).unwrap();
        let asked = [
            ("left-pad".to_owned(), "^1".to_owned()),
            ("@me/greet".to_owned(), "2".to_owned()),
        ];
        let (count, versions) = node_versions(&modules, &asked);
        assert_eq!(count, 3);
        assert_eq!(
            versions,
            [
                ("left-pad".into(), "1.1.0".into()),
                ("@me/greet".into(), "2.0.0".into())
            ]
        );

        let python = dir.path().join("python");
        fs::create_dir_all(python.join("Nektar_Hello-1.0.dist-info")).unwrap();
        fs::create_dir_all(python.join("numpy-2.1.0.dist-info")).unwrap();
        fs::create_dir_all(python.join("numpy")).unwrap();
        let asked = [("nektar.hello".to_owned(), "nektar.hello==1.0".to_owned())];
        assert_eq!(
            python_versions(&python, &asked),
            (2, vec![("nektar.hello".into(), "1.0".into())])
        );

        let lock = dir.path().join("deno.lock");
        write(
            &lock,
            r#"{"version": "5", "specifiers": {"jsr:@std/path@1": "1.1.6", "npm:chalk@5": "5.6.2_x@1.0.0"},
                "jsr": {"@std/path@1.1.6": {}, "@std/internal@1.0.0": {}}, "npm": {"chalk@5.6.2": {}}}"#,
        );
        let asked = [
            ("@std/path".to_owned(), "jsr:@std/path@^1".to_owned()),
            ("chalk".to_owned(), "npm:chalk@5".to_owned()),
        ];
        assert_eq!(
            deno_versions(dir.path(), &asked),
            (
                3,
                vec![
                    ("@std/path".into(), "1.1.6".into()),
                    ("chalk".into(), "5.6.2".into())
                ]
            )
        );
    }

    #[test]
    fn a_set_s_files_are_read_through_no_link_and_its_links_out_are_removed() {
        let dir = tempfile::tempdir().unwrap();
        let secret = dir.path().join("secret");
        write(&secret.join("package.json"), r#"{"version": "6.6.6"}"#);
        let modules = dir.path().join("set/node_modules");
        write(
            &modules.join("left-pad/package.json"),
            r#"{"version": "1.1.0"}"#,
        );
        // a workspace member's link, as pnpm and npm make them
        symlink(&secret, modules.join("member")).unwrap();
        fs::create_dir_all(modules.join(".bin")).unwrap();
        symlink("../left-pad/index.js", modules.join(".bin/left-pad")).unwrap();
        symlink("/etc/passwd", modules.join(".bin/away")).unwrap();
        symlink("../../..", modules.join(".bin/up")).unwrap();
        let asked = [
            ("left-pad".to_owned(), "^1".to_owned()),
            ("member".to_owned(), "*".to_owned()),
        ];
        assert_eq!(
            node_versions(&modules, &asked).1,
            [("left-pad".into(), "1.1.0".into())]
        );

        checked_set(&modules).unwrap();
        assert!(modules.join(".bin/left-pad").is_symlink());
        for gone in ["member", ".bin/away", ".bin/up"] {
            assert!(!modules.join(gone).is_symlink(), "{gone}");
        }
        // a set that is a link to a folder elsewhere isn't kept, nor is it one
        let linked = dir.path().join("linked");
        fs::create_dir_all(&linked).unwrap();
        symlink(&secret, linked.join("node_modules")).unwrap();
        assert!(checked_set(&linked.join("node_modules")).is_err());
        assert!(!real_dir(&linked.join("node_modules")));
        assert!(real_dir(&modules));
    }

    #[test]
    fn a_project_is_written_within_its_folder_alone() {
        let dir = tempfile::tempdir().unwrap();
        let project = dir.path().join("project");
        write_project(
            &project,
            &[
                ("package.json".into(), "{}".into()),
                ("packages/a/package.json".into(), "{}".into()),
            ],
        )
        .unwrap();
        assert!(project.join("packages/a/package.json").is_file());
        for bad in ["../x", "/etc/x", "a/../../x", ""] {
            assert!(
                write_project(&project, &[(bad.into(), String::new())]).is_err(),
                "{bad}"
            );
        }
    }

    #[test]
    fn a_fork_gets_the_sets_with_their_links_within_and_a_half_made_install_is_swept() {
        let dir = tempfile::tempdir().unwrap();
        let packages = packages(dir.path());
        let from = dir.path().join("packages/a");
        write(&from.join("node_modules/left-pad/index.js"), "x");
        fs::create_dir_all(from.join("node_modules/.bin")).unwrap();
        symlink(
            "../left-pad/index.js",
            from.join("node_modules/.bin/left-pad"),
        )
        .unwrap();
        symlink("/etc/passwd", from.join("node_modules/.bin/away")).unwrap();
        symlink("../../../b", from.join("node_modules/.bin/out")).unwrap();
        write(&from.join("python/x.py"), "x");
        write(&from.join(".installing-deno/half"), "x");

        assert_eq!(packages.languages("a"), [Language::Node, Language::Python]);
        let mounts = packages.mounts("a");
        assert_eq!(mounts.folder, Some(from.clone()));
        assert!(
            mounts.env.is_empty(),
            "Deno is told the registries only when it has a set"
        );

        packages.copy("a", "b").unwrap();
        let to = dir.path().join("packages/b");
        assert!(to.join("node_modules/left-pad/index.js").is_file());
        assert!(to.join("node_modules/.bin/left-pad").is_symlink());
        assert!(
            !to.join("node_modules/.bin/away").exists()
                && !to.join("node_modules/.bin/away").is_symlink()
        );
        assert!(!to.join("node_modules/.bin/out").is_symlink());
        assert!(to.join("python/x.py").is_file());
        assert!(!to.join(".installing-deno").exists());

        packages.clean_up();
        assert!(!from.join(".installing-deno").exists());
        packages.forget("a");
        assert!(!from.exists());
        assert!(packages.languages("../b").is_empty());
        assert_eq!(packages.mounts("../b"), Mounts::default());
    }

    /// Installs with the real fetch image, from the stand-in `registry`.
    fn real_packages(dir: &Path, registry: &Registry) -> Packages {
        let fetcher = Fetcher::new(
            Some("podman".into()),
            "nektar-sandbox=real-install-test".into(),
            dir.join("cache"),
            registry.registries(),
        )
        .trusting(Some(registry.ca()));
        Packages::new(dir.join("packages"), fetcher, registry.registries())
    }

    /// The real images under the machine's own Podman, both built (deploy/sandbox), installing
    /// from the stand-in registry on this machine's loopback: only when asked for,
    /// `cargo test -p nektar-server -- --ignored real_installs`.
    #[tokio::test]
    #[ignore = "needs Podman and the sandbox's and the fetch images"]
    async fn real_installs_are_found_by_the_sandbox_s_later_runs() {
        use crate::sandbox::{Language as Run, Sandbox};

        let dir = tempfile::tempdir().unwrap();
        let registry = Registry::start();
        let packages = real_packages(dir.path(), &registry);
        let sandbox = Sandbox::new(Some("podman".into()), dir.path().join("sandbox"));
        assert!(
            sandbox.ready().await,
            "podman build -t {} deploy/sandbox",
            crate::sandbox::IMAGE
        );
        // the answer's container running before any is installed: each shows in it as it comes
        let mut folder = sandbox.turn_folder("real-turn", &[]).unwrap();
        folder.give_packages(packages.mounts("real"));
        let before = sandbox
            .run(&folder, Run::Python, "x = 1\nimport nektar_hello")
            .await
            .unwrap();
        assert!(before.stderr.contains("ModuleNotFoundError"), "{before:?}");
        for (language, asked) in [
            (Language::Node, vec!["@nektar/greet@^2"]),
            (Language::Python, vec!["nektar-hello==1.0"]),
            (
                Language::Deno,
                vec!["jsr:@nektar/hello@^1", "npm:nektar-left-pad@^1"],
            ),
        ] {
            let asked: Vec<String> = asked.into_iter().map(str::to_owned).collect();
            let rebuilt = crate::manifests::from_packages(language, &asked).unwrap();
            let installed = packages.install("real", &rebuilt, ROOM).await.unwrap();
            println!("{language:?}: {installed:?}");
            assert!(installed.count > 0);
        }
        // what Deno is told of the registries, now it has a set
        folder.give_packages(packages.mounts("real"));
        let ran = |language, code: &'static str| sandbox.run(&folder, language, code);
        let node = ran(
            Run::Node,
            "import pad from 'nektar-left-pad'\nconsole.log(pad('x', 3, '.'))",
        )
        .await
        .unwrap();
        assert_eq!(node.stdout, "..x\n", "{node:?}");
        let python = ran(
            Run::Python,
            "import nektar_hello\nprint(nektar_hello.hello('you'))",
        )
        .await
        .unwrap();
        assert_eq!(python.stdout, "Hello, you!\n", "{python:?}");
        let kept = ran(Run::Python, "x").await.unwrap();
        assert_eq!(kept.stdout, "1\n", "the same Python: {kept:?}");
        let deno = ran(
            Run::Deno,
            "import { hello } from 'jsr:@nektar/hello@^1'\nimport pad from 'npm:nektar-left-pad@^1'\n\
             console.log(pad(hello('Deno'), 14, '.'))",
        )
        .await
        .unwrap();
        assert_eq!(deno.stdout, "..Hello, Deno!\n", "{deno:?}");
        // read-only, whatever the code tries
        let bash = ran(
            Run::Bash,
            "touch /work/node_modules/x /work/python-packages/x /work/deno/x 2>&1; echo $?",
        )
        .await
        .unwrap();
        assert!(bash.stdout.contains("Read-only file system"), "{bash:?}");
    }

    /// A uv project with its lockfile, made by this machine's uv against the stand-in: the
    /// lockfile kept, and its pins exported with their hashes, the project itself not built.
    /// Only when asked for, `cargo test -p nektar-server -- --ignored real_installs`.
    #[tokio::test]
    #[ignore = "needs Podman, the fetch image and uv"]
    async fn real_installs_of_a_uv_project_go_by_its_lockfile() {
        let dir = tempfile::tempdir().unwrap();
        let registry = Registry::start();
        let packages = real_packages(dir.path(), &registry);
        let project = dir.path().join("project");
        fs::create_dir_all(&project).unwrap();
        fs::write(
            project.join("pyproject.toml"),
            "[project]\nname = \"app\"\nversion = \"0.1.0\"\nrequires-python = \">=3.13\"\n\
             dependencies = [\"nektar-hello==1.0\"]\n\n[build-system]\nrequires = [\"setuptools\"]\n\
             build-backend = \"setuptools.build_meta\"\n",
        )
        .unwrap();
        let locked = std::process::Command::new("uv")
            .args([
                "lock",
                "--no-config",
                "--default-index",
                &registry.registries().pypi,
            ])
            // the stand-in's certificate, as the install has it
            .env("SSL_CERT_FILE", registry.ca())
            .current_dir(&project)
            .status()
            .unwrap();
        assert!(locked.success());
        let rebuilt =
            crate::manifests::read(&project.join("pyproject.toml"), &packages.origins()).unwrap();
        assert_eq!(
            rebuilt.lock,
            crate::manifests::Lock::Kept("uv.lock".into()),
            "{rebuilt:?}"
        );
        let installed = packages.install("real", &rebuilt, ROOM).await.unwrap();
        assert_eq!(
            installed.versions,
            [("nektar-hello".to_owned(), "1.0".to_owned())]
        );
    }

    #[tokio::test]
    async fn without_podman_nothing_installs_and_the_set_stays() {
        let dir = tempfile::tempdir().unwrap();
        let packages = packages(dir.path());
        write(&dir.path().join("packages/a/python/x.py"), "x");
        let rebuilt =
            crate::manifests::from_packages(Language::Python, &["numpy".to_owned()]).unwrap();
        let failed = packages.install("a", &rebuilt, ROOM).await.unwrap_err();
        assert!(failed.why.contains("Podman"), "{failed:?}");
        assert!(dir.path().join("packages/a/python/x.py").is_file());
        assert!(!dir.path().join("packages/a/.installing-python").exists());
    }
}
