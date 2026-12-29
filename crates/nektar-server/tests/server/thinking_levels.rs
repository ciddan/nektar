//! Levels of reasoning, as each runner takes them, and the room they leave the answer.

use super::*;

/// A turn in `conversation` whose conversation asks for reasoning at `level` (none: as Settings
/// say), on `model`; its reply once written.
async fn turn_at(nektar: &Nektar, conversation: &str, level: Option<&str>, model: &str) -> Value {
    let mut start = turn_request(
        conversation,
        question("q1", None, "Hi"),
        "r1",
        json!({"model": model}),
    );
    start["conversation"]["reasoning"] = json!(level);
    let started = call(nektar, "POST", "/turns", Some(start), &PAGE).await;
    assert_eq!(started.status, 200, "{}", started.text());
    let reply = finished_reply(nektar, conversation, "r1").await;
    // the model is asked for its title too, which is not to count among a later turn's requests
    all_quiet(nektar).await;
    reply
}

#[tokio::test]
async fn a_chat_s_level_goes_to_flm_in_its_names_and_its_default_is_sent_as_what_it_is() {
    let nektar = nektar().await;
    // the turn's own request, not the title's after it
    let sent_at = |before: usize| nektar.flm.requests()[before].clone();
    // Qwen 3 on FLM thinks on and off: no level of its own
    let before = nektar.flm.requests().len();
    let reply = turn_at(&nektar, "off", Some("none"), "qwen3:0.6b").await;
    let sent = sent_at(before);
    assert_eq!(
        (sent["think"].clone(), sent.get("reasoning_effort")),
        (json!(false), None)
    );
    assert!(sent.get("reasoning").is_none());
    assert_eq!(reply["stats"]["reasoning"], json!({"level": "none"}));
    // none kept: Settings' default, here the old on/off setting's off
    let settings = json!({"reason": false});
    call(&nektar, "PUT", "/store/settings", Some(settings), &PAGE).await;
    let before = nektar.flm.requests().len();
    turn_at(&nektar, "old", None, "qwen3:0.6b").await;
    assert_eq!(sent_at(before)["think"], false);
    // the model's default: FLM keeps the last level sent, so it's sent as the one it is
    call(
        &nektar,
        "PUT",
        "/store/settings",
        Some(json!({"reasoning": "default"})),
        &PAGE,
    )
    .await;
    let before = nektar.flm.requests().len();
    let reply = turn_at(&nektar, "default", None, "qwen3:0.6b").await;
    assert_eq!(sent_at(before)["think"], true);
    assert_eq!(reply["stats"]["reasoning"], json!({"level": "high"}));
}

#[tokio::test]
async fn llama_cpp_gets_the_template_s_level_and_a_level_it_hasn_t_is_clamped_in_the_stats() {
    let (nektar, llama) = nektar_with_llama(Options::default()).await;
    llama.set_template_caps(
        "qwen3-4b",
        json!({"reasoning_effort_levels": ["low", "high", "xhigh"],
               "reasoning_effort_rejected": ["minimal", "medium", "max"]}),
        Some("high"),
    );
    // not loaded yet: its levels are asked once it is, before the request goes
    let reply = turn_at(&nektar, "chat", Some("medium"), "qwen3-4b").await;
    assert_eq!(reply["finish"], "stop", "{reply}");
    // the turn's own request, not the title's after it
    let sent = llama.requests()[0].clone();
    assert_eq!(sent["reasoning_effort"], "low");
    assert_eq!(sent["chat_template_kwargs"]["enable_thinking"], true);
    assert_eq!(
        reply["stats"]["reasoning"],
        json!({"level": "low", "asked": "medium"})
    );
    assert_eq!(llama.props_asked(), ["qwen3-4b"]);
    // and the chat keeps what it asked for: the model is global
    let detail = call(&nektar, "GET", "/store/conversations/chat", None, &PAGE)
        .await
        .json();
    assert_eq!(detail["reasoning"], "medium");
}

