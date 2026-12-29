//! Podman, as the sandbox (sandbox.rs) and the installs (fetch.rs) call it: whether an image is
//! there, building one, and removing containers. What a container may do is said by each.

use std::path::PathBuf;
use std::process::Stdio;

use tempfile::TempDir;
use tokio::process::Command;

/// The arguments that kill containers, whatever they run, and remove them: their names follow.
/// It returns once they are gone.
pub const REMOVE: [&str; 4] = ["rm", "--force", "--time", "0"];

pub struct Podman {
    /// the command; none: Podman isn't installed
    path: Option<PathBuf>,
    /// what is done in it, as the user is told when it isn't installed
    used_for: &'static str,
}

impl Podman {
    pub fn new(path: Option<PathBuf>, used_for: &'static str) -> Self {
        Podman { path, used_for }
    }

    pub fn is_installed(&self) -> bool {
        self.path.is_some()
    }

    /// The command itself, for what outlives this.
    pub fn path(&self) -> Option<PathBuf> {
        self.path.clone()
    }

    /// Podman, to be given what it is to do. It ends when it is dropped.
    pub fn command(&self) -> Result<Command, String> {
        let path = self
            .path
            .as_ref()
            .ok_or_else(|| format!("Podman isn't installed: {}.", self.used_for))?;
        let mut command = Command::new(path);
        command.kill_on_drop(true).stdin(Stdio::null());
        Ok(command)
    }

    /// Whether `image` is built.
    pub async fn has_image(&self, image: &str) -> bool {
        let Ok(mut command) = self.command() else {
            return false;
        };
        command
            .args(["image", "exists", image])
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .await
            .is_ok_and(|status| status.success())
    }
}

/// A build of an image: from its files, in a folder of their own while it runs.
pub struct Build {
    folder: TempDir,
}

impl Build {
    /// Of `files`, each its name and its text; the Containerfile is one.
    pub fn of(files: &[(&str, &str)]) -> Result<Self, String> {
        let folder = tempfile::tempdir().map_err(|e| format!("No folder to build in: {e}"))?;
        for (name, text) in files {
            std::fs::write(folder.path().join(name), text)
                .map_err(|e| format!("Couldn't write {name} to build: {e}"))?;
        }
        Ok(Build { folder })
    }

    /// Has `podman` build `image` from them, up to `stage` if one is named.
    pub fn args<'a>(
        &self,
        podman: &'a mut Command,
        image: &str,
        stage: Option<&str>,
    ) -> &'a mut Command {
        podman.args(["build", "--pull=missing"]);
        if let Some(stage) = stage {
            podman.args(["--target", stage]);
        }
        podman
            .args(["--tag", image, "--file"])
            .arg(self.folder.path().join("Containerfile"))
            .arg(self.folder.path())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn without_podman_it_says_what_it_is_needed_for() {
        let podman = Podman::new(None, "the sandbox runs in it");
        assert_eq!(
            podman.command().unwrap_err(),
            "Podman isn't installed: the sandbox runs in it."
        );
        assert!(!podman.is_installed() && !podman.has_image("any").await);
    }
}
