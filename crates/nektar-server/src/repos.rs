//! Git repositories the model clones for the code it runs (the `clone_repo` tool,
//! turns/tools/repo.rs).
//!
//! The sandbox has no network, and keeps it that way: code the model runs, which a page or a
//! file may have talked it into, can't send the chat's files anywhere. So this server clones,
//! and the sandbox is given the result read-only in `/work/in/repos`. What it clones is held to
//! little: an https URL on GitHub, GitLab or a git host the user named in Settings; public, as
//! git is given no credentials and may not ask for any; the last commit only, without
//! submodules or LFS; and within a size and a time limit, and not stalled.
//!
//! The user's own hosts are named one by one, not taken as "anything on this network": a git
//! server there that lets anyone clone (a NAS's, a Gitea) is not for a page the model read to
//! send it to, and what the model read there could leave through its web tools.
//!
//! A conversation's repositories are kept in a folder of its own (`repos/<conversation>` in the
//! data folder), so its later replies find them without cloning again. They go with it.

use std::io;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::{Duration, Instant};

use tokio::process::Command;
use url::{Host, Url};

use crate::sandbox::{link_tree, read_at_most};

/// The most a repository may take on disk, its history and its files, in MB, unless
/// NEKTAR_CLONE_MB says otherwise.
pub const CLONE_MB: u64 = 200;
/// How long a clone may take.
pub const TIME_LIMIT: Duration = Duration::from_secs(120);
/// How often a clone's size is checked while it runs.
const CHECK_EVERY: Duration = Duration::from_millis(200);
/// The most of git's errors that are kept, in bytes.
const MAX_ERROR: usize = 4000;
/// The most of a repository's top level the model is told of.
const TOP_ENTRIES: usize = 40;
/// What git is set to for a clone: https alone, and no redirect elsewhere; no credential
/// helper; symbolic links checked out as plain files; no submodules; and given up when it gets
/// less than 1 kB a second for nearly the two minutes a clone may take ([`TIME_LIMIT`]), so a
/// git left running by a server that stopped ends too. Not sooner: a slow server sends next to
/// nothing while it packs a large repository, and the clone is still well.
const GIT_SETTINGS: [&str; 8] = [
    "protocol.allow=never",
    "protocol.https.allow=always",
    "http.followRedirects=false",
    "credential.helper=",
    "core.symlinks=false",
    "submodule.recurse=false",
    "http.lowSpeedLimit=1000",
    "http.lowSpeedTime=110",
];
/// The hosts anyone's repositories are cloned from, besides those the user names.
pub const HOSTS: [&str; 2] = ["github.com", "gitlab.com"];
/// The folders of clones being made, in a conversation's folder: `.cloning-<name>`.
const CLONING: &str = ".cloning-";

/// Where the conversations' repositories are, and how they are cloned.
pub struct Repos {
    /// a folder for each conversation that has any
    root: PathBuf,
    /// the most a repository may take, in bytes
    most: u64,
    /// a CA certificate the clones from the user's own hosts trust, in place of the system's:
    /// a server there may have one of its own, and the tests' does
    ca: Option<PathBuf>,
}

/// A repository to clone, as the model named it.
#[derive(Debug, PartialEq)]
pub struct Source {
    /// the URL git is given
    pub url: String,
    /// how the reply names it: `owner/repo`, or the host and path of one on this machine's
    /// network
    pub label: String,
    /// its folder's name in `/work/in/repos`, as the repository names itself
    pub name: String,
    /// it is on one of the user's own hosts, not GitHub or GitLab
    pub own_host: bool,
}

/// A repository cloned.
#[derive(Debug)]
pub struct Cloned {
    /// its folder's name in `/work/in/repos`
    pub name: String,
    /// the commit it is at; none when it is empty
    pub commit: Option<String>,
    /// what it takes on disk, its history included, in bytes
    pub size: u64,
    /// its top level, folders ending in `/`, and a last line saying how many more there are
    pub top: Vec<String>,
}

