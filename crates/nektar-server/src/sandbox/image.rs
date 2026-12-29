//! The sandbox's image: what it is built from, its build as Settings follows it, and what it has.

use std::collections::VecDeque;
use std::process::Stdio;

use serde::Serialize;
use tokio::io::{AsyncBufReadExt, AsyncRead, BufReader};
use tokio::process::Command;

use super::Sandbox;
use crate::podman;

/// The image, its number raised when deploy/sandbox changes.
pub const IMAGE: &str = "localhost/nektar-sandbox:4";

/// the build context, as nektar was built with it: the sandbox's image's, and the fetch image's
/// (fetch.rs)
pub(crate) const CONTEXT: [(&str, &str); 6] = [
    (
        "Containerfile",
        include_str!("../../../../deploy/sandbox/Containerfile"),
    ),
    (
        "nektar-run",
        include_str!("../../../../deploy/sandbox/nektar-run"),
    ),
    (
        "nektar-kernel.py",
        include_str!("../../../../deploy/sandbox/nektar-kernel.py"),
    ),
    (
        "inventory.py",
        include_str!("../../../../deploy/sandbox/inventory.py"),
    ),
    (
        "nektar-fetch",
        include_str!("../../../../deploy/sandbox/nektar-fetch"),
    ),
    (
        "nektar-relay",
        include_str!("../../../../deploy/sandbox/nektar-relay"),
    ),
];

/// what the image has, written into it when it was built (inventory.py)
const INVENTORY: &str = "/etc/nektar-sandbox/inventory.txt";

/// the lines of a build's output kept for Settings
const BUILD_LINES: usize = 400;

impl Sandbox {
    /// Whether the image is built.
    pub async fn image_exists(&self) -> bool {
        self.podman.has_image(IMAGE).await
    }

    /// Whether Podman is installed, so that code can run once the image is built.
    pub fn installed(&self) -> bool {
        self.podman.is_installed()
    }

    /// Whether code can run: Podman installed and the image built.
    pub async fn ready(&self) -> bool {
        self.podman.is_installed() && self.image_exists().await
    }

    /// Whether code can run, as for `ready`; when it can't only because the image isn't built,
    /// a build is started. A new Nektar can want an image of a new tag, which nothing else would
    /// build for those who turned Running code on before. A build that failed isn't
    /// tried again here: Settings says why, and builds it again when asked.
    pub async fn ready_or_build(self: &std::sync::Arc<Self>) -> bool {
        if self.ready().await {
            return true;
        }
        if !self.podman.is_installed() {
            return false;
        }
        let failed = self.build.lock().failed.is_some();
        if !failed && self.build().is_ok() {
            tracing::info!("building the sandbox's image {IMAGE}, which isn't there");
        }
        false
    }

    pub async fn status(&self) -> Status {
        let image = self.image_exists().await;
        let inventory = if image { self.inventory().await } else { None };
        let build = self.build.lock();
        Status {
            podman: self.podman.is_installed(),
            image,
            building: build.building,
            failed: build.failed.clone(),
            output: build.output.iter().cloned().collect(),
            inventory,
        }
    }

    /// What the image has (inventory.py), read from it once.
    pub async fn inventory(&self) -> Option<String> {
        if let Some(known) = self.inventory.lock().clone() {
            return Some(known);
        }
        let mut command = self.podman.command().ok()?;
        let output = command
            .args([
                "run",
                "--rm",
                "--network=none",
                "--entrypoint",
                "cat",
                IMAGE,
                INVENTORY,
            ])
            .output()
            .await
            .ok()?;
        let text = String::from_utf8_lossy(&output.stdout).trim().to_owned();
        if !output.status.success() || text.is_empty() {
            return None;
        }
        *self.inventory.lock() = Some(text.clone());
        Some(text)
    }

    /// Starts building the image, unless a build is under way. Its output is kept for
    /// `status`.
    pub fn build(self: &std::sync::Arc<Self>) -> Result<(), String> {
        let command = self.podman.command()?;
        {
            let mut build = self.build.lock();
            if build.building {
                return Ok(());
            }
            *build = Build {
                building: true,
                ..Build::default()
            };
        }
        let sandbox = self.clone();
        tokio::spawn(async move {
            let failed = sandbox.run_build(command).await.err();
            if failed.is_none() {
                *sandbox.inventory.lock() = None;
                sandbox.inventory().await;
            }
            let mut build = sandbox.build.lock();
            build.building = false;
            build.failed = failed;
        });
        Ok(())
    }

    async fn run_build(&self, mut command: Command) -> Result<(), String> {
        let build = podman::Build::of(&CONTEXT)?;
        let mut child = build
            .args(&mut command, IMAGE, None)
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(|e| format!("Couldn't start podman: {e}"))?;
        let stdout = child.stdout.take().expect("piped");
        let stderr = child.stderr.take().expect("piped");
        let ((), (), status) = tokio::join!(
            self.keep_lines(stdout),
            self.keep_lines(stderr),
            child.wait()
        );
        match status {
            Ok(status) if status.success() => Ok(()),
            Ok(status) => Err(format!("The build failed ({status}).")),
            Err(e) => Err(format!("The build failed: {e}")),
        }
    }