#[tokio::test]
async fn a_thinking_round_on_llama_cpp_leaves_its_answer_room_before_the_context_ends() {
    let (nektar, llama) = llama_with_levels().await;
    let reply = turn_at(&nektar, "chat", Some("high"), "gemma-4-26b-a4b").await;
    assert_eq!(reply["finish"], "stop", "{reply}");
    let sent = llama.requests()[0].clone();
    assert!(sent.get("reasoning_room").is_none());
    assert_eq!(sent["reasoning_budget_message"], "Time to answer.");
    let budget = sent["reasoning_budget_tokens"].as_u64().unwrap();
    let most = sent["max_tokens"].as_u64().unwrap();
    // the budget, the closing line and the answer's reserve, within the context
    let reserve = most - budget - 16;
    assert!((2048..=8192).contains(&reserve), "{sent}");
    assert!(most < 8192 && budget > 1024, "{sent}");

    // a set output limit is the answer's reserve
    let mut start = turn_request(
        "limit",
        question("q1", None, "Hi"),
        "r1",
        json!({"model": "gemma-4-26b-a4b", "maxTokens": 1500}),
    );
    start["conversation"]["reasoning"] = json!("high");
    let before = llama.requests().len();
    call(&nektar, "POST", "/turns", Some(start), &PAGE).await;
    finished_reply(&nektar, "limit", "r1").await;
    let sent = llama.requests()[before].clone();
    let budget = sent["reasoning_budget_tokens"].as_u64().unwrap();
    assert_eq!(
        sent["max_tokens"].as_u64().unwrap(),
        budget + 16 + 1500,
        "{sent}"
    );
}

#[tokio::test]
async fn a_round_left_too_little_room_to_think_answers_without_thinking() {
    let (nektar, llama) = llama_with_levels().await;
    // about 2,800 tokens of room are left: the answer's 2,048, and not enough to think in
    let mut start = stored_conversation(&nektar, 8000, None).await;
    start["settings"]["model"] = json!("gemma-4-26b-a4b");
    start["conversation"]["reasoning"] = json!("high");
    let started = call(&nektar, "POST", "/turns", Some(start), &PAGE).await;
    assert_eq!(started.status, 200, "{}", started.text());
    let reply = finished_reply(&nektar, "long", "a2").await;
    assert_eq!(reply["finish"], "stop", "{reply}");
    let sent = llama.requests()[0].clone();
    // the prompt begins as the rounds before it did, so the runner's cache still matches
    assert_eq!(sent["reasoning_budget_tokens"], 0, "{sent}");
    assert_eq!(sent["reasoning_effort"], "high");
    assert_eq!(sent["chat_template_kwargs"]["enable_thinking"], true);
    assert_eq!(
        reply["stats"]["reasoning"],
        json!({"level": "high", "skipped": true})
    );
}

#[tokio::test]
async fn suggestions_on_llama_cpp_keep_the_turns_prompt_and_do_not_think() {
    let (nektar, llama) = llama_with_levels().await;
    let prompt = json!({"name": "Suggesting", "text": "Be brief.", "updated": 5, "suggest": true});
    call(&nektar, "PUT", "/store/prompts/s", Some(prompt), &PAGE).await;
    let mut start = turn_request(
        "chat",
        question("q1", None, "Hi"),
        "r1",
        json!({"model": "gemma-4-26b-a4b"}),
    );
    start["conversation"]["promptId"] = json!("s");
    start["conversation"]["reasoning"] = json!("high");
    let events = whole_turn(&nektar, start).await;
    assert!(events.last().unwrap()["fields"]["suggestions"].is_array());

    let requests = llama.requests();
    let (turn, asked) = (&requests[0], requests.last().unwrap());
    // what a template writes the prompt from: the level, whether to think, the tools
    for field in ["reasoning_effort", "chat_template_kwargs", "tools"] {
        assert_eq!(asked.get(field), turn.get(field), "{field}");
    }
    let sent = turn["messages"].as_array().unwrap();
    let messages = asked["messages"].as_array().unwrap();
    assert_eq!(&messages[..sent.len()], &sent[..]);
    let thought = &finished_reply(&nektar, "chat", "r1").await["reasoning"];
    assert!(thought.is_string());
    assert_eq!(&messages[sent.len()]["reasoning_content"], thought);
    assert_eq!(asked["reasoning_budget_tokens"], 0);
    assert_eq!(asked["max_tokens"], 1024);
}

