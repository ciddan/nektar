//! The bin: deleted chats, until they are restored or gone for good.

use super::*;

/// A chat saved as the page saves one, in `project`, whose question has a file attached and
/// says `words`; and the folders its code would have left: its scratch folder, repositories and
/// packages. Answers the file's hash and those folders.
async fn chat_with_files(
    nektar: &Nektar,
    id: &str,
    project: Option<&str>,
    words: &str,
) -> (String, Vec<PathBuf>) {
    let chat = json!({"title": id, "created": 1, "updated": 1, "promptId": null,
                      "projectId": project});
    let path = format!("/store/conversations/{id}");
    assert_eq!(put_status(nektar, &path, chat).await, 204);
    let hash = upload_file(nektar, "text/plain", format!("notes of {id}").as_bytes()).await;
    let message = json!({"parent": null, "created": 2, "role": "user", "content": words,
                         "files": [{"name": "notes.txt", "mime": "text/plain", "size": 13,
                                    "hash": hash}]});
    assert_eq!(
        put_status(nektar, &format!("{path}/messages/q1"), message).await,
        204
    );
    let data = nektar.dir.path().join("data");
    let folders: Vec<PathBuf> = ["scratch", "repos", "packages"]
        .iter()
        .map(|kind| data.join(kind).join(id))
        .collect();
    for folder in &folders {
        fs::create_dir_all(folder).unwrap();
        fs::write(folder.join("kept.txt"), "kept").unwrap();
    }
    (hash, folders)
}

#[tokio::test]
async fn a_deleted_chat_waits_in_the_bin_with_its_files_until_restored_or_deleted_for_good() {
    let nektar = nektar().await;
    assert_eq!(
        put_status(&nektar, "/store/projects/thesis", json!({"name": "Thesis"})).await,
        204
    );
    let (hash, folders) = chat_with_files(&nektar, "kept", Some("thesis"), "a rare word").await;
    chat_with_files(&nektar, "other", None, "something else").await;
    let file = format!("/store/attachments/{hash}");

    // binned: out of the list, its search, its project and the Files page; not to be opened
    assert_eq!(
        status_of(&nektar, "POST", "/store/conversations/kept/bin").await,
        204
    );
    assert_eq!(listed_ids(&nektar, "/store/conversations").await, ["other"]);
    assert!(
        listed_ids(&nektar, "/store/conversations?q=rare")
            .await
            .is_empty()
    );
    let projects = call(&nektar, "GET", "/store/projects", None, &PAGE)
        .await
        .json();
    assert_eq!(projects[0]["count"], 0);
    assert_eq!(
        status_of(&nektar, "GET", "/store/conversations/kept").await,
        404
    );
    let files = call(&nektar, "GET", "/store/files", None, &PAGE)
        .await
        .json();
    assert!(
        files["files"]
            .as_array()
            .unwrap()
            .iter()
            .all(|f| f["hash"] != hash.as_str()),
        "{files}"
    );
    // and no turn starts in it
    let start = turn_request(
        "kept",
        question("q2", Some("q1"), "Go on"),
        "r2",
        json!({"model": "qwen3:0.6b"}),
    );
    let refused = call(&nektar, "POST", "/turns", Some(start), &PAGE).await;
    assert_ne!(refused.status, 200, "{}", refused.text());
    assert!(nektar.flm.requests().is_empty());

    // in the bin, with the project it goes back to; everything it had stays
    let bin = call(&nektar, "GET", "/store/bin", None, &PAGE).await.json();
    assert_eq!(bin.as_array().unwrap().len(), 1, "{bin}");
    assert_eq!(bin[0]["id"], "kept");
    assert_eq!(bin[0]["projectId"], "thesis");
    assert!(bin[0]["binned"].as_i64().unwrap() > 0);
    assert_eq!(status_of(&nektar, "GET", &file).await, 200);
    for folder in &folders {
        assert!(folder.join("kept.txt").exists(), "{}", folder.display());
    }

    // restored: back in its project, and on the Files page
    assert_eq!(
        status_of(&nektar, "POST", "/store/conversations/kept/restore").await,
        204
    );
    assert!(listed_ids(&nektar, "/store/bin").await.is_empty());
    let chats = call(&nektar, "GET", "/store/conversations?q=rare", None, &PAGE)
        .await
        .json();
    assert_eq!(chats[0]["id"], "kept");
    assert_eq!(chats[0]["projectId"], "thesis");
    let files = call(&nektar, "GET", "/store/files", None, &PAGE)
        .await
        .json();
    assert!(
        files["files"]
            .as_array()
            .unwrap()
            .iter()
            .any(|f| f["hash"] == hash.as_str())
    );

    // binned again and deleted for good: its file and its code's folders go
    assert_eq!(
        status_of(&nektar, "POST", "/store/conversations/kept/bin").await,
        204
    );
    assert_eq!(
        status_of(&nektar, "DELETE", "/store/conversations/kept").await,
        204
    );
    assert!(listed_ids(&nektar, "/store/bin").await.is_empty());
    assert_eq!(status_of(&nektar, "GET", &file).await, 404);
    for folder in &folders {
        assert!(!folder.exists(), "{}", folder.display());
    }

    // a chat that isn't there can't be binned or restored
    assert_eq!(
        status_of(&nektar, "POST", "/store/conversations/kept/bin").await,
        404
    );
    assert_eq!(
        status_of(&nektar, "POST", "/store/conversations/kept/restore").await,
        404
    );
}