    /// Keeps a build's output lines as they come.
    async fn keep_lines(&self, stream: impl AsyncRead + Unpin) {
        let mut lines = BufReader::new(stream).lines();
        while let Ok(Some(line)) = lines.next_line().await {
            let mut build = self.build.lock();
            if build.output.len() == BUILD_LINES {
                build.output.pop_front();
            }
            build.output.push_back(line.chars().take(400).collect());
        }
    }
}

#[derive(Default)]
pub(super) struct Build {
    building: bool,
    /// why the last build failed
    failed: Option<String>,
    output: VecDeque<String>,
}

/// What Settings shows of the sandbox.
#[derive(Serialize, Debug, ts_rs::TS)]
#[ts(rename = "SandboxStatus")]
pub struct Status {
    pub podman: bool,
    /// the image is built
    pub image: bool,
    pub building: bool,
    /// why the last build failed
    pub failed: Option<String>,
    /// the last build's output, its last lines
    pub output: Vec<String>,
    /// what the image has, a few lines
    pub inventory: Option<String>,
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::sync::Arc;
    use std::time::Duration;

    use super::*;
    use crate::sandbox::Language;
    use crate::sandbox::testing::Fake;

    #[tokio::test]
    async fn without_the_image_or_podman_nothing_runs() {
        let fake = Fake::new();
        let folder = fake.folder(&[]);
        let error = fake
            .sandbox
            .run(&folder, Language::Bash, "true")
            .await
            .unwrap_err();
        assert!(error.to_string().contains("image not known"), "{error}");
        assert!(!fake.sandbox.ready().await);

        let none = Arc::new(Sandbox::new(None, fake.dir.path().join("none")));
        assert!(!none.ready().await);
        assert!(none.build().unwrap_err().contains("Podman isn't installed"));
        let status = none.status().await;
        assert!(!status.podman && !status.image);
    }

    #[tokio::test]
    async fn an_image_that_isn_t_there_is_built_when_a_turn_wants_it_but_a_failed_one_isn_t_retried()
     {
        let fake = Fake::new();
        fs::write(fake.state("build-seconds"), "0").unwrap();
        let built = |fake: &Fake| {
            fake.log()
                .lines()
                .filter(|l| l.starts_with("build"))
                .count()
        };
        let settled = async |fake: &Fake| loop {
            let status = fake.sandbox.status().await;
            if !status.building {
                break status;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        };

        // not there: not ready for this turn, but built for the next
        assert!(!fake.sandbox.ready_or_build().await);
        assert!(settled(&fake).await.image);
        assert!(fake.sandbox.ready_or_build().await);
        assert_eq!(built(&fake), 1);

        // a build that failed is left to Settings
        fs::remove_file(fake.state("image")).unwrap();
        fs::write(fake.state("fail-build"), "").unwrap();
        fake.sandbox.build().unwrap();
        assert!(settled(&fake).await.failed.is_some());
        assert!(!fake.sandbox.ready_or_build().await);
        assert!(!fake.sandbox.status().await.building);
        assert_eq!(built(&fake), 2);

        let none = Arc::new(Sandbox::new(None, fake.dir.path().join("none")));
        assert!(!none.ready_or_build().await);
    }

    #[tokio::test]
    async fn the_image_is_built_from_the_files_nektar_has_and_says_what_it_has() {
        let fake = Fake::new();
        fs::write(fake.state("build-seconds"), "1").unwrap();
        fake.sandbox.build().unwrap();
        assert!(fake.sandbox.status().await.building);
        fake.sandbox.build().unwrap(); // one build at a time
        let status = loop {
            let status = fake.sandbox.status().await;
            if !status.building {
                break status;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        };
        assert!(status.image);
        assert_eq!(status.failed, None);
        assert!(
            status
                .output
                .iter()
                .any(|line| line.starts_with("STEP 1/8"))
        );
        assert_eq!(
            status.inventory.as_deref(),
            Some("Python 3.13 (fake), with Pillow.\nText and files: grep sed.")
        );
        assert_eq!(
            fs::read_to_string(fake.state("context")).unwrap(),
            "Containerfile\ninventory.py\nnektar-fetch\nnektar-kernel.py\nnektar-relay\nnektar-run\n"
        );
        assert_eq!(
            fake.log()
                .lines()
                .filter(|l| l.starts_with("build"))
                .count(),
            1
        );

        fs::remove_file(fake.state("image")).unwrap();
        fs::write(fake.state("fail-build"), "").unwrap();
        fs::write(fake.state("build-seconds"), "0").unwrap();
        fake.sandbox.build().unwrap();
        let status = loop {
            let status = fake.sandbox.status().await;
            if !status.building {
                break status;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        };
        assert!(!status.image);
        assert!(status.failed.unwrap().starts_with("The build failed"));
        assert!(
            status
                .output
                .iter()
                .any(|line| line.contains("the fake build fails"))
        );
    }
}
