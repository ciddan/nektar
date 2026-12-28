//! The folders of a chat deleted for good, left by a server that stopped before it had removed
//! them: they go when the server next sweeps the bin, and no other chat's do.

use super::*;

/// The scratch folder, repositories and packages of chat `id`, as its code would leave them.
fn code_folders(nektar: &Nektar, id: &str) -> Vec<PathBuf> {
    let data = nektar.dir.path().join("data");
    let folders: Vec<PathBuf> = ["scratch", "repos", "packages"]
        .iter()
        .map(|kind| data.join(kind).join(id))
        .collect();
    for folder in &folders {
        fs::create_dir_all(folder.join("deep")).unwrap();
        fs::write(folder.join("deep/kept.txt"), "kept").unwrap();
    }
    folders
}

#[tokio::test]
async fn folders_left_by_a_server_that_stopped_while_deleting_a_chat_go_at_the_next_launch() {
    let nektar = nektar().await;
    for chat in ["kept", "binned", "gone"] {
        let saved = json!({"title": chat, "created": 1, "updated": 1, "promptId": null});
        let path = format!("/store/conversations/{chat}");
        assert_eq!(put_status(&nektar, &path, saved).await, 204);
    }
    let kept = code_folders(&nektar, "kept");
    let binned = code_folders(&nektar, "binned");
    assert_eq!(
        status_of(&nektar, "POST", "/store/conversations/binned/bin").await,
        204
    );
    // deleted for good; and then its folders are there still, as when the server stops between
    // the chat's going from the store and theirs from the disk
    assert_eq!(
        status_of(&nektar, "DELETE", "/store/conversations/gone").await,
        204
    );
    let gone = code_folders(&nektar, "gone");
    // what the repositories keep beside the chats' folders
    let home = nektar.dir.path().join("data/repos/.home");
    fs::create_dir_all(&home).unwrap();
    fs::write(home.join(".gitconfig"), "").unwrap();

    let nektar = nektar.restart().await;
    for _ in 0..500 {
        if gone.iter().all(|folder| !folder.exists()) {
            break;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    for folder in &gone {
        assert!(!folder.exists(), "{}", folder.display());
    }
    // a chat that is there keeps its own, in the bin or out of it
    for folder in kept.iter().chain(&binned) {
        assert!(
            folder.join("deep/kept.txt").exists(),
            "{}",
            folder.display()
        );
    }
    assert!(home.join(".gitconfig").exists());
    assert_eq!(listed_ids(&nektar, "/store/conversations").await, ["kept"]);
}
