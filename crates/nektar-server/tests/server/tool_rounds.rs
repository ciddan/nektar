//! The rounds of tool calls an answer has: a model that keeps calling a tool past its limit is
//! told to answer, whichever tool it is, and only web search's own tools use up the searches.

use super::*;

async fn set(nektar: &Nektar, settings: Value) {
    let saved = call(nektar, "PUT", "/store/settings", Some(settings), &PAGE).await;
    assert_eq!(saved.status, 204, "{}", saved.text());
}

/// How many rounds in a row may do nothing before the model is told to answer.
const IDLE_ROUNDS: usize = 3;

#[tokio::test]
async fn an_answer_that_keeps_reading_memories_past_the_limit_is_told_to_answer() {
    let nektar = nektar().await;
    set(&nektar, json!({"memoryReads": 1})).await;
    for _ in 0..12 {
        nektar.flm.call_tool("read_memory", json!({"query": "tea"}));
    }
    let reply = asked_with_web(&nektar, "q1", None, "r1").await;
    assert_eq!(reply["finish"], "stop", "{reply}");

    // the one read it has, then as many refused as may be in a row, and no more
    let told = tool_answers(&nektar);
    assert_eq!(told.len(), 1 + IDLE_ROUNDS, "{told:?}");
    assert!(!told[0].contains("at most 1 reads"), "{}", told[0]);
    for refused in &told[1..] {
        assert!(refused.contains("at most 1 reads"), "{refused}");
    }
    assert!(told.last().unwrap().ends_with(LAST_CALL), "{told:?}");
    assert_eq!(
        round_requests(&nektar).last().unwrap()["tool_choice"],
        "none"
    );
}

#[tokio::test]
async fn an_answer_that_keeps_saving_memories_past_the_limit_is_told_to_answer() {
    let nektar = nektar().await;
    set(&nektar, json!({"memorySaves": 1})).await;
    for n in 0..12 {
        let memory = json!({"line": format!("Likes tea number {n}")});
        nektar.flm.call_tool("save_memory", memory);
    }
    let reply = asked_with_web(&nektar, "q1", None, "r1").await;
    assert_eq!(reply["finish"], "stop", "{reply}");

    let told = tool_answers(&nektar);
    assert_eq!(told.len(), 1 + IDLE_ROUNDS, "{told:?}");
    assert!(told[0].starts_with("Saved as m1."), "{}", told[0]);
    for refused in &told[1..] {
        assert!(refused.contains("at most 1 memories"), "{refused}");
    }
    assert!(told.last().unwrap().ends_with(LAST_CALL), "{told:?}");
}

#[tokio::test]
async fn a_round_that_proposes_a_document_uses_up_no_search() {
    let nektar = nektar_with(Options::default()).await;
    let recipes = json!({"name": "Recipes", "description": "cooking", "text": "A recipe has steps.",
                         "updated": 1, "document_type": "recipe"});
    save_skill(&nektar, "recipes", recipes).await;
    let flm = &nektar.flm;
    let quiche = json!({"document_type": "recipe", "topic": "Quiche",
                        "document": {"serves": 4}, "why": "you described it"});
    flm.call_tool("propose_document", quiche);
    flm.call_tool("open", json!({"url": "nowhere"}));
    let reply = asked_with_web(&nektar, "q1", None, "r1").await;
    assert_eq!(reply["finish"], "stop", "{reply}");

    let told = tool_answers(&nektar);
    assert!(
        told[0].contains("load the skill \"Recipes\""),
        "{}",
        told[0]
    );
    // the page is the first of the answer's rounds of searches and pages
    assert!(
        told[1].ends_with("9 of 10 rounds of searches and pages left in this answer."),
        "{}",
        told[1]
    );
}