/// What the model is told of a host it may not clone from: those it may.
fn not_allowed(host: &str, own: &[String]) -> String {
    let mut allowed: Vec<&str> = HOSTS.to_vec();
    allowed.extend(own.iter().map(String::as_str));
    let last = allowed.pop().unwrap_or_default();
    format!(
        "{host} isn't a host repositories can be cloned from: only {} and {last}. The user can \
         add their own git hosts in Settings, under Advanced tool calling.",
        allowed.join(", ")
    )
}

/// Whether `host` on `port` is one of the user's own hosts: each `host` or `host:port`, a name
/// or an address. One listed with a port is the host on that port alone, 443 included; one
/// listed with none is the host on any.
fn own(host: &Host<&str>, port: u16, hosts: &[String]) -> bool {
    hosts.iter().any(|entry| {
        let entry = entry.trim();
        let entry = entry.strip_prefix("https://").unwrap_or(entry);
        let entry = entry.trim_end_matches('/');
        let Some((listed, listed_port)) = host_and_port(entry) else {
            return false;
        };
        // an address of IPv6's written without its brackets
        let listed = if listed.contains(':') && !listed.starts_with('[') {
            format!("[{listed}]")
        } else {
            listed.to_owned()
        };
        // read as a URL reads it: names in lower case, addresses as written the one way
        let Ok(listed) = Url::parse(&format!("https://{listed}")) else {
            return false;
        };
        listed
            .host()
            .is_some_and(|h| h.to_string() == host.to_string())
            && listed_port.is_none_or(|p| p == port)
    })
}

/// An entry's host, and the port it names, as written: a URL would drop 443, https's own, and
/// so let the host on every port. An address of IPv6's has its port after its brackets, and
/// none without them.
fn host_and_port(entry: &str) -> Option<(&str, Option<u16>)> {
    let (host, port) = match entry.rsplit_once(':') {
        Some((host, port))
            if (host.ends_with(']') || !host.contains(':'))
                && port.bytes().all(|b| b.is_ascii_digit()) =>
        {
            (host, Some(port.parse().ok()?))
        }
        _ => (entry, None),
    };
    (!host.is_empty()).then_some((host, port))
}

/// The repository a URL the model gave names, or why it can't be cloned: on GitHub, GitLab or
/// one of the user's `own` hosts. GitHub's and GitLab's pages within a repository
/// (`/tree/main/src`) name the repository; a URL with no scheme is taken as https.
pub fn source(given: &str, own_hosts: &[String]) -> Result<Source, String> {
    let given = given.trim();
    if given.is_empty() {
        return Err("Give the repository's URL, as https://github.com/owner/repo.".to_owned());
    }
    let full = if given.contains("://") {
        given.to_owned()
    } else {
        format!("https://{given}")
    };
    let url = Url::parse(&full).map_err(|_| {
        format!("{given} isn't a URL to clone: give the repository's https URL, as https://github.com/owner/repo.")
    })?;
    if url.scheme() != "https" {
        return Err(format!(
            "Only https URLs can be cloned, not {}: give the repository's https URL.",
            url.scheme()
        ));
    }
    if !url.username().is_empty() || url.password().is_some() {
        return Err(
            "The URL can't carry a user name or a password: only public repositories can be \
             cloned."
                .to_owned(),
        );
    }
    if url.query().is_some() || url.fragment().is_some() {
        return Err("Give the repository's URL without a query or a fragment.".to_owned());
    }
    let Some(host) = url.host() else {
        return Err(format!("{given} names no host."));
    };
    let segments: Vec<&str> = url
        .path_segments()
        .map(|s| s.filter(|s| !s.is_empty()).collect())
        .unwrap_or_default();
    let not_a_repository = || format!("{given} doesn't name a repository.");
    match host {
        Host::Domain(domain) if HOSTS.contains(&domain) => {
            // GitHub's are owner/repo; GitLab's may be in groups within groups, its pages after `-`
            let path: Vec<&str> = if domain == "github.com" {
                segments.iter().take(2).copied().collect()
            } else {
                segments
                    .iter()
                    .take_while(|s| **s != "-")
                    .copied()
                    .collect()
            };
            let plain = |s: &&str| {
                s.bytes()
                    .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'-' | b'_' | b'.'))
            };
            if path.len() < 2 || !path.iter().all(plain) {
                return Err(not_a_repository());
            }
            let path = path.join("/");
            let path = path.strip_suffix(".git").unwrap_or(&path);
            Ok(Source {
                url: format!("https://{domain}/{path}.git"),
                label: path.to_owned(),
                name: folder_name(path),
                own_host: false,
            })
        }
        // a URL without a port is on https's, 443
        _ if own(&host, url.port_or_known_default().unwrap_or(443), own_hosts) => {
            if segments.is_empty() {
                return Err(not_a_repository());
            }
            let path = segments.join("/");
            let path = path.strip_suffix(".git").unwrap_or(&path);
            let host = match url.port() {
                Some(port) => format!("{host}:{port}"),
                None => host.to_string(),
            };
            Ok(Source {
                url: url.to_string(),
                label: format!("{host}/{path}"),
                name: folder_name(path),
                own_host: true,
            })
        }
        _ => Err(not_allowed(&host.to_string(), own_hosts)),
    }
}

