//! The folders a chat's code has, one in each of the stores that keep them (repos.rs,
//! packages.rs, scratch.rs): which chats have one, for the bin to find those of chats that are
//! gone (chat_bin.rs).

use std::path::Path;

/// The chats with a folder in `root`: the names there that `is_chat` takes for a chat's id. A
/// store keeps other things beside them, as the repositories' keep git's home.
pub fn chats_in(root: &Path, is_chat: impl Fn(&str) -> bool) -> Vec<String> {
    let Ok(entries) = std::fs::read_dir(root) else {
        return Vec::new();
    };
    entries
        .flatten()
        .filter_map(|entry| entry.file_name().into_string().ok())
        .filter(|name| is_chat(name))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_chats_with_a_folder_are_the_names_that_can_be_a_chat_s() {
        let root = tempfile::tempdir().unwrap();
        for name in ["chat-1", "chat_2", ".home"] {
            std::fs::create_dir(root.path().join(name)).unwrap();
        }
        let mut chats = chats_in(root.path(), |name| !name.starts_with('.'));
        chats.sort_unstable();
        assert_eq!(chats, ["chat-1", "chat_2"]);
        // a store that has kept nothing yet has no folder
        let none = chats_in(&root.path().join("never-made"), |_| true);
        assert_eq!(none, Vec::<String>::new());
    }
}
