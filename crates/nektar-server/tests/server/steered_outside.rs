//! A reply that a message steered is saved as two, and what the first of them read is known to the
//! second: a memory it saves waits for the user when the first asked for a page, also one that left
//! no source as it was cut short.

use super::*;

#[tokio::test]
async fn a_memory_saved_after_steering_waits_when_a_page_was_asked_for_before_it() {
    let (nektar, pages) = steerable().await;
    nektar.flm.call_tools(&[open_page("a")]);
    nektar
        .flm
        .call_tool("save_memory", json!({"line": "The user's NPU is fast"}));
    let turn = start_steerable(&nektar, "q1", None, "r1").await;
    pages.asked_for(1).await;
    steer_with(&nektar, "n1", "r1", json!({})).await;
    let now = call(&nektar, "POST", "/queue/n1/send", None, &PAGE).await;
    assert_eq!(now.status, 204, "{}", now.text());

    let reply = ended_reply(&followed(&nektar, &turn).await);
    assert_ne!(reply["id"], "r1");
    assert!(
        reply["sources"].as_array().is_none_or(Vec::is_empty),
        "{reply}"
    );
    let steps = reply["steps"].as_array().unwrap();
    assert_eq!(steps.len(), 1, "{reply}");
    assert_eq!(steps[0]["kind"], "memory", "{reply}");
    assert_eq!(steps[0]["waits"], true, "{reply}");
}
