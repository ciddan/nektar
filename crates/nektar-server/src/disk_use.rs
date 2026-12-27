//! Settings' "Disk use": how much Nektar keeps on disk, by kind, and how much each chat does.
//!
//! What a chat keeps is in the store (the text of its messages, and the files they name, by
//! hash: store/disk.rs) and in three folders of its own in the data folder: its cloned
//! repositories (`repos/<chat>`), its installed packages (`packages/<chat>`) and its code's
//! scratch folder (`scratch/<chat>`). The store's part is asked anew each time; walking the
//! folders can take a while (a chat's packages may be a hundred thousand files), so what they
//! hold is kept for [`FRESH_FOR`], and measured again only after that or when the user asks.
//!
//! Sizes are what the files take on disk, in whole blocks, as `du` counts them. A fork's
//! repositories and scratch files are hard links to the original's: each chat counts them in
//! full, and the totals once.

use std::collections::{HashMap, HashSet};
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use serde::Serialize;

use crate::store::ChatStored;

/// How long the folders' sizes are shown before they are measured again.
pub const FRESH_FOR: Duration = Duration::from_secs(10 * 60);

/// What Nektar keeps on disk, by kind, in bytes.
#[derive(Serialize, Clone, Copy, Default, Debug, PartialEq, Eq, ts_rs::TS)]
#[ts(rename = "DiskParts")]
pub struct Parts {
    /// llama.cpp's models, in the data folder or wherever they are kept
    pub models: u64,
    /// the files chats, documents and skills name: attached, downloaded or written by code
    pub files: u64,
    /// the repositories cloned for the chats' code
    pub repos: u64,
    /// the packages installed for it, their download cache, and its scratch folders
    pub code: u64,
    /// the LoRAs trained, their sample pictures, and the sets that wait to be trained
    pub trainings: u64,
    /// the store's database, and the copies made before its migrations
    pub database: u64,
    /// the rest: pictures' previews, the sandbox's runs, the prompt cache kept for ComfyUI
    pub other: u64,
}

impl Parts {
    pub fn total(&self) -> u64 {
        self.models
            + self.files
            + self.repos
            + self.code
            + self.trainings
            + self.database
            + self.other
    }
}

/// One chat's share, in bytes.
#[derive(Serialize, Debug, PartialEq, Eq, ts_rs::TS)]
#[serde(rename_all = "camelCase")]
#[ts(rename = "ChatDiskUse")]
pub struct ChatUse {
    pub id: String,
    pub title: String,
    /// in the bin, waiting to go for good
    pub binned: bool,
    /// the text of its messages, of every branch, its draft and its queued messages
    pub messages: u64,
    /// the files its messages name, each once: one named in another chat too counts in both
    pub files: u64,
    /// its cloned repositories
    pub repos: u64,
    /// its installed packages and its scratch folder
    pub code: u64,
    pub total: u64,
}

/// What Settings' "Disk use" shows: `GET /store/disk-use`.
#[derive(Serialize, Debug, ts_rs::TS)]
#[serde(rename_all = "camelCase")]
pub struct DiskUse {
    /// when the folders were measured, in milliseconds
    pub measured: i64,
    /// Nektar's data folder
    pub folder: String,
    /// all of it, each file once
    pub total: u64,
    pub parts: Parts,
    /// every chat, the bin's too, the largest first
    pub chats: Vec<ChatUse>,
}

/// The folders as last measured.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Folders {
    pub parts: Parts,
    /// each chat's repositories, and its packages and scratch folder, by its id
    pub chats: HashMap<String, (u64, u64)>,
}

/// The last measure of the folders, and when it was taken.
#[derive(Default)]
pub struct Measured(tokio::sync::Mutex<Option<(Instant, i64, Folders)>>);

impl Measured {
    /// The folders' sizes: as last measured, unless that's older than [`FRESH_FOR`] or
    /// `again` asks for a new measure. With when they were measured, in milliseconds. A
    /// second asker while they are measured waits for that measure.
    pub async fn folders(
        &self,
        data: PathBuf,
        models: PathBuf,
        now_ms: i64,
        again: bool,
    ) -> (i64, Folders) {
        let mut kept = self.0.lock().await;
        if let Some((at, measured, folders)) = kept.as_ref()
            && !again
            && at.elapsed() < FRESH_FOR
        {
            return (*measured, folders.clone());
        }
        let folders = tokio::task::spawn_blocking(move || measure(&data, &models))
            .await
            .unwrap_or_default();
        *kept = Some((Instant::now(), now_ms, folders.clone()));
        (now_ms, folders)
    }
}