/// A repository's folder name, from the last part of its path: letters, digits and `-_.`, not
/// hidden.
fn folder_name(path: &str) -> String {
    let last = path.rsplit('/').next().unwrap_or_default();
    let clean: String = last
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.') {
                c
            } else {
                '-'
            }
        })
        .take(100)
        .collect();
    let clean = clean.trim_start_matches('.');
    if clean.is_empty() {
        "repo".to_owned()
    } else {
        clean.to_owned()
    }
}

/// A branch or tag as git may be given it, or why not.
pub fn check_ref(reference: &str) -> Result<(), String> {
    let fine = !reference.starts_with('-')
        && !reference.contains("..")
        && reference.len() <= 200
        && reference
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'-' | b'_' | b'.' | b'/' | b'+'));
    if fine {
        Ok(())
    } else {
        Err(format!("{reference} isn't a branch or tag name."))
    }
}

impl Repos {
    pub fn new(root: PathBuf, most_mb: u64, ca: Option<PathBuf>) -> Self {
        Repos {
            root,
            most: most_mb << 20,
            ca,
        }
    }

    /// The most a repository may take, in MB.
    pub fn most_mb(&self) -> u64 {
        self.most >> 20
    }

    /// A conversation's folder, or none for an id that can't be one.
    fn folder(&self, conversation: &str) -> Option<PathBuf> {
        let valid = !conversation.is_empty()
            && conversation
                .bytes()
                .all(|c| c.is_ascii_alphanumeric() || c == b'-' || c == b'_');
        valid.then(|| self.root.join(conversation))
    }

    /// A conversation's repositories: each its folder's name and where it is.
    pub fn of(&self, conversation: &str) -> Vec<(String, PathBuf)> {
        let Some(folder) = self.folder(conversation) else {
            return Vec::new();
        };
        let Ok(entries) = std::fs::read_dir(folder) else {
            return Vec::new();
        };
        let mut repos: Vec<(String, PathBuf)> = entries
            .flatten()
            .filter(|e| e.file_type().is_ok_and(|t| t.is_dir()))
            .filter_map(|e| Some((e.file_name().into_string().ok()?, e.path())))
            // one being cloned
            .filter(|(name, _)| !name.starts_with('.'))
            .collect();
        repos.sort();
        repos
    }

