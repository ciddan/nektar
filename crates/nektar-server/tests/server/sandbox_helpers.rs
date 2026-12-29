//! Nektar with a stand-in podman, so that a model's code is run without a container.

use super::*;

/// The stand-in podman (tests/fake-podman), its state in `state`: a script to run in its place.
pub(super) fn fake_podman(dir: &Path) -> PathBuf {
    programs::stand_in_podman(dir, &dir.join("podman"))
}

/// Waits until the stand-in podman, its state in `dir`, was called with arguments that begin so.
pub(super) async fn podman_called(dir: &Path, with: &str) {
    eventually(format!("podman {with}"), async || {
        let log = fs::read_to_string(dir.join("podman/log")).unwrap_or_default();
        found_if(log.lines().any(|call| call.starts_with(with)), log)
    })
    .await;
}

/// A server with the stand-in podman, its image built, and Settings' "Running code" on.
pub(super) async fn sandboxed(dir: &Path) -> Nektar {
    let nektar = nektar_with(Options {
        podman: Some(fake_podman(dir)),
        ..Options::default()
    })
    .await;
    fs::write(dir.join("podman/image"), "").unwrap();
    let on = json!({"advancedTools": true});
    let saved = call(&nektar, "PUT", "/store/settings", Some(on), &PAGE).await;
    assert_eq!(saved.status, 204, "{}", saved.text());
    nektar
}
