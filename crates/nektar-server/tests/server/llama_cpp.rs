//! llama.cpp beside FLM: which runner a chat goes to, and what each turn is recorded with.

use super::*;

#[tokio::test]
async fn a_llama_turns_parts_are_counted_by_its_models_tokenizer_when_asked_for() {
    let (nektar, llama) = nektar_with_llama(Options::default()).await;
    let mut chat = llama_chat("gemma-4-26b-a4b");
    chat["messages"] = json!([
        {"role": "system", "content": "Be brief, please."},
        {"role": "user", "content": "hi there"},
    ]);
    let reply = call(&nektar, "POST", "/v1/chat/completions", Some(chat), &[]).await;
    assert_eq!(reply.status, 200, "{}", reply.text());
    // nothing counted until the turn is asked for
    let counted = async || !llama.tokenized().is_empty();
    never_within("its parts are counted", Duration::from_millis(50), counted).await;

    let profile =
        || async { call(&nektar, "GET", "/profile", None, &[]).await.json()["turns"].clone() };
    let turns = profile().await;
    let last = turns.as_array().unwrap().last().unwrap();
    assert_eq!(last["parts_counted"], true, "{last}");
    // a token a word, as the stand-in counts
    assert_eq!(last["parts"]["system"], 3);
    assert_eq!(last["parts"]["messages"], 2);
    assert_eq!(last["parts"]["tools"], 0);
    assert_eq!(last["pictures"], 0);
    assert!(
        last.get("text_tokens").is_none(),
        "no pictures to tell apart"
    );
    assert_eq!(llama.tokenized(), ["Be brief, please.", "hi there"]);
    assert!(llama.input_counted().is_empty());

    // counted once
    assert_eq!(profile().await, turns);
    assert_eq!(llama.tokenized().len(), 2);
}

#[tokio::test]
async fn a_llama_turns_pictures_are_told_from_its_template_by_counting_it_again_without_them() {
    let (nektar, llama) = nektar_with_llama(Options::default()).await;
    let picture = "data:image/png;base64,cG5n";
    let mut chat = llama_chat("gemma-4-26b-a4b");
    chat["messages"] = json!([{"role": "user", "content": [
        {"type": "text", "text": "what is this"},
        {"type": "image_url", "image_url": {"url": picture}},
    ]}]);
    let reply = call(&nektar, "POST", "/v1/chat/completions", Some(chat), &[]).await;
    assert_eq!(reply.status, 200, "{}", reply.text());

    let turns = call(&nektar, "GET", "/profile", None, &[]).await.json()["turns"].clone();
    let last = turns.as_array().unwrap().last().unwrap();
    assert_eq!(last["parts"]["messages"], 3);
    assert_eq!(
        last["parts"]["files"], 0,
        "the tokenizer doesn't count pictures"
    );
    assert_eq!(last["pictures"], 1);
    // the one message's 3 template tokens and its 3 words, counted again without the picture
    assert_eq!(last["text_tokens"], 6);
    let counted = llama.input_counted();
    assert_eq!(counted.len(), 1);
    assert_eq!(counted[0]["model"], "gemma-4-26b-a4b");
    assert_eq!(
        counted[0]["messages"][0]["content"],
        json!([{"type": "text", "text": "what is this"}])
    );
    assert!(counted[0].get("stream").is_none());
}

#[tokio::test]
async fn an_flm_turns_parts_stay_a_guess() {
    let nektar = nektar().await;
    let chat = json!({"model": "qwen3:0.6b", "stream": true,
                      "messages": [{"role": "user", "content": "hi there"}]});
    let reply = call(&nektar, "POST", "/v1/chat/completions", Some(chat), &[]).await;
    assert_eq!(reply.status, 200, "{}", reply.text());
    let turns = call(&nektar, "GET", "/profile", None, &[]).await.json()["turns"].clone();
    let last = turns.as_array().unwrap().last().unwrap().clone();
    assert_eq!(
        last["parts"]["messages"], 3,
        "8 characters, at three to a token"
    );
    assert!(last.get("parts_counted").is_none());
}

