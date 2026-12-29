//! A turn that can't be started leaves nothing of itself in the store: no question without its
//! reply, and no reply saved as being written that no turn writes. And one whose page went away as
//! it was started is written all the same.

use super::*;

/// The test server's database, opened beside the server.
fn database(nektar: &Nektar) -> rusqlite::Connection {
    rusqlite::Connection::open(nektar.dir.path().join("data/nektar.db")).unwrap()
}

async fn conversation(nektar: &Nektar, id: &str) -> Reply {
    let path = format!("/store/conversations/{id}");
    call(nektar, "GET", &path, None, &PAGE).await
}

#[tokio::test]
async fn a_turn_whose_reply_can_t_be_saved_saves_no_question_either() {
    let nektar = nektar().await;
    // the question can be written, and then the disk is full
    let db = database(&nektar);
    db.execute_batch(
        "CREATE TRIGGER full BEFORE INSERT ON messages WHEN NEW.role = 'assistant'
         BEGIN SELECT RAISE(ABORT, 'database or disk is full'); END",
    )
    .unwrap();
    let start = turn_request(
        "c",
        question("q1", None, "Hello"),
        "r1",
        json!({"model": "qwen3:0.6b"}),
    );
    let refused = call(&nektar, "POST", "/turns", Some(start.clone()), &PAGE).await;
    assert_eq!(refused.status, 500, "{}", refused.text());
    all_quiet(&nektar).await;
    // nothing of it is there: neither the question, nor the chat it would have begun
    let chat = conversation(&nektar, "c").await;
    assert_eq!(chat.status, 404, "{}", chat.text());

    // the store works again: the same turn starts, as one never asked for
    db.execute_batch("DROP TRIGGER full").unwrap();
    let started = call(&nektar, "POST", "/turns", Some(start), &PAGE).await;
    assert_eq!(started.status, 200, "{}", started.text());
    let reply = finished_reply(&nektar, "c", "r1").await;
    assert_eq!(reply["parent"], "q1", "{reply}");
    assert_eq!(reply["finish"], "stop", "{reply}");
    all_quiet(&nektar).await;
}

#[tokio::test]
async fn a_page_that_reads_a_turn_which_can_t_start_is_told_it_is_no_more() {
    let nektar = nektar().await;
    // the turn is listed, and waits to save its question
    let writes = nektar.server.hold_writes();
    let settings = json!({"model": "qwen3:0.6b"});
    let start = turn_request("c", question("q1", None, "Hello"), "r1", settings).to_string();
    let started = sent(
        nektar.server.addr,
        "POST",
        "/turns",
        Some(start.as_bytes()),
        &PAGE,
    )
    .await;
    let turn = eventually("the turn begins", async || {
        let turns = call(&nektar, "GET", "/turns", None, &PAGE).await.json();
        turns[0]["turn"].as_str().map(str::to_owned)
    })
    .await;
    // a page reads its events: once the head of the answer has come, the server has the turn
    let path = format!("/turns/{turn}/events");
    let (name, value) = PAGE[0];
    let reading = reqwest::Client::new()
        .get(format!("{}{path}", nektar.server.url()))
        .header(name, value);
    let events = in_time("the turn's events", reading.send()).await.unwrap();
    assert_eq!(events.status(), 200);

    database(&nektar)
        .execute_batch(
            "CREATE TRIGGER full BEFORE INSERT ON messages
             BEGIN SELECT RAISE(ABORT, 'database or disk is full'); END",
        )
        .unwrap();
    drop(writes);
    let refused = in_time("the turn is refused", answer_on(started)).await;
    assert_eq!(refused.status, 500, "{}", refused.text());

    // the events end, with none that says how the reply did, and the turn is no more
    let read = in_time("the turn's events end", events.text()).await;
    let told: Vec<String> = read.unwrap().lines().map(str::to_owned).collect();
    let nothing = |line: &String| line.is_empty() || line.starts_with(':');
    assert!(told.iter().all(nothing), "{told:?}");
    let again = call(&nektar, "GET", &path, None, &PAGE).await;
    assert_eq!(again.status, 404, "{}", again.text());
    let chat = conversation(&nektar, "c").await;
    assert_eq!(chat.status, 404, "{}", chat.text());
}

