//! Whether a path someone else wrote (a model, a package, a program) stays in the folder it is
//! meant for. By its parts alone: nothing is looked up, so a symbolic link in the folder is the
//! caller's to mind.

use std::path::{Component, Path};

/// Whether `path` is names alone, folders' and a file's: nothing in it leads up, to the root, or
/// nowhere (`.`). An empty path is, and is the caller's to refuse.
pub fn only_names(path: &Path) -> bool {
    path.components()
        .all(|part| matches!(part, Component::Normal(_)))
}

/// As [`only_names`], for a path that may begin with `./`.
pub fn only_names_from_here(path: &Path) -> bool {
    path.components()
        .all(|part| matches!(part, Component::Normal(_) | Component::CurDir))
}

/// Whether `path`, read from the folder `dir` of a project or a set, stays within that: it may
/// lead up, but never above it.
pub fn stays_within(dir: &Path, path: &Path) -> bool {
    let mut depth = dir
        .components()
        .filter(|part| *part != Component::CurDir)
        .count();
    for part in path.components() {
        match part {
            Component::ParentDir if depth == 0 => return false,
            Component::ParentDir => depth -= 1,
            Component::Normal(_) => depth += 1,
            Component::CurDir => {}
            Component::RootDir | Component::Prefix(_) => return false,
        }
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_path_of_names_leads_nowhere_else() {
        for (path, names, from_here) in [
            ("a", true, true),
            ("a/b.txt", true, true),
            // within a path a `.` is as if it weren't there
            ("a/./b", true, true),
            ("", true, true),
            ("./a", false, true),
            (".", false, true),
            ("..", false, false),
            ("a/../b", false, false),
            ("./../a", false, false),
            ("/", false, false),
            ("/etc/passwd", false, false),
        ] {
            assert_eq!(only_names(Path::new(path)), names, "{path:?}");
            assert_eq!(only_names_from_here(Path::new(path)), from_here, "{path:?}");
        }
    }

    #[test]
    fn a_path_from_a_folder_may_lead_up_to_the_top_and_no_further() {
        for (dir, path, within) in [
            ("", "a", true),
            ("", "a/../b", true),
            ("", "..", false),
            (".", "..", false),
            ("./web", "..", true),
            ("web", "../shared", true),
            ("web", "../../shared", false),
            ("web/app", "../../shared/./x", true),
            ("web", "a/../../..", false),
            ("web", "/etc/passwd", false),
        ] {
            let stays = stays_within(Path::new(dir), Path::new(path));
            assert_eq!(stays, within, "{path:?} from {dir:?}");
        }
    }
}