#[tokio::test]
async fn models_lists_both_runners_with_what_each_model_runs_with() {
    let (nektar, _llama) = nektar_with_llama(Options::default()).await;
    let reply = call(&nektar, "GET", "/v1/models", None, &[]).await;
    assert_eq!(reply.status, 200);
    let list = reply.json();
    let models = list["data"].as_array().unwrap();
    let ids: Vec<&str> = models.iter().map(|m| m["id"].as_str().unwrap()).collect();
    assert_eq!(
        ids,
        [
            "qwen3.6-hauhau:35b-a3b",
            "qwen3:0.6b",
            "gemma-4-26b-a4b",
            "qwen3-4b",
            "broken"
        ]
    );
    let model = |id: &str| models.iter().find(|m| m["id"] == id).unwrap();
    assert_eq!(model("qwen3:0.6b")["runner"], "flm");
    let gemma = model("gemma-4-26b-a4b");
    assert_eq!(gemma["owned_by"], "llama.cpp");
    assert_eq!(gemma["runner"], "llama.cpp");
    assert_eq!(gemma["input_modalities"], json!(["text", "image"]));
    assert_eq!(
        gemma["context_length"], 8192,
        "the preset's, not the trained 262144"
    );
    assert_eq!(gemma["loaded"], false);
    assert!(gemma.get("status").is_none());
    assert!(model("qwen3-4b").get("context_length").is_none());
}

#[tokio::test]
async fn a_chat_for_a_llama_model_loads_it_there_and_records_its_timings() {
    let (nektar, llama) = nektar_with_llama(Options::default()).await;
    let reply = call(
        &nektar,
        "POST",
        "/v1/chat/completions",
        Some(llama_chat("gemma-4-26b-a4b")),
        &[],
    )
    .await;
    assert_eq!(reply.status, 200, "{}", reply.text());
    assert_eq!(content_of(&reply), "Hello from llama");
    assert_eq!(llama.loads(), ["gemma-4-26b-a4b"]);
    assert!(nektar.flm.requests().is_empty(), "FLM wasn't asked");

    // the reply began with the load, so the page could say so
    let events = sse_events(&reply);
    assert_eq!(
        events[0],
        json!({"object": "nektar.load", "model": "gemma-4-26b-a4b", "state": "loading"})
    );
    assert_eq!(events[1]["object"], "nektar.load");
    assert_eq!(events[1]["state"], "loaded");
    assert!(
        events[1]["load_s"].as_f64().unwrap() >= 0.25,
        "{}",
        events[1]
    );

    let sent = llama.requests().pop().unwrap();
    assert_eq!(
        sent["chat_template_kwargs"],
        json!({"enable_thinking": false})
    );
    assert_eq!(sent["max_tokens"], 64);
    assert!(sent.get("think").is_none() && sent.get("enable_thinking").is_none());

    let turns = recorded_turns(&nektar).await;
    let turn = &turns[0];
    assert_eq!(turn["runner"], "llama.cpp");
    assert_eq!(turn["model"], "gemma-4-26b-a4b");
    assert!(turn["load_s"].as_f64().unwrap() >= 0.25, "{turn}");
    assert_eq!(turn["prefill_s"], 0.25);
    assert_eq!(turn["decode_s"], 0.2);
    assert_eq!(turn["decode_tps"], 15.0);
    assert_eq!(turn["prompt_tokens"], 42);
    assert_eq!(turn["cached_tokens"], 30);
    assert_eq!(turn["draft_tokens"], 4);
    assert_eq!(turn["draft_accepted"], 3);

    let health = call(&nektar, "GET", "/health", None, &[]).await.json();
    assert_eq!(health["arch"], "llama.cpp");
    assert_eq!(health["runner"], "llama.cpp");
    assert_eq!(health["model"], "gemma-4-26b-a4b");
    assert_eq!(health["context_tokens"], 8192);
    assert_eq!(
        health["runners"],
        json!({"flm": true, "llama.cpp": true, "remote": null})
    );

    // loaded now: the next chat doesn't load it again
    let reply = call(
        &nektar,
        "POST",
        "/v1/chat/completions",
        Some(llama_chat("gemma-4-26b-a4b")),
        &[],
    )
    .await;
    assert_eq!(reply.status, 200);
    assert_eq!(llama.loads(), ["gemma-4-26b-a4b"]);
    assert!(
        sse_events(&reply)
            .iter()
            .all(|event| event["object"] != "nektar.load"),
        "no load, no load events: {}",
        reply.text()
    );
}

