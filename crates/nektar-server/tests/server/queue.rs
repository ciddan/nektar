//! Queued messages: sent in turn, held, edited, and sent ahead of the others.

use super::*;

#[tokio::test]
async fn messages_queued_while_nektar_answers_are_sent_in_turn_each_after_its_reply() {
    let nektar = nektar().await;
    without_memories(&nektar).await;
    nektar.flm.set_delay(Duration::ZERO);
    let held = nektar.flm.hold_answer(1);
    let turn = start_turn(&nektar, "chat", "q1", "r1").await;
    // two in the branch being answered, and one in another chat between them
    let first = enqueue(&nektar, "chat", "n1", Some("r1")).await;
    assert_eq!(first.status, 200, "{}", first.text());
    assert_eq!(first.json()["held"], false);
    assert_eq!(enqueue(&nektar, "other", "o1", None).await.status, 200);
    assert_eq!(enqueue(&nektar, "chat", "n2", Some("r1")).await.status, 200);
    let listed = queue_of(&nektar, "chat").await;
    assert_eq!(listed[0]["id"], "n1");
    assert_eq!(listed[0]["content"], "Queued n1");
    assert_eq!(listed[1]["id"], "n2");
    let conversations = call(&nektar, "GET", "/store/conversations", None, &PAGE)
        .await
        .json();
    let count = |id: &str| {
        conversations
            .as_array()
            .unwrap()
            .iter()
            .find(|c| c["id"] == id)
            .map(|c| c["queued"].clone())
    };
    assert_eq!(count("chat"), Some(json!(2)));
    assert_eq!(count("other"), Some(json!(1)));
    drop(held);

    // each turn says which runs next: oldest first, across chats
    let events = followed(&nektar, &turn).await;
    let next = next_of(&events).expect("the first queued message runs next");
    assert_eq!(events.last().unwrap()["type"], "next");
    assert_eq!(next["conversation"], "chat");
    assert_eq!(next["question"]["id"], "n1");
    assert_eq!(next["question"]["parent"], "r1");
    assert_eq!(next["question"]["content"], "Queued n1");
    let r_n1 = next["reply"]["id"].as_str().unwrap().to_owned();
    assert_eq!(next["reply"]["parent"], "n1");

    let events = followed(&nektar, next["turn"].as_str().unwrap()).await;
    let next = next_of(&events).unwrap();
    assert_eq!(next["conversation"], "other");
    assert_eq!(next["question"]["id"], "o1");
    assert_eq!(next["question"]["parent"], Value::Null);

    let events = followed(&nektar, next["turn"].as_str().unwrap()).await;
    let next = next_of(&events).unwrap();
    assert_eq!(next["question"]["id"], "n2");
    // the rest of a queue follows the reply before it
    assert_eq!(next["question"]["parent"], r_n1.as_str());
    let r_n2 = next["reply"]["id"].as_str().unwrap().to_owned();

    let events = followed(&nektar, next["turn"].as_str().unwrap()).await;
    assert!(next_of(&events).is_none());
    assert_eq!(
        finished_reply(&nektar, "chat", &r_n2).await["finish"],
        "stop"
    );
    assert_eq!(queue_of(&nektar, "chat").await, json!([]));
    let detail = call(&nektar, "GET", "/store/conversations/chat", None, &PAGE)
        .await
        .json();
    assert_eq!(detail["leaf"], r_n2.as_str());
    let sent = nektar.flm.requests();
    let asked = sent
        .iter()
        .rev()
        .find(|r| r["messages"].as_array().is_some_and(|m| m.len() == 5))
        .expect("the last reply was asked with the whole branch");
    let contents: Vec<_> = asked["messages"]
        .as_array()
        .unwrap()
        .iter()
        .map(|m| m["content"].as_str().unwrap_or_default().to_owned())
        .collect();
    assert_eq!(contents[0], "slow please");
    assert_eq!(contents[2], "Queued n1");
    assert_eq!(contents[4], "Queued n2");
}

