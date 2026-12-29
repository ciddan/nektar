//! `/v1/chat/completions` passed on to FLM: what is translated, streamed and recorded.

use super::*;

#[tokio::test]
async fn chat_request_is_translated() {
    let nektar = nektar().await;
    let body = with(
        chat_body("hi"),
        json!({"enable_thinking": false, "max_completion_tokens": 256, "cache_slot": 2,
               "context_compaction": "auto"}),
    );
    let reply = call(
        &nektar,
        "POST",
        "/v1/chat/completions",
        Some(body.clone()),
        &[],
    )
    .await;
    assert_eq!(reply.status, 200);
    let sent = nektar.flm.last().unwrap();
    assert_eq!(sent["think"], false);
    assert!(sent.get("enable_thinking").is_none());
    assert_eq!(sent["max_tokens"], 256);
    assert!(sent.get("max_completion_tokens").is_none());
    assert!(sent.get("cache_slot").is_none() && sent.get("context_compaction").is_none());
    assert_eq!(sent["stream_options"]["include_usage"], true);
    assert_eq!(sent["messages"], body["messages"]);
    assert_eq!(sent["temperature"], 0.7);
}

#[tokio::test]
async fn chat_streams_reasoning_content_and_usage() {
    let nektar = nektar().await;
    let body = with(chat_body("hi"), json!({"enable_thinking": true}));
    let reply = call(&nektar, "POST", "/v1/chat/completions", Some(body), &[]).await;
    assert_eq!(reply.status, 200);
    let events = sse_events(&reply);
    let deltas: Vec<&Value> = events
        .iter()
        .filter_map(|e| e["choices"].as_array().and_then(|c| c.first()))
        .map(|choice| &choice["delta"])
        .collect();
    assert_eq!(deltas[0]["reasoning_content"], "Let me think.");
    let content: String = deltas
        .iter()
        .filter_map(|d| d["content"].as_str())
        .collect();
    assert_eq!(content, "Hello there!");
    assert_eq!(events.last().unwrap()["usage"]["decoding_speed_tps"], 15.0);
    assert!(reply.text().trim_end().ends_with("data: [DONE]"));
}

/// A turn's request on the side, its conversation's title, is counted but not recorded, so the
/// Monitor's turns stay the chat's. Only nektar can say so: a caller's header doesn't.
#[tokio::test]
async fn a_request_on_the_side_is_counted_but_not_recorded() {
    let nektar = nektar().await;
    let events = whole_turn(
        &nektar,
        turn_request(
            "chat",
            question("q1", None, "Hi"),
            "r1",
            json!({"model": "qwen3:0.6b"}),
        ),
    )
    .await;
    assert_eq!(events.last().unwrap()["type"], "title");
    let completed = async |wanted: u64| {
        eventually(format!("{wanted} requests completed"), async || {
            let health = call(&nektar, "GET", "/health", None, &[]).await.json();
            let completed = health["scheduler"]["completed"].as_u64().unwrap_or(0);
            found_if(completed == wanted, completed)
        })
        .await
    };
    // the reply and the title were asked for, and the reply is the turn
    assert_eq!(completed(2).await, 2);
    let turns = call(&nektar, "GET", "/profile", None, &[]).await.json()["turns"].clone();
    assert_eq!(turns.as_array().unwrap().len(), 1, "{turns}");

    let aside = [("X-Nektar-Aside", "1")];
    call(
        &nektar,
        "POST",
        "/v1/chat/completions",
        Some(chat_body("a title")),
        &aside,
    )
    .await;
    assert_eq!(completed(3).await, 3);
    let turns = call(&nektar, "GET", "/profile", None, &[]).await.json()["turns"].clone();
    assert_eq!(turns.as_array().unwrap().len(), 2, "{turns}");
}

#[tokio::test]
async fn chat_turn_is_recorded_for_profile() {
    let nektar = nektar().await;
    call(
        &nektar,
        "POST",
        "/v1/chat/completions",
        Some(chat_body("hi")),
        &[],
    )
    .await;
    let turns = recorded_turns(&nektar).await;
    assert_eq!(turns.len(), 1);
    let turn = &turns[0];
    assert_eq!(turn["model"], "qwen3:0.6b");
    assert_eq!(
        (
            turn["prompt_tokens"].as_u64(),
            turn["completion_tokens"].as_u64()
        ),
        (Some(42), Some(3))
    );
    assert_eq!(
        (turn["load_s"].as_f64(), turn["prefill_s"].as_f64()),
        (Some(0.5), Some(0.25))
    );
    assert_eq!(turn["decode_s"], 0.2);
    assert_eq!(
        (turn["prefill_tps"].as_f64(), turn["decode_tps"].as_f64()),
        (Some(168.0), Some(15.0))
    );
    assert_eq!(turn["prefix_cache"]["lookup"], "hit");
    assert_eq!(turn["cached_tokens"], 30);
    assert!(turn["wall_s"].as_f64().unwrap() > 0.0);
    let health = call(&nektar, "GET", "/health", None, &[]).await.json();
    assert_eq!(health["scheduler"]["completed"], 1);
}

#[tokio::test]
async fn non_streaming_chat_is_recorded_too() {
    let nektar = nektar().await;
    let body = with(chat_body("hi"), json!({"stream": false}));
    let reply = call(&nektar, "POST", "/v1/chat/completions", Some(body), &[]).await;
    assert_eq!(reply.status, 200);
    assert_eq!(
        reply.json()["choices"][0]["message"]["content"],
        "Hello there"
    );
    assert_eq!(recorded_turns(&nektar).await[0]["prompt_tokens"], 42);
}

#[tokio::test]
async fn bad_chat_body_is_400() {
    let nektar = nektar().await;
    let reply = call_raw(
        &nektar,
        "POST",
        "/v1/chat/completions",
        Some(b"[1, 2]"),
        &[],
    )
    .await;
    assert_eq!(reply.status, 400);
}

#[tokio::test]
async fn stopping_a_reply_closes_the_upstream_connection() {
    let nektar = nektar().await;
    nektar.flm.set_delay(Duration::from_millis(20));
    let _held = nektar.flm.hold_answer(100);
    let body = chat_body("please be slow").to_string();
    let mut stream = TcpStream::connect(nektar.server.addr).await.unwrap();
    stream
        .write_all(&request_bytes(
            nektar.port(),
            "POST",
            "/v1/chat/completions",
            Some(body.as_bytes()),
            &[],
        ))
        .await
        .unwrap();
    let mut received = Vec::new();
    let mut buffer = [0; 65536];
    while String::from_utf8_lossy(&received)
        .matches("\"content\"")
        .count()
        < 3
    {
        let more = stream.read(&mut buffer);
        let n = in_time("the reply comes on", more).await.unwrap();
        assert!(n > 0, "the reply ended early");
        received.extend_from_slice(&buffer[..n]);
    }
    // a reset, as a browser's abort sends
    stream.set_zero_linger().unwrap();
    drop(stream);

    assert!(
        nektar.flm.stream_ended(PATIENCE).await,
        "FLM kept streaming after the page went away"
    );
    assert_eq!(nektar.flm.disconnects(), 1);
    let scheduler = eventually("the request is counted as cancelled", async || {
        let health = call(&nektar, "GET", "/health", None, &[]).await.json();
        let scheduler = health["scheduler"].clone();
        found_if(scheduler["cancelled"] == 1, scheduler)
    })
    .await;
    assert_eq!(scheduler["active"], 0);
}
