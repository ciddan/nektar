//! Replies written again, and those that go on where they stopped.

use super::*;

#[tokio::test]
async fn a_reply_is_written_again_goes_on_and_an_edited_question_branches() {
    let nektar = nektar().await;
    let settings = json!({"model": "qwen3:0.6b", "web": true});
    whole_turn(
        &nektar,
        turn_request("chat", question("q1", None, "Hi"), "r1", settings.clone()),
    )
    .await;
    let conversation = json!({"id": "chat", "title": "Hello there!", "created": 1, "updated": 1, "promptId": null});

    // written again: beside the first, which the model isn't sent
    let again = json!({"conversation": conversation, "kind": "again", "asked": "q1", "reply": "r2",
                       "settings": settings});
    let events = whole_turn(&nektar, again).await;
    assert!(events.iter().all(|e| e["type"] != "title"));
    let end = events.iter().find(|e| e["type"] == "end").unwrap();
    assert_eq!(end["reply"]["parent"], "q1");
    assert_eq!(end["reply"]["content"], "Hello there!");
    let sent = nektar.flm.last().unwrap();
    assert_eq!(
        sent["messages"].as_array().unwrap().last().unwrap(),
        &json!({"role": "user", "content": "Hi"})
    );
    let detail = call(&nektar, "GET", "/store/conversations/chat", None, &PAGE)
        .await
        .json();
    assert_eq!(detail["leaf"], "r2");
    assert_eq!(
        saved_message(&nektar, "chat", "r1").await["content"],
        "Hello there!"
    );

    // going on: the reply as it was, and the rest added to it
    let cont = json!({"conversation": conversation, "kind": "continue", "reply": "r2", "settings": settings});
    let events = whole_turn(&nektar, cont.clone()).await;
    let start = events.iter().find(|e| e["type"] == "start").unwrap();
    assert_eq!(start["reply"]["content"], "Hello there!");
    assert_eq!(start["reply"]["finish"], "running");
    let sent = nektar.flm.last().unwrap();
    let messages = sent["messages"].as_array().unwrap();
    assert_eq!(messages[messages.len() - 2]["content"], "Hello there!");
    assert!(
        messages.last().unwrap()["content"]
            .as_str()
            .unwrap()
            .starts_with("Your last reply was cut off")
    );
    let reply = saved_message(&nektar, "chat", "r2").await;
    assert_eq!(reply["content"], "Hello there!Hello there!");
    assert_eq!(reply["finish"], "stop");
    // only the shown branch's last reply goes on
    let mut other = cont.clone();
    other["reply"] = json!("r1");
    assert_eq!(
        call(&nektar, "POST", "/turns", Some(other), &PAGE)
            .await
            .status,
        400
    );

    // an edited question: a new one beside it, with its own reply
    let edited = turn_request(
        "chat",
        question("q1b", None, "Hello"),
        "r3",
        settings.clone(),
    );
    let events = whole_turn(&nektar, edited).await;
    assert!(events.iter().all(|e| e["type"] != "title"));
    let sent = nektar.flm.last().unwrap();
    let messages = sent["messages"].as_array().unwrap();
    assert_eq!(
        messages.last().unwrap(),
        &json!({"role": "user", "content": "Hello"})
    );
    assert!(!sent["messages"].to_string().contains("\"Hi\""));
    let detail = call(&nektar, "GET", "/store/conversations/chat", None, &PAGE)
        .await
        .json();
    assert_eq!(detail["leaf"], "r3");
    assert_eq!(detail["title"], "Hello there!");
}

/// Has reply `reply` of the conversation "chat" go on, to its end; answers it as saved then.
async fn gone_on(nektar: &Nektar, reply: &str, settings: Value) -> Value {
    let start = json!({
        "conversation": {"id": "chat", "title": "Run it", "created": 1, "updated": 1,
                         "promptId": null},
        "kind": "continue", "reply": reply, "settings": settings,
    });
    whole_turn(nektar, start).await;
    finished_reply(nektar, "chat", reply).await
}

