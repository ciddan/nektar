//! What the trainings on a pod are likely to take and to cost, as they go on.

use super::*;

/// The pace of the one GPU there is, by its field, in ms.
async fn pace(nektar: &Nektar, field: &str) -> Option<f64> {
    let paces = call(nektar, "GET", "/trainings/paces", None, &PAGE)
        .await
        .json();
    paces[0][field].as_f64()
}

/// mira is at `step`, `minutes` after it was last seen to be anywhere.
async fn after(nektar: &Nektar, runpod: &FakeRunPod, minutes: u32, step: u64) {
    pass_time_there(nektar, runpod, MINUTE * minutes).await;
    runpod.set_job("mira", |job| job.step = step);
    training_when(nektar, "mira", "further", |t| t["step"] == step).await;
}

#[tokio::test]
async fn a_long_loading_isn_t_taken_for_slow_steps_and_a_note_says_what_is_left() {
    let dir = tempfile::tempdir().unwrap();
    let (nektar, runpod) = nektar_that_trains(dir.path()).await;
    runpod.downloaded(26_300_000_000, true);
    let step = chat_asks_to_train(&nektar, "one", &["mira"], 1000).await;
    let approved = approve_ask(&nektar, &step, json!({"rent": approval()})).await;
    assert_eq!(approved.status, 200, "{}", approved.text());
    messages_when(&nektar, "one", 4).await;
    training_is(&nektar, "mira", "training").await;

    // 20 minutes to its first step, and few steps since: by the clock alone, each took minutes
    after(&nektar, &runpod, 20, 1).await;
    after(&nektar, &runpod, 0, 6).await;
    assert_eq!(pace(&nektar, "step_ms").await, None, "too soon to say");
    let second = chat_asks_to_train(&nektar, "two", &["nova"], 1000).await;
    assert_eq!(second["joined"], true, "{second}");

    // 100 steps in 5 minutes are 3 s each, whatever it took before them
    after(&nektar, &runpod, 5, 101).await;
    let step_ms = pace(&nektar, "step_ms").await.unwrap();
    assert!((2900.0..3300.0).contains(&step_ms), "{step_ms}");
    let load_ms = pace(&nektar, "load_ms").await.unwrap();
    assert!((1_100_000.0..1_300_000.0).contains(&load_ms), "{load_ms}");

    // at step 300, after 10 more: 35 minutes are left of it, and with nova's loading and its 50
    // it is some 105
    after(&nektar, &runpod, 10, 300).await;
    let messages = messages_when(&nektar, "one", 6).await;
    let note = &messages[4];
    assert_eq!(note["said"], "mira is at step 250 of 1000", "{note}");
    let left = note["left"].as_str().unwrap();
    assert!(left.starts_with("About 35 minutes and $1."), "{left}");
    let text = note["content"].as_str().unwrap();
    for part in [
        "The rest of it takes about 35 minutes more, which costs about $1.",
        "stopping it now saves that",
        "with this one, takes about 1.",
        "of at most $20.",
    ] {
        assert!(text.contains(part), "{part}: {text}");
    }

    // and the status says what all of it comes to
    nektar.flm.call_tool("training_status", json!({}));
    let last = messages[5]["id"].as_str().unwrap();
    let start = turn_request(
        "one",
        question("q2", Some(last), "How far is it?"),
        "r2",
        json!({"model": "qwen3:0.6b"}),
    );
    whole_turn(&nektar, start).await;
    let told = tool_answers(&nektar).pop().unwrap();
    assert!(
        told.contains("All there is to train takes about 1.")
            && told.contains("by when the pod has cost about $"),
        "{told}"
    );
}
