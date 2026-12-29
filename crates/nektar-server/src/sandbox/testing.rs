//! A sandbox for the tests, run by the stand-in podman.

use std::fs;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use super::{Sandbox, TurnFolder};
use crate::commands::testing::stand_in_podman;

/// A sandbox run by the stand-in podman (tests/fake-podman), with its state in a folder of
/// its own.
pub(super) struct Fake {
    pub(super) dir: tempfile::TempDir,
    /// the stand-in's state
    pub(super) state: PathBuf,
    pub(super) sandbox: Arc<Sandbox>,
}

impl Fake {
    pub(super) fn new() -> Self {
        Self::with_state("podman")
    }

    /// A stand-in whose state, its containers' folders with it, is at `state` in its folder.
    pub(super) fn with_state(state: &str) -> Self {
        let dir = tempfile::tempdir().unwrap();
        let state = dir.path().join(state);
        let podman = stand_in_podman(dir.path(), &state);
        let sandbox = Sandbox::new(Some(podman), dir.path().join("sandbox"));
        Fake {
            dir,
            state,
            sandbox: Arc::new(sandbox),
        }
    }

    pub(super) fn state(&self, name: &str) -> PathBuf {
        self.state.join(name)
    }

    /// With these times to start a container in, and for one to wait for a run.
    pub(super) fn with_times(mut self, start_time: Duration, idle: Duration) -> Self {
        let sandbox = Arc::try_unwrap(self.sandbox).ok().expect("not shared yet");
        self.sandbox = Arc::new(sandbox.with_times(start_time, idle));
        self
    }

    pub(super) fn built(self) -> Self {
        fs::write(self.state("image"), "").unwrap();
        self
    }

    pub(super) fn log(&self) -> String {
        fs::read_to_string(self.state("log")).unwrap_or_default()
    }

    /// How many containers were started.
    pub(super) fn started(&self) -> usize {
        self.log()
            .lines()
            .filter(|l| l.starts_with("run --detach"))
            .count()
    }

    /// The containers there now, by name.
    pub(super) fn containers(&self) -> Vec<String> {
        let mut names: Vec<String> = fs::read_dir(self.state("containers"))
            .map(|entries| {
                entries
                    .flatten()
                    .map(|e| e.file_name().to_string_lossy().into_owned())
                    .collect()
            })
            .unwrap_or_default();
        names.sort();
        names
    }

    /// A container's folder, as the stand-in keeps it: its /work and /tmp.
    pub(super) fn container(&self) -> PathBuf {
        let names = self.containers();
        assert_eq!(names.len(), 1, "{names:?}");
        self.state("containers").join(&names[0])
    }

    pub(super) fn folder(&self, originals: &[(&str, &str)]) -> TurnFolder {
        let stored: Vec<(String, PathBuf)> = originals
            .iter()
            .enumerate()
            .map(|(i, (name, text))| {
                let path = self.dir.path().join(format!("stored-{i}"));
                fs::write(&path, text).unwrap();
                (name.to_string(), path)
            })
            .collect();
        self.sandbox.turn_folder("turn-1", &stored).unwrap()
    }
}

/// Waits for `done`, at most 5 seconds.
pub(super) async fn wait_for(done: impl Fn() -> bool) {
    for _ in 0..100 {
        if done() {
            return;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    assert!(done(), "not done in 5 seconds");
}
