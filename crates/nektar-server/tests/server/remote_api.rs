//! An OpenAI-compatible API elsewhere, its models beside this machine's.

use super::*;

#[tokio::test]
async fn the_remote_api_s_models_are_listed_beside_flm_s() {
    let (nektar, _api) = nektar_with_remote().await;
    let reply = call(&nektar, "GET", "/v1/models", None, &[]).await;
    assert_eq!(reply.status, 200);
    let models = reply.json()["data"].as_array().unwrap().clone();
    let remote: Vec<&Value> = models.iter().filter(|m| m["runner"] == "remote").collect();
    let ids: Vec<&str> = remote.iter().filter_map(|m| m["id"].as_str()).collect();
    // the embedding model can't chat
    assert_eq!(ids, ["gpt-fake", "vision-fake", "reasoner-fake"]);
    assert!(
        models
            .iter()
            .any(|m| m["id"] == "qwen3:0.6b" && m["runner"] == "flm")
    );
    // its host names it, and a list that gives no context or inputs gets the defaults
    assert_eq!(remote[0]["runner_name"], "127.0.0.1");
    assert_eq!(remote[0]["context_length"], 32768);
    assert_eq!(remote[0]["input_modalities"], json!(["text"]));
    assert_eq!(remote[1]["context_length"], 200000);
    assert_eq!(remote[1]["input_modalities"], json!(["text", "image"]));
    assert_eq!(remote[1]["name"], "Vision Fake");
}

#[tokio::test]
async fn a_chat_for_a_remote_model_goes_there_with_its_key_alone() {
    let (nektar, api) = nektar_with_remote().await;
    let messages = json!([
        {"role": "user", "content": "hi"},
        {"role": "assistant", "content": "Hello", "reasoning_content": "they greet me"},
        {"role": "user", "content": "how are you?"},
    ]);
    let body = with(
        remote_chat("gpt-fake"),
        json!({"enable_thinking": true, "max_completion_tokens": 256, "cache_slot": 2,
               "messages": messages}),
    );
    // as the page sends it, with its own headers and cookie
    let page = [
        ("X-Nektar-UI", "1"),
        ("Cookie", "nektar_session=secret"),
        ("Authorization", "Bearer local-key"),
    ];
    let reply = call(&nektar, "POST", "/v1/chat/completions", Some(body), &page).await;
    assert_eq!(reply.status, 200);
    let content: String = sse_events(&reply)
        .iter()
        .filter_map(|e| {
            e.pointer("/choices/0/delta/content")?
                .as_str()
                .map(str::to_owned)
        })
        .collect();
    assert_eq!(content, "Hello from far away");

    let sent = api.requests().pop().unwrap();
    assert!(sent.get("enable_thinking").is_none() && sent.get("cache_slot").is_none());
    assert_eq!(sent["max_completion_tokens"], 256);
    assert!(sent.get("max_tokens").is_none());
    assert_eq!(sent["stream_options"]["include_usage"], true);
    // its earlier reasoning isn't sent back
    assert_eq!(
        sent["messages"][1],
        json!({"role": "assistant", "content": "Hello"})
    );
    assert_eq!(sent["messages"][2]["content"], "how are you?");
    let headers = api.headers().pop().unwrap();
    assert_eq!(headers["authorization"], format!("Bearer {OPENAI_KEY}"));
    for name in ["cookie", "x-nektar-ui", "origin"] {
        assert!(headers.get(name).is_none(), "{name} stays here");
    }

    let turns = recorded_turns(&nektar).await;
    assert_eq!(turns[0]["runner"], "remote");
    assert_eq!(turns[0]["model"], "gpt-fake");
    let health = call(&nektar, "GET", "/health", None, &[]).await.json();
    assert_eq!(health["runner"], "remote");
    assert_eq!(health["context_tokens"], 32768);
    assert_eq!(health["runners"]["remote"], true);
    assert_eq!(health["system"]["engine_rss_gb"], 0.0);
    // nothing of FLM's was touched
    assert!(nektar.flm.last().is_none());
}

