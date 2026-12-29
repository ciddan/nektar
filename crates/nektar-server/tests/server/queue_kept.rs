//! A queued message the store failed to start is kept: what the user wrote isn't dropped for a
//! database that was busy or a disk that was full.

use super::*;

/// The test server's database, opened beside the server.
fn database(nektar: &Nektar) -> rusqlite::Connection {
    rusqlite::Connection::open(nektar.dir.path().join("data/nektar.db")).unwrap()
}

/// The queued messages of conversation `c`, once its first is `held` or not.
async fn queue_once(nektar: &Nektar, held: bool) -> Value {
    let is = if held { "held" } else { "let go" };
    eventually(format!("the queue is {is}"), async || {
        let queue = queue_of(nektar, "c").await;
        found_if(queue[0]["held"] == held, queue)
    })
    .await
}

#[tokio::test]
async fn a_queued_message_the_store_failed_to_start_is_kept_and_held_for_the_user() {
    let nektar = nektar().await;
    // no message can be written, as when the disk is full
    let db = database(&nektar);
    db.execute_batch(
        "CREATE TRIGGER full BEFORE INSERT ON messages
         BEGIN SELECT RAISE(ABORT, 'database or disk is full'); END",
    )
    .unwrap();
    let queued = enqueue(&nektar, "c", "n1", None).await;
    assert_eq!(queued.status, 200, "{}", queued.text());

    // it is tried at once, as nothing runs, and is kept as the user wrote it
    let queue = queue_once(&nektar, true).await;
    assert_eq!(queue.as_array().unwrap().len(), 1, "{queue}");
    assert_eq!(queue[0]["id"], "n1");
    assert_eq!(queue[0]["content"], "Queued n1");
    all_quiet(&nektar).await;
    let chat = call(&nektar, "GET", "/store/conversations/c", None, &PAGE).await;
    assert_eq!(chat.json()["messages"], json!([]));

    // the store works again: the user resumes the queue, and the message is sent
    db.execute_batch("DROP TRIGGER full").unwrap();
    let branch = json!({"conversation": "c", "after": null});
    let resumed = call(&nektar, "POST", "/queue/resume", Some(branch), &PAGE).await;
    assert_eq!(resumed.status, 204, "{}", resumed.text());
    let leaf = once_begun(&nektar, "c").await;
    let reply = finished_reply(&nektar, "c", &leaf).await;
    assert_eq!(reply["parent"], "n1", "{reply}");
    assert_eq!(reply["finish"], "stop", "{reply}");
    assert_eq!(queue_of(&nektar, "c").await, json!([]));
    all_quiet(&nektar).await;
}

#[tokio::test]
async fn a_message_let_go_while_a_note_goes_in_is_sent_once_it_is_in() {
    let (nektar, _runpod) = nektar_to_rent().await;
    let start = turn_request(
        "c",
        question("q1", None, "Hello"),
        "r1",
        json!({"model": "qwen3:0.6b"}),
    );
    whole_turn(&nektar, start).await;
    // a message is held, as it couldn't be sent
    let db = database(&nektar);
    db.execute_batch(
        "CREATE TRIGGER full BEFORE INSERT ON messages
         BEGIN SELECT RAISE(ABORT, 'database or disk is full'); END",
    )
    .unwrap();
    let queued = enqueue(&nektar, "c", "n1", Some("r1")).await;
    assert_eq!(queued.status, 200, "{}", queued.text());
    queue_once(&nektar, true).await;
    all_quiet(&nektar).await;
    db.execute_batch("DROP TRIGGER full").unwrap();

    // a note takes the runner, with no reply to follow, and waits to be saved
    let writes = nektar.server.hold_writes();
    training_note_waits(&db, "c", "r1");
    // (the account's pods are looked at, and with them what there is to tell)
    call(&nektar, "GET", "/runpod/account", None, &PAGE).await;
    eventually("the note has the runner", async || {
        let turns = call(&nektar, "GET", "/turns", None, &PAGE).await.json();
        found_if(turns[0]["kind"] == "event", turns)
    })
    .await;
    // the message is let go meanwhile, as `/queue/resume` does, which sends nothing while a turn
    // runs
    db.execute_batch("UPDATE queued SET held = 0").unwrap();
    drop(writes);

    let messages = messages_when(&nektar, "c", 5).await;
    let of = |what: &str| {
        messages
            .iter()
            .find(|m| m["event"] == what || m["id"] == what)
    };
    assert_eq!(of("training").unwrap()["content"], "A note", "{messages:?}");
    let reply = messages.iter().find(|m| m["parent"] == "n1").unwrap();
    assert_eq!(reply["finish"], "stop", "{messages:?}");
    assert_eq!(queue_of(&nektar, "c").await, json!([]));
    all_quiet(&nektar).await;
}