    /// Gives conversation `to` the repositories of `from`, as a fork of it: each file a hard
    /// link to its original, so a copy costs little. What `to` had goes. Each repository is
    /// made beside its place and moved there once whole: one that couldn't be is left out, as
    /// an import's are, and the fork's replies are told to clone it again. Answers the first
    /// error, once the others are given.
    pub fn copy(&self, from: &str, to: &str) -> io::Result<()> {
        let Some(target) = self.folder(to) else {
            return Ok(());
        };
        let repos = self.of(from);
        if repos.is_empty() {
            return Ok(());
        }
        match std::fs::remove_dir_all(&target) {
            Err(error) if error.kind() != io::ErrorKind::NotFound => return Err(error),
            _ => {}
        }
        let mut failed = None;
        for (name, kept) in repos {
            // named as a clone being made, so a server that stops halfway leaves it to be swept
            let staging = Staging(target.join(format!("{CLONING}{name}")));
            let copied = link_tree(&kept, &staging.0)
                .and_then(|()| std::fs::rename(&staging.0, target.join(&name)));
            if let Err(error) = copied {
                failed.get_or_insert(error);
            }
        }
        failed.map_or(Ok(()), Err)
    }

    /// Removes the clones left half made, as a server that stopped while it cloned leaves
    /// them: each conversation's.
    pub fn clean_up(&self) {
        let Ok(conversations) = std::fs::read_dir(&self.root) else {
            return;
        };
        for conversation in conversations.flatten() {
            sweep(&conversation.path());
        }
    }

    /// Removes a conversation's repositories, as the conversation goes.
    pub fn forget(&self, conversation: &str) {
        let Some(folder) = self.folder(conversation) else {
            return;
        };
        if let Err(error) = std::fs::remove_dir_all(&folder)
            && error.kind() != io::ErrorKind::NotFound
        {
            eprintln!("nektar: could not remove {}: {error}", folder.display());
        }
    }

    /// Clones `source` at `reference` (its default branch when none) into the conversation's
    /// folder: in place of the one cloned from the same URL before, if any. That stays if this
    /// clone fails.
    pub async fn clone(
        &self,
        conversation: &str,
        source: &Source,
        reference: Option<&str>,
    ) -> Result<Cloned, String> {
        let folder = self
            .folder(conversation)
            .ok_or("The conversation can't keep repositories.")?;
        let home = self.root.join(".home");
        let name = {
            let (folder, home) = (folder.clone(), home.clone());
            let (source, wanted) = (source.url.clone(), source.name.clone());
            tokio::task::spawn_blocking(move || {
                std::fs::create_dir_all(&folder)?;
                std::fs::create_dir_all(&home)?;
                // a clone left half made: by one stopped, or a server that stopped
                sweep(&folder);
                Ok::<_, io::Error>(name_for(&folder, &source, &wanted))
            })
            .await
            .map_err(|e| e.to_string())?
            .map_err(|e| format!("Couldn't make a folder for the repository: {e}"))?
        };
        let staging = Staging(folder.join(format!("{CLONING}{name}")));

        let mut command = self.git(&home);
        if let (Some(ca), true) = (&self.ca, source.own_host) {
            command
                .arg("-c")
                .arg(format!("http.sslCAInfo={}", ca.display()));
        }
        command
            .args([
                "clone",
                "--depth=1",
                "--single-branch",
                "--no-tags",
                "--quiet",
            ])
            .args(reference.map(|r| format!("--branch={r}")))
            .arg("--")
            .arg(&source.url)
            .arg(&staging.0)
            .stderr(Stdio::piped());
        let mut child = command
            .spawn()
            .map_err(|e| format!("Couldn't start git: {e}"))?;
        // git starts helpers of its own (git-remote-https, index-pack): stopping the clone stops
        // them all, as when the user stops the turn
        let mut group = Group(child.id());
        let errors = tokio::spawn(read_at_most(child.stderr.take().expect("piped"), MAX_ERROR));
        let started = Instant::now();
        let status = loop {
            tokio::select! {
                status = child.wait() => break status.map_err(|e| e.to_string())?,
                () = tokio::time::sleep(CHECK_EVERY) => {}
            }
            if started.elapsed() > TIME_LIMIT {
                return Err(format!(
                    "The clone took more than {} seconds, and was stopped.",
                    TIME_LIMIT.as_secs()
                ));
            }
            if size_of(&staging.0).await > self.most {
                return Err(self.too_large());
            }
        };
        // it ended, and its helpers with it
        group.0 = None;
        let errors = errors.await.unwrap_or_default();
        if !status.success() {
            return Err(git_failed(&String::from_utf8_lossy(&errors)));
        }
        let size = size_of(&staging.0).await;
        if size > self.most {
            return Err(self.too_large());
        }

        let mut command = self.git(&home);
        let commit = command
            .arg("-C")
            .arg(&staging.0)
            .args(["rev-parse", "HEAD"])
            .stdout(Stdio::piped())
            .output()
            .await
            .map_err(|e| format!("Couldn't read the commit: {e}"))?;
        // none in an empty repository, which has no commit yet
        let commit = Some(String::from_utf8_lossy(&commit.stdout).trim().to_owned()).filter(|c| {
            commit.status.success() && !c.is_empty() && c.bytes().all(|b| b.is_ascii_hexdigit())
        });
        let target = folder.join(&name);
        let from = staging.0.clone();
        let top = tokio::task::spawn_blocking(move || {
            let top = top_level(&from);
            if target.exists() {
                std::fs::remove_dir_all(&target)?;
            }
            std::fs::rename(&from, &target)?;
            Ok::<_, io::Error>(top)
        })
        .await
        .map_err(|e| e.to_string())?
        .map_err(|e| format!("Couldn't keep the repository: {e}"))?;
        Ok(Cloned {
            name,
            commit,
            size,
            top,
        })
    }

