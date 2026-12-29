//! Projects: chats and projects in them, moved, limited in depth and deleted.

use super::*;

#[tokio::test]
async fn projects_hold_chats_and_deleting_one_waits_for_a_reply_then_bins_its_chats() {
    let nektar = nektar().await;
    let put = |path: &'static str, body: Value| call(&nektar, "PUT", path, Some(body), &PAGE);
    assert_eq!(
        put("/store/projects/garden", json!({"name": "Garden"}))
            .await
            .status,
        204
    );
    assert_eq!(
        put("/store/projects/thesis", json!({"name": "Thesis"}))
            .await
            .status,
        204
    );
    assert_eq!(
        put("/store/projects/empty", json!({"name": " "}))
            .await
            .status,
        400
    );
    // the newest first, until the user puts them in order
    let listed = call(&nektar, "GET", "/store/projects", None, &PAGE)
        .await
        .json();
    assert_eq!(listed[0]["name"], "Thesis");
    assert_eq!(
        put(
            "/store/projects/order",
            json!({"ids": ["garden", "thesis"]})
        )
        .await
        .status,
        204
    );
    let listed = call(&nektar, "GET", "/store/projects", None, &PAGE)
        .await
        .json();
    assert_eq!(listed[0]["name"], "Garden");
    assert_eq!(listed[1]["count"], 0);

    // a chat started in a project is in it; another is moved in, then out
    nektar.flm.set_delay(Duration::ZERO);
    let held = nektar.flm.hold_answer(1);
    let mut start = turn_request(
        "slow",
        question("q1", None, "Tell me something slow"),
        "r1",
        json!({"model": "qwen3:0.6b"}),
    );
    start["conversation"]["projectId"] = json!("thesis");
    let started = call(&nektar, "POST", "/turns", Some(start), &PAGE).await;
    assert_eq!(started.status, 200, "{}", started.text());
    let loose = json!({"title": "Loose", "created": 1, "updated": 1, "promptId": null});
    assert_eq!(put("/store/conversations/loose", loose).await.status, 204);
    let into = |project: Value| {
        put(
            "/store/conversations/loose/project",
            json!({"project": project}),
        )
    };
    assert_eq!(into(json!("thesis")).await.status, 204);
    assert_eq!(into(json!("nowhere")).await.status, 404);
    let chats = call(&nektar, "GET", "/store/conversations", None, &PAGE)
        .await
        .json();
    let project_of = |id: &str| {
        chats
            .as_array()
            .unwrap()
            .iter()
            .find(|c| c["id"] == id)
            .unwrap()["projectId"]
            .clone()
    };
    assert_eq!(project_of("slow"), "thesis");
    assert_eq!(project_of("loose"), "thesis");
    assert_eq!(into(Value::Null).await.status, 204);
    assert_eq!(into(json!("thesis")).await.status, 204);

    // while Nektar answers in one of its chats, the project stays
    let refused = call(&nektar, "DELETE", "/store/projects/thesis", None, &PAGE).await;
    assert_eq!(refused.status, 409, "{}", refused.text());
    drop(held);
    finished_reply(&nektar, "slow", "r1").await;
    let deleted = call(&nektar, "DELETE", "/store/projects/thesis", None, &PAGE).await;
    assert_eq!(deleted.status, 204, "{}", deleted.text());
    for chat in ["slow", "loose"] {
        let gone = call(
            &nektar,
            "GET",
            &format!("/store/conversations/{chat}"),
            None,
            &PAGE,
        )
        .await;
        assert_eq!(gone.status, 404, "{chat}");
    }
    // they wait in the bin; the project is gone, so restored, one is in none
    let mut binned = listed_ids(&nektar, "/store/bin").await;
    binned.sort();
    assert_eq!(binned, ["loose", "slow"]);
    assert_eq!(
        status_of(&nektar, "POST", "/store/conversations/loose/restore").await,
        204
    );
    let chats = call(&nektar, "GET", "/store/conversations", None, &PAGE)
        .await
        .json();
    assert_eq!(chats[0]["id"], "loose");
    assert_eq!(chats[0]["projectId"], Value::Null);
    let listed = call(&nektar, "GET", "/store/projects", None, &PAGE)
        .await
        .json();
    assert_eq!(listed.as_array().unwrap().len(), 1);
    assert_eq!(
        call(&nektar, "DELETE", "/store/projects/thesis", None, &PAGE)
            .await
            .status,
        404
    );
}

