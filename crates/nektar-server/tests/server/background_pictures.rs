//! Pictures made in the background: the job, the note once it is done, and Nektar's look.

use super::*;

// Pictures made in the background, ComfyUI sharing the GPU side by side (the stand-in's config
// doesn't hand it over): the call answers at once, a job follows ComfyUI, and a note says when
// the pictures are done, with Nektar's look at them for a model that reads pictures.

#[tokio::test]
async fn a_picture_made_in_the_background_comes_with_a_note_and_nektar_s_look() {
    let (nektar, comfy) = nektar_with_workflow().await;
    nektar
        .flm
        .call_tool("use_skill", json!({"name": "Portraits"}));
    nektar.flm.call_tool(
        "generate_image",
        json!({"skill": "Portraits", "file": "portrait.json", "slots": {"prompt": "a fox"}}),
    );
    let start = turn_request(
        "chat",
        question("q1", None, "A fox, please"),
        "r1",
        json!({"model": "qwen3.6-hauhau:35b-a3b", "web": false}),
    );
    whole_turn(&nektar, start).await;
    // the call answered at once: the model is told it's queued, to finish this reply without
    // them, and that they come later in a message of Nektar's own
    let queued = tool_answers(&nektar)[1].clone();
    assert!(
        queued.starts_with("Queued: ComfyUI is making the pictures"),
        "{queued}"
    );
    assert!(
        queued.contains("Finish it now without describing them"),
        "{queued}"
    );
    assert!(queued.contains("in a message of its own"), "{queued}");

    // the question, the reply, the note, and the look
    let messages = messages_when(&nektar, "chat", 4).await;
    let reply = &messages[1];
    let step = &reply["steps"][0];
    assert_eq!(
        (&step["state"], &step["background"]),
        (&json!("ok"), &json!(true)),
        "{step}"
    );
    assert_eq!(step["waited"], Value::Null);
    let hash = reply["files"][0]["hash"].as_str().unwrap();
    assert_eq!(step["pictures"], json!([hash]));
    assert_eq!(comfy.state.lock().unwrap().prompts.len(), 1);

    let note = &messages[2];
    assert_eq!(
        (
            &note["role"],
            &note["parent"],
            &note["event"],
            &note["about"]
        ),
        (
            &json!("user"),
            &json!("r1"),
            &json!("picture"),
            &json!("r1")
        )
    );
    assert_eq!(note["images"], json!([hash]));
    let said = note["content"].as_str().unwrap();
    assert!(
        said.starts_with("(Nektar: the picture you queued with portrait.json is done"),
        "{said}"
    );
    let look = &messages[3];
    assert_eq!(
        (&look["role"], &look["parent"], &look["finish"]),
        (&json!("assistant"), &note["id"], &json!("stop"))
    );

    // the look was sent the picture with the note, and the earlier call as it was answered
    let sent = last_with_tools(&nektar);
    let sent_messages = sent["messages"].as_array().unwrap();
    let last = sent_messages.last().unwrap();
    assert_eq!(last["role"], "user");
    assert!(
        last["content"][0]["text"]
            .as_str()
            .unwrap()
            .starts_with("(Nektar: the picture"),
        "{last}"
    );
    assert!(
        last["content"][1]["image_url"]["url"]
            .as_str()
            .unwrap()
            .starts_with("data:image/png;base64,")
    );
    let answers = tool_answers(&nektar);
    assert!(answers.iter().any(|a| a == &queued), "{answers:?}");

    // the conversation is unread until a page shows it
    let listed = call(&nektar, "GET", "/store/conversations", None, &PAGE)
        .await
        .json();
    assert_eq!(listed[0]["unread"], true, "{listed}");
    let read = call(
        &nektar,
        "POST",
        "/store/conversations/chat/read",
        None,
        &PAGE,
    )
    .await;
    assert_eq!(read.status, 204);
    let listed = call(&nektar, "GET", "/store/conversations", None, &PAGE)
        .await
        .json();
    assert_eq!(listed[0]["unread"], false);
    assert!(jobs_in(&nektar, "chat").await.is_empty());
}

#[tokio::test]
async fn a_model_that_can_t_see_pictures_gets_the_note_alone_before_the_next_question() {
    let (nektar, _comfy) = nektar_with_workflow().await;
    nektar
        .flm
        .call_tool("use_skill", json!({"name": "Portraits"}));
    nektar.flm.call_tool(
        "generate_image",
        json!({"skill": "Portraits", "file": "portrait.json"}),
    );
    let settings = json!({"model": "qwen3:0.6b", "web": false});
    whole_turn(
        &nektar,
        turn_request(
            "chat",
            question("q1", None, "A fox"),
            "r1",
            settings.clone(),
        ),
    )
    .await;
    let messages = messages_when(&nektar, "chat", 3).await;
    let note = &messages[2];
    assert_eq!(
        (&note["parent"], &note["event"]),
        (&json!("r1"), &json!("picture"))
    );
    // no look: the note is the shown branch's end
    let detail = call(&nektar, "GET", "/store/conversations/chat", None, &PAGE)
        .await
        .json();
    assert_eq!(detail["leaf"], note["id"]);

    // the next question follows it, and the model reads them as one
    let next = question("q2", note["id"].as_str(), "Thanks!");
    whole_turn(&nektar, turn_request("chat", next, "r2", settings)).await;
    let sent = nektar.flm.requests().pop().unwrap();
    let last = sent["messages"].as_array().unwrap().last().unwrap().clone();
    let text = last["content"].as_str().unwrap();
    assert!(
        text.starts_with("(Nektar: the picture you queued"),
        "{text}"
    );
    assert!(text.ends_with("\n\nThanks!"), "{text}");
}