#[tokio::test]
async fn a_stopped_reply_holds_its_queue_until_resumed_and_send_sends_one_alone() {
    let nektar = nektar().await;
    nektar.flm.set_delay(Duration::ZERO);
    let held = nektar.flm.hold_answer(1);
    let turn = start_turn(&nektar, "chat", "q1", "r1").await;
    for id in ["n1", "n2"] {
        assert_eq!(enqueue(&nektar, "chat", id, Some("r1")).await.status, 200);
    }
    let stopped = call(&nektar, "POST", &format!("/turns/{turn}/stop"), None, &PAGE).await;
    assert_eq!(stopped.status, 204);
    let events = followed(&nektar, &turn).await;
    drop(held);
    assert!(next_of(&events).is_none());
    assert_eq!(
        finished_reply(&nektar, "chat", "r1").await["finish"],
        "aborted"
    );
    all_quiet(&nektar).await;
    let held = queue_of(&nektar, "chat").await;
    assert_eq!(held[0]["held"], true);
    assert_eq!(held[1]["held"], true);
    // a message joining a held queue waits with it
    let joined = enqueue(&nektar, "chat", "n3", Some("r1")).await;
    assert_eq!(joined.json()["held"], true);
    assert_eq!(
        call(&nektar, "DELETE", "/queue/n3", None, &PAGE)
            .await
            .json()["content"],
        "Queued n3"
    );

    // Send: that one alone, after the stopped reply; the other stays held, after it
    let sent = call(&nektar, "POST", "/queue/n2/send", None, &PAGE).await;
    assert_eq!(sent.status, 204);
    let r_n2 = eventually("n2 is sent", async || {
        let messages = all_messages(&nektar, "chat").await;
        let reply = messages.iter().find(|m| m["parent"] == "n2")?;
        reply["id"].as_str().map(str::to_owned)
    })
    .await;
    assert_eq!(saved_message(&nektar, "chat", "n2").await["parent"], "r1");
    finished_reply(&nektar, "chat", &r_n2).await;
    all_quiet(&nektar).await;
    let left = queue_of(&nektar, "chat").await;
    assert_eq!(left.as_array().unwrap().len(), 1);
    assert_eq!(left[0]["id"], "n1");
    assert_eq!(left[0]["held"], true);
    assert_eq!(left[0]["after"], r_n2.as_str());

    // Resume: the queue goes on
    let branch = json!({"conversation": "chat", "after": r_n2});
    let resumed = call(&nektar, "POST", "/queue/resume", Some(branch), &PAGE).await;
    assert_eq!(resumed.status, 204);
    let sent_n1 = once_saved(&nektar, "chat", "n1", |n1| !n1.is_null()).await;
    assert_eq!(sent_n1["parent"], r_n2.as_str());
    assert_eq!(queue_of(&nektar, "chat").await, json!([]));
    all_quiet(&nektar).await;
}

#[tokio::test]
async fn send_stops_the_reply_being_written_and_goes_first() {
    let nektar = nektar().await;
    nektar.flm.set_delay(Duration::ZERO);
    let held = nektar.flm.hold_answer(1);
    let turn = start_turn(&nektar, "chat", "q1", "r1").await;
    assert_eq!(enqueue(&nektar, "chat", "n1", Some("r1")).await.status, 200);
    assert_eq!(enqueue(&nektar, "other", "o1", None).await.status, 200);
    let sent = call(&nektar, "POST", "/queue/o1/send", None, &PAGE).await;
    assert_eq!(sent.status, 204);
    let events = followed(&nektar, &turn).await;
    drop(held);
    let next = next_of(&events).expect("o1 runs next");
    assert_eq!(next["question"]["id"], "o1");
    assert_eq!(
        finished_reply(&nektar, "chat", "r1").await["finish"],
        "aborted"
    );
    followed(&nektar, next["turn"].as_str().unwrap()).await;
    all_quiet(&nektar).await;
    // the stopped reply's queue waits
    let held = queue_of(&nektar, "chat").await;
    assert_eq!(held[0]["id"], "n1");
    assert_eq!(held[0]["held"], true);
    let cleared = json!({"conversation": "chat", "after": "r1"});
    let cleared = call(&nektar, "POST", "/queue/clear", Some(cleared), &PAGE).await;
    assert_eq!(cleared.status, 204);
    assert_eq!(queue_of(&nektar, "chat").await, json!([]));
}