#[tokio::test]
async fn a_chat_being_answered_is_not_binned() {
    let nektar = nektar().await;
    nektar.flm.set_delay(Duration::ZERO);
    let held = nektar.flm.hold_answer(1);
    let start = turn_request(
        "slow",
        question("q1", None, "Tell me something slow"),
        "r1",
        json!({"model": "qwen3:0.6b"}),
    );
    let started = call(&nektar, "POST", "/turns", Some(start), &PAGE).await;
    assert_eq!(started.status, 200, "{}", started.text());
    let refused = call(
        &nektar,
        "POST",
        "/store/conversations/slow/bin",
        None,
        &PAGE,
    )
    .await;
    assert_eq!(refused.status, 409, "{}", refused.text());
    drop(held);
    finished_reply(&nektar, "slow", "r1").await;
    assert_eq!(
        status_of(&nektar, "POST", "/store/conversations/slow/bin").await,
        204
    );
    assert_eq!(listed_ids(&nektar, "/store/bin").await, ["slow"]);
}

#[tokio::test]
async fn the_bin_empties_when_asked_and_by_itself_after_the_days_settings_give() {
    let nektar = nektar().await;
    let (a_file, a_folders) = chat_with_files(&nektar, "a", None, "first").await;
    let (_, b_folders) = chat_with_files(&nektar, "b", None, "second").await;
    let (c_file, c_folders) = chat_with_files(&nektar, "c", None, "third").await;
    for chat in ["a", "b"] {
        let path = format!("/store/conversations/{chat}/bin");
        assert_eq!(status_of(&nektar, "POST", &path).await, 204);
    }
    let mut binned = listed_ids(&nektar, "/store/bin").await;
    binned.sort();
    assert_eq!(binned, ["a", "b"]);

    // emptied: the chats the page saw there go for good, with their files and their code's
    // folders; a chat binned since, or one not in the bin, stays
    let emptied = call(
        &nektar,
        "POST",
        "/store/bin/empty",
        Some(json!({"ids": ["a"]})),
        &PAGE,
    )
    .await;
    assert_eq!(emptied.status, 204, "{}", emptied.text());
    assert_eq!(listed_ids(&nektar, "/store/bin").await, ["b"]);
    let emptied = call(
        &nektar,
        "POST",
        "/store/bin/empty",
        Some(json!({"ids": ["b", "c"]})),
        &PAGE,
    )
    .await;
    assert_eq!(emptied.status, 204, "{}", emptied.text());
    assert!(listed_ids(&nektar, "/store/bin").await.is_empty());
    assert_eq!(
        status_of(&nektar, "GET", &format!("/store/attachments/{a_file}")).await,
        404
    );
    for folder in a_folders.iter().chain(&b_folders) {
        assert!(!folder.exists(), "{}", folder.display());
    }
    assert_eq!(listed_ids(&nektar, "/store/conversations").await, ["c"]);

    // with two days set, a chat stays in the bin two days, and then goes by itself
    let days = json!({"binDays": 2});
    assert_eq!(put_status(&nektar, "/store/settings", days).await, 204);
    assert_eq!(
        status_of(&nektar, "POST", "/store/conversations/c/bin").await,
        204
    );
    let day = Duration::from_secs(24 * 60 * 60);
    nektar.server.pass_time(day + Duration::from_secs(60 * 60));
    assert_eq!(listed_ids(&nektar, "/store/bin").await, ["c"]);
    assert_eq!(
        status_of(&nektar, "GET", &format!("/store/attachments/{c_file}")).await,
        200
    );
    for folder in &c_folders {
        assert!(folder.exists(), "{}", folder.display());
    }
    nektar.server.pass_time(day);
    assert!(listed_ids(&nektar, "/store/bin").await.is_empty());
    assert_eq!(
        status_of(&nektar, "GET", &format!("/store/attachments/{c_file}")).await,
        404
    );
    for folder in &c_folders {
        assert!(!folder.exists(), "{}", folder.display());
    }

    // a number of days out of bounds is held within them: at least one day
    let days = json!({"binDays": 0});
    assert_eq!(put_status(&nektar, "/store/settings", days).await, 204);
    chat_with_files(&nektar, "d", None, "fourth").await;
    assert_eq!(
        status_of(&nektar, "POST", "/store/conversations/d/bin").await,
        204
    );
    nektar.server.pass_time(Duration::from_secs(23 * 60 * 60));
    assert_eq!(listed_ids(&nektar, "/store/bin").await, ["d"]);
}

