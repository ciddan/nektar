//! Each conversation's scratch folder: the sandbox's `/work/scratch`, where the model keeps its
//! own working files (a crop to give a workflow, the steps of a batch) apart from the files for
//! the user, which it writes to `/work/out`. A turn's runs start from what the folder holds, and
//! what they change goes back to it (sandbox.rs), so later answers find it again. It isn't one of
//! the reply's files, nor in the chat's files: it goes when the conversation goes, and a fork is
//! given a copy. It is the conversation's, not a branch's: an answer regenerated finds what the
//! one before it left.

use std::io;
use std::path::{Path, PathBuf};

pub struct Scratch {
    root: PathBuf,
}

impl Scratch {
    pub fn new(root: PathBuf) -> Self {
        Scratch { root }
    }

    /// A conversation's folder, or none for an id that can't be one. It may not be there yet.
    pub fn folder(&self, conversation: &str) -> Option<PathBuf> {
        let valid = !conversation.is_empty()
            && conversation
                .bytes()
                .all(|c| c.is_ascii_alphanumeric() || c == b'-' || c == b'_');
        valid.then(|| self.root.join(conversation))
    }

    /// Gives conversation `to` a copy of what `from` holds, as a fork of it: each file a hard link
    /// to its original where it can be (a run writes a file anew, so the two don't share a
    /// change). What `to` had goes.
    pub fn copy(&self, from: &str, to: &str) -> io::Result<()> {
        let (Some(source), Some(target)) = (self.folder(from), self.folder(to)) else {
            return Ok(());
        };
        if !source.is_dir() {
            return Ok(());
        }
        match std::fs::remove_dir_all(&target) {
            Err(error) if error.kind() != io::ErrorKind::NotFound => return Err(error),
            _ => {}
        }
        copy_tree(&source, &target)
    }

    /// The conversations that have a folder here.
    pub fn conversations(&self) -> Vec<String> {
        crate::chat_folders::chats_in(&self.root, |id| self.folder(id).is_some())
    }

    /// Removes a conversation's folder, as the conversation goes.
    pub fn forget(&self, conversation: &str) {
        let Some(folder) = self.folder(conversation) else {
            return;
        };
        if let Err(error) = std::fs::remove_dir_all(&folder)
            && error.kind() != io::ErrorKind::NotFound
        {
            tracing::warn!(target: crate::telemetry::LOCAL, "could not remove {}: {error}", folder.display());
        }
    }
}

/// Copies the files and folders under `from` to `to`, linking each file where it can. Links
/// aren't followed: the sandbox sends back files alone.
fn copy_tree(from: &Path, to: &Path) -> io::Result<()> {
    std::fs::create_dir_all(to)?;
    for entry in std::fs::read_dir(from)? {
        let entry = entry?;
        let kind = entry.file_type()?;
        let target = to.join(entry.file_name());
        if kind.is_dir() {
            copy_tree(&entry.path(), &target)?;
        } else if kind.is_file() && std::fs::hard_link(entry.path(), &target).is_err() {
            std::fs::copy(entry.path(), &target)?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use std::fs;

    use super::Scratch;

    #[test]
    fn a_fork_is_given_a_copy_and_a_conversation_s_folder_goes_with_it() {
        let dir = tempfile::tempdir().unwrap();
        let scratch = Scratch::new(dir.path().join("scratch"));
        assert_eq!(scratch.folder("../x"), None);
        assert_eq!(scratch.folder(""), None);
        let a = scratch.folder("a").unwrap();
        fs::create_dir_all(a.join("crops")).unwrap();
        fs::write(a.join("crops/1.png"), "one").unwrap();
        fs::write(a.join("notes.txt"), "two").unwrap();

        // nothing to give: the fork has none
        scratch.copy("none", "c").unwrap();
        assert!(!scratch.folder("c").unwrap().exists());

        let b = scratch.folder("b").unwrap();
        fs::create_dir_all(&b).unwrap();
        fs::write(b.join("old.txt"), "gone").unwrap();
        scratch.copy("a", "b").unwrap();
        assert_eq!(fs::read_to_string(b.join("crops/1.png")).unwrap(), "one");
        assert_eq!(fs::read_to_string(b.join("notes.txt")).unwrap(), "two");
        assert!(!b.join("old.txt").exists());

        scratch.forget("a");
        assert!(!a.exists());
        assert_eq!(fs::read_to_string(b.join("notes.txt")).unwrap(), "two");
        // forgetting one that has none is no error
        scratch.forget("a");
    }
}
