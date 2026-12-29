//! Chats that fill the model's context, by what was said before or by what tools answer.

use super::*;

/// qwen3:0.6b's context, in tokens, as the model list has it.
pub(super) async fn qwen_context(nektar: &Nektar) -> u64 {
    let models = call(nektar, "GET", "/v1/models", None, &[]).await.json();
    models["data"]
        .as_array()
        .unwrap()
        .iter()
        .find(|m| m["id"] == "qwen3:0.6b")
        .and_then(|m| m["context_length"].as_u64())
        .unwrap()
}

/// A conversation of two messages each filling about 0.4 of qwen3:0.6b's context, stored, and
/// the request for a turn that asks one more question in it.
pub(super) async fn long_conversation(nektar: &Nektar) -> Value {
    let size = usize::try_from(qwen_context(nektar).await).unwrap();
    // each about 0.4 of the context at three characters to a token
    stored_conversation(nektar, size * 6 / 5, None).await
}

/// A conversation "long" of a question and its answer, `chars` characters each, stored, the
/// answer with the model's `stats` when given; and the request for a turn that asks one more
/// question in it.
pub(super) async fn stored_conversation(
    nektar: &Nektar,
    chars: usize,
    stats: Option<Value>,
) -> Value {
    let long = |c: &str| c.repeat(chars);
    let meta = json!({"title": "Long", "created": 1, "updated": 1, "promptId": null, "leaf": "a1"});
    call(
        nektar,
        "PUT",
        "/store/conversations/long",
        Some(meta),
        &PAGE,
    )
    .await;
    let mut answer = json!({"id": "a1", "parent": "q1", "created": 2, "role": "assistant", "content": long("b")});
    if let Some(stats) = stats {
        answer["stats"] = stats;
    }
    for m in [
        json!({"id": "q1", "parent": null, "created": 1, "role": "user", "content": long("a")}),
        answer,
    ] {
        let path = format!(
            "/store/conversations/long/messages/{}",
            m["id"].as_str().unwrap()
        );
        assert_eq!(call(nektar, "PUT", &path, Some(m), &PAGE).await.status, 204);
    }
    let mut start = turn_request(
        "long",
        question("q2", Some("a1"), "And now?"),
        "a2",
        json!({"model": "qwen3:0.6b"}),
    );
    start["conversation"]["title"] = json!("Long");
    start
}

/// The room a round keeps for the answer, in qwen3:0.6b's context, with no output limit set.
const ANSWER_ROOM: u64 = 2048;

/// Has the model load the skill "Notes" and read its file of 12,000 characters `times` times in
/// one answer, as the runner counts its prompts: 3,000 tokens a read.
pub(super) async fn reading_notes(nektar: &Nektar, times: usize) {
    nektar.flm.count_prompts();
    let hash = upload_file(nektar, "text/plain", "n".repeat(12_000).as_bytes()).await;
    let skill = json!({"name": "Notes", "description": "notes", "text": "Read the notes.",
        "updated": 1, "files": [{"name": "notes.txt", "hash": hash, "mime": "text/plain",
        "description": "The notes."}]});
    let put = call(nektar, "PUT", "/store/skills/notes", Some(skill), &PAGE).await;
    assert_eq!(put.status, 204, "{}", put.text());
    nektar.flm.call_tool("use_skill", json!({"name": "Notes"}));
    for _ in 0..times {
        nektar.flm.call_tool(
            "read_skill_file",
            json!({"skill": "Notes", "file": "notes.txt"}),
        );
    }
}

/// That no request of the turn's answer was sent that wouldn't leave the answer its room.
pub(super) fn every_round_fit(nektar: &Nektar, size: u64) {
    for request in nektar.flm.requests() {
        if request.get("tools").is_some() {
            let prompt = prompt_count(&request);
            assert!(prompt + ANSWER_ROOM <= size, "{prompt} of {size} sent");
        }
    }
}

/// A stored answer's stats counting far fewer tokens than it has, so that the turn doesn't
/// compact the conversation first, and the runner's count shows it full once a round has.
pub(super) fn undercounted() -> Value {
    json!({"prompt": 100, "out": 50, "from": 0})
}

/// Has the model make `count` calls of about `share` sixteenths of the context each, whose results
/// say little.
pub(super) async fn long_calls(nektar: &Nektar, count: usize, share: usize) {
    let size = usize::try_from(qwen_context(nektar).await).unwrap();
    call(
        nektar,
        "PUT",
        "/store/settings",
        Some(json!({"webRounds": 90})),
        &PAGE,
    )
    .await;
    nektar.flm.count_prompts();
    for n in 0..count {
        let written = format!("{n} {}", "w".repeat(size * 3 * share / 16));
        let args = json!({"url": format!("nowhere-{n}"), "why": written});
        nektar.flm.call_tools(&[("open", args)]);
    }
}