#[tokio::test]
async fn a_queued_message_that_can_never_be_sent_is_still_dropped() {
    let nektar = nektar().await;
    nektar.flm.set_delay(Duration::ZERO);
    let held = nektar.flm.hold_answer(1);
    // a turn runs, so the message waits
    let turn = start_turn(&nektar, "c", "q1", "r1").await;
    let queued = enqueue(&nektar, "c", "n1", Some("r1")).await;
    assert_eq!(queued.status, 200, "{}", queued.text());
    // its settings are no longer ones a turn can be written with
    database(&nektar)
        .execute(
            "UPDATE queued SET body = json_set(body, '$.settings.model', ' ') WHERE id = 'n1'",
            [],
        )
        .unwrap();
    drop(held);
    followed(&nektar, &turn).await;
    all_quiet(&nektar).await;
    assert_eq!(queue_of(&nektar, "c").await, json!([]));
}

/// Settings kept in a shape that can't be read don't stand in the way of the rest of the queue.
#[tokio::test]
async fn a_queued_message_with_settings_not_known_is_listed_and_dropped() {
    let nektar = nektar().await;
    nektar.flm.set_delay(Duration::ZERO);
    let held = nektar.flm.hold_answer(1);
    let turn = start_turn(&nektar, "c", "q1", "r1").await;
    let queued = enqueue(&nektar, "c", "n1", Some("r1")).await;
    assert_eq!(queued.status, 200, "{}", queued.text());
    database(&nektar)
        .execute(
            "UPDATE queued SET body = json_set(body, '$.settings', 'odd') WHERE id = 'n1'",
            [],
        )
        .unwrap();
    let queue = queue_of(&nektar, "c").await;
    assert_eq!(queue[0]["id"], "n1", "{queue}");
    drop(held);
    followed(&nektar, &turn).await;
    all_quiet(&nektar).await;
    assert_eq!(queue_of(&nektar, "c").await, json!([]));

    let mut odd = json!({
        "conversation": {"id": "c", "title": "Queue", "created": 1, "updated": 1, "promptId": null},
        "message": {"id": "n2", "content": "Hi", "settings": {"model": 3}},
    });
    let refused = call(&nektar, "POST", "/queue", Some(odd.clone()), &PAGE).await;
    assert_eq!(refused.status, 400);
    assert_eq!(refused.json()["error"], "Invalid settings.");
    odd["message"]["settings"] = json!({"model": " "});
    let refused = call(&nektar, "POST", "/queue", Some(odd), &PAGE).await;
    assert_eq!(refused.json()["error"], "Choose a model first.");
}

#[tokio::test]
async fn a_queued_message_whose_turn_can_t_be_read_is_kept_and_not_half_sent() {
    let nektar = nektar().await;
    let db = database(&nektar);
    db.execute_batch("ALTER TABLE skills RENAME TO skills_away")
        .unwrap();
    let queued = enqueue(&nektar, "c", "n1", None).await;
    assert_eq!(queued.status, 200, "{}", queued.text());
    let queue = queue_once(&nektar, true).await;
    assert_eq!(queue[0]["id"], "n1", "{queue}");
    all_quiet(&nektar).await;
    let chat = call(&nektar, "GET", "/store/conversations/c", None, &PAGE).await;
    assert_eq!(chat.json()["messages"], json!([]));
}