#[tokio::test]
async fn a_reply_that_can_t_end_the_shown_branch_isn_t_left_as_being_written() {
    let nektar = nektar().await;
    let settings = json!({"model": "qwen3:0.6b"});
    let first = turn_request("c", question("q1", None, "Hi"), "r1", settings.clone());
    whole_turn(&nektar, first).await;
    let written = saved_message(&nektar, "c", "r1").await;
    assert_eq!(written["finish"], "stop", "{written}");

    // a reply can be written, and then the store fails
    let db = database(&nektar);
    db.execute_batch(
        "CREATE TRIGGER full BEFORE UPDATE OF leaf_id ON conversations
         BEGIN SELECT RAISE(ABORT, 'database or disk is full'); END",
    )
    .unwrap();
    let chat = json!({"id": "c", "title": "Turns", "created": 1, "updated": 1, "promptId": null,
                      "reasoning": "low"});
    let again = json!({"conversation": chat, "kind": "again", "asked": "q1", "reply": "r2",
                       "settings": settings});
    let refused = call(&nektar, "POST", "/turns", Some(again.clone()), &PAGE).await;
    assert_eq!(refused.status, 500, "{}", refused.text());
    // written again: no second reply waits for a turn that isn't there
    assert_eq!(saved_message(&nektar, "c", "r2").await, Value::Null);

    let go_on = json!({"conversation": chat, "kind": "continue", "reply": "r1",
                       "settings": settings});
    let refused = call(&nektar, "POST", "/turns", Some(go_on), &PAGE).await;
    assert_eq!(refused.status, 500, "{}", refused.text());
    // going on: the reply is as it ended, and the chat as it was
    assert_eq!(saved_message(&nektar, "c", "r1").await, written);
    let kept = conversation(&nektar, "c").await.json();
    assert_eq!(kept["leaf"], "r1", "{kept}");
    assert_eq!(kept["reasoning"], Value::Null, "{kept}");
    all_quiet(&nektar).await;

    // the store works again: the reply is written again, and the chat shows it
    db.execute_batch("DROP TRIGGER full").unwrap();
    whole_turn(&nektar, again).await;
    let kept = conversation(&nektar, "c").await.json();
    assert_eq!(kept["leaf"], "r2", "{kept}");
    assert_eq!(kept["reasoning"], "low", "{kept}");
    assert_eq!(
        saved_message(&nektar, "c", "r2").await["finish"],
        "stop",
        "written to its end"
    );
}

#[tokio::test]
async fn a_turn_whose_skills_can_t_be_read_saves_nothing() {
    let nektar = nektar().await;
    let db = database(&nektar);
    db.execute_batch("ALTER TABLE skills RENAME TO skills_away")
        .unwrap();
    let settings = json!({"model": "qwen3:0.6b"});
    let start = turn_request("c", question("q1", None, "Hello"), "r1", settings);
    let refused = call(&nektar, "POST", "/turns", Some(start.clone()), &PAGE).await;
    assert_eq!(refused.status, 500, "{}", refused.text());
    all_quiet(&nektar).await;
    let chat = conversation(&nektar, "c").await;
    assert_eq!(chat.status, 404, "{}", chat.text());

    db.execute_batch("ALTER TABLE skills_away RENAME TO skills")
        .unwrap();
    whole_turn(&nektar, start).await;
    let reply = saved_message(&nektar, "c", "r1").await;
    assert_eq!(reply["finish"], "stop", "{reply}");
}

#[tokio::test]
async fn a_page_that_goes_away_as_its_turn_starts_leaves_the_runner_free_once_it_is_written() {
    let nektar = nektar().await;
    // the turn has the runner, and waits to save what it begins with
    let writes = nektar.server.hold_writes();
    let settings = json!({"model": "qwen3:0.6b"});
    let start = turn_request("c", question("q1", None, "Hello"), "r1", settings);
    let start = start.to_string();
    let page = sent(
        nektar.server.addr,
        "POST",
        "/turns",
        Some(start.as_bytes()),
        &PAGE,
    )
    .await;
    eventually("the turn begins", async || {
        let turns = call(&nektar, "GET", "/turns", None, &PAGE).await.json();
        found_if(turns[0]["reply"] == "r1", turns)
    })
    .await;
    drop(page);
    // a request that comes after is answered, so the server has seen the page go
    call(&nektar, "GET", "/turns", None, &PAGE).await;
    drop(writes);
    all_quiet(&nektar).await;
    let reply = saved_message(&nektar, "c", "r1").await;
    assert_eq!(reply["finish"], "stop", "{reply}");
}