    fn too_large(&self) -> String {
        format!(
            "The repository is larger than {} MB, the most that can be cloned.",
            self.most_mb()
        )
    }

    /// Git, kept from anything of this machine's or this user's that would reach further than
    /// a public https clone: no config, so no credential helper, token or LFS filter; no
    /// prompts for a password; https alone, and no redirect elsewhere; symbolic links checked
    /// out as plain files, so none points at this machine's files.
    fn git(&self, home: &Path) -> Command {
        let mut command = Command::new("git");
        command
            .env_clear()
            .env("PATH", std::env::var_os("PATH").unwrap_or_default())
            .env("HOME", home)
            .env("LC_ALL", "C")
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .env("GIT_TERMINAL_PROMPT", "0")
            .env("GIT_LFS_SKIP_SMUDGE", "1")
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .process_group(0)
            .kill_on_drop(true);
        for setting in GIT_SETTINGS {
            command.arg("-c").arg(setting);
        }
        command
    }
}

/// The folder in `folder` a clone of `url` goes to: the one cloned from it before, else one of
/// the repository's name that no other has.
fn name_for(folder: &Path, url: &str, wanted: &str) -> String {
    let same = |a: &str, b: &str| {
        let key = |u: &str| {
            let u = u.trim().trim_end_matches('/').to_lowercase();
            u.strip_suffix(".git").map(str::to_owned).unwrap_or(u)
        };
        key(a) == key(b)
    };
    (1..)
        .map(|n| {
            if n == 1 {
                wanted.to_owned()
            } else {
                format!("{wanted}-{n}")
            }
        })
        .find(|name| match origin(&folder.join(name)) {
            Some(origin) => same(&origin, url),
            None => !folder.join(name).exists(),
        })
        .expect("a free name")
}

/// Removes the clones left half made in a conversation's folder.
fn sweep(folder: &Path) {
    let Ok(entries) = std::fs::read_dir(folder) else {
        return;
    };
    for entry in entries.flatten() {
        if entry.file_name().to_string_lossy().starts_with(CLONING)
            && let Err(error) = std::fs::remove_dir_all(entry.path())
        {
            eprintln!(
                "nektar: could not remove {}: {error}",
                entry.path().display()
            );
        }
    }
}

