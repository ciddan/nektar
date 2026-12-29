//! Each conversation's scratch folder: the sandbox's `/work/scratch`, where the model keeps its
//! own working files (a crop to give a workflow, the steps of a batch) apart from the files for
//! the user, which it writes to `/work/out`. A turn's runs start from what the folder holds, and
//! what they change goes back to it (sandbox.rs), so later answers find it again. It isn't one of
//! the reply's files, nor in the chat's files: it goes when the conversation goes, and a fork is
//! given a copy. It is the conversation's, not a branch's: an answer regenerated finds what the
//! one before it left.

use std::io;
use std::path::PathBuf;

use crate::chat_folders::{ChatFolders, ChatStore, remove};
use crate::fs_util::link_tree;

pub struct Scratch {
    folders: ChatFolders,
}

impl Scratch {
    pub fn new(root: PathBuf) -> Self {
        Scratch {
            folders: ChatFolders::new(root),
        }
    }

    /// A conversation's folder, or none for an id that can't be one. It may not be there yet.
    pub fn folder(&self, conversation: &str) -> Option<PathBuf> {
        self.folders.of(conversation)
    }
}

impl ChatStore for Scratch {
    fn what(&self) -> &'static str {
        "scratch folder"
    }

    fn folders(&self) -> &ChatFolders {
        &self.folders
    }

    /// Gives conversation `to` a copy of what `from` holds: each file a hard link to its original
    /// where it can be (a run writes a file anew, so the two don't share a change). One that
    /// holds nothing gives nothing, and `to` keeps what it had.
    fn copy(&self, from: &str, to: &str) -> io::Result<()> {
        let (Some(source), Some(target)) = (self.folder(from), self.folder(to)) else {
            return Ok(());
        };
        if !source.is_dir() {
            return Ok(());
        }
        remove(&target)?;
        link_tree(&source, &target)
    }
}

#[cfg(test)]
mod tests {
    use std::fs;

    use super::Scratch;
    use crate::chat_folders::ChatStore;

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

        scratch.folders().forget("a");
        assert!(!a.exists());
        assert_eq!(fs::read_to_string(b.join("notes.txt")).unwrap(), "two");
        // forgetting one that has none is no error
        scratch.folders().forget("a");
    }
}
