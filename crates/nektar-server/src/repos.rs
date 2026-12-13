//! Git repositories the model clones for the code it runs (the `clone_repo` tool,
//! turns/tools/repo.rs).
//!
//! The sandbox has no network, and keeps it that way: code the model runs, which a page or a
//! file may have talked it into, can't send the chat's files anywhere. So this server clones,
//! and the sandbox is given the result read-only in `/work/in/repos`. What it clones is held to
//! little: an https URL on GitHub, GitLab or this machine's own network; public, as git is given
//! no credentials and may not ask for any; the last commit only, without submodules or LFS; and
//! within a size and a time limit.
//!
//! A conversation's repositories are kept in a folder of its own (`repos/<conversation>` in the
//! data folder), so its later replies find them without cloning again. They go with it.

use std::io;
use std::net::IpAddr;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::{Duration, Instant};

use tokio::process::Command;
use url::{Host, Url};

use crate::sandbox::read_at_most;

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
/// helper; symbolic links checked out as plain files; no submodules.
const GIT_SETTINGS: [&str; 6] = [
    "protocol.allow=never",
    "protocol.https.allow=always",
    "http.followRedirects=false",
    "credential.helper=",
    "core.symlinks=false",
    "submodule.recurse=false",
];
/// The hosts besides this machine's own network.
const HOSTS: [&str; 2] = ["github.com", "gitlab.com"];

/// Where the conversations' repositories are, and how they are cloned.
pub struct Repos {
    /// a folder for each conversation that has any
    root: PathBuf,
    /// the most a repository may take, in bytes
    most: u64,
    /// a CA certificate the clones from this machine's network trust, in place of the
    /// system's: a server there may have one of its own, and the tests' does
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
    /// it is on this machine's own network, not GitHub or GitLab
    pub own_network: bool,
}

/// A repository cloned.
#[derive(Debug)]
pub struct Cloned {
    /// its folder's name in `/work/in/repos`
    pub name: String,
    /// the commit it is at
    pub commit: String,
    /// what it takes on disk, its history included, in bytes
    pub size: u64,
    /// its top level, folders ending in `/`, and a last line saying how many more there are
    pub top: Vec<String>,
}

/// What the model is told of a host it may not clone from.
fn not_allowed(host: &str) -> String {
    format!(
        "{host} isn't a host repositories can be cloned from. Only github.com, gitlab.com and \
         the user's own network are: localhost, private addresses (10.x, 172.16-31.x, 192.168.x, \
         Tailscale's 100.64-127.x), and .local names."
    )
}

/// The repository a URL the model gave names, or why it can't be cloned. GitHub's and GitLab's
/// pages within a repository (`/tree/main/src`) name the repository; a URL with no scheme is
/// taken as https.
pub fn source(given: &str) -> Result<Source, String> {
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
                own_network: false,
            })
        }
        _ if local(&host) => {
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
                own_network: true,
            })
        }
        _ => Err(not_allowed(&host.to_string())),
    }
}

/// A host on this machine or its own network: localhost, a private, link-local or Tailscale
/// address, or a `.local` name.
fn local(host: &Host<&str>) -> bool {
    match host {
        Host::Domain(name) => {
            *name == "localhost" || name.ends_with(".localhost") || name.ends_with(".local")
        }
        Host::Ipv4(ip) => local_ip(IpAddr::V4(*ip)),
        Host::Ipv6(ip) => local_ip(IpAddr::V6(*ip)),
    }
}

fn local_ip(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(ip) => {
            let [a, b, ..] = ip.octets();
            ip.is_loopback()
                || ip.is_private()
                || ip.is_link_local()
                // Tailscale's, which is shared address space
                || (a == 100 && (64..128).contains(&b))
        }
        IpAddr::V6(ip) => {
            let first = ip.segments()[0];
            match ip.to_ipv4_mapped() {
                Some(v4) => local_ip(IpAddr::V4(v4)),
                None => {
                    ip.is_loopback()
                        || (first & 0xfe00) == 0xfc00 // unique local
                        || (first & 0xffc0) == 0xfe80 // link-local
                }
            }
        }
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
            let (folder, home, source) = (folder.clone(), home.clone(), source.url.clone());
            tokio::task::spawn_blocking(move || {
                std::fs::create_dir_all(&folder)?;
                std::fs::create_dir_all(&home)?;
                Ok::<_, io::Error>(name_for(&folder, &source))
            })
            .await
            .map_err(|e| e.to_string())?
            .map_err(|e| format!("Couldn't make a folder for the repository: {e}"))?
        };
        let staging = Staging(folder.join(format!(".cloning-{name}")));
        if staging.0.exists() {
            std::fs::remove_dir_all(&staging.0).map_err(|e| e.to_string())?;
        }

        let mut command = self.git(&home);
        if let (Some(ca), true) = (&self.ca, source.own_network) {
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
        let commit = String::from_utf8_lossy(&commit.stdout).trim().to_owned();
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
fn name_for(folder: &Path, url: &str) -> String {
    let wanted = source(url).map_or_else(|_| "repo".to_owned(), |s| s.name);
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
                wanted.clone()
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
        let github = source("https://github.com/rust-lang/cargo/tree/master/src").unwrap();
        assert_eq!(
            github,
            Source {
                url: "https://github.com/rust-lang/cargo.git".into(),
                label: "rust-lang/cargo".into(),
                name: "cargo".into(),
                own_network: false,
            }
        );
        assert_eq!(source("github.com/rust-lang/cargo.git").unwrap(), github);
        let gitlab = source("https://gitlab.com/group/sub/project/-/blob/main/README.md").unwrap();
        assert_eq!(gitlab.url, "https://gitlab.com/group/sub/project.git");
        assert_eq!(gitlab.label, "group/sub/project");
        assert!(source("https://github.com/rust-lang").is_err());
    }

    #[test]
    fn only_https_on_the_two_hosts_and_this_network_is_cloned() {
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
            "https://[2001:db8::1]/a/b",
            "https://github.com/a/b?x=1",
        ] {
            assert!(source(refused).is_err(), "{refused} was allowed");
        }
        let refused = source("https://example.com/a/b").unwrap_err();
        assert!(refused.starts_with("example.com isn't a host"), "{refused}");
        for allowed in [
            "https://localhost/a.git",
            "https://localhost:3000/me/a",
            "https://git.localhost/a",
            "https://nas.local/a",
            "https://127.0.0.1:8443/a",
            "https://10.1.2.3/a",
            "https://172.20.0.1/a",
            "https://192.168.1.10/a",
            "https://100.101.102.103/a",
            "https://[::1]/a",
            "https://[fd00::1]/a",
        ] {
            assert!(source(allowed).is_ok(), "{allowed} was refused");
        }
        let local = source("https://192.168.1.10:3000/me/tools.git").unwrap();
        assert_eq!(local.label, "192.168.1.10:3000/me/tools");
        assert_eq!(local.name, "tools");
        assert!(source("https://localhost/").is_err());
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
        assert_eq!(
            name_for(dir.path(), "https://github.com/me/tools.git"),
            "tools"
        );
        assert_eq!(
            name_for(dir.path(), "https://gitlab.com/you/tools.git"),
            "tools-2"
        );
    }
}
