//! Where code comes from: a stand-in git host and a stand-in package registry, each a process of
//! its own, and Nektar trusting them.

use super::*;

/// The stand-in git host (tests/git-server): https on 127.0.0.1, serving the bare repositories
/// in `repos`. Stopped when dropped.
pub(super) struct GitHost {
    child: std::process::Child,
    pub(super) port: u16,
    repos: PathBuf,
    /// the certificate the server under test is to trust
    pub(super) ca: PathBuf,
}

impl GitHost {
    pub(super) fn start(dir: &Path) -> Self {
        use std::io::BufRead;
        let repos = dir.join("git-host");
        let certificates = dir.join("git-host-certificates");
        fs::create_dir_all(&repos).unwrap();
        let script = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/git-server");
        let mut child = std::process::Command::new(script)
            .arg(&repos)
            .arg(&certificates)
            .stdout(std::process::Stdio::piped())
            .spawn()
            .unwrap();
        let mut line = String::new();
        std::io::BufReader::new(child.stdout.take().unwrap())
            .read_line(&mut line)
            .unwrap();
        let port = line.trim().parse().expect("the git host's port");
        GitHost {
            child,
            port,
            repos,
            ca: certificates.join("cert.pem"),
        }
    }

    pub(super) fn url(&self, name: &str) -> String {
        format!("https://127.0.0.1:{}/{name}.git", self.port)
    }

    /// The same repository's URL by the name `localhost`, which its certificate has too.
    pub(super) fn named_url(&self, name: &str) -> String {
        format!("https://localhost:{}/{name}.git", self.port)
    }

    /// A repository with no commits yet.
    pub(super) fn empty(&self, name: &str) {
        let bare = self.repos.join(format!("{name}.git"));
        let made = std::process::Command::new("git")
            .args(["init", "--quiet", "--bare"])
            .arg(&bare)
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .status()
            .unwrap();
        assert!(made.success());
    }

    /// Has each answer wait a minute, as a host that stalls.
    pub(super) fn stall(&self) {
        fs::write(self.repos.join("stall"), "").unwrap();
    }

    /// Puts a commit with `files` (each a path and its bytes) on repository `name`'s main
    /// branch, made the first time. Answers the commit.
    pub(super) fn commit(&self, name: &str, files: &[(&str, &[u8])]) -> String {
        let work = self.repos.join(format!("{name}.work"));
        let bare = self.repos.join(format!("{name}.git"));
        let git = |args: &[&str], dir: &Path| {
            let out = std::process::Command::new("git")
                .args(["-c", "user.name=Test", "-c", "user.email=test@example.com"])
                .args(args)
                .current_dir(dir)
                .env("GIT_CONFIG_GLOBAL", "/dev/null")
                .env("GIT_CONFIG_NOSYSTEM", "1")
                .output()
                .unwrap();
            assert!(
                out.status.success(),
                "git {args:?}: {}",
                String::from_utf8_lossy(&out.stderr)
            );
            String::from_utf8_lossy(&out.stdout).trim().to_owned()
        };
        if !work.exists() {
            fs::create_dir_all(&work).unwrap();
            git(&["init", "--quiet", "--initial-branch=main"], &work);
        }
        for (path, bytes) in files {
            let path = work.join(path);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, bytes).unwrap();
        }
        git(&["add", "--all"], &work);
        git(&["commit", "--quiet", "--message=change"], &work);
        if !bare.exists() {
            git(
                &["clone", "--quiet", "--bare", ".", bare.to_str().unwrap()],
                &work,
            );
        } else {
            git(&["push", "--quiet", bare.to_str().unwrap(), "main"], &work);
        }
        git(&["rev-parse", "HEAD"], &work)
    }

    /// Puts `files` on a new `branch` of repository `name`, from its main branch.
    pub(super) fn branch(&self, name: &str, branch: &str, files: &[(&str, &[u8])]) {
        let work = self.repos.join(format!("{name}.work"));
        let bare = self.repos.join(format!("{name}.git"));
        let git = |args: &[&str]| {
            let out = std::process::Command::new("git")
                .args(["-c", "user.name=Test", "-c", "user.email=test@example.com"])
                .args(args)
                .current_dir(&work)
                .env("GIT_CONFIG_GLOBAL", "/dev/null")
                .env("GIT_CONFIG_NOSYSTEM", "1")
                .output()
                .unwrap();
            assert!(
                out.status.success(),
                "git {args:?}: {}",
                String::from_utf8_lossy(&out.stderr)
            );
        };
        git(&["checkout", "--quiet", "-b", branch, "main"]);
        for (path, bytes) in files {
            let path = work.join(path);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, bytes).unwrap();
        }
        git(&["add", "--all"]);
        git(&["commit", "--quiet", "--message=branch"]);
        git(&["push", "--quiet", bare.to_str().unwrap(), branch]);
        git(&["checkout", "--quiet", "main"]);
    }
}