#[tokio::test]
async fn a_binned_chat_is_not_answered_forked_moved_or_written_in() {
    let nektar = nektar().await;
    for project in ["garden", "thesis"] {
        let path = format!("/store/projects/{project}");
        assert_eq!(
            put_status(&nektar, &path, json!({"name": project})).await,
            204
        );
    }
    chat_with_files(&nektar, "c", Some("thesis"), "a word").await;
    assert_eq!(
        status_of(&nektar, "POST", "/store/conversations/c/bin").await,
        204
    );

    // no turn of any kind: a question, or a summary to compact it
    let asked = turn_request(
        "c",
        question("q2", Some("q1"), "Go on"),
        "r2",
        json!({"model": "qwen3:0.6b"}),
    );
    let compact = summary_request("c", "compact", None);
    for start in [asked, compact] {
        let refused = call(&nektar, "POST", "/turns", Some(start), &PAGE).await;
        assert_eq!(refused.status, 404, "{}", refused.text());
    }
    assert!(nektar.flm.requests().is_empty());
    let context = "/turns/context?conversation=c&model=qwen3:0.6b";
    assert_eq!(status_of(&nektar, "GET", context).await, 404);

    // no fork, no move, and no message written, changed or deleted
    let fork =
        json!({"into": "copy", "title": "Copy", "message": "q1", "leaf": "q1", "mode": "to"});
    let forked = call(
        &nektar,
        "POST",
        "/store/conversations/c/fork",
        Some(fork),
        &PAGE,
    )
    .await;
    assert_eq!(forked.status, 404, "{}", forked.text());
    let moved = json!({"project": "garden"});
    assert_eq!(
        put_status(&nektar, "/store/conversations/c/project", moved).await,
        404
    );
    let message = json!({"parent": "q1", "created": 3, "role": "user", "content": "More"});
    assert_eq!(
        put_status(&nektar, "/store/conversations/c/messages/q2", message).await,
        404
    );
    let saved = json!({"title": "c", "created": 1, "updated": 2, "promptId": null,
                       "projectId": "garden"});
    assert_eq!(
        put_status(&nektar, "/store/conversations/c", saved).await,
        404
    );
    assert_eq!(
        status_of(&nektar, "DELETE", "/store/conversations/c/messages/q1").await,
        404
    );
    let copies = listed_ids(&nektar, "/store/conversations").await;
    assert!(copies.is_empty(), "{copies:?}");

    // its projects can still be deleted, and it goes back into none of them
    for project in ["garden", "thesis"] {
        let path = format!("/store/projects/{project}");
        assert_eq!(status_of(&nektar, "DELETE", &path).await, 204);
    }
    assert_eq!(
        status_of(&nektar, "POST", "/store/conversations/c/restore").await,
        204
    );
    let chats = call(&nektar, "GET", "/store/conversations", None, &PAGE)
        .await
        .json();
    assert_eq!(chats[0]["id"], "c");
    assert_eq!(chats[0]["projectId"], Value::Null);
    assert_eq!(all_messages(&nektar, "c").await.len(), 1);
}

