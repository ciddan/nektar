//! What the page keeps in Nektar: settings, prompts, conversations and drafts.

use super::*;

/// A page that is left sends its last saves at once: the older one of an entry, still on its way,
/// mustn't end after the newer.
#[tokio::test]
async fn saves_of_one_entry_are_made_in_the_order_they_came() {
    let nektar = nektar().await;
    let save = async |name: String| {
        let skill = json!({"name": name, "description": "", "text": "x".repeat(200_000),
                           "updated": 1, "files": []});
        let skill = skill.to_string().into_bytes();
        let path = "/store/skills/one";
        sent(nektar.server.addr, "PUT", path, Some(&skill), &PAGE).await
    };
    // often: in one round, saves made in any order may still end in this one
    for round in 0..30 {
        let mut saves = Vec::new();
        for n in 0..6 {
            // each as soon as the one before it is sent, which is still being saved
            saves.push(save(format!("round {round}, save {n}")).await);
        }
        for saved in saves {
            let saved = in_time("a save", answer_on(saved)).await;
            assert_eq!(saved.status, 204, "{}", saved.text());
        }
        let skills = call(&nektar, "GET", "/store/skills", None, &PAGE)
            .await
            .json();
        assert_eq!(skills[0]["name"], format!("round {round}, save 5"));
    }
}