#[tokio::test]
async fn a_queued_edit_is_sent_beside_the_question_it_edits_and_the_rest_follow_it() {
    let nektar = nektar().await;
    nektar.flm.set_delay(Duration::ZERO);
    let held = nektar.flm.hold_answer(1);
    let turn = start_turn(&nektar, "chat", "q1", "r1").await;
    let edit = json!({
        "conversation": {"id": "chat", "title": "Queue", "created": 1, "updated": 1, "promptId": null},
        "message": {
            "id": "e1", "after": "r1", "edits": "q1", "content": "Fast, please", "skill": null,
            "settings": {"model": "qwen3:0.6b"},
        },
    });
    let queued = call(&nektar, "POST", "/queue", Some(edit), &PAGE).await;
    assert_eq!(queued.status, 200, "{}", queued.text());
    assert_eq!(queued.json()["edits"], "q1");
    assert_eq!(enqueue(&nektar, "chat", "n1", Some("r1")).await.status, 200);
    drop(held);

    let events = followed(&nektar, &turn).await;
    let next = next_of(&events).expect("the edit runs next");
    assert_eq!(next["question"]["id"], "e1");
    assert_eq!(next["question"]["parent"], Value::Null);
    assert_eq!(next["question"]["content"], "Fast, please");
    let r_e1 = next["reply"]["id"].as_str().unwrap().to_owned();

    let events = followed(&nektar, next["turn"].as_str().unwrap()).await;
    let next = next_of(&events).expect("the message queued after it runs next");
    assert_eq!(next["question"]["id"], "n1");
    assert_eq!(next["question"]["parent"], r_e1.as_str());
    followed(&nektar, next["turn"].as_str().unwrap()).await;
    all_quiet(&nektar).await;
    // both versions of the question are kept, and the chat shows the new one
    let detail = call(&nektar, "GET", "/store/conversations/chat", None, &PAGE)
        .await
        .json();
    assert_eq!(detail["leaf"], next["reply"]["id"]);
    let r1 = finished_reply(&nektar, "chat", "r1").await;
    assert_eq!(r1["parent"], "q1");
}

#[tokio::test]
async fn a_queued_message_takes_the_level_its_chat_has_when_it_is_sent() {
    let nektar = nektar().await;
    nektar.flm.set_delay(Duration::ZERO);
    let held = nektar.flm.hold_answer(1);
    let turn = start_turn(&nektar, "chat", "q1", "r1").await;
    // queued as the page did before there were levels: its settings say reasoning is on
    let asked = json!({
        "conversation": {"id": "chat", "title": "Queue", "created": 1, "updated": 1, "promptId": null},
        "message": {"id": "n1", "after": "q1", "content": "Queued", "skill": null,
                    "settings": {"model": "qwen3:0.6b", "reasoning": true}},
    });
    assert_eq!(
        call(&nektar, "POST", "/queue", Some(asked), &PAGE)
            .await
            .status,
        200
    );
    // the level chosen while it waits
    let meta = json!({"title": "Queue", "created": 1, "updated": 2, "promptId": null, "reasoning": "none"});
    let saved = call(
        &nektar,
        "PUT",
        "/store/conversations/chat",
        Some(meta),
        &PAGE,
    )
    .await;
    assert_eq!(saved.status, 204, "{}", saved.text());
    drop(held);
    let events = followed(&nektar, &turn).await;
    let next = next_of(&events).expect("the queued message runs next");
    let reply = next["reply"]["id"].as_str().unwrap().to_owned();
    let reply = finished_reply(&nektar, "chat", &reply).await;
    assert_eq!(reply["finish"], "stop", "{reply}");
    assert_eq!(reply["stats"]["reasoning"], json!({"level": "none"}));
    assert_eq!(nektar.flm.last().unwrap()["think"], false);
    all_quiet(&nektar).await;
}

#[tokio::test]
async fn a_message_queued_while_nothing_runs_is_sent_at_once_and_a_queue_is_checked() {
    let nektar = nektar().await;
    let plain = [("Content-Type", "application/json")];
    let asked = json!({"conversation": {"id": "c", "title": "Q", "created": 1, "updated": 1, "promptId": null},
                       "message": {"id": "n1", "content": "Hi", "settings": {"model": "qwen3:0.6b"}}});
    let refused = call(&nektar, "POST", "/queue", Some(asked), &plain).await;
    assert_eq!(refused.status, 403);
    let no_model = json!({"conversation": {"id": "c", "title": "Q", "created": 1, "updated": 1, "promptId": null},
                          "message": {"id": "n1", "content": "Hi", "settings": {"model": " "}}});
    let refused = call(&nektar, "POST", "/queue", Some(no_model), &PAGE).await;
    assert_eq!(refused.status, 400);
    assert_eq!(
        enqueue(&nektar, "c", "n0", Some("nowhere")).await.status,
        404
    );

    let queued = enqueue(&nektar, "c", "n1", None).await;
    assert_eq!(queued.status, 200);
    let leaf = once_begun(&nektar, "c").await;
    let reply = finished_reply(&nektar, "c", &leaf).await;
    assert_eq!(reply["parent"], "n1");
    assert_eq!(reply["finish"], "stop");
    assert_eq!(queue_of(&nektar, "c").await, json!([]));
    all_quiet(&nektar).await;
}
