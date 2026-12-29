//! Steering: messages that reach a reply while it is being written, between its tool calls or at
//! once.

use super::*;

/// The last request's messages after the system message, each as its role and text.
fn last_sent(nektar: &Nektar) -> Vec<(String, String)> {
    last_with_tools(nektar)["messages"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|m| m["role"] != "system")
        .map(|m| {
            let text = match &m["content"] {
                Value::String(text) => text.clone(),
                other => other.to_string(),
            };
            (m["role"].as_str().unwrap().to_owned(), text)
        })
        .collect()
}

const NOT_RUN: &str =
    "Not run: the user sent a message first. Call it again if it is still needed.";

#[tokio::test]
async fn a_message_steers_the_reply_between_its_tool_calls_and_the_rest_are_left_out() {
    let (nektar, pages) = steerable().await;
    nektar
        .flm
        .call_tools(&["a", "b", "c", "d", "e"].map(open_page));
    let turn = start_steerable(&nektar, "q1", None, "r1").await;
    pages.asked_for(1).await;
    // one to wait for the reply, and two that steer it
    let waits = steer_with(&nektar, "w", "r1", json!({"steer": false})).await;
    assert_eq!(waits["steer"], false);
    assert_eq!(
        steer_with(&nektar, "n1", "r1", json!({})).await["steer"],
        true
    );
    steer_with(&nektar, "n2", "r1", json!({})).await;
    pages.let_go.add_permits(100);

    let events = followed(&nektar, &turn).await;
    // the four pages opened together were finished, and the one after them never begun
    assert_eq!(pages.asked(), 4);
    let steers = steers_of(&events);
    assert_eq!(steers.len(), 1);
    let steer = steers[0];
    assert_eq!(steer["ended"]["id"], "r1");
    assert_eq!(steer["ended"]["finish"], "steered");
    assert_eq!(steer["messages"][0]["parent"], "r1");
    assert_eq!(steer["messages"][1]["parent"], "n1");
    let went_on = steer["reply"]["id"].as_str().unwrap().to_owned();
    assert_eq!(steer["reply"]["parent"], "n2");
    // the turn ends with the reply that went on, and then the one that waited is sent
    let end = events.iter().find(|e| e["type"] == "end").unwrap();
    assert_eq!(end["reply"]["id"], went_on.as_str());
    assert_eq!(end["reply"]["content"], "Hello there!");
    let next = next_of(&events).expect("the message that waited is sent");
    assert_eq!(next["question"]["id"], "w");
    assert_eq!(next["question"]["parent"], went_on.as_str());
    followed(&nektar, next["turn"].as_str().unwrap()).await;
    all_quiet(&nektar).await;

    // saved as the pages were told
    let ended = saved_message(&nektar, "chat", "r1").await;
    assert_eq!(ended["finish"], "steered");
    assert_eq!(ended["steps"].as_array().unwrap().len(), 4);
    assert_eq!(ended["rounds"].as_array().unwrap().len(), 1);
    assert!(ended["stats"]["took"].is_number());
    let last = saved_message(&nektar, "chat", &went_on).await;
    assert_eq!(last["finish"], "stop");
    // the model cites the pages by the numbers it was given
    assert_eq!(last["sources"], ended["sources"]);
    assert_eq!(queue_of(&nektar, "chat").await, json!([]));

    // the request went on: every call has a result, then what the user wrote, in one message
    let sent = nektar.flm.requests();
    let steered = sent
        .iter()
        .find(|r| {
            r["messages"]
                .as_array()
                .is_some_and(|m| m.last().unwrap()["content"] == "Steer n1\n\nSteer n2")
        })
        .expect("what the user wrote was sent");
    let messages = steered["messages"].as_array().unwrap();
    let end = &messages[messages.len() - 7..];
    assert_eq!(end[0]["tool_calls"].as_array().unwrap().len(), 5);
    let read = end[1]["content"].as_str().unwrap();
    assert!(read.contains("The text of page a"), "{read}");
    assert_eq!(end[1]["tool_call_id"], "call_1");
    assert_eq!(end[5]["content"], NOT_RUN);
    assert_eq!(end[6]["role"], "user");
}

