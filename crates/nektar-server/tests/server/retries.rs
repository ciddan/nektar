//! Model calls that fail: made again, given up, or stopped while they wait.

use super::*;

#[tokio::test]
async fn a_model_call_that_fails_for_now_is_made_again() {
    // each kind of trouble, then a reply
    for faults in [
        [Fault::Status(503, None), Fault::Status(429, Some(0))],
        // broken off in the thinking, and then in the text
        [Fault::Cut(1), Fault::Cut(3)],
        // ended as if that were all
        [Fault::Short(0), Fault::Short(3)],
        [Fault::Said(502), Fault::Not],
    ] {
        let nektar = nektar().await;
        nektar.flm.go_wrong(&faults);
        let (events, reply) = asked_hello(&nektar).await;
        assert_eq!(reply["finish"], "stop", "{reply}");
        assert_eq!(reply.get("error"), None);
        // what the broken tries wrote is gone, here and on the pages
        assert_eq!(reply["content"], "Hello there!");
        assert_eq!(reply["reasoning"], "Let me think.");
        let shown = ("Hello there!".to_owned(), "Let me think.".to_owned());
        assert_eq!(as_followed(&events), shown);
        assert_eq!(
            saved_message(&nektar, "chat", "r1").await["content"],
            "Hello there!"
        );
        let tries = faults.iter().filter(|f| **f != Fault::Not).count();
        assert_eq!(retried(&events), tries);
        // the same request each time
        let sent = nektar.flm.requests();
        for again in &sent[1..=tries] {
            assert_eq!(again, &sent[0]);
        }
    }
}

#[tokio::test]
async fn a_model_call_that_goes_on_failing_ends_the_reply_with_what_it_last_wrote() {
    let nektar = nektar().await;
    nektar.flm.go_wrong(&[Fault::Status(503, None); 4]);
    let (events, reply) = asked_hello(&nektar).await;
    assert_eq!(reply["finish"], "error");
    assert_eq!(reply["error"], "Error: The stand-in says 503");
    assert_eq!(retried(&events), 3);
    assert_eq!(nektar.flm.requests().len(), 4);

    let nektar = self::nektar().await;
    nektar.flm.go_wrong(&[Fault::Short(3); 4]);
    let (_, reply) = asked_hello(&nektar).await;
    assert_eq!(reply["finish"], "error");
    assert_eq!(
        reply["error"],
        "Error: the reply broke off before it was done"
    );
    assert_eq!(reply["content"], "Hello there");
}

#[tokio::test]
async fn a_model_call_that_fails_for_good_isn_t_made_again() {
    for (fault, said) in [
        (Fault::Status(401, None), "The stand-in says 401"),
        (Fault::Said(400), "The stand-in gave up"),
        // llama-server's answer to a request that will never work
        (Fault::Status(500, None), "The stand-in says 500"),
        (
            Fault::Status(429, Some(600)),
            "The stand-in says 429 (it asks to be left alone for 10 minutes)",
        ),
    ] {
        let nektar = nektar().await;
        nektar.flm.go_wrong(&[fault]);
        let (events, reply) = asked_hello(&nektar).await;
        assert_eq!(reply["finish"], "error");
        assert_eq!(reply["error"], format!("Error: {said}"));
        assert_eq!(retried(&events), 0);
    }
}

#[tokio::test]
async fn each_round_of_an_answer_has_its_own_tries() {
    let nektar = nektar().await;
    let busy = Fault::Status(503, None);
    // two before the round that searches, and three before the one that answers
    nektar
        .flm
        .go_wrong(&[busy, busy, Fault::Not, busy, busy, Fault::Cut(20)]);
    nektar.flm.call_tool("search", json!({"query": "bees"}));
    let settings = json!({"model": "qwen3:0.6b", "web": true});
    let start = turn_request("chat", question("q1", None, "slow bees"), "r1", settings);
    nektar.flm.set_delay(Duration::ZERO);
    let events = whole_turn(&nektar, start).await;
    let reply = saved_message(&nektar, "chat", "r1").await;
    assert_eq!(reply["finish"], "stop", "{reply}");
    assert_eq!(reply["content"], "x".repeat(200));
    assert_eq!(retried(&events), 5);
    // the search was made once, and its result sent each time
    assert_eq!(steps_of(&reply, "search").len(), 1);
}

#[tokio::test]
async fn a_reply_waiting_to_try_again_stops_at_once() {
    let nektar = nektar().await;
    nektar.flm.go_wrong(&[Fault::Status(429, Some(50))]);
    let start = turn_request(
        "chat",
        question("q1", None, "Hello"),
        "r1",
        json!({"model": "qwen3:0.6b"}),
    );
    let started = call(&nektar, "POST", "/turns", Some(start), &PAGE).await;
    let turn = started.json()["turn"].as_str().unwrap().to_owned();
    let waits = |event: &Value| event["phase"] == "retrying";
    once_told(&nektar, &turn, "it waits to try again", waits).await;
    let asked = std::time::Instant::now();
    let stopped = call(&nektar, "POST", &format!("/turns/{turn}/stop"), None, &PAGE).await;
    assert_eq!(stopped.status, 204, "{}", stopped.text());
    let events = followed(&nektar, &turn).await;
    assert!(asked.elapsed() < Duration::from_secs(10));
    assert_eq!(retried(&events), 1);
    let reply = saved_message(&nektar, "chat", "r1").await;
    assert_eq!(reply["finish"], "aborted");
    assert_eq!(nektar.flm.requests().len(), 1);
}

#[tokio::test]
async fn a_message_sent_now_is_read_at_once_by_a_reply_waiting_to_try_again() {
    let (nektar, _pages) = steerable().await;
    nektar.flm.go_wrong(&[Fault::Status(429, Some(50))]);
    let turn = start_slow(&nektar, 0).await;
    flm_asked(&nektar).await;
    steer_with(&nektar, "n1", "r1", json!({"steer": false})).await;
    let asked = std::time::Instant::now();
    send_it_now(&nektar, "n1").await;
    let events = followed(&nektar, &turn).await;
    assert!(asked.elapsed() < Duration::from_secs(10));
    assert_eq!(retried(&events), 1);
    let sent = nektar.flm.requests();
    let last = sent[1]["messages"].as_array().unwrap().last().unwrap();
    assert!(last["content"].as_str().unwrap().contains("Steer n1"));
}

#[tokio::test]
async fn a_summary_is_tried_again_too() {
    let nektar = nektar().await;
    let (_, reply) = asked_hello(&nektar).await;
    assert_eq!(reply["finish"], "stop");
    let second = turn_request(
        "chat",
        question("q2", Some("r1"), "And again"),
        "r2",
        json!({"model": "qwen3:0.6b"}),
    );
    whole_turn(&nektar, second).await;
    nektar
        .flm
        .go_wrong(&[Fault::Status(503, None), Fault::Cut(2)]);
    let events = whole_turn(&nektar, summary_request("chat", "compact", None)).await;
    let end = events.iter().find(|e| e["type"] == "end").unwrap();
    assert_eq!(end["summary"], "Hello there!", "{end}");
    assert_eq!(retried(&events), 2);
}
