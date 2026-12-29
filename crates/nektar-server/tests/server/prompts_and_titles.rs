//! What a turn is sent with, its prompt, summary and skill, and what the model is asked on the
//! side: titles, summaries and suggested replies.

use super::*;

#[tokio::test]
async fn a_turn_sends_the_branch_from_its_summary_with_the_prompt_and_the_chosen_skill() {
    let nektar = nektar().await;
    let prompt = json!({"name": "Brief", "text": "Be brief.", "updated": 1});
    call(&nektar, "PUT", "/store/prompts/brief", Some(prompt), &PAGE).await;
    let skill =
        json!({"name": "Haiku", "description": "Poems", "text": "Write in 5-7-5.", "updated": 1});
    call(&nektar, "PUT", "/store/skills/haiku", Some(skill), &PAGE).await;
    let meta =
        json!({"title": "Garden", "created": 1, "updated": 1, "promptId": "brief", "leaf": "a2"});
    call(
        &nektar,
        "PUT",
        "/store/conversations/garden",
        Some(meta),
        &PAGE,
    )
    .await;
    let line = [
        json!({"id": "q1", "parent": null, "created": 1, "role": "user", "content": "What grows in shade?"}),
        json!({"id": "a1", "parent": "q1", "created": 2, "role": "assistant", "content": "Ferns."}),
        json!({"id": "q2", "parent": "a1", "created": 3, "role": "user", "content": "And in sun?",
               "summary": "They talked about shade."}),
        json!({"id": "a2", "parent": "q2", "created": 4, "role": "assistant", "content": ""}),
    ];
    for m in line {
        let path = format!(
            "/store/conversations/garden/messages/{}",
            m["id"].as_str().unwrap()
        );
        assert_eq!(
            call(&nektar, "PUT", &path, Some(m), &PAGE).await.status,
            204
        );
    }
    let mut start = turn_request(
        "garden",
        question("q3", Some("a2"), "Write about it"),
        "a3",
        json!({"model": "qwen3:0.6b", "web": false}),
    );
    start["conversation"]["promptId"] = json!("brief");
    start["skill"] = json!("haiku");
    let started = call(&nektar, "POST", "/turns", Some(start), &PAGE).await;
    assert_eq!(started.status, 200, "{}", started.text());
    let reply = finished_reply(&nektar, "garden", "a3").await;
    assert_eq!(
        reply["skills"],
        json!([{"name": "Haiku", "text": "Write in 5-7-5.", "chosen": true}])
    );

    let sent = nektar.flm.last().unwrap();
    let messages = sent["messages"].as_array().unwrap();
    let system = messages[0]["content"].as_str().unwrap();
    // the skills offered, the prompt, and the summary in place of what came before it
    assert!(
        system.starts_with("Be brief.\n\nThe earlier part of this conversation"),
        "{system}"
    );
    assert!(system.contains("They talked about shade."));
    assert!(system.contains("- Haiku: Poems"));
    assert_eq!(sent["tools"][0]["function"]["name"], "use_skill");
    // from the summary on; the empty reply left out, so the two questions go as one
    assert_eq!(
        messages[1],
        json!({"role": "user", "content": "And in sun?\n\nWrite about it"})
    );
    assert_eq!(
        messages[2]["tool_calls"][0]["function"]["name"],
        "use_skill"
    );
    assert_eq!(messages[3]["role"], "tool");
    assert_eq!(messages.len(), 4);
}

#[tokio::test]
async fn a_message_is_the_user_s_or_the_assistant_s() {
    let nektar = nektar().await;
    for (role, status) in [
        ("user", 404),
        ("assistant", 404),
        ("system", 400),
        ("tool", 400),
    ] {
        let message = json!({"parent": null, "created": 1, "role": role, "content": "Hi"});
        let reply = call(
            &nektar,
            "PUT",
            "/store/conversations/none/messages/m1",
            Some(message),
            &PAGE,
        )
        .await;
        // one with a role the store keeps gets as far as its conversation, which isn't there
        assert_eq!(reply.status, status, "{role}: {}", reply.text());
    }
}