#[tokio::test]
async fn a_conversation_whose_first_reply_was_steered_is_still_named() {
    let (nektar, pages) = steerable().await;
    nektar.flm.call_tools(&[open_page("a")]);
    let turn = start_steerable(&nektar, "q1", None, "r1").await;
    pages.asked_for(1).await;
    steer_with(&nektar, "n1", "r1", json!({})).await;
    pages.let_go.add_permits(1);
    let events = followed(&nektar, &turn).await;
    assert_eq!(steers_of(&events).len(), 1);
    let title = events.iter().find(|e| e["type"] == "title");
    assert_eq!(title.expect("a title")["title"], "Hello there!");
}

#[tokio::test]
async fn a_message_written_as_the_model_calls_its_tools_leaves_them_all_out() {
    let (nektar, pages) = steerable().await;
    let held = nektar.flm.hold_calls(0);
    nektar.flm.call_tools(&[open_page("a"), open_page("b")]);
    let settings = json!({"model": STEERED_WITH, "web": true});
    let start = turn_request("chat", question("q1", None, "slow please"), "r1", settings);
    let started = call(&nektar, "POST", "/turns", Some(start), &PAGE).await;
    let turn = started.json()["turn"].as_str().unwrap().to_owned();
    flm_asked(&nektar).await;
    // while the calls are being written
    steer_with(&nektar, "n1", "r1", json!({})).await;
    nektar.flm.set_delay(Duration::ZERO);
    drop(held);
    pages.let_go.add_permits(100);
    let events = followed(&nektar, &turn).await;
    assert_eq!(steers_of(&events).len(), 1);
    assert_eq!(pages.asked(), 0);
    let ended = saved_message(&nektar, "chat", "r1").await;
    assert_eq!(ended["steps"], json!([]));
    let sent = last_sent(&nektar);
    assert_eq!(
        sent[sent.len() - 3..],
        [
            ("tool".to_owned(), NOT_RUN.to_owned()),
            ("tool".to_owned(), NOT_RUN.to_owned()),
            ("user".to_owned(), "Steer n1".to_owned()),
        ]
    );
}

#[tokio::test]
async fn what_cannot_steer_waits_for_the_reply_and_leaves_no_call_out() {
    let (nektar, pages) = steerable().await;
    nektar.flm.call_tools(&[open_page("a"), open_page("b")]);
    let turn = start_steerable(&nektar, "q1", None, "r1").await;
    pages.asked_for(1).await;
    let other = json!({"settings": {"model": "gemma4:12b", "web": true}});
    steer_with(&nektar, "n1", "r1", other).await;
    // it would steer, but changes its mind
    steer_with(&nektar, "n2", "r1", json!({})).await;
    let changed = json!({"steer": false});
    let changed = call(&nektar, "POST", "/queue/n2/steer", Some(changed), &PAGE).await;
    assert_eq!(changed.json()["steer"], false);
    let unknown = json!({"steer": false});
    let unknown = call(&nektar, "POST", "/queue/none/steer", Some(unknown), &PAGE).await;
    assert_eq!(unknown.status, 404);
    pages.let_go.add_permits(100);
    let events = followed(&nektar, &turn).await;
    assert!(steers_of(&events).is_empty());
    assert_eq!(pages.asked(), 2);
    let next = next_of(&events).unwrap();
    assert_eq!(next["question"]["id"], "n1");
    assert_eq!(next["question"]["parent"], "r1");
    assert_eq!(saved_message(&nektar, "chat", "r1").await["finish"], "stop");
    all_quiet(&nektar).await;
}