#[tokio::test]
async fn projects_nest_three_deep_never_inside_themselves_and_go_with_all_inside_them() {
    let nektar = nektar().await;
    assert_eq!(
        put_status(
            &nektar,
            "/store/projects/thesis",
            json!({"name": "thesis", "parent": Value::Null})
        )
        .await,
        204
    );
    assert_eq!(
        put_status(
            &nektar,
            "/store/projects/chapter",
            json!({"name": "chapter", "parent": json!("thesis")})
        )
        .await,
        204
    );
    assert_eq!(
        put_status(
            &nektar,
            "/store/projects/notes",
            json!({"name": "notes", "parent": json!("chapter")})
        )
        .await,
        204
    );
    // a fourth level is too deep; a parent that isn't there is missing
    assert_eq!(
        put_status(
            &nektar,
            "/store/projects/drafts",
            json!({"name": "drafts", "parent": json!("notes")})
        )
        .await,
        400
    );
    assert_eq!(
        put_status(
            &nektar,
            "/store/projects/drafts",
            json!({"name": "drafts", "parent": json!("nowhere")})
        )
        .await,
        404
    );
    assert_eq!(
        put_status(
            &nektar,
            "/store/projects/garden",
            json!({"name": "garden", "parent": Value::Null})
        )
        .await,
        204
    );
    let parent_of = |listed: &Value, id: &str| {
        listed
            .as_array()
            .unwrap()
            .iter()
            .find(|p| p["id"] == id)
            .unwrap()["parentId"]
            .clone()
    };
    let listed = call(&nektar, "GET", "/store/projects", None, &PAGE)
        .await
        .json();
    assert_eq!(parent_of(&listed, "notes"), "chapter");
    assert_eq!(parent_of(&listed, "thesis"), Value::Null);

    // into another and back out to the top
    assert_eq!(
        put_status(
            &nektar,
            "/store/projects/garden/parent",
            json!({"parent": json!("thesis")})
        )
        .await,
        204
    );
    assert_eq!(
        put_status(
            &nektar,
            "/store/projects/garden/parent",
            json!({"parent": Value::Null})
        )
        .await,
        204
    );
    // never into itself or what's inside it, nor too deep
    assert_eq!(
        put_status(
            &nektar,
            "/store/projects/thesis/parent",
            json!({"parent": json!("thesis")})
        )
        .await,
        400
    );
    assert_eq!(
        put_status(
            &nektar,
            "/store/projects/thesis/parent",
            json!({"parent": json!("notes")})
        )
        .await,
        400
    );
    assert_eq!(
        put_status(
            &nektar,
            "/store/projects/chapter/parent",
            json!({"parent": json!("garden")})
        )
        .await,
        204
    );
    assert_eq!(
        put_status(
            &nektar,
            "/store/projects/garden/parent",
            json!({"parent": json!("thesis")})
        )
        .await,
        400
    );
    assert_eq!(
        put_status(
            &nektar,
            "/store/projects/nowhere/parent",
            json!({"parent": Value::Null})
        )
        .await,
        404
    );
    let listed = call(&nektar, "GET", "/store/projects", None, &PAGE)
        .await
        .json();
    assert_eq!(parent_of(&listed, "chapter"), "garden");
    assert_eq!(parent_of(&listed, "garden"), Value::Null);

    // a reply being written in a chat two levels down keeps the whole tree
    nektar.flm.set_delay(Duration::ZERO);
    let held = nektar.flm.hold_answer(1);
    let mut start = turn_request(
        "deep",
        question("q1", None, "Tell me something slow"),
        "r1",
        json!({"model": "qwen3:0.6b"}),
    );
    start["conversation"]["projectId"] = json!("notes");
    let started = call(&nektar, "POST", "/turns", Some(start), &PAGE).await;
    assert_eq!(started.status, 200, "{}", started.text());
    let shallow = json!({"title": "Shallow", "created": 1, "updated": 1, "promptId": null});
    assert_eq!(
        put_status(&nektar, "/store/conversations/top", shallow).await,
        204
    );
    assert_eq!(
        put_status(
            &nektar,
            "/store/conversations/top/project",
            json!({"project": "garden"})
        )
        .await,
        204
    );
    let refused = call(&nektar, "DELETE", "/store/projects/garden", None, &PAGE).await;
    assert_eq!(refused.status, 409, "{}", refused.text());
    drop(held);
    finished_reply(&nektar, "deep", "r1").await;
    let deleted = call(&nektar, "DELETE", "/store/projects/garden", None, &PAGE).await;
    assert_eq!(deleted.status, 204, "{}", deleted.text());
    for chat in ["deep", "top"] {
        let gone = call(
            &nektar,
            "GET",
            &format!("/store/conversations/{chat}"),
            None,
            &PAGE,
        )
        .await;
        assert_eq!(gone.status, 404, "{chat}");
    }
    let mut binned = listed_ids(&nektar, "/store/bin").await;
    binned.sort();
    assert_eq!(binned, ["deep", "top"]);
    let listed = call(&nektar, "GET", "/store/projects", None, &PAGE)
        .await
        .json();
    let left: Vec<&str> = listed
        .as_array()
        .unwrap()
        .iter()
        .map(|p| p["id"].as_str().unwrap())
        .collect();
    assert_eq!(left, ["thesis"]);
}