#[tokio::test]
async fn a_note_the_store_failed_to_keep_comes_after_the_next_reply() {
    let (nektar, _comfy) = nektar_with_workflow().await;
    let data = nektar.dir.path().join("data/nektar.db");
    let db = rusqlite::Connection::open(data).unwrap();
    db.execute_batch(
        "CREATE TRIGGER full BEFORE INSERT ON messages
         WHEN NEW.role = 'user' AND NEW.id <> 'q1' AND NEW.id <> 'q2'
         BEGIN SELECT RAISE(ABORT, 'database or disk is full'); END",
    )
    .unwrap();
    nektar
        .flm
        .call_tool("use_skill", json!({"name": "Portraits"}));
    nektar.flm.call_tool(
        "generate_image",
        json!({"skill": "Portraits", "file": "portrait.json"}),
    );
    let settings = json!({"model": "qwen3:0.6b", "web": false});
    let start = turn_request(
        "chat",
        question("q1", None, "A fox"),
        "r1",
        settings.clone(),
    );
    whole_turn(&nektar, start).await;
    let made = |reply: &Value| reply["steps"][0]["state"] == "ok";
    once_saved(&nektar, "chat", "r1", made).await;
    all_quiet(&nektar).await;

    db.execute_batch("DROP TRIGGER full").unwrap();
    let next = question("q2", Some("r1"), "And now?");
    whole_turn(&nektar, turn_request("chat", next, "r2", settings)).await;
    let messages = messages_when(&nektar, "chat", 5).await;
    let note = messages.iter().find(|m| m["event"] == "picture");
    assert_eq!(note.unwrap()["about"], "r1", "{messages:?}");
}

#[tokio::test]
async fn a_chat_whose_note_fails_holds_up_no_other_chat_s() {
    let (nektar, _comfy) = nektar_with_workflow().await;
    let data = nektar.dir.path().join("data/nektar.db");
    let db = rusqlite::Connection::open(data).unwrap();
    db.execute_batch(
        "CREATE TRIGGER full BEFORE INSERT ON messages
         WHEN NEW.conversation_id = 'one' AND json_extract(NEW.body, '$.event') = 'picture'
         BEGIN SELECT RAISE(ABORT, 'database or disk is full'); END",
    )
    .unwrap();
    // Each is queued, and sent when the runner is free: a note being tried again may have it.
    let asks_for_a_picture = async |chat: &str| {
        nektar
            .flm
            .call_tool("use_skill", json!({"name": "Portraits"}));
        nektar.flm.call_tool(
            "generate_image",
            json!({"skill": "Portraits", "file": "portrait.json"}),
        );
        let queued = enqueue(&nektar, chat, &format!("{chat}-q"), None).await;
        assert_eq!(queued.status, 200, "{}", queued.text());
    };
    asks_for_a_picture("one").await;
    eventually("the first chat's note waits", async || {
        let jobs = jobs_in(&nektar, "one").await;
        let landed = jobs.first().is_some_and(|job| job["landed"] == true);
        found_if(landed, format!("{jobs:?}"))
    })
    .await;

    let leaf = once_begun(&nektar, "one").await;
    training_note_waits(&db, "one", &leaf);

    asks_for_a_picture("two").await;
    let messages = messages_when(&nektar, "two", 3).await;
    assert_eq!(messages[2]["event"], "picture", "{messages:?}");
    assert_eq!(all_messages(&nektar, "one").await.len(), 2);

    // the first chat's come as the next turn ends, a training's after the picture's before it
    db.execute_batch("DROP TRIGGER full").unwrap();
    let queued = enqueue(&nektar, "three", "q", None).await;
    assert_eq!(queued.status, 200, "{}", queued.text());
    let messages = messages_when(&nektar, "one", 4).await;
    let notes = [&messages[2]["event"], &messages[3]["event"]];
    assert_eq!(notes, ["picture", "training"], "{messages:?}");
}

