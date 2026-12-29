//! `/v1/responses`, as Codex asks it.

use super::*;

#[tokio::test]
async fn responses_stream_as_responses_events() {
    let nektar = nektar().await;
    let body = json!({
        "model": "qwen3:0.6b", "instructions": "Be brief.", "stream": true,
        "input": [{"type": "message", "role": "user", "content": [{"type": "input_text", "text": "hi"}]}],
        "tools": [{"type": "custom", "name": "apply_patch", "description": "Patch."}],
    });
    let reply = call(&nektar, "POST", "/v1/responses", Some(body), &[]).await;
    assert_eq!(reply.status, 200, "{}", reply.text());
    assert_eq!(reply.header("content-type"), Some("text/event-stream"));
    let events = sse_events(&reply);
    let kinds: Vec<&str> = events.iter().map(|e| e["type"].as_str().unwrap()).collect();
    assert_eq!(kinds.first(), Some(&"response.created"));
    assert_eq!(kinds.last(), Some(&"response.completed"));
    let response = &events.last().unwrap()["response"];
    assert_eq!(response["output"][0]["summary"][0]["text"], "Let me think.");
    assert_eq!(response["output"][1]["content"][0]["text"], "Hello there!");
    assert!(response["usage"]["total_tokens"].as_u64().unwrap() > 0);

    // FLM got a chat request.
    let sent = nektar.flm.last().unwrap();
    assert_eq!(
        sent["messages"][0],
        json!({"role": "system", "content": "Be brief."})
    );
    assert_eq!(
        sent["messages"][1],
        json!({"role": "user", "content": "hi"})
    );
    assert_eq!(sent["tools"][0]["function"]["name"], "apply_patch");
    assert_eq!(sent["stream_options"]["include_usage"], true);
}

#[tokio::test]
async fn responses_without_streaming_answer_one_response() {
    let nektar = nektar().await;
    let body = json!({"model": "qwen3:0.6b", "input": "hi"});
    let reply = call(&nektar, "POST", "/v1/responses", Some(body), &[]).await;
    assert_eq!(reply.status, 200);
    let response = reply.json();
    assert_eq!(response["object"], "response");
    assert_eq!(response["status"], "completed");
    assert_eq!(response["model"], "qwen3:0.6b");
    assert_eq!(response["output"][1]["content"][0]["text"], "Hello there!");
}

#[tokio::test]
async fn responses_are_on_the_monitor_as_chats_that_ended() {
    let nektar = nektar().await;
    for (n, stream) in [(1, true), (2, false)] {
        let body = json!({"model": "qwen3:0.6b", "input": "hi", "stream": stream,
                          "max_output_tokens": 50});
        let reply = call(&nektar, "POST", "/v1/responses", Some(body), &[]).await;
        assert_eq!(reply.status, 200, "{}", reply.text());
        let scheduler = eventually(format!("{n} requests are over"), async || {
            let health = call(&nektar, "GET", "/health", None, &[]).await.json();
            let scheduler = health["scheduler"].clone();
            let over = |how: &str| scheduler[how].as_u64().unwrap_or(0);
            found_if(over("completed") + over("cancelled") == n, scheduler)
        })
        .await;
        assert_eq!(scheduler["completed"], n, "{scheduler}");
        // FLM's own name for the longest answer
        assert_eq!(nektar.flm.last().unwrap()["max_tokens"], 50);
    }
    assert_eq!(recorded_turns(&nektar).await.len(), 2);
}

#[tokio::test]
async fn responses_refuse_what_is_not_a_request() {
    let nektar = nektar().await;
    let empty = call_raw(&nektar, "POST", "/v1/responses", Some(b""), &[]).await;
    assert_eq!(empty.status, 400);
    for body in [&b"not json"[..], b"[1, 2]"] {
        let reply = call_raw(&nektar, "POST", "/v1/responses", Some(body), &[]).await;
        assert_eq!(reply.status, 400);
        assert_eq!(reply.json()["error"]["type"], "invalid_request_error");
    }
    assert!(nektar.flm.last().is_none());

    let down = nektar_with(Options {
        flm_url: Some("http://127.0.0.1:9".into()),
        ..Options::default()
    })
    .await;
    let reply = call(
        &down,
        "POST",
        "/v1/responses",
        Some(json!({"input": "hi"})),
        &[],
    )
    .await;
    assert_eq!(reply.status, 502);
    assert_eq!(reply.json()["error"]["type"], "server_error");
}

#[tokio::test]
async fn codex_going_away_stops_flm() {
    let nektar = nektar().await;
    nektar.flm.set_delay(Duration::from_millis(20));
    let _held = nektar.flm.hold_answer(100);
    let body =
        json!({"model": "qwen3:0.6b", "input": "please be slow", "stream": true}).to_string();
    let mut stream = TcpStream::connect(nektar.server.addr).await.unwrap();
    stream
        .write_all(&request_bytes(
            nektar.port(),
            "POST",
            "/v1/responses",
            Some(body.as_bytes()),
            &[],
        ))
        .await
        .unwrap();
    let mut received = Vec::new();
    let mut buffer = [0; 65536];
    while String::from_utf8_lossy(&received)
        .matches("output_text.delta")
        .count()
        < 3
    {
        let more = stream.read(&mut buffer);
        let n = in_time("the reply comes on", more).await.unwrap();
        assert!(n > 0, "the reply ended early");
        received.extend_from_slice(&buffer[..n]);
    }
    stream.set_zero_linger().unwrap();
    drop(stream);
    assert!(
        nektar.flm.stream_ended(PATIENCE).await,
        "FLM kept streaming after Codex went away"
    );
    assert_eq!(nektar.flm.disconnects(), 1);
}
