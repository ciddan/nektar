//! Saving the config file: one change at a time, each through a file of its own.

use std::fs;
use std::io::Write;
use std::os::unix::fs::PermissionsExt;
use std::path::Path;

use parking_lot::{Mutex, MutexGuard};

/// Held by whoever changes the config file, from reading it until the changed file is in its
/// place. Two changes made at once would both start from the file as it was, and the one saved
/// last would take the other's away.
static CHANGING: Mutex<()> = Mutex::new(());

/// Waits for the changes to the config file before this one. The file is this one's to read
/// and replace until the answer is dropped.
pub(super) fn turn() -> MutexGuard<'static, ()> {
    CHANGING.lock()
}

/// Puts `text` in the file at `path`: in a new file beside it, which then takes its place, so a
/// crash can't leave half of one. The new file has a name no other has, and is gone again when
/// it can't be written.
pub(super) fn replace(path: &Path, text: &str) -> Result<(), String> {
    let shown = path.display();
    let folder = path.parent().unwrap_or(Path::new("."));
    fs::create_dir_all(folder).map_err(|e| format!("{}: {e}", folder.display()))?;
    let mut name = path.file_name().unwrap_or_default().to_owned();
    name.push(".");
    let mut new = tempfile::Builder::new()
        .prefix(&name)
        .suffix(".new")
        // as a file made without saying who may read it: the user's own mask decides
        .permissions(fs::Permissions::from_mode(0o666))
        .tempfile_in(folder)
        .map_err(|e| format!("{shown}: {e}"))?;
    new.write_all(text.as_bytes())
        .map_err(|e| format!("{shown}: {e}"))?;
    new.persist(path)
        .map_err(|e| format!("{shown}: {}", e.error))?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use std::sync::Barrier;
    use std::thread;

    use toml_edit::{DocumentMut, value};

    use super::super::write_table;
    use super::*;

    fn files_in(folder: &Path) -> Vec<String> {
        let files = fs::read_dir(folder).unwrap();
        let mut names: Vec<String> = files
            .map(|file| file.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        names.sort();
        names
    }

    #[test]
    fn changes_made_at_once_are_all_kept() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.toml");
        let tables = [
            "flm_serve",
            "llama_server",
            "kokoro_server",
            "remote",
            "runpod",
            "telemetry",
        ];
        for round in 0..40_i64 {
            // every table's change starts at the same moment
            let start = Barrier::new(tables.len());
            thread::scope(|scope| {
                for table in tables {
                    let (start, path) = (&start, &path);
                    scope.spawn(move || {
                        start.wait();
                        let values = vec![("round", Some(value(round)))];
                        write_table(path, table, &["round"], values).unwrap();
                    });
                }
            });
            let text = fs::read_to_string(&path).unwrap();
            let saved: DocumentMut = text.parse().unwrap();
            for table in tables {
                let kept = saved[table]["round"].as_integer();
                assert_eq!(kept, Some(round), "{table}, in round {round}:\n{text}");
            }
        }
        assert_eq!(files_in(dir.path()), ["config.toml"]);
    }

    #[test]
    fn a_change_is_written_through_a_file_of_its_own() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.toml");
        // a file with the name a change could have taken: someone else's
        let other = dir.path().join("config.toml.new");
        fs::write(&other, "not this change's").unwrap();
        for at_once in [2, 3] {
            let values = vec![("at_once", Some(value(at_once)))];
            write_table(&path, "runpod", &["at_once"], values).unwrap();
        }
        assert_eq!(
            fs::read_to_string(&path).unwrap(),
            "[runpod]\nat_once = 3\n"
        );
        assert_eq!(fs::read_to_string(&other).unwrap(), "not this change's");
        // and who may read the config file is as for any file the user makes
        let mode = |file: &Path| fs::metadata(file).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode(&path), mode(&other));
        assert_eq!(files_in(dir.path()), ["config.toml", "config.toml.new"]);
    }

    #[test]
    fn a_change_that_can_t_be_saved_leaves_no_file_behind() {
        let dir = tempfile::tempdir().unwrap();
        // a folder where the file should be: nothing can take its place
        let path = dir.path().join("config.toml");
        fs::create_dir(&path).unwrap();
        fs::write(path.join("kept"), "").unwrap();
        assert!(replace(&path, "[runpod]\n").is_err());
        assert_eq!(files_in(dir.path()), ["config.toml"]);
    }
}