#[tokio::test]
async fn one_model_stays_in_memory_across_the_runners() {
    let (nektar, llama) = nektar_with_llama(Options::default()).await;
    let ask = async |model: &str| {
        let reply = call(
            &nektar,
            "POST",
            "/v1/chat/completions",
            Some(llama_chat(model)),
            &[],
        )
        .await;
        assert_eq!(reply.status, 200, "{model}: {}", reply.text());
    };
    ask("gemma-4-26b-a4b").await;
    // another of llama.cpp's models takes the first one's place
    ask("qwen3-4b").await;
    assert_eq!(llama.unloads(), ["gemma-4-26b-a4b"]);
    assert_eq!(llama.loaded(), ["qwen3-4b"]);
    // one of FLM's frees llama.cpp's
    ask("qwen3:0.6b").await;
    assert_eq!(llama.unloads(), ["gemma-4-26b-a4b", "qwen3-4b"]);
    assert!(llama.loaded().is_empty());
    assert_eq!(nektar.flm.requests().len(), 1);
    // and the next of FLM's doesn't ask llama.cpp again
    ask("qwen3:0.6b").await;
    assert_eq!(llama.unloads().len(), 2);
}

#[tokio::test]
async fn each_listed_model_says_what_it_can_do_about_reasoning() {
    let (nektar, llama) = nektar_with_llama(Options::default()).await;
    let caps_of = async |id: &str| {
        let list = call(&nektar, "GET", "/v1/models", None, &[]).await.json();
        let model = list["data"]
            .as_array()
            .unwrap()
            .iter()
            .find(|m| m["id"] == id)
            .cloned();
        model.unwrap_or_else(|| panic!("{id} isn't listed: {list}"))["reasoning"].clone()
    };
    // FLM's: from the catalog, on and off for Qwen 3; none said: it doesn't reason
    let qwen = caps_of("qwen3:0.6b").await;
    assert_eq!(
        (
            qwen["kind"].clone(),
            qwen["levels"].clone(),
            qwen["off"].clone()
        ),
        (json!("levels"), json!([]), json!(true))
    );
    assert_eq!(caps_of("qwen3.6-hauhau:35b-a3b").await["kind"], "none");

    // llama.cpp's, before it has loaded: its header says nothing of thinking here
    llama.set_template_caps(
        "qwen3-4b",
        json!({"reasoning_effort_levels": ["low", "high", "xhigh"],
               "reasoning_effort_rejected": ["minimal", "medium", "max"]}),
        Some("high"),
    );
    assert_eq!(caps_of("qwen3-4b").await["kind"], "none");
    assert!(llama.props_asked().is_empty(), "{:?}", llama.props_asked());
    // loaded: its template's levels, and the one it uses when sent none
    llama.set_loaded("qwen3-4b");
    let caps = caps_of("qwen3-4b").await;
    assert_eq!(caps["levels"], json!(["low", "high", "xhigh"]));
    assert_eq!(
        (caps["default"].clone(), caps["via"].clone()),
        (json!("high"), json!("native"))
    );
    // asked once per server
    caps_of("qwen3-4b").await;
    assert_eq!(llama.props_asked(), ["qwen3-4b"]);
}

#[tokio::test]
async fn a_model_llama_cpp_had_loaded_before_is_freed_for_flm() {
    let (nektar, llama) = nektar_with_llama(Options::default()).await;
    llama.set_loaded("qwen3-4b");
    let reply = call(
        &nektar,
        "POST",
        "/v1/chat/completions",
        Some(chat_body("hi")),
        &[],
    )
    .await;
    assert_eq!(reply.status, 200);
    assert_eq!(llama.unloads(), ["qwen3-4b"]);
}

#[tokio::test]
async fn a_failed_load_is_a_502_that_says_why() {
    let (nektar, _llama) = nektar_with_llama(Options::default()).await;
    let mut body = llama_chat("broken");
    body["stream"] = json!(false);
    let reply = call(&nektar, "POST", "/v1/chat/completions", Some(body), &[]).await;
    assert_eq!(reply.status, 502);
    let error = reply.json()["error"].to_string();
    assert!(
        error.contains(
            "couldn't load broken (exit code 1). Nektar didn't start this llama-server, \
             so its log is wherever it runs."
        ),
        "{error}"
    );
}