/// The URL a repository was cloned from, as its `.git/config` has it.
fn origin(repo: &Path) -> Option<String> {
    let config = std::fs::read_to_string(repo.join(".git/config")).ok()?;
    config
        .lines()
        .find_map(|line| line.trim().strip_prefix("url = "))
        .map(str::to_owned)
}

/// What the model is told of a clone that failed, from what git said.
fn git_failed(errors: &str) -> String {
    let errors = errors.trim();
    if errors.contains("could not read Username") || errors.contains("Authentication failed") {
        return "The repository doesn't exist, or is private: only public repositories can be \
                cloned."
            .to_owned();
    }
    let said: Vec<&str> = errors
        .lines()
        .map(|l| l.strip_prefix("fatal: ").unwrap_or(l).trim())
        .filter(|l| !l.is_empty())
        .collect();
    if said.is_empty() {
        "git couldn't clone it.".to_owned()
    } else {
        format!("git couldn't clone it: {}", said.join(" "))
    }
}

/// What a folder takes, its files' sizes added up: symbolic links are not followed.
async fn size_of(folder: &Path) -> u64 {
    let folder = folder.to_owned();
    tokio::task::spawn_blocking(move || {
        let mut size = 0;
        let mut folders = vec![folder];
        while let Some(folder) = folders.pop() {
            let Ok(entries) = std::fs::read_dir(&folder) else {
                continue;
            };
            for entry in entries.flatten() {
                match entry.metadata() {
                    Ok(meta) if meta.is_dir() => folders.push(entry.path()),
                    Ok(meta) => size += meta.len(),
                    Err(_) => {}
                }
            }
        }
        size
    })
    .await
    .unwrap_or(0)
}

/// A repository's top level, without `.git`: folders first, each ending in `/`.
fn top_level(repo: &Path) -> Vec<String> {
    let Ok(entries) = std::fs::read_dir(repo) else {
        return Vec::new();
    };
    let mut names: Vec<(bool, String)> = entries
        .flatten()
        .filter_map(|e| {
            let name = e.file_name().into_string().ok()?;
            let folder = e.file_type().is_ok_and(|t| t.is_dir());
            (name != ".git").then_some((!folder, if folder { name + "/" } else { name }))
        })
        .collect();
    names.sort_by_key(|(file, name)| (*file, name.to_lowercase()));
    let more = names.len().saturating_sub(TOP_ENTRIES);
    let mut top: Vec<String> = names
        .into_iter()
        .take(TOP_ENTRIES)
        .map(|(_, n)| n)
        .collect();
    if more > 0 {
        top.push(format!("… and {more} more"));
    }
    top
}

/// A clone's folder while it is made: removed when the clone fails or is stopped.
struct Staging(PathBuf);

impl Drop for Staging {
    fn drop(&mut self) {
        if let Err(error) = std::fs::remove_dir_all(&self.0)
            && error.kind() != io::ErrorKind::NotFound
        {
            eprintln!("nektar: could not remove {}: {error}", self.0.display());
        }
    }
}

/// Git's process group, stopped when this is dropped: git, and the helpers it started.
struct Group(Option<u32>);

