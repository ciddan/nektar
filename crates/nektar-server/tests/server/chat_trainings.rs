//! LoRAs trained from a chat: asked for by the model, approved by the user, and told of when done.

use super::*;

async fn trained_notes(nektar: &Nektar, after: &Value) -> Value {
    let path = format!("/trainings/notes?after={after}");
    call(nektar, "GET", &path, None, &PAGE).await.json()
}

#[tokio::test]
async fn a_chat_s_training_waits_for_the_user_and_the_model_prints_how_to_connect() {
    let dir = tempfile::tempdir().unwrap();
    let (nektar, runpod) = nektar_that_trains(dir.path()).await;
    let since = trained_notes(&nektar, &json!(0)).await["after"].clone();
    let step = chat_asks_to_train(&nektar, "chat", &["mira"], 1000).await;
    assert_eq!(
        (&step["kind"], &step["action"], &step["state"]),
        (&json!("training"), &json!("train"), &json!("ok")),
        "{step}"
    );
    let job = &step["jobs"][0];
    assert_eq!(
        (
            &job["name"],
            &job["steps"],
            &job["pictures"],
            &job["excluded"]
        ),
        (&json!("mira"), &json!(1000), &json!(2), &json!(1))
    );
    let told = tool_answers(&nektar).remove(0);
    assert!(told.contains("wait for the user's approval"), "{told}");
    let asked = training_is(&nektar, "mira", "asked").await;
    assert_eq!(asked["ask"], step["ask"]);
    left_alone(&runpod).await;
    assert_eq!(runpod.requests(), Vec::<String>::new(), "nothing is rented");

    // only the page approves
    let path = format!("/trainings/asks/{}/approve", step["ask"].as_str().unwrap());
    let json_type = [("Content-Type", "application/json")];
    let refused = call(
        &nektar,
        "POST",
        &path,
        Some(json!({"rent": approval()})),
        &json_type,
    )
    .await;
    assert_eq!(refused.status, 403);
    // there is no pod to join
    let refused = approve_ask(&nektar, &step, json!({})).await;
    assert_eq!(refused.status, 409, "{}", refused.text());
    let approved = approve_ask(&nektar, &step, json!({"rent": approval()})).await;
    assert_eq!(approved.status, 200, "{}", approved.text());

    // the note, and the model's answer to it
    let messages = messages_when(&nektar, "chat", 4).await;
    let rental = rental_when(&nektar, "up", |r| r["pods"][0]["toolkit"].is_object()).await;
    let toolkit = &rental["pods"][0]["toolkit"];
    let note = &messages[2];
    assert_eq!(
        (&note["event"], &note["what"], &note["about"]),
        (&json!("training"), &json!("up"), &json!("chat-r"))
    );
    assert_eq!(&note["toolkit"], toolkit);
    let text = note["content"].as_str().unwrap();
    for part in ["address", "password"] {
        assert!(text.contains(toolkit[part].as_str().unwrap()), "{text}");
    }
    assert_eq!(messages[3]["parent"], note["id"]);
    let sent = last_with_tools(&nektar);
    let last = sent["messages"].as_array().unwrap().last().unwrap().clone();
    assert!(
        last["content"]
            .as_str()
            .unwrap()
            .contains(toolkit["password"].as_str().unwrap()),
        "the model reads it: {last}"
    );

    // the pages open then are told of it, once
    let came = trained_notes(&nektar, &since).await;
    assert_eq!(came["notes"].as_array().unwrap().len(), 1);
    assert_eq!(came["notes"][0]["note"]["id"], note["id"]);
    assert_eq!(came["notes"][0]["reply"]["id"], messages[3]["id"]);
    assert_eq!(
        trained_notes(&nektar, &came["after"]).await["notes"],
        json!([])
    );

    // done: a note, which no one answers
    training_is(&nektar, "mira", "training").await;
    runpod.set_job("mira", |job| job.status = "completed".to_owned());
    let messages = messages_when(&nektar, "chat", 5).await;
    assert_eq!(messages[4]["what"], "done");
    let text = messages[4]["content"].as_str().unwrap();
    assert!(
        text.contains("mira is done") && text.contains("of steps 250, 500, 750, 1000."),
        "{text}"
    );

    // which its card shows, by the training
    let trained = training_is(&nektar, "mira", "done").await;
    assert_eq!(messages[4]["training"], trained["id"]);
    all_here(&nektar, "mira").await;

    // the model ends the pod when the user asks for it
    nektar.flm.call_tool("stop_training", json!({"pod": true}));
    let last = messages[4]["id"].as_str().unwrap();
    let start = turn_request(
        "chat",
        question("q2", Some(last), "End the pod"),
        "r2",
        json!({"model": "qwen3:0.6b"}),
    );
    whole_turn(&nektar, start).await;
    let told = tool_answers(&nektar).pop().unwrap();
    assert!(told.starts_with("The pod ends once"), "{told}");
    // and the question said what the user did since the first reply
    let sent = last_with_tools(&nektar)["messages"].to_string();
    assert!(
        sent.contains("since your last answer, the user approved training mira"),
        "{sent}"
    );

    when_over(&nektar).await;
    assert!(runpod.pods().is_empty());
    let messages = messages_when(&nektar, "chat", 8).await;
    assert_eq!(messages[7]["what"], "over");
    assert_eq!(messages[7]["state"], "stopped", "nothing is lost");
}