#[tokio::test]
async fn a_failed_load_in_a_streamed_reply_is_an_error_event() {
    let (nektar, llama) = nektar_with_llama(Options::default()).await;
    let reply = call(
        &nektar,
        "POST",
        "/v1/chat/completions",
        Some(llama_chat("broken")),
        &[],
    )
    .await;
    // the reply had begun, with the load
    assert_eq!(reply.status, 200);
    let events = sse_events(&reply);
    assert_eq!(events.len(), 2, "{}", reply.text());
    assert_eq!(events[0]["state"], "loading");
    let error = events[1]["error"]["message"].as_str().unwrap();
    assert!(
        error.contains("couldn't load broken (exit code 1)"),
        "{error}"
    );
    assert!(
        llama.requests().is_empty(),
        "no chat for a model not loaded"
    );
}

#[tokio::test]
async fn with_flm_down_llama_cpp_s_models_are_the_list() {
    let (nektar, _llama) = nektar_with_llama(Options {
        flm_url: Some(nowhere()),
        ..Options::default()
    })
    .await;
    let health = call(&nektar, "GET", "/health", None, &[]).await;
    assert_eq!(health.status, 200, "{}", health.text());
    assert_eq!(
        health.json()["runners"],
        json!({"flm": false, "llama.cpp": true, "remote": null})
    );
    let models = call(&nektar, "GET", "/v1/models", None, &[]).await;
    assert_eq!(models.status, 200);
    assert_eq!(
        model_ids(&models),
        ["gemma-4-26b-a4b", "qwen3-4b", "broken"]
    );
}

#[tokio::test]
async fn responses_go_to_the_model_s_runner() {
    let (nektar, llama) = nektar_with_llama(Options::default()).await;
    let body = json!({"model": "qwen3-4b", "input": "hi", "stream": false});
    let reply = call(&nektar, "POST", "/v1/responses", Some(body), &[]).await;
    assert_eq!(reply.status, 200, "{}", reply.text());
    assert_eq!(llama.requests().len(), 1);
    assert!(nektar.flm.requests().is_empty());
}

#[tokio::test]
async fn the_flm_serve_nektar_started_gives_up_its_model_for_llama_cpp() {
    let flm_url = nowhere();
    let (nektar, llama) = nektar_with_llama(Options {
        flm_cli: true,
        start_flm: true,
        flm_url: Some(flm_url.clone()),
        config_file: Some("[flm_serve]\nmodel = \"qwen3:0.6b\"\n"),
        ..Options::default()
    })
    .await;
    nektar.serve_state("running").await;
    let port = flm_url.rsplit(':').next().unwrap();
    assert!(
        nektar
            .serve_log()
            .contains(&format!("serve qwen3:0.6b --port {port}"))
    );

    let reply = call(
        &nektar,
        "POST",
        "/v1/chat/completions",
        Some(llama_chat("gemma-4-26b-a4b")),
        &[],
    )
    .await;
    assert_eq!(reply.status, 200, "{}", reply.text());
    // started again without its model; its settings stand
    let log = nektar.serve_log();
    assert!(
        log.starts_with(&format!("[FLM]  serve --port {port}")),
        "{log}"
    );
    let status = nektar.serve_status().await;
    assert_eq!(status["applied"], true);
    assert_eq!(status["settings"]["model"], "qwen3:0.6b");

    // one of FLM's models goes to it once it answers, and frees llama.cpp's
    let reply = call(
        &nektar,
        "POST",
        "/v1/chat/completions",
        Some(chat_body("hi")),
        &[],
    )
    .await;
    assert_eq!(reply.status, 200, "{}", reply.text());
    assert_eq!(llama.unloads(), ["gemma-4-26b-a4b"]);
    // having been asked for a model, it holds one again: the next llama.cpp chat empties it
    let reply = call(
        &nektar,
        "POST",
        "/v1/chat/completions",
        Some(llama_chat("qwen3-4b")),
        &[],
    )
    .await;
    assert_eq!(reply.status, 200);
    nektar.serve_state("running").await;
    nektar.server.shutdown().await;
}