#[tokio::test]
async fn files_deleted_from_the_files_page_stay_in_a_binned_chat() {
    let nektar = nektar().await;
    let (hash, _) = chat_with_files(&nektar, "kept", None, "kept words").await;
    // the same file in a chat that is listed
    let chat = json!({"title": "shown", "created": 1, "updated": 1, "promptId": null});
    assert_eq!(
        put_status(&nektar, "/store/conversations/shown", chat).await,
        204
    );
    let message = json!({"parent": null, "created": 2, "role": "user", "content": "Look",
                         "files": [{"name": "notes.txt", "mime": "text/plain", "size": 13,
                                    "hash": hash}]});
    assert_eq!(
        put_status(&nektar, "/store/conversations/shown/messages/q1", message).await,
        204
    );
    assert_eq!(
        status_of(&nektar, "POST", "/store/conversations/kept/bin").await,
        204
    );

    // deleted from the Files page: it leaves the chat that is listed, and only that one
    let gone = json!({"hashes": [hash]});
    let deleted = call(&nektar, "POST", "/store/files/delete", Some(gone), &PAGE).await;
    assert_eq!(deleted.status, 204, "{}", deleted.text());
    let shown = json!(all_messages(&nektar, "shown").await).to_string();
    assert!(!shown.contains(&hash), "{shown}");
    let file = format!("/store/attachments/{hash}");
    assert_eq!(status_of(&nektar, "GET", &file).await, 200);

    // restored, the chat has it still, and the Files page lists it again
    assert_eq!(
        status_of(&nektar, "POST", "/store/conversations/kept/restore").await,
        204
    );
    let kept = json!(all_messages(&nektar, "kept").await).to_string();
    assert!(kept.contains(&hash), "{kept}");
    assert_eq!(status_of(&nektar, "GET", &file).await, 200);
    let files = call(&nektar, "GET", "/store/files", None, &PAGE)
        .await
        .json();
    assert!(
        files["files"]
            .as_array()
            .unwrap()
            .iter()
            .any(|f| f["hash"] == hash.as_str()),
        "{files}"
    );
}

#[tokio::test]
async fn a_picture_made_after_its_chat_was_binned_brings_no_note_and_no_look() {
    let (nektar, comfy) = nektar_with_workflow().await;
    comfy.state.lock().unwrap().hold = true;
    nektar
        .flm
        .call_tool("use_skill", json!({"name": "Portraits"}));
    nektar.flm.call_tool(
        "generate_image",
        json!({"skill": "Portraits", "file": "portrait.json"}),
    );
    whole_turn(
        &nektar,
        turn_request(
            "chat",
            question("q1", None, "A fox"),
            "r1",
            json!({"model": "qwen3.6-hauhau:35b-a3b", "web": false}),
        ),
    )
    .await;
    assert_eq!(jobs_in(&nektar, "chat").await.len(), 1);
    // a picture being made is no turn: the chat goes to the bin meanwhile
    assert_eq!(
        status_of(&nektar, "POST", "/store/conversations/chat/bin").await,
        204
    );
    let asked = nektar.flm.requests().len();

    comfy.state.lock().unwrap().hold = false;
    let over = async || jobs_in(&nektar, "chat").await.is_empty();
    eventually("the picture is made", over).await;
    // the model wasn't asked to look
    assert_eq!(nektar.flm.requests().len(), asked);

    // restored: the reply has its picture, and there is no note
    assert_eq!(
        status_of(&nektar, "POST", "/store/conversations/chat/restore").await,
        204
    );
    let messages = all_messages(&nektar, "chat").await;
    assert_eq!(messages.len(), 2, "{:#}", json!(messages));
    assert_eq!(messages[1]["steps"][0]["state"], "ok");
    assert!(messages.iter().all(|m| m["event"] != "picture"));
}