#[tokio::test]
async fn more_trainings_join_the_pod_until_they_would_cost_more_than_approved() {
    let dir = tempfile::tempdir().unwrap();
    let (nektar, runpod) = nektar_that_trains(dir.path()).await;
    let first = chat_asks_to_train(&nektar, "one", &["mira"], 1000).await;
    assert_eq!(
        approve_ask(&nektar, &first, json!({"rent": approval()}))
            .await
            .status,
        200
    );
    messages_when(&nektar, "one", 4).await;
    training_is(&nektar, "mira", "training").await;

    // another chat's: no approval, and its answer says how to connect, so no note does
    let second = chat_asks_to_train(&nektar, "two", &["nova"], 1000).await;
    assert_eq!(second["joined"], true, "{second}");
    let password = when_ready(&nektar).await["pods"][0]["toolkit"]["password"].clone();
    let told = tool_answers(&nektar).pop().unwrap();
    assert!(told.contains(password.as_str().unwrap()), "{told}");
    training_is(&nektar, "nova", "queued").await;
    a_few_looks(&runpod).await;
    assert_eq!(all_messages(&nektar, "two").await.len(), 2);

    // at 12 s a step, with 7.4 hours to $20: 5000 more take 16
    runpod.set_job("mira", |job| job.step = 1);
    training_when(&nektar, "mira", "begun", |t| t["step"] == 1).await;
    pass_time_there(&nektar, &runpod, 20 * MINUTE).await;
    runpod.set_job("mira", |job| job.step = 101);
    training_when(&nektar, "mira", "further", |t| t["step"] == 101).await;
    let third = chat_asks_to_train(&nektar, "three", &["orla"], 5000).await;
    assert_eq!(third["joined"], Value::Null, "{third}");
    let told = tool_answers(&nektar).pop().unwrap();
    assert!(told.contains("more than its cap of $20"), "{told}");
    training_is(&nektar, "orla", "asked").await;
    // the user takes it all the same, without more money: the chats are asked
    assert_eq!(approve_ask(&nektar, &third, json!({})).await.status, 200);
    training_is(&nektar, "orla", "queued").await;
    for chat in ["one", "two", "three"] {
        let asks = async || {
            let messages = all_messages(&nektar, chat).await;
            messages.iter().filter(|m| m["what"] == "cap").count()
        };
        let what = format!("{chat} is asked about the cap");
        eventually(what, async || asks().await > 0).await;
        assert_eq!(asks().await, 1, "{chat}");
    }

    let rental = when_ready(&nektar).await;
    let cap = format!("/runpod/pods/{}/cap", rental["id"].as_str().unwrap());
    let raise = async |usd: u32| {
        let new = Some(json!({"cap_usd": usd}));
        call(&nektar, "POST", &cap, new, &CHANGE).await
    };
    assert_eq!(raise(10).await.status, 409, "it only goes up");
    assert_eq!(raise(2000).await.status, 400);
    assert_eq!(raise(80).await.json()["cap_usd"], 80);
    a_few_looks(&runpod).await;
    let messages = all_messages(&nektar, "one").await;
    let asks = messages.iter().filter(|m| m["what"] == "cap").count();
    assert_eq!(asks, 1, "all fits now");
}