#[tokio::test]
async fn a_first_reply_names_the_conversation_and_summaries_are_written_on_request() {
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
    // after the reply's end: the title the model gave
    let types: Vec<&str> = events.iter().map(|e| e["type"].as_str().unwrap()).collect();
    assert_eq!(&types[types.len() - 2..], ["end", "title"]);
    assert_eq!(events.last().unwrap()["title"], "Hello there!");
    let asked = nektar.flm.last().unwrap();
    assert!(
        asked["messages"][2]["content"]
            .as_str()
            .unwrap()
            .starts_with("Write a title")
    );
    let detail = call(&nektar, "GET", "/store/conversations/chat", None, &PAGE)
        .await
        .json();
    assert_eq!(detail["title"], "Hello there!");

    // a second question, then "Summarize now": what comes before it, kept on it
    let q2 = json!({"id": "q2", "parent": "r1", "created": 9, "role": "user", "content": "More"});
    call(
        &nektar,
        "PUT",
        "/store/conversations/chat/messages/q2",
        Some(q2),
        &PAGE,
    )
    .await;
    let leaf = json!({"title": "Hello there!", "created": 1, "updated": 9, "promptId": null, "leaf": "q2"});
    call(
        &nektar,
        "PUT",
        "/store/conversations/chat",
        Some(leaf),
        &PAGE,
    )
    .await;
    let events = whole_turn(&nektar, summary_request("chat", "compact", None)).await;
    assert_eq!(events[0], json!({"type": "phase", "phase": "summarizing"}));
    assert!(
        events.contains(&json!({"type": "summary", "message": "q2", "summary": "Hello there!"}))
    );
    assert_eq!(
        events.last().unwrap(),
        &json!({"type": "end", "summary": "Hello there!"})
    );
    let asked = nektar.flm.last().unwrap();
    let messages = asked["messages"].as_array().unwrap();
    assert_eq!(messages[0], json!({"role": "user", "content": "Hi"}));
    assert!(
        messages[2]["content"]
            .as_str()
            .unwrap()
            .starts_with("Summarize the conversation")
    );
    assert_eq!(asked["temperature"], 0.2);
    assert_eq!(
        saved_message(&nektar, "chat", "q2").await["summary"],
        "Hello there!"
    );
    // and nothing new to summarize after it
    let again = call(
        &nektar,
        "POST",
        "/turns",
        Some(summary_request("chat", "compact", None)),
        &PAGE,
    );
    assert_eq!(again.await.status, 400);

    // a summary for a fork is only answered
    let events = whole_turn(&nektar, summary_request("chat", "summary", Some("r1"))).await;
    assert_eq!(events.last().unwrap()["summary"], "Hello there!");
    assert!(
        saved_message(&nektar, "chat", "r1")
            .await
            .get("summary")
            .is_none()
    );
    let first = call(
        &nektar,
        "POST",
        "/turns",
        Some(summary_request("chat", "summary", Some("q1"))),
        &PAGE,
    );
    assert_eq!(first.await.status, 400);
}

#[tokio::test]
async fn a_prompt_that_asks_for_them_has_the_model_suggest_replies_after_each_reply() {
    let nektar = nektar().await;
    let prompt = json!({"name": "Suggesting", "text": "Be brief.", "updated": 5, "suggest": true});
    call(&nektar, "PUT", "/store/prompts/s", Some(prompt), &PAGE).await;
    let listed = call(&nektar, "GET", "/store/prompts", None, &PAGE)
        .await
        .json();
    assert_eq!(listed[0]["suggest"], true);
    assert_eq!(listed[0]["suggestPrompt"], "");

    let mut start = turn_request(
        "chat",
        question("q1", None, "Hi"),
        "r1",
        json!({"model": "qwen3:0.6b"}),
    );
    start["conversation"]["promptId"] = json!("s");
    let events = whole_turn(&nektar, start.clone()).await;
    // after the reply's end and the title: the suggestions, one a line of the model's answer
    let types: Vec<&str> = events.iter().map(|e| e["type"].as_str().unwrap()).collect();
    assert_eq!(&types[types.len() - 3..], ["end", "title", "reply"]);
    let suggestions = json!(["Hello there!"]);
    assert_eq!(
        events.last().unwrap()["fields"],
        json!({"suggestions": suggestions})
    );
    assert_eq!(
        saved_message(&nektar, "chat", "r1").await["suggestions"],
        suggestions
    );
    // asked after the reply, the turn's request first, so the runner's cached prompt still
    // matches: short
    let asked = nektar.flm.last().unwrap();
    let messages = asked["messages"].as_array().unwrap();
    let requests = nektar.flm.requests();
    let turn = requests
        .iter()
        .find(|r| r["messages"].as_array().unwrap().last().unwrap()["content"] == "Hi")
        .unwrap();
    let sent = turn["messages"].as_array().unwrap();
    assert_eq!(&messages[..sent.len()], &sent[..]);
    assert_eq!(
        messages[sent.len()],
        json!({"role": "assistant", "content": "Hello there!"})
    );
    let ask = messages[sent.len() + 1]["content"].as_str().unwrap();
    assert!(ask.starts_with("Suggest 3 to 5 short messages"), "{ask}");
    assert_eq!(asked["max_tokens"], 1024);

    // steered by the prompt's own text, when it has one
    let prompt = json!({"name": "Suggesting", "text": "Be brief.", "updated": 6, "suggest": true, "suggestPrompt": "Two, please."});
    call(&nektar, "PUT", "/store/prompts/s", Some(prompt), &PAGE).await;
    let mut again = turn_request(
        "chat",
        question("q2", Some("r1"), "More"),
        "r2",
        json!({"model": "qwen3:0.6b"}),
    );
    again["conversation"]["promptId"] = json!("s");
    let events = whole_turn(&nektar, again.clone()).await;
    assert_eq!(events.last().unwrap()["fields"]["suggestions"], suggestions);
    let asked = nektar.flm.last().unwrap();
    let ask = asked["messages"].as_array().unwrap().last().unwrap()["content"]
        .as_str()
        .unwrap()
        .to_owned();
    assert!(ask.starts_with("Two, please.\n\n"), "{ask}");
    // the next turn's request has nothing of the ask before it, nor of the suggestions: only
    // the exchanges themselves
    let next = nektar
        .flm
        .requests()
        .into_iter()
        .find(|r| r["messages"].as_array().unwrap().last().unwrap()["content"] == "More")
        .unwrap();
    let sent = serde_json::to_string(&next["messages"]).unwrap();
    assert!(!sent.contains("Suggest 3 to 5"), "{sent}");
    assert!(!sent.contains("each on a line of its own"), "{sent}");
    assert_eq!(next["messages"].as_array().unwrap().len(), 4, "{sent}");

    // none from a prompt that doesn't ask for them
    let prompt = json!({"name": "Quiet", "text": "Be brief.", "updated": 7});
    call(&nektar, "PUT", "/store/prompts/s", Some(prompt), &PAGE).await;
    let mut quiet = turn_request(
        "chat",
        question("q3", Some("r2"), "Thanks"),
        "r3",
        json!({"model": "qwen3:0.6b"}),
    );
    quiet["conversation"]["promptId"] = json!("s");
    let events = whole_turn(&nektar, quiet).await;
    assert_eq!(events.last().unwrap()["type"], "end");
    assert!(
        saved_message(&nektar, "chat", "r3")
            .await
            .get("suggestions")
            .is_none()
    );
}

