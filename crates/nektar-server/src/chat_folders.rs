//! The folders a chat's code has: the repositories it cloned (repos.rs), the packages it
//! installed (packages.rs) and its scratch folder (scratch.rs). Each of these stores keeps a
//! folder for each chat that has any, named by the chat's id ([`ChatFolders`]). They go with the
//! chat, and a fork is given a copy of each: what every store does ([`ChatStore`]), so that the
//! app lists them once (`App::chat_stores`).

use std::io;
use std::path::{Path, PathBuf};

/// A store that keeps a folder for each chat.
pub trait ChatStore: Sync {
    /// What it keeps for a chat, as a message names it: `repositories`.
    fn what(&self) -> &'static str;

    fn folders(&self) -> &ChatFolders;

    /// Gives chat `to` what `from` has, as a fork of it. What `to` had goes.
    fn copy(&self, from: &str, to: &str) -> io::Result<()>;

    /// Removes what a server that stopped left half made, in every chat's folder.
    fn clean_up(&self) {}
}

/// The chats' folders in one store: `<root>/<chat>`.
///
/// What a store puts in one it may make beside its place, and move there once whole. While it
/// is made its name begins as the store has it (`making`, as `.cloning-`), so what was left half
/// made can be told and swept.
pub struct ChatFolders {
    root: PathBuf,
}

/// Where something is made in a chat's folder: removed when that ends, or is stopped. Whole, it
/// has been moved to its place by then.
pub struct Staging(pub PathBuf);

impl Staging {
    /// For `name` in a chat's `folder`.
    pub fn new(folder: &Path, making: &str, name: &str) -> Self {
        Staging(folder.join(format!("{making}{name}")))
    }
}

impl Drop for Staging {
    fn drop(&mut self) {
        remove_or_say(&self.0);
    }
}

/// Whether a chat's id can name a folder. Those the page makes all can.
pub fn is_id(id: &str) -> bool {
    !id.is_empty()
        && id
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || c == b'-' || c == b'_')
}

/// Removes a folder, if it is there.
pub fn remove(folder: &Path) -> io::Result<()> {
    match std::fs::remove_dir_all(folder) {
        Err(error) if error.kind() != io::ErrorKind::NotFound => Err(error),
        _ => Ok(()),
    }
}

/// Removes a folder, if it is there; one that can't be is left, and the log says so.
fn remove_or_say(folder: &Path) {
    if let Err(error) = remove(folder) {
        tracing::warn!(target: crate::telemetry::LOCAL, "could not remove {}: {error}", folder.display());
    }
}

/// Gives a fork its folder, `target`, with `names` in it, each made by `copy` from its name and
/// where to. What the fork had goes. Each is made beside its place, as one being made is, so a
/// server that stops halfway leaves it to be swept: one that couldn't be made whole is left out.
/// Answers the first error, once the others are given.
pub fn give<'a>(
    target: &Path,
    making: &str,
    names: impl IntoIterator<Item = &'a str>,
    copy: impl Fn(&str, &Path) -> io::Result<()>,
) -> io::Result<()> {
    remove(target)?;
    let mut failed = None;
    for name in names {
        let staging = Staging::new(target, making, name);
        let copied =
            copy(name, &staging.0).and_then(|()| std::fs::rename(&staging.0, target.join(name)));
        if let Err(error) = copied {
            failed.get_or_insert(error);
        }
    }
    failed.map_or(Ok(()), Err)
}

/// Removes what was left half made in a chat's `folder`: by one stopped, or by a server that
/// stopped.
pub fn sweep(folder: &Path, making: &str) {
    let Ok(entries) = std::fs::read_dir(folder) else {
        return;
    };
    for entry in entries.flatten() {
        if entry.file_name().to_string_lossy().starts_with(making) {
            remove_or_say(&entry.path());
        }
    }
}

impl ChatFolders {
    pub fn new(root: PathBuf) -> Self {
        ChatFolders { root }
    }

    /// The folder the chats' are in. A store may keep other things there beside them, as the
    /// repositories' keeps git's home: named as no chat can be.
    pub fn root(&self) -> &Path {
        &self.root
    }