#[tokio::test]
async fn a_note_of_a_training_comes_once_its_chat_can_be_read_again() {
    let dir = tempfile::tempdir().unwrap();
    let (nektar, runpod) = nektar_that_trains(dir.path()).await;
    let step = chat_asks_to_train(&nektar, "chat", &["mira"], 1000).await;
    let approved = approve_ask(&nektar, &step, json!({"rent": approval()})).await;
    assert_eq!(approved.status, 200, "{}", approved.text());
    messages_when(&nektar, "chat", 4).await;
    all_quiet(&nektar).await;
    training_is(&nektar, "mira", "training").await;

    let data = nektar.dir.path().join("data/nektar.db");
    let db = rusqlite::Connection::open(data).unwrap();
    db.execute_batch("ALTER TABLE messages RENAME TO messages_away")
        .unwrap();
    runpod.set_job("mira", |job| job.status = "completed".to_owned());
    training_is(&nektar, "mira", "done").await;
    a_few_looks(&runpod).await;
    db.execute_batch("ALTER TABLE messages_away RENAME TO messages")
        .unwrap();
    let messages = messages_when(&nektar, "chat", 5).await;
    assert_eq!(messages[4]["what"], "done", "{messages:?}");
}

#[tokio::test]
async fn a_chat_whose_note_of_a_training_fails_holds_up_no_other_chat_s() {
    let dir = tempfile::tempdir().unwrap();
    let (nektar, runpod) = nektar_that_trains(dir.path()).await;
    let step = chat_asks_to_train(&nektar, "one", &["mira"], 1000).await;
    let approved = approve_ask(&nektar, &step, json!({"rent": approval()})).await;
    assert_eq!(approved.status, 200, "{}", approved.text());
    messages_when(&nektar, "one", 4).await;
    training_is(&nektar, "mira", "training").await;
    let joined = chat_asks_to_train(&nektar, "two", &["nova"], 1000).await;
    assert_eq!(joined["joined"], true, "{joined}");
    all_quiet(&nektar).await;

    let data = nektar.dir.path().join("data/nektar.db");
    let db = rusqlite::Connection::open(data).unwrap();
    db.execute_batch(
        "CREATE TRIGGER full BEFORE INSERT ON messages WHEN NEW.conversation_id = 'one'
         BEGIN SELECT RAISE(ABORT, 'database or disk is full'); END",
    )
    .unwrap();
    for name in ["mira", "nova"] {
        training_is(&nektar, name, "training").await;
        runpod.set_job(name, |job| job.status = "completed".to_owned());
        training_is(&nektar, name, "done").await;
    }
    let messages = messages_when(&nektar, "two", 3).await;
    assert_eq!(messages[2]["what"], "done", "{messages:?}");
    assert_eq!(all_messages(&nektar, "one").await.len(), 4);

    db.execute_batch("DROP TRIGGER full").unwrap();
    let messages = messages_when(&nektar, "one", 5).await;
    assert_eq!(messages[4]["what"], "done", "{messages:?}");
}