#[tokio::test]
async fn a_field_a_remote_model_refuses_is_left_out_from_then_on() {
    let (nektar, api) = nektar_with_remote().await;
    for _ in 0..2 {
        let reply = call(
            &nektar,
            "POST",
            "/v1/chat/completions",
            Some(remote_chat("reasoner-fake")),
            &[],
        )
        .await;
        assert_eq!(reply.status, 200, "{}", reply.text());
    }
    let temperatures: Vec<bool> = api
        .requests()
        .iter()
        .map(|r| r.get("temperature").is_some())
        .collect();
    // asked again without it, and the next time without it at once
    assert_eq!(temperatures, [true, false, false]);
    // another model keeps it
    call(
        &nektar,
        "POST",
        "/v1/chat/completions",
        Some(remote_chat("gpt-fake")),
        &[],
    )
    .await;
    assert_eq!(api.requests().last().unwrap()["temperature"], 0.7);
}

#[tokio::test]
async fn a_response_of_a_remote_model_does_without_a_field_it_refuses_too() {
    let (nektar, api) = nektar_with_remote().await;
    let body = json!({"model": "reasoner-fake", "input": "hi", "temperature": 0.7,
                      "max_output_tokens": 50});
    let reply = call(&nektar, "POST", "/v1/responses", Some(body), &[]).await;
    assert_eq!(reply.status, 200, "{}", reply.text());
    let asked = api.requests();
    assert_eq!(asked.len(), 2);
    assert_eq!(asked[1].get("temperature"), None);
    assert_eq!(asked[1]["max_tokens"], 50);
}

#[tokio::test]
async fn a_remote_api_refusing_the_key_leaves_the_other_models_listed() {
    let api = FakeOpenAi::start(0).await.unwrap();
    let nektar = nektar_with(Options {
        remote_url: Some(api.url()),
        remote_key: Some("sk-wrong".to_owned()),
        ..Options::default()
    })
    .await;
    let models = call(&nektar, "GET", "/v1/models", None, &[]).await.json();
    let models = models["data"].as_array().unwrap();
    assert!(!models.is_empty());
    assert!(models.iter().all(|m| m["runner"] == "flm"));
    let status = call(&nektar, "GET", "/remote", None, &PAGE).await.json();
    assert_eq!(
        status["error"],
        "127.0.0.1 answered: Incorrect API key provided."
    );
    assert_eq!(status["key_from_env"], true);
    let health = call(&nektar, "GET", "/health", None, &[]).await.json();
    assert_eq!(health["runners"]["remote"], false);
}

#[tokio::test]
async fn health_answers_with_only_the_remote_api() {
    let api = FakeOpenAi::start(0).await.unwrap();
    let nektar = nektar_with(Options {
        flm_url: Some(nowhere()),
        remote_url: Some(api.url()),
        remote_key: Some(OPENAI_KEY.to_owned()),
        ..Options::default()
    })
    .await;
    let health = call(&nektar, "GET", "/health", None, &[]).await;
    assert_eq!(health.status, 200);
    assert_eq!(health.json()["runners"]["flm"], false);
    assert_eq!(health.json()["runners"]["remote"], true);
    let models = call(&nektar, "GET", "/v1/models", None, &[]).await.json();
    assert_eq!(models["data"].as_array().unwrap().len(), 3);
}

