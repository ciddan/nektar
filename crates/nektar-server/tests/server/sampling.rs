//! Each model's sampling settings, and what each runner is sent of them.

use super::*;

async fn set_sampling(nektar: &Nektar, settings: Value) -> Reply {
    call(nektar, "POST", "/models/sampling", Some(settings), &PAGE).await
}

#[tokio::test]
async fn a_model_s_sampling_settings_fill_what_its_requests_leave_out() {
    let nektar = nektar().await;
    let gemma = json!({"model": "qwen3:0.6b", "temperature": 1.0, "top_k": 64, "top_p": 0.95,
                       "repetition_penalty": 1.1, "min_p": null});
    let saved = set_sampling(&nektar, gemma).await;
    assert_eq!(saved.status, 200, "{}", saved.text());
    let listed = call(&nektar, "GET", "/models/sampling", None, &PAGE).await;
    let expected = json!({"models": {"qwen3:0.6b": {"temperature": 1.0, "top_k": 64,
                                                    "top_p": 0.95, "repetition_penalty": 1.1}}});
    assert_eq!(listed.json(), expected);
    assert_eq!(saved.json(), expected);

    let mut chat = chat_body("hi");
    chat.as_object_mut().unwrap().remove("temperature");
    let reply = call(&nektar, "POST", "/v1/chat/completions", Some(chat), &[]).await;
    assert_eq!(reply.status, 200);
    let sent = nektar.flm.last().unwrap();
    assert_eq!(
        (
            &sent["temperature"],
            &sent["top_k"],
            &sent["top_p"],
            &sent["repetition_penalty"]
        ),
        (&json!(1.0), &json!(64), &json!(0.95), &json!(1.1))
    );
    assert!(sent.get("min_p").is_none(), "unset: FLM's default holds");

    // a request that sets a field keeps it
    let chat = with(chat_body("hi"), json!({"top_k": 20}));
    call(&nektar, "POST", "/v1/chat/completions", Some(chat), &[]).await;
    let sent = nektar.flm.last().unwrap();
    assert_eq!(
        (&sent["temperature"], &sent["top_k"]),
        (&json!(0.7), &json!(20))
    );

    // with none set, the model has no settings any more
    let cleared = set_sampling(&nektar, json!({"model": "qwen3:0.6b"})).await;
    assert_eq!(cleared.json(), json!({"models": {}}));
    call(
        &nektar,
        "POST",
        "/v1/chat/completions",
        Some(chat_body("hi")),
        &[],
    )
    .await;
    assert!(nektar.flm.last().unwrap().get("top_k").is_none());
}

#[tokio::test]
async fn sampling_settings_are_the_page_s_to_change_and_checked() {
    let nektar = nektar().await;
    let gemma = json!({"model": "qwen3:0.6b", "top_k": 64});
    let foreign = call(
        &nektar,
        "POST",
        "/models/sampling",
        Some(gemma.clone()),
        &[],
    )
    .await;
    assert_eq!(foreign.status, 403);
    let refused = |settings: Value| {
        let nektar = &nektar;
        async move {
            let reply = set_sampling(nektar, settings).await;
            assert_eq!(reply.status, 400, "{}", reply.text());
            reply.json()["error"].as_str().unwrap().to_owned()
        }
    };
    let hot = json!({"model": "qwen3:0.6b", "temperature": 3});
    assert!(refused(hot).await.contains("temperature"));
    let wide = json!({"model": "qwen3:0.6b", "top_p": 1.5});
    assert!(refused(wide).await.contains("Top-p"));
    let unknown = json!({"model": "qwen3:0.6b", "top_z": 3});
    assert!(refused(unknown).await.contains("Expected"));
    assert!(refused(json!({"top_k": 64})).await.contains("Expected"));
    let nameless = json!({"model": " ", "top_k": 64});
    assert!(refused(nameless).await.contains("Name the model"));
    let listed = call(&nektar, "GET", "/models/sampling", None, &PAGE).await;
    assert_eq!(listed.json(), json!({"models": {}}));
}