    /// A chat's folder, or none for an id that can't be one. It may not be there yet.
    pub fn of(&self, chat: &str) -> Option<PathBuf> {
        is_id(chat).then(|| self.root.join(chat))
    }

    /// The chats that have a folder here.
    pub fn chats(&self) -> Vec<String> {
        let Ok(entries) = std::fs::read_dir(&self.root) else {
            return Vec::new();
        };
        entries
            .flatten()
            .filter_map(|entry| entry.file_name().into_string().ok())
            .filter(|name| is_id(name))
            .collect()
    }

    /// Removes what was left half made in every chat's folder.
    pub fn sweep(&self, making: &str) {
        let Ok(chats) = std::fs::read_dir(&self.root) else {
            return;
        };
        for chat in chats.flatten() {
            sweep(&chat.path(), making);
        }
    }

    /// Removes a chat's folder, as the chat goes.
    pub fn forget(&self, chat: &str) {
        if let Some(folder) = self.of(chat) {
            remove_or_say(&folder);
        }
    }
}

#[cfg(test)]
mod tests {
    use std::fs;

    use super::*;

    fn names(folder: &Path) -> Vec<String> {
        let mut names: Vec<String> = fs::read_dir(folder)
            .unwrap()
            .map(|entry| entry.unwrap().file_name().into_string().unwrap())
            .collect();
        names.sort_unstable();
        names
    }

    #[test]
    fn the_chats_with_a_folder_are_the_names_that_can_be_a_chat_s() {
        let dir = tempfile::tempdir().unwrap();
        // within the test's own folder, so that `..` could never lead out of it
        let root = dir.path().join("store");
        for name in ["chat-1", "chat_2", ".home", "not one"] {
            fs::create_dir_all(root.join(name)).unwrap();
        }
        let folders = ChatFolders::new(root.clone());
        let mut chats = folders.chats();
        chats.sort_unstable();
        assert_eq!(chats, ["chat-1", "chat_2"]);
        // a store that has kept nothing yet has no folder
        let none = ChatFolders::new(root.join("never-made"));
        assert_eq!(none.chats(), Vec::<String>::new());

        assert_eq!(folders.of("chat-1"), Some(root.join("chat-1")));
        for id in ["", "..", "a/b", ".home", "not one", "é"] {
            assert_eq!(folders.of(id), None, "{id}");
        }
        // none is no folder to remove, rather than all of them
        folders.forget("");
        folders.forget("..");
        folders.forget("chat-1");
        folders.forget("chat-1");
        assert_eq!(names(&root), [".home", "chat_2", "not one"]);
    }

    #[test]
    fn a_fork_is_given_what_came_whole_in_place_of_what_it_had() {
        let root = tempfile::tempdir().unwrap();
        let fork = root.path().join("fork");
        fs::create_dir_all(fork.join("old")).unwrap();
        let copied = give(&fork, ".making-", ["a", "b", "c", "d"], |name, to| {
            // each is made beside its place, which it takes once whole
            assert_eq!(to, fork.join(format!(".making-{name}")));
            assert!(!fork.join(name).exists());
            fs::create_dir_all(to)?;
            fs::write(to.join("half"), name)?;
            match name {
                "b" | "c" => Err(io::Error::other(format!("{name} broke"))),
                _ => Ok(()),
            }
        });
        assert_eq!(copied.unwrap_err().to_string(), "b broke");
        assert_eq!(names(&fork), ["a", "d"]);
        assert_eq!(fs::read_to_string(fork.join("d/half")).unwrap(), "d");
    }

    #[test]
    fn what_was_left_half_made_is_swept_and_nothing_else() {
        let root = tempfile::tempdir().unwrap();
        for made in ["a/.making-x", "a/x", "b/.making-y", "b/.other"] {
            fs::create_dir_all(root.path().join(made)).unwrap();
        }
        sweep(&root.path().join("a"), ".making-");
        assert_eq!(names(&root.path().join("a")), ["x"]);
        assert_eq!(names(&root.path().join("b")), [".making-y", ".other"]);
        ChatFolders::new(root.path().to_owned()).sweep(".making-");
        assert_eq!(names(&root.path().join("b")), [".other"]);
    }
}