#[tokio::test]
async fn the_remote_api_is_set_up_from_the_page_and_its_key_kept_apart() {
    use std::os::unix::fs::PermissionsExt;

    let api = FakeOpenAi::start(0).await.unwrap();
    let nektar = nektar().await;
    let before = call(&nektar, "GET", "/remote", None, &PAGE).await.json();
    assert_eq!(before["settings"]["url"], Value::Null);
    assert!(before.get("name").is_none());

    let change = [("X-Nektar-UI", "1"), ("Content-Type", "application/json")];
    let settings = json!({"url": api.url(), "name": "Far", "models": "vision-fake, gpt-fake",
                          "context": 65536, "key": OPENAI_KEY});
    let saved = call(&nektar, "POST", "/remote/settings", Some(settings), &change).await;
    assert_eq!(saved.status, 200, "{}", saved.text());
    let status = saved.json();
    assert_eq!(status["name"], "Far");
    assert_eq!(status["has_key"], true);
    assert_eq!(status["models"], json!(["vision-fake", "gpt-fake"]));
    assert!(
        !saved.text().contains(OPENAI_KEY),
        "the key never goes back to the page"
    );

    let config = fs::read_to_string(nektar.dir.path().join("config.toml")).unwrap();
    assert!(config.contains("[remote_api]") && config.contains("context = 65536"));
    assert!(!config.contains(OPENAI_KEY));
    let key_file = nektar.dir.path().join("remote-api-key");
    assert_eq!(fs::read_to_string(&key_file).unwrap().trim(), OPENAI_KEY);
    assert_eq!(
        fs::metadata(&key_file).unwrap().permissions().mode() & 0o777,
        0o600
    );

    // the models the settings name, in their order, with the settings' context where the list
    // gives none
    let models = call(&nektar, "GET", "/v1/models", None, &[]).await.json();
    let remote: Vec<Value> = models["data"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|m| m["runner"] == "remote")
        .cloned()
        .collect();
    assert_eq!(remote[0]["id"], "vision-fake");
    assert_eq!(remote[0]["context_length"], 200000);
    assert_eq!(remote[1]["context_length"], 65536);
    assert_eq!(remote[1]["runner_name"], "Far");
    let reply = call(
        &nektar,
        "POST",
        "/v1/chat/completions",
        Some(remote_chat("gpt-fake")),
        &[],
    )
    .await;
    assert_eq!(reply.status, 200);

    // saved again without a key, it keeps the one there is; with null, it goes
    let again = json!({"url": api.url(), "name": "Far"});
    let status = call(&nektar, "POST", "/remote/settings", Some(again), &change)
        .await
        .json();
    assert_eq!(status["has_key"], true);
    let without = json!({"url": api.url(), "key": null});
    let status = call(&nektar, "POST", "/remote/settings", Some(without), &change)
        .await
        .json();
    assert_eq!(status["has_key"], false);
    assert!(!key_file.exists());
    assert_eq!(
        status["error"],
        "127.0.0.1 answered: Incorrect API key provided."
    );

    // and with no address, there is none
    let none = json!({"url": ""});
    let status = call(&nektar, "POST", "/remote/settings", Some(none), &change)
        .await
        .json();
    assert!(status.get("name").is_none());
    let models = call(&nektar, "GET", "/v1/models", None, &[]).await.json();
    assert!(
        models["data"]
            .as_array()
            .unwrap()
            .iter()
            .all(|m| m["runner"] != "remote")
    );
}

#[tokio::test]
async fn the_remote_settings_are_only_for_the_page() {
    let nektar = nektar().await;
    let plain = [("Content-Type", "application/json")];
    let settings = json!({"url": "http://127.0.0.1:9/v1", "key": "sk-x"});
    let reply = call(&nektar, "POST", "/remote/settings", Some(settings), &plain).await;
    assert_eq!(reply.status, 403);
    let foreign = [("X-Nektar-UI", "1"), ("Origin", "https://example.com")];
    assert_eq!(
        call(&nektar, "GET", "/remote", None, &foreign).await.status,
        403
    );
    let bad = json!({"url": "ftp://example.com"});
    let change = [("X-Nektar-UI", "1"), ("Content-Type", "application/json")];
    let reply = call(&nektar, "POST", "/remote/settings", Some(bad), &change).await;
    assert_eq!(reply.status, 400);
}
