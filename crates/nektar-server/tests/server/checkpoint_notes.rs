//! The notes a chat gets as a training it asked for comes to its checkpoints.

use super::*;

/// A chat whose model asked to train mira for 1000 steps, which the user approved, and its messages
/// once the note that the pod is up is answered.
async fn chat_that_trains(nektar: &Nektar, runpod: &FakeRunPod) -> Vec<Value> {
    runpod.downloaded(26_300_000_000, true);
    let step = chat_asks_to_train(nektar, "chat", &["mira"], 1000).await;
    let approved = approve_ask(nektar, &step, json!({"rent": approval()})).await;
    assert_eq!(approved.status, 200, "{}", approved.text());
    let messages = messages_when(nektar, "chat", 4).await;
    training_is(nektar, "mira", "training").await;
    messages
}

fn at_step(runpod: &FakeRunPod, step: u64) {
    runpod.set_job("mira", |job| job.step = step);
}

#[tokio::test]
async fn a_chat_is_told_of_a_checkpoint_once_its_samples_are_here_and_the_model_may_stop_there() {
    let dir = tempfile::tempdir().unwrap();
    let (nektar, runpod) = nektar_that_trains(dir.path()).await;
    chat_that_trains(&nektar, &runpod).await;

    // the model looks at them; it may not do more than the user asked for
    nektar
        .flm
        .call_tool("training_samples", json!({"name": "mira"}));
    nektar.flm.call_tool("stop_training", json!({"pod": true}));
    at_step(&runpod, 510);
    let messages = messages_when(&nektar, "chat", 6).await;
    let (note, answer) = (&messages[4], &messages[5]);
    assert_eq!(
        (&note["what"], &note["said"]),
        (&json!("checkpoint"), &json!("mira is at step 500 of 1000"))
    );
    assert_eq!(note["checkpoint"], json!({"run": 1, "step": 500}));
    let text = note["content"].as_str().unwrap();
    assert!(text.contains("its 4 sample pictures"), "{text}");
    let answer = finished_reply(&nektar, "chat", answer["id"].as_str().unwrap()).await;
    assert_eq!(answer["steps"][0]["samples"]["steps"], json!([500]));
    assert_eq!(answer["files"].as_array().unwrap().len(), 4);
    let err = answer["steps"][1]["err"].as_str().unwrap();
    assert!(err.contains("no one asked for this"), "{err}");
    a_few_looks(&runpod).await;
    assert_eq!(
        messages_when(&nektar, "chat", 6).await.len(),
        6,
        "told once, and not of step 250, which is past"
    );

    // the next one: the model stops it, as the user may have asked before
    nektar
        .flm
        .call_tool("stop_training", json!({"name": "mira"}));
    at_step(&runpod, 760);
    let messages = messages_when(&nektar, "chat", 8).await;
    assert_eq!(messages[6]["checkpoint"]["step"], 750);
    let answer = finished_reply(&nektar, "chat", messages[7]["id"].as_str().unwrap()).await;
    assert_eq!(answer["steps"][0]["state"], "ok", "{answer}");
    let stopped = training_is(&nektar, "mira", "stopped").await;
    assert_eq!(stopped["loras"], 3, "250, 500 and 750 are kept");
}

#[tokio::test]
async fn chats_aren_t_told_of_checkpoints_when_settings_say_so() {
    let dir = tempfile::tempdir().unwrap();
    let (nektar, runpod) = nektar_that_trains(dir.path()).await;
    let quiet = json!({"template": RUNPOD_TEMPLATE, "checkpoint_notes": false});
    let saved = call(&nektar, "POST", "/runpod/settings", Some(quiet), &CHANGE).await;
    assert_eq!(saved.status, 200, "{}", saved.text());
    let config = fs::read_to_string(nektar.dir.path().join("config.toml")).unwrap();
    assert!(config.contains("checkpoint_notes = false"), "{config}");
    let messages = chat_that_trains(&nektar, &runpod).await;
    let up = messages[2]["content"].as_str().unwrap();
    assert!(up.contains("a note comes when one is over"), "{up}");

    at_step(&runpod, 510);
    training_when(&nektar, "mira", "fetched", |t| t["samples"] == 12).await;
    a_few_looks(&runpod).await;
    assert_eq!(messages_when(&nektar, "chat", 4).await.len(), 4);
}
