//! The rounds of calls an answer has that aren't the sum of its tools' own limits are settings:
//! the fewest it has, those a message that steers it adds, and those to search LoRAs, look up
//! ComfyUI's nodes and ask for trainings in.

use super::odd_arguments::{MODEL, served, set};
use super::*;

/// More calls than any answer here has rounds.
const CALLS: usize = 200;

/// Has the model call tools for as long as it may.
fn call_on(nektar: &Nektar) {
    for _ in 0..CALLS {
        // a call of a tool there isn't is no idle one, so only the rounds end it
        let round = [("open", json!({})), ("nothing", json!({}))];
        nektar.flm.call_tools(&round);
    }
}

/// How many rounds of calls an answer has, with `settings`.
async fn rounds(nektar: &Nektar, id: &str, settings: Value) -> usize {
    set(nektar, settings).await;
    call_on(nektar);
    let asked = question(&format!("{id}-q"), None, "Go.");
    let start = turn_request(id, asked, id, json!({"model": MODEL, "web": true}));
    let reply = ended_reply(&whole_turn(nektar, start).await);
    nektar.flm.forget_calls();
    assert_eq!(reply["finish"], "stop", "{reply}");
    reply["rounds"].as_array().unwrap().len()
}

#[tokio::test]
async fn an_answer_has_the_rounds_that_settings_gives_it_besides_its_tools_own() {
    let dir = tempfile::tempdir().unwrap();
    let served = served(dir.path(), "find_loras").await;
    let nektar = &served.nektar;
    nektar.flm.set_delay(Duration::ZERO);
    // few of the tools' own, for the turns to be short
    let own = [
        "codeRuns",
        "clones",
        "installs",
        "downloads",
        "codeViews",
        "imageRuns",
        "maps",
    ]
    .into_iter()
    .chain([
        "documentReads",
        "documentProposals",
        "memoryReads",
        "memorySaves",
    ]);
    set(nektar, own.map(|limit| (limit, json!(1))).collect()).await;
    let usual = rounds(nektar, "usual", json!({})).await;
    for (key, default) in [("loraRounds", 2), ("nodeRounds", 10), ("trainingRounds", 4)] {
        let without = rounds(nektar, key, json!({key: 0})).await;
        assert_eq!(without + default, usual, "{key}");
        set(nektar, json!({key: null})).await;
    }
    // the fewest has the 10 of web search and 3 of the answer's own in it
    let more = rounds(nektar, "least", json!({"leastRounds": 20})).await;
    assert_eq!(more, usual + 7);
}

#[tokio::test]
async fn a_message_that_steers_an_answer_adds_the_rounds_that_settings_gives_it() {
    let mut had = Vec::new();
    for steer in [0, 7] {
        let (nektar, pages) = steerable().await;
        set(&nektar, json!({"steerRounds": steer})).await;
        nektar.flm.call_tools(&[open_page("a")]);
        call_on(&nektar);
        let turn = start_steerable(&nektar, "q1", None, "r1").await;
        pages.asked_for(1).await;
        steer_with(&nektar, "n1", "r1", json!({})).await;
        pages.let_go.add_permits(100);

        let events = followed(&nektar, &turn).await;
        assert_eq!(steers_of(&events).len(), 1);
        let reply = ended_reply(&events);
        assert_eq!(reply["finish"], "stop", "{reply}");
        had.push(reply["rounds"].as_array().unwrap().len());
    }
    assert_eq!(had[0] + 7, had[1], "{had:?}");
}