impl Drop for GitHost {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

/// A server with the stand-in podman, its image built, Settings' "Running code" on,
/// and clones trusting the stand-in git host, of at most `clone_mb` (Settings), from GitHub,
/// GitLab and the user's `own` hosts.
pub(super) async fn cloning(dir: &Path, host: &GitHost, clone_mb: u64, own: &[&str]) -> Nektar {
    let nektar = nektar_with(Options {
        podman: Some(fake_podman(dir)),
        git_ca: Some(host.ca.clone()),
        ..Options::default()
    })
    .await;
    fs::write(dir.join("podman/image"), "").unwrap();
    let on = json!({"advancedTools": true, "gitHosts": own, "cloneMb": clone_mb});
    let saved = call(&nektar, "PUT", "/store/settings", Some(on), &PAGE).await;
    assert_eq!(saved.status, 204, "{}", saved.text());
    nektar
}

/// The stand-in registry (tests/registry), on 127.0.0.1: npm's, JSR's and PyPI's packages for
/// the tests' installs. Stopped when dropped.
pub(super) struct Registry {
    child: std::process::Child,
    port: u16,
    /// its certificates: its CA's is `ca.pem`, which the package managers are given to trust
    certificates: tempfile::TempDir,
}

impl Registry {
    pub(super) fn start() -> Self {
        Self::with_elsewhere("127.0.0.1:9")
    }

    /// One whose nektar-elsewhere packages have their files on `elsewhere`, a host and port that
    /// isn't a registry's.
    pub(super) fn with_elsewhere(elsewhere: &str) -> Self {
        use std::io::BufRead;
        let script = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/registry");
        let certificates = tempfile::tempdir().unwrap();
        let mut child = std::process::Command::new(script)
            .arg(certificates.path())
            .env("NEKTAR_ELSEWHERE", elsewhere)
            .stdout(std::process::Stdio::piped())
            .spawn()
            .unwrap();
        let mut line = String::new();
        std::io::BufReader::new(child.stdout.take().unwrap())
            .read_line(&mut line)
            .unwrap();
        let port = line.trim().parse().expect("the registry's port");
        Registry {
            child,
            port,
            certificates,
        }
    }

    pub(super) fn ca(&self) -> PathBuf {
        self.certificates.path().join("ca.pem")
    }

    pub(super) fn registries(&self) -> nektar_server::Registries {
        let base = format!("https://127.0.0.1:{}", self.port);
        nektar_server::Registries {
            npm: format!("{base}/npm/"),
            jsr: format!("{base}/jsr/"),
            jsr_npm: format!("{base}/jsr-npm/"),
            pypi: format!("{base}/pypi/simple"),
        }
    }
}

impl Drop for Registry {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

/// Fails the test unless this machine has `command`, which the stand-in podman installs with:
/// one that passed without it would have tested nothing.
pub(super) fn need(command: &str) {
    let found = std::process::Command::new("sh")
        .args(["-c", &format!("command -v {command}")])
        .stdout(std::process::Stdio::null())
        .status()
        .is_ok_and(|s| s.success());
    assert!(
        found,
        "this test needs {command} on PATH: the stand-in podman installs with it"
    );
}

/// A server with the stand-in podman, its image built, Settings' "Running code" on,
/// and packages installed from the stand-in `registry`, at most `packages_mb` a set (Settings).
pub(super) async fn installing(dir: &Path, registry: &Registry, packages_mb: u64) -> Nektar {
    let nektar = nektar_with(Options {
        podman: Some(fake_podman(dir)),
        registries: Some(registry.registries()),
        registry_ca: Some(registry.ca()),
        ..Options::default()
    })
    .await;
    fs::write(dir.join("podman/image"), "").unwrap();
    let on = json!({"advancedTools": true, "packagesMb": packages_mb});
    let saved = call(&nektar, "PUT", "/store/settings", Some(on), &PAGE).await;
    assert_eq!(saved.status, 204, "{}", saved.text());
    nektar
}