#[tokio::test]
async fn a_reply_stopped_before_it_says_how_to_connect_leaves_that_to_the_note() {
    let dir = tempfile::tempdir().unwrap();
    let (nektar, _runpod) = nektar_that_trains(dir.path()).await;
    let first = chat_asks_to_train(&nektar, "one", &["mira"], 1000).await;
    let approved = approve_ask(&nektar, &first, json!({"rent": approval()})).await;
    assert_eq!(approved.status, 200, "{}", approved.text());
    messages_when(&nektar, "one", 4).await;

    // the model has the pod's address, and the user stops it before it says a word
    nektar.flm.set_delay(Duration::ZERO);
    let held = nektar.flm.hold_answer(1);
    let start = request_to_train(&nektar, "two", "Train this, slow", &["nova"], 1000).await;
    let started = call(&nektar, "POST", "/turns", Some(start), &PAGE).await;
    let turn = started.json()["turn"].as_str().unwrap().to_owned();
    let asked = |reply: &Value| reply["steps"][0]["joined"] == true;
    once_saved(&nektar, "two", "two-r", asked).await;
    let stopped = call(&nektar, "POST", &format!("/turns/{turn}/stop"), None, &PAGE).await;
    assert_eq!(stopped.status, 204);
    let stopped = finished_reply(&nektar, "two", "two-r").await;
    drop(held);
    assert_eq!(stopped["finish"], "aborted");

    let messages = messages_when(&nektar, "two", 4).await;
    let password = when_ready(&nektar).await["pods"][0]["toolkit"]["password"].clone();
    assert_eq!(messages[2]["what"], "up");
    let text = messages[2]["content"].as_str().unwrap();
    assert!(text.contains(password.as_str().unwrap()), "{text}");
}

#[tokio::test]
async fn a_pod_that_takes_a_slow_one_s_place_is_told_with_its_own_password() {
    let dir = tempfile::tempdir().unwrap();
    let (nektar, runpod) = nektar_that_trains(dir.path()).await;
    runpod.downloaded(1_000_000_000, false);
    let step = chat_asks_to_train(&nektar, "chat", &["mira"], 1000).await;
    approve_ask(&nektar, &step, json!({"rent": approval()})).await;
    let first = messages_when(&nektar, "chat", 4).await[2].clone();
    nektar.server.pass_time(10 * MINUTE);
    let second = messages_when(&nektar, "chat", 6).await[4].clone();
    assert_eq!(second["what"], "up");
    assert_ne!(second["toolkit"]["password"], first["toolkit"]["password"]);
    let text = second["content"].as_str().unwrap();
    assert!(
        text.contains("takes the place of a pod that was too slow"),
        "{text}"
    );
}

#[tokio::test]
async fn a_failed_training_is_explained_by_the_model_which_starts_nothing_by_itself() {
    let dir = tempfile::tempdir().unwrap();
    let (nektar, runpod) = nektar_that_trains(dir.path()).await;
    let step = chat_asks_to_train(&nektar, "chat", &["mira", "nova"], 1000).await;
    approve_ask(&nektar, &step, json!({"rent": approval()})).await;
    messages_when(&nektar, "chat", 4).await;
    training_is(&nektar, "mira", "training").await;
    nektar.flm.call_tool(
        "train_loras",
        json!({"jobs": [{"dataset": "/work/in/mira.zip"}]}),
    );
    runpod.set_job("mira", |job| {
        job.status = "error".to_owned();
        job.info = "No such file".to_owned();
        job.log = "Loading\n```\nNo such file".to_owned();
    });
    let messages = messages_when(&nektar, "chat", 6).await;
    let note = &messages[4];
    assert_eq!(
        (&note["what"], &note["state"], &note["why"]),
        (&json!("failed"), &json!("err"), &json!("No such file"))
    );
    let text = note["content"].as_str().unwrap();
    assert!(text.contains("Loading\n'''\nNo such file"), "{text}");
    let refused = &messages[5]["steps"][0];
    assert_eq!(refused["state"], "err", "{refused}");
    let all = call(&nektar, "GET", "/trainings", None, &PAGE).await.json();
    assert_eq!(all.as_array().unwrap().len(), 2, "{all}");
}

