//! What a chat's code has, its repositories, packages and scratch folder, as the chat is forked,
//! deleted for good, and after a server that stopped while one of them was being made.

use super::*;

/// The files under `folder`, each by its path there, sorted.
fn files(folder: &Path) -> Vec<String> {
    fn list(root: &Path, folder: &Path, found: &mut Vec<String>) {
        for entry in fs::read_dir(folder).into_iter().flatten().flatten() {
            let path = entry.path();
            if entry.file_type().unwrap().is_dir() {
                list(root, &path, found);
            } else {
                let inside = path.strip_prefix(root).unwrap();
                found.push(inside.display().to_string());
            }
        }
    }
    let mut found = Vec::new();
    list(folder, folder, &mut found);
    found.sort_unstable();
    found
}

fn write(path: &Path) {
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, "kept").unwrap();
}

#[tokio::test]
async fn a_fork_is_given_what_the_chat_s_code_has_and_keeps_it_when_the_chat_goes() {
    let nektar = nektar().await;
    let data = nektar.dir.path().join("data");
    let path = "/store/conversations/chat";
    let saved = json!({"title": "Code", "created": 1, "updated": 1, "promptId": null});
    assert_eq!(put_status(&nektar, path, saved).await, 204);
    let question = json!({"id": "q1", "parent": null, "role": "user", "content": "Go on.",
                          "created": 1, "position": 0});
    assert_eq!(
        put_status(&nektar, &format!("{path}/messages/q1"), question).await,
        204
    );
    let kept = [
        ("repos", "tools/src/main.py"),
        ("repos", "other/README.md"),
        ("packages", "node_modules/left-pad/index.js"),
        ("packages", "python/x.py"),
        ("scratch", "crops/1.png"),
        ("scratch", "notes.txt"),
    ];
    // being made as the server stopped
    let half = [
        ("repos", ".cloning-third/HEAD"),
        ("packages", ".installing-deno/out"),
    ];
    for (store, file) in kept.iter().chain(&half) {
        write(&data.join(store).join("chat").join(file));
    }
    let given = |chat: &str| -> Vec<(&str, Vec<String>)> {
        ["repos", "packages", "scratch"]
            .map(|store| (store, files(&data.join(store).join(chat))))
            .to_vec()
    };
    let whole = ["repos", "packages", "scratch"].map(|store| {
        let mut files: Vec<String> = kept
            .iter()
            .filter(|(of, _)| *of == store)
            .map(|(_, file)| (*file).to_owned())
            .collect();
        files.sort_unstable();
        (store, files)
    });

    // the fork isn't given what was half made
    let fork = json!({"into": "fork", "title": "Code (fork)", "message": "q1", "leaf": "q1",
                      "mode": "to"});
    let forked = call(&nektar, "POST", &format!("{path}/fork"), Some(fork), &PAGE).await;
    assert_eq!(forked.status, 200, "{}", forked.text());
    let forked = forked.json()["id"].as_str().unwrap().to_owned();
    assert_eq!(given(&forked), whole);

    // and what was half made goes as the server starts
    let nektar = nektar.restart().await;
    for _ in 0..500 {
        if given("chat") == whole {
            break;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    assert_eq!(given("chat"), whole);

    assert_eq!(status_of(&nektar, "DELETE", path).await, 204);
    for store in ["repos", "packages", "scratch"] {
        assert!(!data.join(store).join("chat").exists(), "{store}");
    }
    assert_eq!(given(&forked), whole);
}