/// The page's view: the store's chats with the folders' sizes.
pub fn disk_use(
    folder: &Path,
    measured: i64,
    folders: &Folders,
    stored: Vec<ChatStored>,
) -> DiskUse {
    let mut chats: Vec<ChatUse> = stored
        .into_iter()
        .map(|chat| {
            let (repos, code) = folders.chats.get(&chat.id).copied().unwrap_or_default();
            ChatUse {
                total: chat.messages + chat.files + repos + code,
                id: chat.id,
                title: chat.title,
                binned: chat.binned,
                messages: chat.messages,
                files: chat.files,
                repos,
                code,
            }
        })
        .collect();
    chats.sort_by(|a, b| b.total.cmp(&a.total).then_with(|| a.id.cmp(&b.id)));
    DiskUse {
        measured,
        folder: folder.display().to_string(),
        total: folders.parts.total(),
        parts: folders.parts,
        chats,
    }
}

/// What a chat's folder in one of the folders of chats is counted as.
#[derive(Clone, Copy)]
enum ChatPart {
    Repos,
    Code,
}

/// Measures the data folder, and llama.cpp's `models` folder in it or elsewhere.
pub fn measure(data: &Path, models: &Path) -> Folders {
    let mut folders = Folders::default();
    // the files counted, by device and inode, so a hard link counts once in the totals
    let mut seen = HashSet::new();
    let Ok(entries) = std::fs::read_dir(data) else {
        return folders;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        let name = entry.file_name();
        let name = name.to_string_lossy();
        let chats = match name.as_ref() {
            "repos" => Some(ChatPart::Repos),
            "packages" | "scratch" => Some(ChatPart::Code),
            _ => None,
        };
        let size = if let Some(part) = chats {
            chat_folders(&path, part, &mut seen, &mut folders.chats)
        } else {
            size_of(&path, &mut seen, &mut HashSet::new())
        };
        let parts = &mut folders.parts;
        let into = match name.as_ref() {
            _ if path == models => &mut parts.models,
            "attachments" => &mut parts.files,
            "repos" => &mut parts.repos,
            "packages" | "package-cache" | "scratch" => &mut parts.code,
            "trainings" => &mut parts.trainings,
            database if database.starts_with("nektar.db") => &mut parts.database,
            _ => &mut parts.other,
        };
        *into += size;
    }
    if !models.starts_with(data) {
        folders.parts.models += size_of(models, &mut seen, &mut HashSet::new());
    }
    folders
}

/// Measures a folder of chats' folders (`repos`, `packages` or `scratch`), adding each chat's
/// own size to `chats`, as `part`. Answers what it adds to the total.
fn chat_folders(
    folder: &Path,
    part: ChatPart,
    seen: &mut HashSet<(u64, u64)>,
    chats: &mut HashMap<String, (u64, u64)>,
) -> u64 {
    let Ok(entries) = std::fs::read_dir(folder) else {
        return 0;
    };
    let mut total = std::fs::symlink_metadata(folder).map_or(0, |m| on_disk(&m));
    for entry in entries.flatten() {
        let mut own = HashSet::new();
        let path = entry.path();
        // the walk adds to the total what no other chat had, and answers the chat's own
        let size = walk(&path, &mut |key, size| {
            let new_here = key.is_none_or(|key| own.insert(key));
            if key.is_none_or(|key| seen.insert(key)) {
                total += size;
            }
            if new_here { size } else { 0 }
        });
        let id = entry.file_name().to_string_lossy().into_owned();
        // a clone or an install half made, or the git home, isn't a chat's
        if id.starts_with('.') {
            continue;
        }
        let shares = chats.entry(id).or_default();
        match part {
            ChatPart::Repos => shares.0 += size,
            ChatPart::Code => shares.1 += size,
        }
    }
    total
}

/// What `path` takes on disk, each file once: `seen` across the totals, `own` within it.
fn size_of(path: &Path, seen: &mut HashSet<(u64, u64)>, own: &mut HashSet<(u64, u64)>) -> u64 {
    let mut total = 0;
    walk(path, &mut |key, size| {
        let counted = key.is_none_or(|key| own.insert(key) && seen.insert(key));
        if counted {
            total += size;
        }
        0
    });
    total
}

/// Visits `path` and all under it, without following links: `visit` is given each one's
/// device and inode when it has more than one name (a hard link), and its size on disk, and
/// answers what to count of it. Answers the sum.
fn walk(path: &Path, visit: &mut impl FnMut(Option<(u64, u64)>, u64) -> u64) -> u64 {
    let Ok(meta) = std::fs::symlink_metadata(path) else {
        return 0;
    };
    let key = (!meta.is_dir() && meta.nlink() > 1).then(|| (meta.dev(), meta.ino()));
    let mut sum = visit(key, on_disk(&meta));
    if meta.is_dir()
        && let Ok(entries) = std::fs::read_dir(path)
    {
        for entry in entries.flatten() {
            sum += walk(&entry.path(), visit);
        }
    }
    sum
}

