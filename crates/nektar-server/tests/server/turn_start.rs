//! A turn that can't be started leaves nothing of itself in the store: no question without its
//! reply, and no reply saved as being written that no turn writes.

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