#[tokio::test]
async fn a_llama_model_gets_the_repetition_penalty_by_llama_server_s_name() {
    let (nektar, llama) = nektar_with_llama(Options::default()).await;
    let settings = json!({"model": "gemma-4-26b-a4b", "temperature": 1.0, "top_k": 64,
                          "top_p": 0.95, "min_p": 0.0, "repetition_penalty": 1.05});
    assert_eq!(set_sampling(&nektar, settings).await.status, 200);
    let chat = llama_chat("gemma-4-26b-a4b");
    let reply = call(&nektar, "POST", "/v1/chat/completions", Some(chat), &[]).await;
    assert_eq!(reply.status, 200, "{}", reply.text());
    let sent = llama.requests().last().unwrap().clone();
    assert_eq!(
        (
            &sent["temperature"],
            &sent["top_k"],
            &sent["top_p"],
            &sent["min_p"],
            &sent["repeat_penalty"]
        ),
        (
            &json!(1.0),
            &json!(64),
            &json!(0.95),
            &json!(0.0),
            &json!(1.05)
        )
    );
    assert!(sent.get("repetition_penalty").is_none());
}

#[tokio::test]
async fn a_model_s_own_temperature_comes_in_place_of_the_page_s_in_a_turn() {
    let nektar = nektar().await;
    let own = json!({"model": "qwen3:0.6b", "temperature": 1.0, "top_k": 64});
    assert_eq!(set_sampling(&nektar, own).await.status, 200);
    let settings = json!({"model": "qwen3:0.6b", "temperature": 0.5});
    let start = turn_request("chat", question("q1", None, "Hi"), "r1", settings.clone());
    let started = call(&nektar, "POST", "/turns", Some(start), &PAGE).await;
    assert_eq!(started.status, 200, "{}", started.text());
    finished_reply(&nektar, "chat", "r1").await;
    // the turn's request, not the title's
    let turn_sent = |requests: Vec<Value>| {
        requests
            .into_iter()
            .rfind(|r| r["max_tokens"] != 24)
            .unwrap()
    };
    let sent = turn_sent(nektar.flm.requests());
    assert_eq!(
        (&sent["temperature"], &sent["top_k"]),
        (&json!(1.0), &json!(64))
    );

    // without its own, the page's
    let own = json!({"model": "qwen3:0.6b", "top_k": 64});
    assert_eq!(set_sampling(&nektar, own).await.status, 200);
    let start = turn_request("chat2", question("q2", None, "Hi"), "r2", settings);
    let started = call(&nektar, "POST", "/turns", Some(start), &PAGE).await;
    assert_eq!(started.status, 200, "{}", started.text());
    finished_reply(&nektar, "chat2", "r2").await;
    let sent = turn_sent(nektar.flm.requests());
    assert_eq!(
        (&sent["temperature"], &sent["top_k"]),
        (&json!(0.5), &json!(64))
    );
}

#[tokio::test]
async fn sampling_fields_a_remote_model_refuses_are_left_out_from_then_on() {
    let (nektar, api) = nektar_with_remote().await;
    let settings = json!({"model": "gpt-fake", "top_k": 40, "top_p": 0.9, "min_p": 0.05});
    assert_eq!(set_sampling(&nektar, settings).await.status, 200);
    for _ in 0..2 {
        let chat = remote_chat("gpt-fake");
        let reply = call(&nektar, "POST", "/v1/chat/completions", Some(chat), &[]).await;
        assert_eq!(reply.status, 200, "{}", reply.text());
    }
    let sent: Vec<(bool, bool, Value)> = api
        .requests()
        .iter()
        .map(|r| {
            (
                r.get("top_k").is_some(),
                r.get("min_p").is_some(),
                r["top_p"].clone(),
            )
        })
        .collect();
    // asked again without each it refuses, and the next time without them at once; what it
    // takes stays
    assert_eq!(
        sent,
        [
            (true, true, json!(0.9)),
            (false, true, json!(0.9)),
            (false, false, json!(0.9)),
            (false, false, json!(0.9)),
        ]
    );
}
