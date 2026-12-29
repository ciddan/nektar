//! How Podman is called for all but the code's own runs: whether an image is there, its build,
//! an install's container, and removing what is left. What is confined is confined by these
//! arguments, so each must stay the same to the letter (`podman_calls.txt`; written anew with
//! `NEKTAR_WRITE_PODMAN_CALLS=1`, which only a change to a call calls for). The stand-in Podman
//! (tests/fake-podman) writes down what it is called with; how the real one takes it is for the
//! tests that need Podman.

use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use crate::commands::testing::script;
use crate::fetch::{Fetcher, Installer, Registries, Room};
use crate::sandbox::Sandbox;

const KEPT: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/src/podman_calls.txt");

#[tokio::test]
async fn podman_is_called_as_it_was() {
    let dir = tempfile::tempdir().unwrap();
    let state = dir.path().join("podman");
    std::fs::create_dir(&state).unwrap();
    let podman = dir.path().join("podman.sh");
    let fake = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fake-podman");
    script(
        &podman,
        &format!(
            "#!/bin/sh\nFAKE_PODMAN_DIR='{}' exec '{}' \"$@\"\n",
            state.display(),
            fake.display()
        ),
    );
    // no install ends by itself, whatever package managers this machine has
    std::fs::write(state.join("hang"), "").unwrap();
    std::fs::write(state.join("leftovers"), "one\ntwo\n").unwrap();
    let mut now = String::new();
    let mut said = |what: &str| {
        let log = state.join("log");
        let calls = std::fs::read_to_string(&log).unwrap_or_default();
        let _ = std::fs::remove_file(&log);
        let calls = masked(&calls, dir.path());
        let shown = calls.iter().filter(|call| {
            !(what.ends_with("beside `image exists`") && call.starts_with("image exists "))
        });
        now += &format!("## {what}\n");
        for call in shown {
            now += &format!("{call}\n");
        }
        now.push('\n');
    };

    let fetcher = Fetcher::new(
        Some(podman.clone()),
        "nektar-sandbox=test".to_owned(),
        dir.path().join("cache"),
        Registries::default(),
    )
    .trusting(Some(dir.path().join("ca.pem")));
    fetcher.ready().await.unwrap();
    said("the installer's image, built");
    fetcher.ready().await.unwrap();
    said("the installer's image, there already");
    let (project, out) = (dir.path().join("project"), dir.path().join("out"));
    std::fs::create_dir(&project).unwrap();
    std::fs::create_dir(&out).unwrap();
    let room = Room {
        set: 1 << 20,
        cache: 1 << 30,
    };
    let install = fetcher.fetch(Installer::Uv, &project, &out, room, true);
    let given_up = tokio::time::timeout(Duration::from_millis(500), install).await;
    assert!(given_up.is_err());
    said("an install, given up");

    let sandbox = Arc::new(Sandbox::new(Some(podman), dir.path().join("sandbox")));
    assert!(!sandbox.ready().await);
    said("the sandbox's image, not there");
    sandbox.build().unwrap();
    let building = async {
        while sandbox.status().await.building {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    };
    tokio::time::timeout(Duration::from_secs(20), building)
        .await
        .expect("the build ends");
    // whether the image is there is asked by `status`, at any time meanwhile
    said("the sandbox's image, built, beside `image exists`");
    sandbox.clean_up().await;
    said("what a server left, removed");

    if std::env::var_os("NEKTAR_WRITE_PODMAN_CALLS").is_some() {
        std::fs::write(KEPT, &now).unwrap();
    }
    let kept = std::fs::read_to_string(KEPT).unwrap();
    for (n, (now, kept)) in now.lines().zip(kept.lines()).enumerate() {
        assert_eq!(now, kept, "line {}", n + 1);
    }
    assert_eq!(now.len(), kept.len());
}

/// The `calls` without what differs from run to run: the test's folder, the build's, a
/// container's number, the data folder's label; and each kind of call once, as `status` asks
/// for the image as often as it is asked.
fn masked(calls: &str, dir: &Path) -> Vec<String> {
    let calls = calls.replace(&dir.display().to_string(), "DIR");
    let mut lines: Vec<String> = Vec::new();
    for call in calls.lines() {
        let words = call.split(' ').map(|word| {
            if let Some(file) = word.strip_suffix("/Containerfile") {
                assert!(Path::new(file).is_absolute(), "{file}");
                "BUILD/Containerfile".to_owned()
            } else if word.starts_with("nektar-fetch-") {
                "nektar-fetch-PID-N".to_owned()
            } else if let Some(label) = word.strip_prefix("label=nektar-sandbox=") {
                format!("label=nektar-sandbox={}", label.len())
            } else if Path::new(word).is_absolute() && call.starts_with("build ") {
                "BUILD".to_owned()
            } else {
                word.to_owned()
            }
        });
        let line = words.collect::<Vec<_>>().join(" ");
        if !lines.contains(&line) {
            lines.push(line);
        }
    }
    lines
}