#[tokio::test]
async fn a_llama_cpp_model_told_to_write_no_calls_has_their_token_forbidden() {
    let (nektar, llama) = llama_with_levels().await;
    let mut body = json!({"model": "gemma-4-26b-a4b", "stream": false,
        "messages": [{"role": "user", "content": "Write a note."}],
        "tools": [{"type": "function", "function": {"name": "run", "parameters": {}}}],
        "tool_choice": "none", "forbid_calls": true});
    let sent = async |body: &Value| {
        let path = "/v1/chat/completions";
        let reply = call(&nektar, "POST", path, Some(body.clone()), &PAGE).await;
        assert_eq!(reply.status, 200, "{}", reply.text());
        llama.requests().pop().unwrap()
    };
    let asked = sent(&body).await;
    // only the mark that is one token: the pieces of the other are in other words too
    let forbidden = json!([[fake_flm::CALL_TOKEN, false]]);
    assert_eq!(asked["logit_bias"], forbidden);
    assert!(asked.get("forbid_calls").is_none());
    // the prompt is made of the same, for the runner's cache
    assert_eq!(asked["tools"], body["tools"]);

    body["forbid_calls"] = json!(false);
    let asked = sent(&body).await;
    assert!(asked.get("logit_bias").is_none() && asked.get("forbid_calls").is_none());
}

#[tokio::test]
async fn a_remote_api_gets_the_level_as_reasoning_effort() {
    let (nektar, api) = nektar_with_remote().await;
    let mut body = remote_chat("reasoner-fake");
    body["reasoning"] = json!("xhigh");
    let reply = call(&nektar, "POST", "/v1/chat/completions", Some(body), &[]).await;
    assert_eq!(reply.status, 200, "{}", reply.text());
    let sent = api.requests().last().cloned().unwrap();
    assert_eq!(sent["reasoning_effort"], "xhigh");
    assert!(sent.get("reasoning").is_none());
    // the model's own: nothing
    let mut body = remote_chat("reasoner-fake");
    body["reasoning"] = json!("default");
    call(&nektar, "POST", "/v1/chat/completions", Some(body), &[]).await;
    assert!(
        api.requests()
            .last()
            .unwrap()
            .get("reasoning_effort")
            .is_none()
    );
}

#[tokio::test]
async fn a_level_a_remote_model_refuses_is_dropped_for_it_and_the_chat_is_told() {
    let (nektar, api) = nektar_with_remote().await;
    let caps_of = async |id: &str| {
        let list = call(&nektar, "GET", "/v1/models", None, &[]).await.json();
        let model = list["data"]
            .as_array()
            .unwrap()
            .iter()
            .find(|m| m["id"] == id)
            .cloned();
        model.unwrap()["reasoning"].clone()
    };
    assert_eq!(caps_of("reasoner-fake").await["off"], true);
    // it takes low but not none: asked again without the level
    let reply = turn_at(&nektar, "chat", Some("none"), "reasoner-fake").await;
    assert_eq!(reply["finish"], "stop", "{reply}");
    let sent: Vec<Option<Value>> = api
        .requests()
        .iter()
        .map(|r| r.get("reasoning_effort").cloned())
        .collect();
    assert_eq!(sent[..2], [Some(json!("none")), None]);
    assert_eq!(
        reply["stats"]["reasoning"],
        json!({"level": "default", "asked": "none"})
    );
    let caps = caps_of("reasoner-fake").await;
    assert_eq!(
        (caps["off"].clone(), caps["levels"].clone()),
        (json!(false), json!(["low", "medium", "high"]))
    );
    // and the next goes without it at once (once the turn has asked for the chat's title)
    all_quiet(&nektar).await;
    let before = api.requests().len();
    let mut body = remote_chat("reasoner-fake");
    body["reasoning"] = json!("none");
    call(&nektar, "POST", "/v1/chat/completions", Some(body), &[]).await;
    assert_eq!(api.requests().len(), before + 1);
    assert!(
        api.requests()
            .last()
            .unwrap()
            .get("reasoning_effort")
            .is_none()
    );

    // a model that doesn't take the field at all doesn't reason, as far as Nektar can tell
    let mut body = remote_chat("gpt-fake");
    body["reasoning"] = json!("high");
    let reply = call(&nektar, "POST", "/v1/chat/completions", Some(body), &[]).await;
    assert_eq!(reply.status, 200, "{}", reply.text());
    assert_eq!(caps_of("gpt-fake").await["kind"], "none");
}