/// The blocks a file takes, in bytes.
fn on_disk(meta: &std::fs::Metadata) -> u64 {
    meta.blocks() * 512
}

#[cfg(test)]
mod tests {
    use std::fs;

    use super::*;

    fn write(path: &Path, bytes: usize) {
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, vec![1u8; bytes]).unwrap();
    }

    /// What a folder takes, as [`measure`] counts it.
    fn du(path: &Path) -> u64 {
        size_of(path, &mut HashSet::new(), &mut HashSet::new())
    }

    #[test]
    fn each_kind_and_each_chat_is_measured_and_a_link_counts_once_in_the_total() {
        let dir = tempfile::tempdir().unwrap();
        let data = dir.path().join("data");
        write(&data.join("nektar.db"), 8192);
        write(&data.join("nektar.db.v5"), 4096);
        write(&data.join("attachments/abc"), 20_000);
        write(&data.join("repos/chat/tools/README.md"), 30_000);
        write(&data.join("repos/.home/.gitconfig"), 10);
        write(&data.join("packages/chat/node/index.js"), 12_000);
        write(&data.join("package-cache/npm/x.tgz"), 5000);
        write(&data.join("scratch/chat/crop.png"), 7000);
        write(&data.join("previews/abc"), 3000);
        // a fork: its repository's file is a link to the original's
        fs::create_dir_all(data.join("repos/fork/tools")).unwrap();
        fs::hard_link(
            data.join("repos/chat/tools/README.md"),
            data.join("repos/fork/tools/README.md"),
        )
        .unwrap();
        // llama.cpp's models, kept elsewhere
        let models = dir.path().join("models");
        write(&models.join("gemma.gguf"), 50_000);

        let folders = measure(&data, &models);
        let parts = folders.parts;
        assert_eq!(parts.models, du(&models));
        assert_eq!(parts.files, du(&data.join("attachments")));
        assert_eq!(
            parts.database,
            du(&data.join("nektar.db")) + du(&data.join("nektar.db.v5"))
        );
        // the fork's link isn't counted again
        let repos_folders = du(&data.join("repos"));
        assert_eq!(parts.repos, repos_folders);
        let readme = du(&data.join("repos/chat/tools/README.md"));
        assert!(readme >= 30_000);
        assert_eq!(
            parts.code,
            du(&data.join("packages"))
                + du(&data.join("package-cache"))
                + du(&data.join("scratch"))
        );
        assert_eq!(parts.other, du(&data.join("previews")));

        // each chat counts the whole of its own, the fork its link too
        let (repos, code) = folders.chats["chat"];
        assert_eq!(repos, du(&data.join("repos/chat")));
        assert_eq!(
            code,
            du(&data.join("packages/chat")) + du(&data.join("scratch/chat"))
        );
        assert_eq!(folders.chats["fork"].0, du(&data.join("repos/fork")));
        assert!(folders.chats["fork"].0 >= readme);
        // the git home is no chat's
        assert!(!folders.chats.contains_key(".home"));
        assert_eq!(folders.chats.len(), 2);
    }

    #[test]
    fn models_in_the_data_folder_are_counted_once_as_models() {
        let dir = tempfile::tempdir().unwrap();
        let data = dir.path().to_owned();
        write(&data.join("models/gemma.gguf"), 50_000);
        write(&data.join("nektar.db"), 4096);
        let folders = measure(&data, &data.join("models"));
        assert_eq!(folders.parts.models, du(&data.join("models")));
        assert_eq!(folders.parts.other, 0);
        assert_eq!(
            folders.parts.total(),
            du(&data.join("models")) + du(&data.join("nektar.db"))
        );
    }

    #[test]
    fn the_page_gets_the_chats_largest_first_with_their_folders() {
        let folders = Folders {
            parts: Parts {
                files: 100,
                ..Parts::default()
            },
            chats: HashMap::from([("big".to_owned(), (1000, 500))]),
        };
        let chat = |id: &str, messages, files| ChatStored {
            id: id.into(),
            title: id.to_uppercase(),
            binned: id == "small",
            messages,
            files,
        };
        let shown = disk_use(
            Path::new("/data"),
            42,
            &folders,
            vec![
                chat("small", 10, 0),
                chat("big", 20, 30),
                chat("mid", 5, 200),
            ],
        );
        assert_eq!(shown.measured, 42);
        assert_eq!(shown.folder, "/data");
        assert_eq!(shown.total, 100);
        let order: Vec<_> = shown.chats.iter().map(|c| c.id.as_str()).collect();
        assert_eq!(order, ["big", "mid", "small"]);
        assert_eq!(
            shown.chats[0],
            ChatUse {
                id: "big".into(),
                title: "BIG".into(),
                binned: false,
                messages: 20,
                files: 30,
                repos: 1000,
                code: 500,
                total: 1550,
            }
        );
        assert!(shown.chats[2].binned);
    }
}