#[tokio::test]
async fn what_the_user_wrote_joins_the_pictures_the_round_shows_the_model() {
    let pages = SlowPages::start().await;
    let (searx, _task, _searches) = fake_searx().await;
    let pictures: std::net::SocketAddr = searx.trim_start_matches("http://").parse().unwrap();
    let nektar = nektar_with(Options {
        searx: Some(searx),
        web_resolve: vec![
            ("pics.test".to_owned(), pictures),
            ("gated.test".to_owned(), pages.served.addr),
        ],
        ..Options::default()
    })
    .await;
    use sha2::Digest as _;
    let castle = hex::encode(sha2::Sha256::digest(png_picture()));
    let look = ("view_image", json!({"picture": &castle[..8]}));
    nektar
        .flm
        .call_tool("search", json!({"query": "Kalmar slott", "kind": "images"}));
    nektar.flm.call_tools(&[look.clone(), open_page("a")]);
    // the picture the reply before it found may be looked at by the one that goes on
    nektar.flm.call_tools(&[look]);
    let model = "qwen3.6-hauhau:35b-a3b";
    let settings = json!({"model": model, "web": true});
    let start = turn_request(
        "chat",
        question("q1", None, "Look."),
        "r1",
        settings.clone(),
    );
    let started = call(&nektar, "POST", "/turns", Some(start), &PAGE).await;
    let turn = started.json()["turn"].as_str().unwrap().to_owned();
    pages.asked_for(1).await;
    let sent = steer_with(
        &nektar,
        "n1",
        "r1",
        json!({"settings": settings, "images": [castle]}),
    );
    sent.await;
    pages.let_go.add_permits(100);
    let events = followed(&nektar, &turn).await;
    let steers = steers_of(&events);
    assert_eq!(steers.len(), 1);
    let went_on = steers[0]["reply"]["id"].as_str().unwrap();
    let last = saved_message(&nektar, "chat", went_on).await;
    assert_eq!(last["steps"][0]["kind"], "view");
    assert_eq!(last["steps"][0]["state"], "ok", "{last}");

    let sent = last_with_tools(&nektar)["messages"].clone();
    let sent = sent.as_array().unwrap();
    let joined = sent
        .iter()
        .find(|m| m.to_string().contains("Steer n1"))
        .unwrap();
    let kinds: Vec<&str> = joined["content"]
        .as_array()
        .unwrap()
        .iter()
        .map(|part| part["type"].as_str().unwrap())
        .collect();
    // the pictures' own words and pictures first, then the user's, which say they are theirs
    let said = kinds.len() - 3;
    let text = |at: usize| joined["content"][at]["text"].as_str().unwrap();
    assert!(text(said).starts_with("The rest of this message is from the user"));
    assert!(text(said + 1).starts_with("Steer n1"), "{}", text(said + 1));
    assert_eq!(kinds[said + 2], "image_url");
    // no two messages of the user's in a row
    assert!(
        sent.windows(2)
            .all(|two| two[0]["role"] != "user" || two[1]["role"] != "user")
    );
}

#[tokio::test]
async fn a_summary_written_after_a_reply_was_steered_doesn_t_send_what_steered_it_twice() {
    let (nektar, pages) = steerable().await;
    let size = qwen_context(&nektar).await;
    let chars = usize::try_from(size).unwrap() * 2 * 78 / 100;
    let mut start = stored_conversation(&nektar, chars, Some(undercounted())).await;
    start["settings"]["web"] = json!(true);
    let (chat, first) = (start["conversation"].clone(), start["reply"].clone());
    let model = start["settings"]["model"].clone();
    nektar.flm.call_tools(&[open_page("a")]);
    reading_notes(&nektar, 2).await;
    let started = call(&nektar, "POST", "/turns", Some(start), &PAGE).await;
    assert_eq!(started.status, 200, "{}", started.text());
    let turn = started.json()["turn"].as_str().unwrap().to_owned();
    pages.asked_for(1).await;
    let steer = json!({"conversation": chat, "message": {
        "id": "n1", "after": first, "content": "Steer n1", "skill": null, "steer": true,
        "settings": {"model": model, "web": true},
    }});
    let queued = call(&nektar, "POST", "/queue", Some(steer), &PAGE).await;
    assert_eq!(queued.status, 200, "{}", queued.text());
    pages.let_go.add_permits(100);
    let events = followed(&nektar, &turn).await;
    let at = |kind: &str| events.iter().position(|e| e["type"] == kind);
    assert!(at("steer").unwrap() < at("summary").expect("a summary"));
    let reply = ended_reply(&events);
    assert_eq!(reply["finish"], "stop", "{reply}");
    let sent = last_with_tools(&nektar).to_string();
    assert_eq!(sent.matches("Steer n1").count(), 1);
    assert!(!sent.contains(&"a".repeat(100)));
}

