//! Finding a program the user names by its name, `llama-server` or `flm`, as their shell would.
//!
//! The desktop app is started by the desktop, not a shell, so its `PATH` is the session's
//! (`/usr/local/bin:/usr/bin` on Fedora). It lacks the folders a shell's startup files add, such
//! as `~/.local/bin`, where programs built or installed for one user go. So after `PATH`, the
//! user's own folders are searched too: `~/.local/bin`, then `~/bin`.

use std::ffi::OsStr;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};

/// Where `command` is: the file it names, or the first in `PATH` or the user's own folders.
pub fn find(command: &str) -> Result<PathBuf, String> {
    let dirs = search_path(
        std::env::var_os("PATH").as_deref(),
        std::env::var_os("HOME").as_deref(),
    );
    find_in(command, &dirs)
}

/// `path`'s folders, then those of the user's own that it hasn't.
fn search_path(path: Option<&OsStr>, home: Option<&OsStr>) -> Vec<PathBuf> {
    let mut dirs: Vec<PathBuf> = path.iter().flat_map(std::env::split_paths).collect();
    if let Some(home) = home.filter(|home| !home.is_empty()) {
        let home = Path::new(home);
        for own in [home.join(".local/bin"), home.join("bin")] {
            if !dirs.contains(&own) {
                dirs.push(own);
            }
        }
    }
    dirs
}

fn find_in(command: &str, dirs: &[PathBuf]) -> Result<PathBuf, String> {
    if command.contains('/') {
        let path = PathBuf::from(command);
        return if runnable(&path) {
            Ok(path)
        } else {
            Err(format!("{command} isn't a program on this computer."))
        };
    }
    dirs.iter()
        .map(|dir| dir.join(command))
        .find(|path| runnable(path))
        .ok_or_else(|| {
            format!(
                "{command} isn't installed, or isn't on PATH or in ~/.local/bin. Set the \
                 command's full path."
            )
        })
}

fn runnable(path: &Path) -> bool {
    path.metadata()
        .is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
}

/// Programs written by tests, here and elsewhere.
#[cfg(test)]
pub mod testing {
    use std::path::Path;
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
}

#[cfg(test)]
mod tests {
    use super::*;

    fn program(dir: &Path, name: &str) -> PathBuf {
        let path = dir.join(name);
        testing::script(&path, "#!/bin/sh\n");
        path
    }

    #[test]
    fn the_command_is_found_on_path_or_where_it_says() {
        let sh = find("sh").unwrap();
        assert!(sh.is_absolute() && sh.ends_with("sh"), "{sh:?}");
        assert_eq!(find(sh.to_str().unwrap()).unwrap(), sh);
        assert!(
            find("no-such-llama-server")
                .unwrap_err()
                .contains("isn't on PATH")
        );
        let dir = tempfile::tempdir().unwrap();
        let plain = dir.path().join("llama-server");
        std::fs::write(&plain, "").unwrap();
        assert!(
            find(plain.to_str().unwrap())
                .unwrap_err()
                .contains("isn't a program")
        );
    }

    #[test]
    fn the_first_folder_that_has_it_wins_and_a_plain_file_is_passed_over() {
        let dir = tempfile::tempdir().unwrap();
        let (system, own) = (dir.path().join("usr-bin"), dir.path().join("local-bin"));
        std::fs::create_dir_all(&system).unwrap();
        std::fs::create_dir_all(&own).unwrap();
        // not runnable, so not the command
        std::fs::write(system.join("llama-server"), "").unwrap();
        let built = program(&own, "llama-server");
        let dirs = [system.clone(), own];
        assert_eq!(find_in("llama-server", &dirs).unwrap(), built);
        let installed = program(&system, "flm");
        program(&dirs[1], "flm");
        assert_eq!(find_in("flm", &dirs).unwrap(), installed);
    }

    #[test]
    fn the_user_s_own_folders_come_after_path() {
        let dirs = |path: &str, home: Option<&str>| {
            search_path(Some(OsStr::new(path)), home.map(OsStr::new))
        };
        let as_paths = |list: &[&str]| list.iter().map(PathBuf::from).collect::<Vec<_>>();
        // the desktop's PATH
        assert_eq!(
            dirs("/usr/local/bin:/usr/bin", Some("/home/me")),
            as_paths(&[
                "/usr/local/bin",
                "/usr/bin",
                "/home/me/.local/bin",
                "/home/me/bin"
            ])
        );
        // a shell's, which has them already: where it has them
        assert_eq!(
            dirs("/home/me/.local/bin:/usr/bin", Some("/home/me")),
            as_paths(&["/home/me/.local/bin", "/usr/bin", "/home/me/bin"])
        );
        assert_eq!(dirs("/usr/bin", None), as_paths(&["/usr/bin"]));
    }
}