#[tokio::test]
async fn the_note_goes_on_the_branch_the_picture_was_asked_on() {
    let (nektar, comfy) = nektar_with_workflow().await;
    comfy.state.lock().unwrap().hold = true;
    nektar
        .flm
        .call_tool("use_skill", json!({"name": "Portraits"}));
    nektar.flm.call_tool(
        "generate_image",
        json!({"skill": "Portraits", "file": "portrait.json"}),
    );
    let settings = json!({"model": "qwen3:0.6b", "web": false});
    whole_turn(
        &nektar,
        turn_request(
            "chat",
            question("q1", None, "A fox"),
            "r1",
            settings.clone(),
        ),
    )
    .await;
    assert_eq!(jobs_in(&nektar, "chat").await.len(), 1);
    // the chat goes on meanwhile, and then the user writes the first question again
    whole_turn(
        &nektar,
        turn_request(
            "chat",
            question("q2", Some("r1"), "And?"),
            "r2",
            settings.clone(),
        ),
    )
    .await;
    whole_turn(
        &nektar,
        turn_request("chat", question("q1b", None, "A hen"), "r1b", settings),
    )
    .await;

    comfy.state.lock().unwrap().hold = false;
    let messages = messages_when(&nektar, "chat", 7).await;
    let note = messages.iter().find(|m| m["event"] == "picture").unwrap();
    assert_eq!(note["parent"], "r2");
    // the branch shown stays the one the user went to
    let detail = call(&nektar, "GET", "/store/conversations/chat", None, &PAGE)
        .await
        .json();
    assert_eq!(detail["leaf"], "r1b");
    assert_eq!(detail["unread"], true);
}

#[tokio::test]
async fn a_picture_made_in_the_background_can_be_stopped() {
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
    let jobs = jobs_in(&nektar, "chat").await;
    let job = jobs[0]["job"].as_str().unwrap();
    assert_eq!(
        (&jobs[0]["reply"], &jobs[0]["at"]),
        (&json!("r1"), &json!(0))
    );
    let stopped = call(&nektar, "POST", &format!("/jobs/{job}/stop"), None, &PAGE).await;
    assert_eq!(stopped.status, 204);

    // stopped, with a note and no look
    let messages = messages_when(&nektar, "chat", 3).await;
    assert_eq!(messages[1]["steps"][0]["state"], "stopped");
    assert_eq!(messages[2]["state"], "stopped");
    assert_eq!(
        comfy.state.lock().unwrap().deleted,
        [json!({"delete": ["job-1"]})]
    );
    // the job's events end with the note
    let events = call(&nektar, "GET", &format!("/jobs/{job}/events"), None, &PAGE).await;
    let events: Vec<Value> = turn_events(&events).into_iter().map(|(_, e)| e).collect();
    let end = events.last().unwrap();
    assert_eq!(
        (&end["type"], &end["note"]["id"]),
        (&json!("end"), &messages[2]["id"])
    );
    assert!(end.get("turn").is_none());
}

#[tokio::test]
async fn the_look_waits_for_the_reply_being_written_and_can_be_skipped() {
    let (nektar, comfy) = nektar_with_workflow().await;
    comfy.state.lock().unwrap().hold = true;
    nektar
        .flm
        .call_tool("use_skill", json!({"name": "Portraits"}));
    nektar.flm.call_tool(
        "generate_image",
        json!({"skill": "Portraits", "file": "portrait.json"}),
    );
    let settings = json!({"model": "qwen3.6-hauhau:35b-a3b", "web": false});
    whole_turn(
        &nektar,
        turn_request(
            "chat",
            question("q1", None, "A fox"),
            "r1",
            settings.clone(),
        ),
    )
    .await;
    let job = jobs_in(&nektar, "chat").await[0]["job"]
        .as_str()
        .unwrap()
        .to_owned();
    // a slow reply in another chat holds the runner while the picture lands
    nektar.flm.set_delay(Duration::ZERO);
    let held = nektar.flm.hold_answer(1);
    let other = call(
        &nektar,
        "POST",
        "/turns",
        Some(turn_request(
            "other",
            question("o1", None, "Hi, slowly"),
            "or1",
            settings,
        )),
        &PAGE,
    )
    .await;
    let other = other.json()["turn"].as_str().unwrap().to_owned();
    comfy.state.lock().unwrap().hold = false;
    let waiting = eventually("the picture lands", async || {
        let job = jobs_in(&nektar, "chat").await.remove(0);
        found_if(job["landed"] == true, job)
    })
    .await;
    assert_eq!(
        (&waiting["landed"], &waiting["look"]),
        (&json!(true), &json!(true))
    );
    assert_eq!(
        all_messages(&nektar, "chat").await.len(),
        2,
        "the note waits"
    );
    let skipped = call(&nektar, "POST", &format!("/jobs/{job}/skip"), None, &PAGE).await;
    assert_eq!(skipped.status, 204);
    drop(held);

    call(
        &nektar,
        "GET",
        &format!("/turns/{other}/events"),
        None,
        &PAGE,
    )
    .await;
    // then the note goes in, without the look
    let messages = messages_when(&nektar, "chat", 3).await;
    assert_eq!(messages[2]["event"], "picture");
}