#[tokio::test]
async fn the_code_a_steered_reply_runs_has_the_files_that_came_with_the_message() {
    let pages = SlowPages::start().await;
    let dir = tempfile::tempdir().unwrap();
    let nektar = nektar_with(Options {
        podman: Some(fake_podman(dir.path())),
        web_resolve: vec![("gated.test".to_owned(), pages.served.addr)],
        ..Options::default()
    })
    .await;
    fs::write(dir.path().join("podman/image"), "").unwrap();
    let on = json!({"advancedTools": true});
    call(&nektar, "PUT", "/store/settings", Some(on), &PAGE).await;
    let headers = [PAGE[0], ("Content-Type", "text/plain")];
    let notes = b"The NPU is fast.";
    let stored = call_raw(&nektar, "POST", "/store/files", Some(notes), &headers).await;
    let hash = stored.json()["hash"].as_str().unwrap().to_owned();
    // the sandbox's folder is made before the file comes
    let run = |code: &str| ("run", json!({"language": "python", "code": code}));
    nektar.flm.call_tools(&[run("print(1)"), open_page("a")]);
    nektar
        .flm
        .call_tools(&[run("print(open('in/notes.txt').read())")]);
    let turn = start_steerable(&nektar, "q1", None, "r1").await;
    pages.asked_for(1).await;
    let files = json!([{"name": "notes.txt", "hash": hash, "mime": "text/plain", "size": 16}]);
    steer_with(&nektar, "n1", "r1", json!({"files": files})).await;
    pages.let_go.add_permits(100);
    let events = followed(&nektar, &turn).await;
    let reply = ended_reply(&events);
    assert_eq!(reply["steps"][0]["state"], "ok", "{reply}");
    assert!(
        reply["steps"][0]["stdout"]
            .as_str()
            .unwrap()
            .contains("The NPU is fast."),
        "{reply}"
    );
    let said = last_sent(&nektar)
        .into_iter()
        .rfind(|(role, _)| role == "user")
        .unwrap();
    assert_eq!(said.1, "Steer n1\n\n(In /work/in: notes.txt.)");
}

#[tokio::test]
async fn a_reply_stopped_after_it_was_steered_holds_what_follows_it() {
    let (nektar, pages) = steerable().await;
    nektar.flm.call_tools(&[open_page("a")]);
    nektar.flm.call_tools(&[open_page("b")]);
    let turn = start_steerable(&nektar, "q1", None, "r1").await;
    pages.asked_for(1).await;
    steer_with(&nektar, "n1", "r1", json!({})).await;
    pages.let_go.add_permits(1);
    // the reply that goes on reads another page
    pages.asked_for(2).await;
    let running = call(&nektar, "GET", "/turns?conversation=chat", None, &PAGE)
        .await
        .json();
    assert_eq!(running[0]["first"], "r1");
    let went_on = running[0]["reply"].as_str().unwrap().to_owned();
    assert_ne!(went_on, "r1");
    let parent = saved_message(&nektar, "chat", &went_on).await["parent"].clone();
    assert_eq!(parent, "n1");
    // one that names the reply before, as a page that hasn't heard yet does
    let late = steer_with(&nektar, "n2", "r1", json!({"steer": false})).await;
    assert_eq!(late["after"], went_on.as_str());
    let stopped = call(&nektar, "POST", &format!("/turns/{turn}/stop"), None, &PAGE).await;
    assert_eq!(stopped.status, 204);
    let events = followed(&nektar, &turn).await;
    assert!(next_of(&events).is_none());
    all_quiet(&nektar).await;
    let last = saved_message(&nektar, "chat", &went_on).await;
    assert_eq!(last["finish"], "aborted");
    let held = queue_of(&nektar, "chat").await;
    assert_eq!(held[0]["id"], "n2");
    assert_eq!(held[0]["held"], true);
}