#[tokio::test]
async fn trainings_a_user_does_not_approve_are_over_and_wrong_ones_are_not_asked_for() {
    let dir = tempfile::tempdir().unwrap();
    let (nektar, runpod) = nektar_that_trains(dir.path()).await;
    let step = chat_asks_to_train(&nektar, "chat", &["mira"], 1000).await;
    let path = format!("/trainings/asks/{}/reject", step["ask"].as_str().unwrap());
    let rejected = call(&nektar, "POST", &path, Some(json!({})), &CHANGE).await;
    assert_eq!(rejected.status, 200, "{}", rejected.text());
    let over = training_is(&nektar, "mira", "stopped").await;
    assert_eq!(over["why"], "You didn't approve it.");
    let late = approve_ask(&nektar, &step, json!({"rent": approval()})).await;
    assert_eq!(late.status, 409, "it is settled");

    nektar.flm.call_tool(
        "train_loras",
        json!({"jobs": [{"dataset": "/work/out/nova.zip"}]}),
    );
    nektar.flm.call_tool(
        "train_loras",
        json!({"jobs": [{"dataset": "/work/in/mira.zip"}], "overrides": {"train.stepz": 5}}),
    );
    nektar.flm.call_tool("training_status", json!({}));
    let mut asked = question("q2", Some("chat-r"), "Try another");
    // after the user said no, as a page has it
    asked["created"] = json!(over["ended"].as_i64().unwrap() + 1);
    let start = turn_request("chat", asked, "r2", json!({"model": "qwen3:0.6b"}));
    whole_turn(&nektar, start).await;
    let told = tool_answers(&nektar);
    let [_, missing, wrong, status] = &told[..] else {
        panic!("{told:?}");
    };
    assert!(
        missing.starts_with("Error: there is no /work/out/nova.zip"),
        "{missing}"
    );
    assert!(
        wrong.contains("nothing was asked for") && wrong.contains("stepz"),
        "{wrong}"
    );
    assert!(status.starts_with("No pod has been rented."), "{status}");
    assert!(
        status.contains("mira was stopped: You didn't approve it."),
        "{status}"
    );
    let sent = last_with_tools(&nektar)["messages"].to_string();
    assert!(
        sent.contains("the user didn't approve training mira"),
        "{sent}"
    );
    assert_eq!(runpod.requests(), Vec::<String>::new());
    assert_eq!(
        all_messages(&nektar, "chat").await.len(),
        4,
        "no notes of it"
    );
}

#[tokio::test]
async fn a_chat_may_train_only_with_runpod_set_up_and_switched_on() {
    let dir = tempfile::tempdir().unwrap();
    let (nektar, _runpod) = nektar_that_trains(dir.path()).await;
    let offered = async |chat: &str| {
        let start = turn_request(
            chat,
            question(&format!("{chat}-q"), None, "Hello"),
            &format!("{chat}-r"),
            json!({"model": "qwen3:0.6b"}),
        );
        whole_turn(&nektar, start).await;
        last_with_tools(&nektar)["tools"]
            .to_string()
            .contains("train_loras")
    };
    assert!(offered("one").await);
    let settings = json!({"template": RUNPOD_TEMPLATE, "in_chats": false});
    let saved = call(&nektar, "POST", "/runpod/settings", Some(settings), &CHANGE).await;
    assert_eq!(saved.json()["settings"]["in_chats"], false);
    assert!(!offered("two").await);
    let settings = json!({"template": null, "in_chats": true});
    call(&nektar, "POST", "/runpod/settings", Some(settings), &CHANGE).await;
    assert!(!offered("three").await);
}
