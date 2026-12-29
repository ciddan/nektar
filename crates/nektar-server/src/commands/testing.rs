//! Programs written by tests, the server's own and those in `tests/`.

use std::path::{Path, PathBuf};
use std::process::Command;

/// Writes a script to run at `path`. It is put in place by a program of its own: a file this
/// process has open for writing is open in whatever another test starts at that moment too,
/// and until that has begun the script can't be run ("Text file busy").
pub fn script(path: &Path, text: &str) {
    let written = path.with_extension("written");
    std::fs::write(&written, text).unwrap();
    let mut install = Command::new("install");
    install.args(["-m", "755"]).args([&*written, path]);
    assert!(install.status().unwrap().success());
    std::fs::remove_file(&written).unwrap();
}

/// The stand-in podman (tests/fake-podman), its state in the folder `state`: a script in `dir` to
/// run in its place.
pub fn stand_in_podman(dir: &Path, state: &Path) -> PathBuf {
    std::fs::create_dir_all(state).unwrap();
    let fake = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fake-podman");
    let podman = dir.join("podman.sh");
    script(
        &podman,
        &format!(
            "#!/bin/sh\nFAKE_PODMAN_DIR='{}' exec '{}' \"$@\"\n",
            state.display(),
            fake.display()
        ),
    );
    podman
}