#[tokio::test]
async fn a_message_sent_now_cuts_the_text_short_and_the_model_goes_on_from_there() {
    let (nektar, _pages) = steerable().await;
    let _held = nektar.flm.hold_answer(100);
    let turn = start_slow(&nektar, 20).await;
    once_saved(&nektar, "chat", "r1", |r| {
        r["content"].as_str().is_some_and(|c| c.starts_with('x'))
    })
    .await;
    steer_with(&nektar, "w", "r1", json!({"steer": false})).await;
    steer_with(&nektar, "n1", "r1", json!({"steer": false})).await;
    nektar.flm.set_delay(Duration::ZERO);
    send_it_now(&nektar, "n1").await;

    let events = followed(&nektar, &turn).await;
    let steers = steers_of(&events);
    assert_eq!(steers.len(), 1);
    assert_eq!(steers[0]["messages"].as_array().unwrap().len(), 1);
    assert_eq!(steers[0]["messages"][0]["id"], "n1");
    let went_on = steers[0]["reply"]["id"].as_str().unwrap();
    // what it had written stays, and is what the model goes on from
    let ended = saved_message(&nektar, "chat", "r1").await;
    assert_eq!(ended["finish"], "steered");
    let text = ended["content"].as_str().unwrap();
    assert!(!text.is_empty() && text.len() < 200, "{text}");
    let sent = nektar.flm.requests();
    let steered = sent
        .iter()
        .find(|r| {
            let messages = r["messages"].as_array().unwrap();
            messages.last().unwrap()["content"] == "Steer n1"
        })
        .unwrap();
    let messages = steered["messages"].as_array().unwrap();
    let before = &messages[messages.len() - 2];
    assert_eq!(before["role"], "assistant");
    assert_eq!(before["content"], text);
    assert!(before.get("reasoning_content").is_none());

    // nothing was stopped, so the other message isn't held: it is sent after the reply
    let next = next_of(&events).expect("the one that waited");
    assert_eq!(next["question"]["id"], "w");
    assert_eq!(next["question"]["parent"], went_on);
    let last = saved_message(&nektar, "chat", went_on).await;
    assert_eq!(last["finish"], "stop");
    all_quiet(&nektar).await;
}

#[tokio::test]
async fn a_message_sent_before_the_reply_has_begun_is_read_with_the_question() {
    let (nektar, _pages) = steerable().await;
    let _held = nektar.flm.hold_answer(0);
    let turn = start_slow(&nektar, 0).await;
    flm_asked(&nektar).await;
    steer_with(&nektar, "n1", "r1", json!({})).await;
    send_it_now(&nektar, "n1").await;
    let events = followed(&nektar, &turn).await;
    assert_eq!(steers_of(&events).len(), 1);
    assert_eq!(
        last_sent(&nektar),
        [("user".to_owned(), "slow please\n\nSteer n1".to_owned())]
    );
    assert_eq!(saved_message(&nektar, "chat", "r1").await["content"], "");
}

#[tokio::test]
async fn a_message_sent_now_stops_the_code_going_on_and_the_next_run_starts_afresh() {
    let dir = tempfile::tempdir().unwrap();
    let nektar = sandboxed(dir.path()).await;
    let run = |code: &str| ("run", json!({"language": "python", "code": code}));
    let started = dir.path().join("started");
    let long = format!(
        "import time\nopen({:?}, 'w').close()\ntime.sleep(60)",
        started.display().to_string()
    );
    nektar.flm.call_tools(&[run(&long), run("print('second')")]);
    nektar.flm.call_tools(&[run("print('third')")]);
    let settings = json!({"model": STEERED_WITH});
    let start = turn_request("chat", question("q1", None, "Run it."), "r1", settings);
    let answer = call(&nektar, "POST", "/turns", Some(start), &PAGE).await;
    let turn = answer.json()["turn"].as_str().unwrap().to_owned();
    eventually("the code runs", async || started.exists()).await;
    let settings = json!({"settings": {"model": STEERED_WITH, "web": false}});
    steer_with(&nektar, "n1", "r1", settings).await;
    let asked = std::time::Instant::now();
    send_it_now(&nektar, "n1").await;
    let events = followed(&nektar, &turn).await;
    assert!(asked.elapsed() < Duration::from_secs(20));
    assert_eq!(steers_of(&events).len(), 1);

    // the first run stopped, the second never begun
    let ended = saved_message(&nektar, "chat", "r1").await;
    let steps = ended["steps"].as_array().unwrap();
    assert_eq!(steps.len(), 1);
    assert_eq!(steps[0]["state"], "stopped");
    // and the one after, in a sandbox of its own, not behind the code that was going on
    let reply = ended_reply(&events);
    assert_eq!(reply["steps"][0]["state"], "ok", "{reply}");
    assert_eq!(reply["steps"][0]["stdout"], "third\n");
    let log = fs::read_to_string(dir.path().join("podman/log")).unwrap();
    let begun = log
        .lines()
        .filter(|l| l.starts_with("run --detach"))
        .count();
    assert_eq!(begun, 2, "{log}");
    let told = tool_answers(&nektar);
    assert!(
        told[0].starts_with("Interrupted: the user sent a message before this was done"),
        "{}",
        told[0]
    );
    assert!(told[0].contains("The sandbox was restarted"));
    assert_eq!(told[1], NOT_RUN);
}