impl Drop for Group {
    fn drop(&mut self) {
        if let Some(pid) = self.0.and_then(|pid| i32::try_from(pid).ok()) {
            // SAFETY: kill with a negative pid signals the process group git leads; a group
            // that has ended already is an error that changes nothing
            unsafe {
                libc::kill(-pid, libc::SIGKILL);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn github_and_gitlab_urls_name_the_repository() {
        let github = source("https://github.com/rust-lang/cargo/tree/master/src", &[]).unwrap();
        assert_eq!(
            github,
            Source {
                url: "https://github.com/rust-lang/cargo.git".into(),
                label: "rust-lang/cargo".into(),
                name: "cargo".into(),
                own_host: false,
            }
        );
        assert_eq!(
            source("github.com/rust-lang/cargo.git", &[]).unwrap(),
            github
        );
        let gitlab = source(
            "https://gitlab.com/group/sub/project/-/blob/main/README.md",
            &[],
        )
        .unwrap();
        assert_eq!(gitlab.url, "https://gitlab.com/group/sub/project.git");
        assert_eq!(gitlab.label, "group/sub/project");
        assert!(source("https://github.com/rust-lang", &[]).is_err());
    }

    #[test]
    fn only_https_on_the_two_hosts_and_those_the_user_names_is_cloned() {
        let own: Vec<String> = [
            "git.home.arpa",
            "nas.tail1234.ts.net:3000",
            "192.168.1.10:3000",
        ]
        .map(str::to_owned)
        .to_vec();
        for refused in [
            "http://github.com/a/b",
            "ssh://git@github.com/a/b",
            "file:///etc",
            "git@github.com:a/b.git",
            "https://token@github.com/a/b",
            "https://user:secret@github.com/a/b",
            "https://example.com/a/b",
            "https://github.com.example.com/a/b",
            "https://8.8.8.8/a/b",
            "https://github.com/a/b?x=1",
            "http://git.home.arpa/a",
            "https://user@git.home.arpa/a",
            // this machine and its network, unless named
            "https://localhost/a.git",
            "https://127.0.0.1/a",
            "https://10.1.2.3/a",
            "https://192.168.1.11:3000/a",
            "https://nas.local/a",
            "https://[fd00::1]/a",
            // a host named with its port, on another
            "https://192.168.1.10/a",
            "https://nas.tail1234.ts.net/a",
        ] {
            assert!(source(refused, &own).is_err(), "{refused} was allowed");
        }
        let refused = source("https://10.1.2.3/a/b", &own).unwrap_err();
        assert_eq!(
            refused,
            "10.1.2.3 isn't a host repositories can be cloned from: only github.com, gitlab.com, \
             git.home.arpa, nas.tail1234.ts.net:3000 and 192.168.1.10:3000. The user can add \
             their own git hosts in Settings, under Advanced tool calling."
        );
        let none = source("https://example.com/a/b", &[]).unwrap_err();
        assert!(none.contains("only github.com and gitlab.com."), "{none}");
        for allowed in [
            "https://git.home.arpa/a",
            "https://GIT.home.arpa:8443/me/a",
            "https://nas.tail1234.ts.net:3000/a",
            "https://192.168.1.10:3000/a",
        ] {
            assert!(source(allowed, &own).is_ok(), "{allowed} was refused");
        }
        let listed = source("https://192.168.1.10:3000/me/tools.git", &own).unwrap();
        assert_eq!(listed.label, "192.168.1.10:3000/me/tools");
        assert_eq!(listed.name, "tools");
        assert!(listed.own_host);
        assert!(source("https://git.home.arpa/", &own).is_err());
        // a port named is that port alone, 443 too; a host named without one is it on any
        let ports = ["nas.lan:443".to_owned(), "pi.lan".to_owned()];
        assert!(source("https://nas.lan/a", &ports).is_ok());
        assert!(source("https://nas.lan:443/a", &ports).is_ok());
        assert!(source("https://nas.lan:3000/a", &ports).is_err());
        assert!(source("https://pi.lan/a", &ports).is_ok());
        assert!(source("https://pi.lan:3000/a", &ports).is_ok());
        let v6 = ["[fd00::1]:443".to_owned(), "fd00::2".to_owned()];
        assert!(source("https://[fd00::1]/a", &v6).is_ok());
        assert!(source("https://[fd00::1]:3000/a", &v6).is_err());
        assert!(source("https://[fd00::2]:3000/a", &v6).is_ok());
        // an address with brackets or without, an entry written as a URL
        let six = ["[fd00::1]".to_owned(), "https://git.lan/".to_owned()];
        assert!(source("https://[fd00::1]/a", &six).is_ok());
        assert!(source("https://git.lan/a", &six).is_ok());
    }

    #[test]
    fn a_ref_is_a_name_git_reads_as_one() {
        assert!(check_ref("main").is_ok());
        assert!(check_ref("v1.2.3").is_ok());
        assert!(check_ref("feature/x").is_ok());
        assert!(check_ref("--upload-pack=evil").is_err());
        assert!(check_ref("a..b").is_err());
        assert!(check_ref("a b").is_err());
    }

    #[test]
    fn a_failed_clone_says_why() {
        assert!(
            git_failed("fatal: could not read Username for 'https://github.com': terminal prompts disabled\n")
                .contains("private")
        );
        assert_eq!(
            git_failed("warning: x\nfatal: Remote branch nope not found in upstream origin\n"),
            "git couldn't clone it: warning: x Remote branch nope not found in upstream origin"
        );
    }

    #[test]
    fn a_url_cloned_again_goes_to_its_folder_and_another_to_one_of_its_own() {
        let dir = tempfile::tempdir().unwrap();
        let repo = dir.path().join("tools/.git");
        std::fs::create_dir_all(&repo).unwrap();
        std::fs::write(
            repo.join("config"),
            "[remote \"origin\"]\n\turl = https://github.com/me/tools.git\n",
        )
        .unwrap();
        let name = |url| name_for(dir.path(), url, "tools");
        assert_eq!(name("https://github.com/me/tools.git"), "tools");
        assert_eq!(name("https://gitlab.com/you/tools.git"), "tools-2");
    }

    #[test]
    fn clones_left_half_made_are_swept_and_a_fork_gets_links_to_the_repositories() {
        let dir = tempfile::tempdir().unwrap();
        let repos = Repos::new(dir.path().to_owned(), 1, None);
        let chat = dir.path().join("chat");
        std::fs::create_dir_all(chat.join("tools/src")).unwrap();
        std::fs::write(chat.join("tools/src/main.py"), "print(1)").unwrap();
        std::fs::create_dir_all(chat.join(".cloning-other/.git")).unwrap();
        repos.clean_up();
        assert!(!chat.join(".cloning-other").exists());
        assert_eq!(repos.of("chat"), [("tools".to_owned(), chat.join("tools"))]);

        repos.copy("chat", "fork").unwrap();
        let copied = dir.path().join("fork/tools/src/main.py");
        assert_eq!(std::fs::read_to_string(&copied).unwrap(), "print(1)");
        use std::os::unix::fs::MetadataExt;
        let ino = |p: &Path| std::fs::metadata(p).unwrap().ino();
        assert_eq!(ino(&copied), ino(&chat.join("tools/src/main.py")));
        // one without any gives none
        repos.copy("nothing", "fork-2").unwrap();
        assert!(!dir.path().join("fork-2").exists());
    }

    #[test]
    fn a_repository_a_fork_couldn_t_be_given_whole_is_left_out() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let repos = Repos::new(dir.path().to_owned(), 1, None);
        let chat = dir.path().join("chat");
        std::fs::create_dir_all(chat.join("tools/locked")).unwrap();
        std::fs::write(chat.join("tools/README.md"), "Tools.").unwrap();
        std::fs::create_dir_all(chat.join("whole")).unwrap();
        std::fs::write(chat.join("whole/README.md"), "Whole.").unwrap();
        // a folder that can't be read: the copy fails halfway through the repository
        let locked = chat.join("tools/locked");
        std::fs::set_permissions(&locked, std::fs::Permissions::from_mode(0o000)).unwrap();
        let copied = repos.copy("chat", "fork");
        std::fs::set_permissions(&locked, std::fs::Permissions::from_mode(0o755)).unwrap();
        assert!(copied.is_err());
        // the fork has the one copied whole, and nothing of the other
        assert_eq!(
            repos.of("fork"),
            [("whole".to_owned(), dir.path().join("fork/whole"))]
        );
        let left: Vec<_> = std::fs::read_dir(dir.path().join("fork"))
            .unwrap()
            .flatten()
            .map(|e| e.file_name())
            .collect();
        assert_eq!(left, ["whole"]);
    }
}