#[tokio::test]
async fn store_settings_and_prompts_are_page_only_and_theme_is_in_html() {
    let nektar = nektar().await;
    let path = "/store/settings";
    let origin = format!("http://127.0.0.1:{}", nektar.port());
    let foreign_port = "http://127.0.0.1:1";
    for headers in [
        &[][..],
        &[PAGE[0], ("Origin", "https://example.com")],
        &[PAGE[0], ("Origin", foreign_port)],
        &[PAGE[0], ("Host", "example.com")],
    ] {
        assert_eq!(call(&nektar, "GET", path, None, headers).await.status, 403);
        assert_eq!(
            call(
                &nektar,
                "PUT",
                path,
                Some(json!({"theme": "light"})),
                headers
            )
            .await
            .status,
            403
        );
    }
    let headers = [PAGE[0], ("Origin", &origin)];
    assert_eq!(
        call(&nektar, "GET", path, None, &headers).await.json(),
        json!({})
    );
    let settings = json!({"theme": "light", "monitorTab": "profiling", "temp": 0.6});
    assert_eq!(
        call(&nektar, "PUT", path, Some(settings.clone()), &headers)
            .await
            .status,
        204
    );
    assert_eq!(
        call(&nektar, "GET", path, None, &PAGE).await.json(),
        settings
    );

    let page = nektar.dir.path().join("static");
    fs::create_dir(&page).unwrap();
    fs::write(
        page.join("index.html"),
        r#"<!doctype html><html lang="en" data-theme="dark"><body></body></html>"#,
    )
    .unwrap();
    assert!(
        call(&nektar, "GET", "/", None, &[])
            .await
            .text()
            .contains(r#"data-theme="light""#)
    );

    let prompts = "/store/prompts";
    let prompt = "/store/prompts/p";
    assert_eq!(
        call(&nektar, "GET", prompts, None, &PAGE).await.json(),
        json!([])
    );
    let body = json!({"name": "Short", "text": "Be brief.", "updated": 5});
    assert_eq!(
        call(&nektar, "PUT", prompt, Some(body), &PAGE).await.status,
        204
    );
    assert_eq!(
        call(&nektar, "GET", prompts, None, &PAGE).await.json(),
        // without suggested replies, unless it says
        json!([{"id": "p", "name": "Short", "text": "Be brief.", "updated": 5, "suggest": false, "suggestPrompt": ""}])
    );
    assert_eq!(
        call(&nektar, "DELETE", prompt, None, &PAGE).await.status,
        204
    );
    assert_eq!(
        call(&nektar, "GET", prompts, None, &PAGE).await.json(),
        json!([])
    );

    let skills = "/store/skills";
    let skill = "/store/skills/s";
    assert_eq!(call(&nektar, "GET", skills, None, &[]).await.status, 403);
    let body = json!({"name": "Image prompts", "description": "for an image generator",
                      "text": "Describe the subject, then the light.", "updated": 7});
    assert_eq!(
        call(&nektar, "PUT", skill, Some(body.clone()), &PAGE)
            .await
            .status,
        204
    );
    assert_eq!(
        call(&nektar, "GET", skills, None, &PAGE).await.json(),
        json!([with(body.clone(), json!({"id": "s", "files": []}))])
    );

    // a file it carries: uploaded as any file is, then named with the skill
    let headers = [PAGE[0], ("Content-Type", "application/json")];
    let workflow = br#"{"6": {"class_type": "CLIPTextEncode"}}"#;
    let stored = call_raw(&nektar, "POST", "/store/files", Some(workflow), &headers).await;
    let hash = stored.json()["hash"].as_str().unwrap().to_owned();
    let file = json!({"name": "portrait.json", "hash": hash, "mime": "application/json",
                      "description": "The portrait workflow.\n`prompt` takes tags."});
    let carrying = with(body.clone(), json!({"files": [file], "updated": 8}));
    assert_eq!(
        call(&nektar, "PUT", skill, Some(carrying.clone()), &PAGE)
            .await
            .status,
        204
    );
    let listed = call(&nektar, "GET", skills, None, &PAGE).await.json();
    assert_eq!(listed[0]["files"][0]["size"], workflow.len());
    assert_eq!(listed[0]["files"][0]["description"], file["description"]);
    let bad_name = with(
        carrying,
        json!({"files": [with(file.clone(), json!({"name": "../x"}))]}),
    );
    let refused = call(&nektar, "PUT", skill, Some(bad_name), &PAGE).await;
    assert_eq!(refused.status, 400);
    assert!(refused.json()["error"].as_str().unwrap().contains("slash"));

    assert_eq!(
        call(&nektar, "DELETE", skill, None, &PAGE).await.status,
        204
    );
    assert_eq!(
        call(
            &nektar,
            "GET",
            &format!("/store/attachments/{hash}"),
            None,
            &PAGE
        )
        .await
        .status,
        404,
        "its file went with it"
    );
    assert_eq!(
        call(&nektar, "GET", skills, None, &PAGE).await.json(),
        json!([])
    );
}

#[tokio::test]
async fn store_conversation_search_edit_delete_and_fork() {
    let nektar = nektar().await;
    let path = "/store/conversations/chat";
    let positions = [
        "/store/conversations/chat/messages/q1",
        "/store/conversations/chat/messages/a1",
        "/store/conversations/chat/messages/q2",
    ];
    let meta =
        json!({"title": "Project notebook", "created": 10, "updated": 10, "promptId": "plain"});
    assert_eq!(
        call(&nektar, "PUT", path, Some(meta), &PAGE).await.status,
        204
    );
    let list = call(
        &nektar,
        "GET",
        "/store/conversations?q=project",
        None,
        &PAGE,
    )
    .await
    .json();
    assert_eq!(list[0]["id"], "chat");
    assert_eq!(list[0]["promptId"], "plain");
    assert!(list[0].get("messages").is_none());

    let user = json!({"id": "q1", "parent": null, "created": 1, "role": "user",
                      "content": "The ratio was 10% at phase_2.",
                      "docs": [{"name": "notes", "text": "extracted document"}]});
    let assistant = json!({"id": "a1", "parent": "q1", "created": 2, "role": "assistant",
                           "content": "Answer", "reasoning": "Thought", "finish": "stop",
                           "stats": {"out": 44}, "sources": [{"url": "https://example.com", "title": "Example"}]});
    let next = json!({"id": "q2", "parent": "a1", "created": 3, "role": "user", "content": "A later turn"});
    for (position, message) in
        positions
            .into_iter()
            .zip([user.clone(), assistant.clone(), next.clone()])
    {
        assert_eq!(
            call(&nektar, "PUT", position, Some(message), &PAGE)
                .await
                .status,
            204
        );
    }
    assert_eq!(
        call(
            &nektar,
            "PATCH",
            positions[1],
            Some(json!({"thinkOpen": true})),
            &PAGE
        )
        .await
        .status,
        204
    );
    let detail = call(&nektar, "GET", path, None, &PAGE).await.json();
    assert_eq!(
        detail["messages"],
        json!([user, with(assistant, json!({"thinkOpen": true})), next])
    );
    assert_eq!(
        call(&nektar, "GET", "/store/conversations?q=10%25", None, &PAGE)
            .await
            .json()[0]["id"],
        "chat"
    );
    assert_eq!(
        call(&nektar, "GET", "/store/conversations?q=phase_", None, &PAGE)
            .await
            .json()[0]["id"],
        "chat"
    );
    assert_eq!(
        call(&nektar, "GET", "/store/conversations?q=%25zzz", None, &PAGE)
            .await
            .json(),
        json!([])
    );
    assert_eq!(
        call(
            &nektar,
            "GET",
            "/store/conversations?q=extracted",
            None,
            &PAGE
        )
        .await
        .json(),
        json!([])
    );

    // an edit leaves the messages after it
    let replacement =
        json!({"id": "a1", "parent": "q1", "created": 2, "role": "assistant", "content": "Edited"});
    assert_eq!(
        call(
            &nektar,
            "PUT",
            positions[1],
            Some(replacement.clone()),
            &PAGE
        )
        .await
        .status,
        204
    );
    let rename =
        json!({"title": "Renamed", "created": 20, "updated": 20, "promptId": null, "leaf": "q2"});
    assert_eq!(
        call(&nektar, "PUT", path, Some(rename), &PAGE).await.status,
        204
    );
    let detail = call(&nektar, "GET", path, None, &PAGE).await.json();
    assert_eq!(detail["title"], "Renamed");
    assert_eq!(detail["created"], 10);
    assert_eq!(detail["promptId"], Value::Null);
    assert_eq!(detail["leaf"], "q2");
    assert_eq!(
        detail["messages"],
        json!([user, replacement.clone(), next.clone()])
    );

    // a fork up to the edited answer, as a new conversation
    let fork = json!({"into": "copy", "title": "Renamed (fork)", "message": "a1", "leaf": "q2", "mode": "to"});
    let copy = call(
        &nektar,
        "POST",
        "/store/conversations/chat/fork",
        Some(fork),
        &PAGE,
    )
    .await;
    assert_eq!(copy.status, 200);
    let copy = copy.json();
    assert_eq!(copy["id"], "copy");
    assert_eq!(copy["leaf"], "a1");
    assert_eq!(copy["messages"], json!([user, replacement]));

    // the answer deleted: the later question follows the first
    assert_eq!(
        call(&nektar, "DELETE", positions[1], None, &PAGE)
            .await
            .status,
        204
    );
    let detail = call(&nektar, "GET", path, None, &PAGE).await.json();
    assert_eq!(
        detail["messages"],
        json!([user, with(next, json!({"parent": "q1"}))])
    );
    assert_eq!(
        call(&nektar, "DELETE", "/store/conversations/copy", None, &PAGE)
            .await
            .status,
        204
    );
    assert_eq!(call(&nektar, "DELETE", path, None, &PAGE).await.status, 204);
    assert_eq!(call(&nektar, "GET", path, None, &PAGE).await.status, 404);
    assert_eq!(
        call(&nektar, "GET", "/store/conversations", None, &PAGE)
            .await
            .json(),
        json!([])
    );
}

#[tokio::test]
async fn a_draft_is_kept_for_the_page_only() {
    let nektar = nektar().await;
    let headers = [PAGE[0], ("Content-Type", "image/jpeg")];
    let upload = call_raw(
        &nektar,
        "POST",
        "/store/attachments",
        Some(b"cat"),
        &headers,
    )
    .await;
    let hash = upload.json()["hash"].as_str().unwrap().to_owned();
    let draft = "/store/drafts/new";
    assert_eq!(call(&nektar, "GET", draft, None, &PAGE).await.status, 404);
    assert_eq!(call(&nektar, "GET", draft, None, &[]).await.status, 403);

    let body = json!({"text": "Half a question", "skill": null,
                      "images": [{"name": "cat.jpg", "hash": hash}], "docs": []});
    assert_eq!(
        call(&nektar, "PUT", draft, Some(body.clone()), &[])
            .await
            .status,
        403
    );
    assert_eq!(
        call(&nektar, "PUT", draft, Some(body.clone()), &PAGE)
            .await
            .status,
        204
    );
    let saved = call(&nektar, "GET", draft, None, &PAGE).await.json();
    assert_eq!(saved["text"], "Half a question");
    assert_eq!(saved["images"], body["images"]);

    let unknown = json!({"text": "x", "images": [{"name": "y", "hash": "0".repeat(64)}]});
    assert_eq!(
        call(&nektar, "PUT", draft, Some(unknown), &PAGE)
            .await
            .status,
        404
    );
    assert_eq!(
        call(&nektar, "DELETE", draft, None, &PAGE).await.status,
        204
    );
    assert_eq!(call(&nektar, "GET", draft, None, &PAGE).await.status, 404);
}

#[tokio::test]
async fn a_conversation_exports_its_shown_branch_as_markdown_and_json() {
    let nektar = nektar().await;
    let headers = [PAGE[0], ("Content-Type", "image/png")];
    let stored = call_raw(
        &nektar,
        "POST",
        "/store/attachments",
        Some(b"dot"),
        &headers,
    )
    .await;
    let picture = stored.json()["hash"].as_str().unwrap().to_owned();
    let put = async |path: &str, body: Value| {
        let reply = call(&nektar, "PUT", path, Some(body), &PAGE).await;
        assert_eq!(reply.status, 204, "{path}: {}", reply.text());
    };
    put(
        "/store/prompts/p",
        json!({"name": " ", "text": "Be brief.", "updated": 5}),
    )
    .await;
    put("/store/settings", json!({"model": "qwen3:0.6b"})).await;
    put(
        "/store/conversations/c",
        json!({"title": "Räkna: a dot!", "created": 1, "updated": 2, "promptId": "p",
               "reasoning": "high"}),
    )
    .await;
    let steps = json!([{"kind": "run", "language": "python", "code": "print(1)", "exit": 0}]);
    for (id, message) in [
        (
            "q",
            json!({"parent": null, "created": 1, "role": "user", "content": "Count.",
                   "images": [picture],
                   "files": [{"name": "dot.png", "hash": picture, "mime": "image/png", "size": 3}],
                   "docs": [{"name": "a.txt", "text": "A"},
                            {"name": "b.pdf", "pages": 2, "text": "B"}]}),
        ),
        (
            "old",
            json!({"parent": "q", "created": 2, "role": "assistant", "content": "Zero."}),
        ),
        (
            "new",
            json!({"parent": "q", "created": 3, "role": "assistant", "content": "One.",
                   "reasoning": "I see one.", "steps": steps, "sources": [],
                   "stats": {"out": 3}}),
        ),
    ] {
        put(&format!("/store/conversations/c/messages/{id}"), message).await;
    }
    put(
        "/store/conversations/c",
        json!({"title": "Räkna: a dot!", "created": 1, "updated": 2, "promptId": "p",
               "reasoning": "high", "leaf": "new"}),
    )
    .await;

    let markdown = "/store/conversations/c/export?as=markdown";
    let export = call(&nektar, "GET", markdown, None, &LINK).await;
    assert_eq!(export.status, 200, "{}", export.text());
    assert_eq!(
        export.header("content-type"),
        Some("text/markdown; charset=utf-8")
    );
    assert_eq!(
        export.header("content-disposition"),
        Some("attachment; filename=\"r_kna-a-dot.md\"; filename*=UTF-8''r%C3%A4kna%2Da%2Ddot%2Emd")
    );
    assert_eq!(
        export.text(),
        "# Räkna: a dot!\n\n**You**\n\n_Attached: a.txt_\n_Attached: b.pdf_\n\n\
         ![Attached picture](data:image/png;base64,ZG90)\n\nCount.\n\n---\n\n\
         **Nektar**\n\nOne.\n"
    );

    let json_file = "/store/conversations/c/export?as=json";
    let export = call(&nektar, "GET", json_file, None, &LINK).await;
    assert_eq!(export.header("content-type"), Some("application/json"));
    let mut body = export.json();
    let exported = body.as_object_mut().unwrap().remove("exported").unwrap();
    assert!(exported.as_str().unwrap().ends_with('Z'), "{exported}");
    assert_eq!(
        body,
        json!({
            "title": "Räkna: a dot!",
            "model": "qwen3:0.6b",
            "systemPrompt": {"name": "Untitled prompt", "text": "Be brief."},
            "reasoning": "high",
            "messages": [
                {"role": "user", "content": "Count.",
                 "documents": [{"name": "a.txt", "text": "A"},
                               {"name": "b.pdf", "pages": 2, "text": "B"}],
                 "images": ["data:image/png;base64,ZG90"],
                 "files": [{"name": "dot.png", "mime": "image/png", "size": 3}]},
                {"role": "assistant", "content": "One.", "reasoning": "I see one.",
                 "steps": steps},
            ],
        })
    );

    let other = "/store/conversations/c/export?as=pdf";
    assert_eq!(call(&nektar, "GET", other, None, &LINK).await.status, 400);
    // one in the bin isn't there, as for the page
    call(
        &nektar,
        "POST",
        "/store/conversations/c/bin",
        Some(json!({})),
        &PAGE,
    )
    .await;
    assert_eq!(
        call(&nektar, "GET", json_file, None, &LINK).await.status,
        404
    );
}
