//! Turns run by the server: saved as they stream, and going on with no page watching.

use super::*;

#[tokio::test]
async fn a_turn_is_saved_as_it_streams_and_its_events_replay() {
    let nektar = nektar().await;
    without_memories(&nektar).await;
    nektar.flm.set_delay(Duration::from_millis(10));
    let held = nektar.flm.hold_answer(1);
    let start = turn_request(
        "chat",
        question("q1", None, "Tell me something slow"),
        "r1",
        json!({"model": "qwen3:0.6b", "temperature": 0.5, "reasoning": true}),
    );
    let started = call(&nektar, "POST", "/turns", Some(start.clone()), &PAGE).await;
    assert_eq!(started.status, 200, "{}", started.text());
    let turn = started.json()["turn"].as_str().unwrap().to_owned();

    // while it runs: it is the conversation's, its reply is saved and shown, and it holds the
    // conversation's shown branch and messages
    let running = call(&nektar, "GET", "/turns?conversation=chat", None, &PAGE)
        .await
        .json();
    assert_eq!(running[0]["turn"], turn.as_str());
    assert_eq!(running[0]["reply"], "r1");
    let detail = call(&nektar, "GET", "/store/conversations/chat", None, &PAGE)
        .await
        .json();
    assert_eq!(detail["leaf"], "r1");
    assert_eq!(
        saved_message(&nektar, "chat", "q1").await["content"],
        "Tell me something slow"
    );
    assert_eq!(saved_message(&nektar, "chat", "r1").await["parent"], "q1");
    let conversation = "/store/conversations/chat";
    let with_leaf =
        json!({"title": "Turns", "created": 1, "updated": 2, "promptId": null, "leaf": "q1"});
    assert_eq!(
        call(&nektar, "PUT", conversation, Some(with_leaf), &PAGE)
            .await
            .status,
        409
    );
    let renamed = json!({"title": "Renamed", "created": 1, "updated": 2, "promptId": null});
    assert_eq!(
        call(&nektar, "PUT", conversation, Some(renamed), &PAGE)
            .await
            .status,
        204
    );
    let delete = call(
        &nektar,
        "DELETE",
        "/store/conversations/chat/messages/q1",
        None,
        &PAGE,
    );
    assert_eq!(delete.await.status, 409);
    // and another turn waits for it
    let other = turn_request(
        "other",
        question("x1", None, "hi"),
        "x2",
        json!({"model": "qwen3:0.6b"}),
    );
    let refused = call(&nektar, "POST", "/turns", Some(other), &PAGE).await;
    assert_eq!(refused.status, 409);
    assert_eq!(refused.json()["turn"]["turn"], turn.as_str());

    // the events, from the start, to its end
    drop(held);
    let events = call(
        &nektar,
        "GET",
        &format!("/turns/{turn}/events"),
        None,
        &PAGE,
    )
    .await;
    assert_eq!(events.header("content-type"), Some("text/event-stream"));
    let events = turn_events(&events);
    let numbers: Vec<u64> = events.iter().map(|(n, _)| *n).collect();
    assert_eq!(numbers, (1..=events.len() as u64).collect::<Vec<_>>());
    assert_eq!(events[0].1["type"], "start");
    assert_eq!(events[0].1["reply"]["id"], "r1");
    let written: String = events
        .iter()
        .filter(|(_, e)| e["type"] == "content")
        .map(|(_, e)| e["text"].as_str().unwrap())
        .collect();
    assert_eq!(written, "x".repeat(200));
    let (last, end) = events.last().unwrap();
    assert_eq!(end["type"], "end");
    assert_eq!(end["reply"]["finish"], "stop");
    assert_eq!(end["reply"]["reasoning"], "Let me think.");
    assert_eq!(end["reply"]["stats"]["out"], 3);
    assert_eq!(end["reply"]["stats"]["cached"], 30);

    // a page that had all but two catches up with them
    let header = (*last - 2).to_string();
    let rest = call(
        &nektar,
        "GET",
        &format!("/turns/{turn}/events"),
        None,
        &[("X-Nektar-UI", "1"), ("Last-Event-ID", &header)],
    )
    .await;
    let rest = turn_events(&rest);
    assert_eq!(rest.len(), 2);
    assert_eq!(rest[1].0, *last);

    // saved, and sent as the page sent it
    let reply = finished_reply(&nektar, "chat", "r1").await;
    assert_eq!(reply["content"], "x".repeat(200));
    assert_eq!(reply["finish"], "stop");
    let sent = nektar.flm.last().unwrap();
    assert_eq!(
        sent["messages"],
        json!([{"role": "user", "content": "Tell me something slow"}])
    );
    assert_eq!(sent["temperature"], 0.5);
    assert_eq!(sent["stream"], true);
    assert!(sent.get("tools").is_none());
    let detail = call(&nektar, "GET", "/store/conversations/chat", None, &PAGE)
        .await
        .json();
    assert_eq!(detail["title"], "Renamed");
    assert_eq!(detail["leaf"], "r1");
    // over: the conversation can change again, and the ids can't be used twice
    let running = call(&nektar, "GET", "/turns", None, &PAGE).await.json();
    assert_eq!(running, json!([]));
    let again = call(&nektar, "POST", "/turns", Some(start), &PAGE).await;
    assert_eq!(again.status, 400);
}

#[tokio::test]
async fn a_turn_goes_on_with_no_page_watching_and_stops_when_asked() {
    let nektar = nektar().await;
    nektar.flm.set_delay(Duration::from_millis(30));
    let _held = nektar.flm.hold_answer(100);
    let start = turn_request(
        "chat",
        question("q1", None, "slow please"),
        "r1",
        json!({"model": "qwen3:0.6b"}),
    );
    let turn = call(&nektar, "POST", "/turns", Some(start), &PAGE)
        .await
        .json()["turn"]
        .as_str()
        .unwrap()
        .to_owned();
    // nobody follows it, and it is saved as it grows
    let has_text = |r: &Value| r["content"].as_str().is_some_and(|c| !c.is_empty());
    let grown = once_saved(&nektar, "chat", "r1", has_text).await;
    assert_eq!(grown["finish"], "running");
    assert!(grown["content"].as_str().unwrap().starts_with('x'));

    let stopped = call(&nektar, "POST", &format!("/turns/{turn}/stop"), None, &PAGE).await;
    assert_eq!(stopped.status, 204);
    let reply = finished_reply(&nektar, "chat", "r1").await;
    assert_eq!(reply["finish"], "aborted");
    // it has all that was written until then, and no more
    let told = followed(&nektar, &turn).await;
    let told = told.iter().filter(|e| e["type"] == "content");
    let told: String = told.filter_map(|e| e["text"].as_str()).collect();
    assert_eq!(reply["content"], told);
    assert!(told.starts_with(grown["content"].as_str().unwrap()));
    assert!(nektar.flm.stream_ended(PATIENCE).await);
}