#[tokio::test]
async fn a_reply_stopped_in_its_work_goes_on_with_it_and_its_tools() {
    let dir = tempfile::tempdir().unwrap();
    let nektar = sandboxed(dir.path()).await;
    let run = |code: &str| ("run", json!({"language": "python", "code": code}));
    let started = dir.path().join("started");
    let long = format!(
        "import time\nopen({:?}, 'w').close()\ntime.sleep(60)",
        started.display().to_string()
    );
    let flm = &nektar.flm;
    flm.say_and_call("First this.", &[run("print('x' * 2000)")]);
    flm.say_and_call("Then that.", &[run(&long)]);
    let settings = json!({"model": STEERED_WITH});
    let mut start = turn_request(
        "chat",
        question("q1", None, "Run it."),
        "r1",
        settings.clone(),
    );
    start["conversation"]["title"] = json!("Run it");
    let answer = call(&nektar, "POST", "/turns", Some(start), &PAGE).await;
    let turn = answer.json()["turn"].as_str().unwrap().to_owned();
    eventually("the code runs", async || started.exists()).await;
    call(&nektar, "POST", &format!("/turns/{turn}/stop"), None, &PAGE).await;
    followed(&nektar, &turn).await;
    assert_eq!(
        finished_reply(&nektar, "chat", "r1").await["finish"],
        "aborted"
    );

    let before = nektar.flm.requests().len();
    flm.call_tools(&[run("print('third')")]);
    let reply = gone_on(&nektar, "r1", settings).await;
    assert_eq!(reply["finish"], "stop", "{reply}");
    assert_eq!(
        reply["content"],
        "First this.\n\nThen that.\n\nHello there!"
    );
    // the work goes on in the same steps and rounds
    let steps = reply["steps"].as_array().unwrap();
    let states: Vec<&Value> = steps.iter().map(|s| &s["state"]).collect();
    assert_eq!(states, ["ok", "stopped", "ok"]);
    let ends = reply["rounds"].as_array().unwrap();
    let ends: Vec<&Value> = ends.iter().map(|end| &end["steps"]).collect();
    assert_eq!(ends, [1, 2, 3]);

    // the model has its rounds as they were, ending with the call the user stopped, and its tools
    let sent = nektar.flm.requests()[before].clone();
    assert!(sent.get("tools").is_some());
    let messages = sent["messages"].as_array().unwrap();
    let roles: Vec<&str> = messages
        .iter()
        .map(|m| m["role"].as_str().unwrap())
        .collect();
    let own = roles.iter().position(|&role| role == "user").unwrap();
    assert_eq!(
        roles[own..],
        ["user", "assistant", "tool", "assistant", "tool"]
    );
    let said: Vec<String> = said_and_called(&sent).into_iter().map(|s| s.0).collect();
    assert_eq!(said, ["First this.", "Then that."]);
    let result = |k: usize| messages[own + k]["content"].as_str().unwrap();
    assert!(result(2).contains(&"x".repeat(2000)), "{}", result(2));
    assert!(
        result(4).starts_with("The user stopped it."),
        "{}",
        result(4)
    );
    assert!(result(4).contains("in a new sandbox"), "{}", result(4));
    // the chat is named now that its first reply is whole
    let detail = call(&nektar, "GET", "/store/conversations/chat", None, &PAGE).await;
    assert_eq!(detail.json()["title"], "Hello there!");
}

#[tokio::test]
async fn a_reply_out_of_rounds_goes_on_with_rounds_anew_and_its_sources_numbered_on() {
    let (nektar, pages) = steerable().await;
    let settings = json!({"webRounds": 1});
    call(&nektar, "PUT", "/store/settings", Some(settings), &PAGE).await;
    pages.let_go.add_permits(2);
    nektar.flm.call_regardless();
    for _ in 0..60 {
        nektar.flm.call_tools(&[open_page("one")]);
    }
    let reply = asked_with_web(&nektar, "q1", None, "r1").await;
    assert_eq!(reply["finish"], "limit", "{reply}");
    assert_eq!(reply["sources"].as_array().unwrap().len(), 1);
    nektar.flm.forget_calls();

    nektar.flm.call_tools(&[open_page("two")]);
    let before = nektar.flm.requests().len();
    let web = json!({"model": "qwen3:0.6b", "web": true});
    let reply = gone_on(&nektar, "r1", web).await;
    assert_eq!(reply["finish"], "stop", "{reply}");
    let sources = reply["sources"].as_array().unwrap();
    assert_eq!(sources.len(), 2, "{reply}");
    let requests = nektar.flm.requests();
    // the page read before is told by its number, with what to do for its text
    let told = requests[before]["messages"].to_string();
    assert!(told.contains("[1] Read"), "{told}");
    assert!(told.contains("open it again"), "{told}");
    assert!(!told.contains(LAST_CALL), "{told}");
    // and the next is cited after it
    let answers = tool_answers(&nektar);
    assert!(answers.last().unwrap().starts_with("[2]"), "{answers:?}");
}

#[tokio::test]
async fn a_reply_that_filled_the_context_goes_on_from_a_note_of_its_work() {
    let nektar = nektar().await;
    let size = qwen_context(&nektar).await;
    let ran = |n: usize| {
        json!({"kind": "run", "language": "bash", "code": format!("cat {n}"), "state": "ok",
               "exit": 0, "stdout": "n".repeat(7000), "stderr": ""})
    };
    // more than the context holds, once told whole
    let count = usize::try_from(size).unwrap() / 2000;
    let steps: Vec<Value> = (0..count).map(ran).collect();
    let rounds: Vec<Value> = (1..=count)
        .map(|steps| json!({"reasoning": 0, "content": 0, "steps": steps}))
        .collect();
    let body = json!({"id": "chat", "leaf": "r1", "title": "Read", "created": 1, "updated": 1, "promptId": null});
    call(
        &nektar,
        "PUT",
        "/store/conversations/chat",
        Some(body),
        &PAGE,
    )
    .await;
    let reply = json!({"id": "r1", "parent": "q1", "created": 6, "role": "assistant", "content": "",
                       "reasoning": "", "finish": "full", "steps": steps, "rounds": rounds});
    for m in [question("q1", None, "Read them all."), reply] {
        let path = format!(
            "/store/conversations/chat/messages/{}",
            m["id"].as_str().unwrap()
        );
        call(&nektar, "PUT", &path, Some(m), &PAGE).await;
    }
    let settings = json!({"model": "qwen3:0.6b"});
    let reply = gone_on(&nektar, "r1", settings).await;
    assert_eq!(reply["finish"], "stop", "{reply}");
    assert_eq!(steps_of(&reply, "compact")[0]["how"], "noted");
    every_round_fit(&nektar, size);
}