#[tokio::test]
async fn a_message_sent_now_waits_for_the_context_s_summary() {
    let (nektar, _pages) = steerable().await;
    let mut start = long_conversation(&nektar).await;
    start["settings"]["web"] = json!(true);
    // the summary is a slow answer, which is held
    start["question"]["content"] = json!("slow please");
    let (chat, first) = (start["conversation"].clone(), start["reply"].clone());
    let model = start["settings"]["model"].clone();
    let slow = json!({"id": "q1", "parent": null, "created": 1, "role": "user",
        "content": format!("slow {}", "a".repeat(40_000))});
    let path = "/store/conversations/long/messages/q1";
    let put = call(&nektar, "PUT", path, Some(slow), &PAGE).await;
    assert_eq!(put.status, 204);
    nektar.flm.set_delay(Duration::ZERO);
    let held = nektar.flm.hold_answer(1);
    let started = call(&nektar, "POST", "/turns", Some(start), &PAGE).await;
    assert_eq!(started.status, 200, "{}", started.text());
    let turn = started.json()["turn"].as_str().unwrap().to_owned();
    flm_asked(&nektar).await;
    let steer = json!({"conversation": chat, "message": {
        "id": "n1", "after": first, "content": "Steer n1", "skill": null, "steer": true,
        "settings": {"model": model, "web": true},
    }});
    let queued = call(&nektar, "POST", "/queue", Some(steer), &PAGE).await;
    assert_eq!(queued.status, 200, "{}", queued.text());
    send_it_now(&nektar, "n1").await;
    drop(held);
    let events = followed(&nektar, &turn).await;
    let at = |kind: &str| events.iter().position(|e| e["type"] == kind);
    assert!(at("summary").expect("the summary, whole") < at("steer").unwrap());
    let reply = ended_reply(&events);
    assert_eq!(reply["finish"], "stop", "{reply}");
    let sent = last_with_tools(&nektar).to_string();
    assert_eq!(sent.matches("Steer n1").count(), 1);
}

#[tokio::test]
async fn a_message_the_turn_cannot_take_stops_the_reply_when_sent_now() {
    let (nektar, _pages) = steerable().await;
    let _held = nektar.flm.hold_answer(100);
    let turn = start_slow(&nektar, 20).await;
    once_saved(&nektar, "chat", "r1", |r| r["content"] != "").await;
    steer_with(&nektar, "w", "r1", json!({"steer": false})).await;
    let other = json!({"settings": {"model": "gemma4:12b", "web": true}});
    steer_with(&nektar, "n1", "r1", other).await;
    nektar.flm.set_delay(Duration::ZERO);
    send_it_now(&nektar, "n1").await;
    let events = followed(&nektar, &turn).await;
    assert!(steers_of(&events).is_empty());
    assert_eq!(
        saved_message(&nektar, "chat", "r1").await["finish"],
        "aborted"
    );
    assert_eq!(next_of(&events).unwrap()["question"]["id"], "n1");
    all_quiet(&nektar).await;
    let held = queue_of(&nektar, "chat").await;
    assert_eq!(
        (held[0]["id"].as_str(), held[0]["held"].as_bool()),
        (Some("w"), Some(true))
    );
}