#[tokio::test]
async fn a_prompt_s_slots_are_filled_in_for_each_turn_and_its_title() {
    let nektar = nektar().await;
    let put = |path: &'static str, body: Value| call(&nektar, "PUT", path, Some(body), &PAGE);
    put("/store/projects/garden", json!({"name": "Garden"})).await;
    put(
        "/store/projects/beds",
        json!({"name": "Beds", "parent": "garden"}),
    )
    .await;
    let text = "{{current_date_iso}}|{{ model }}|{{chat_title}}|{{project}}|{{user}}|{{tools}}";
    let prompt = json!({"name": "Slots", "text": text, "updated": 5});
    put("/store/prompts/slots", prompt).await;

    let mut start = turn_request(
        "chat",
        question("q1", None, "Hi"),
        "r1",
        json!({"model": "qwen3:0.6b", "web": true}),
    );
    start["conversation"]["promptId"] = json!("slots");
    start["conversation"]["projectId"] = json!("beds");
    whole_turn(&nektar, start).await;
    let requests = nektar.flm.requests();
    let turn = requests
        .iter()
        .find(|r| r["messages"].as_array().unwrap().last().unwrap()["content"] == "Hi")
        .unwrap();
    // the prompt, then what the tools say
    let sent = turn["messages"][0]["content"].as_str().unwrap();
    let (system, _) = sent.split_once("\n\n").unwrap();
    let parts: Vec<&str> = system.split('|').collect();
    // the date as 2026-12-18
    let date: Vec<&str> = parts[0].split('-').collect();
    let lengths: Vec<usize> = date.iter().map(|d| d.len()).collect();
    assert_eq!(lengths, [4, 2, 2], "{system}");
    assert!(
        parts[0].chars().all(|c| c.is_ascii_digit() || c == '-'),
        "{system}"
    );
    // a slot of another name is sent as written; the tools are what Settings give a turn
    assert_eq!(
        &parts[1..5],
        ["qwen3:0.6b", "Turns", "Garden / Beds", "{{user}}"],
        "{system}"
    );
    assert_eq!(parts[5], "web search", "{system}");
    // the title is asked for with the prompt as the turn sent it
    let named = nektar.flm.last().unwrap();
    assert!(
        named["messages"].as_array().unwrap().last().unwrap()["content"]
            .as_str()
            .unwrap()
            .starts_with("Write a title")
    );
    assert_eq!(named["messages"][0]["content"], system);
}
