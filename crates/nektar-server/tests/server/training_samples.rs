//! The sample pictures of a training, got in a chat while it still goes on.

use super::*;

/// A model that reads pictures.
const SEES: &str = "qwen3.6-hauhau:35b-a3b";

/// A turn in which the model gets samples, once for each of `calls`: its reply.
async fn gets_samples(nektar: &Nektar, model: &str, reply: &str, calls: &[Value]) -> Value {
    for args in calls {
        nektar.flm.call_tool("training_samples", args.clone());
    }
    let asked = question(&format!("{reply}-q"), None, "How does mira look?");
    let start = turn_request("chat", asked, reply, json!({"model": model}));
    whole_turn(nektar, start).await;
    finished_reply(nektar, "chat", reply).await
}

/// The parts of the last request's message that shows the model pictures.
fn shown_to_the_model(nektar: &Nektar) -> Vec<Value> {
    let sent = last_with_tools(nektar);
    let last = sent["messages"].as_array().unwrap().last().unwrap().clone();
    last["content"].as_array().cloned().unwrap_or_default()
}

#[tokio::test]
async fn the_model_gets_the_samples_of_a_training_that_still_goes_on() {
    let dir = tempfile::tempdir().unwrap();
    let (nektar, runpod) = nektar_that_trains(dir.path()).await;
    training_at(&nektar, &runpod, 300).await;
    training_when(&nektar, "mira", "fetched", |t| t["samples"] == 8).await;

    // the latest of the one that is trained now
    let reply = gets_samples(&nektar, SEES, "r1", &[json!({})]).await;
    let step = &reply["steps"][0];
    assert_eq!(
        (&step["action"], &step["name"], &step["state"]),
        (&json!("samples"), &json!("mira"), &json!("ok")),
        "{step}"
    );
    assert_eq!(step["samples"]["steps"], json!([250]));
    let files = reply["files"].as_array().unwrap();
    let names: Vec<&str> = files.iter().map(|f| f["name"].as_str().unwrap()).collect();
    assert_eq!(
        names,
        [1, 2, 3, 4].map(|n| format!("mira-step-250-prompt-{n}.jpg"))
    );
    let told = tool_answers(&nektar).pop().unwrap();
    for part in [
        "mira is trained now: step 300 of 1000",
        "1 checkpoint and 8 sample pictures",
        "of steps 0 (before the training), 250.",
        "step 250, prompt 2",
        "You see them in the next message.",
        "In /work/in: mira-step-250-prompt-1.jpg",
    ] {
        assert!(told.contains(part), "{part}: {told}");
    }
    let shown = shown_to_the_model(&nektar);
    let pictures = shown.iter().filter(|part| part["type"] == "image_url");
    assert_eq!(pictures.count(), 4);
    assert!(
        shown[0]["text"]
            .as_str()
            .unwrap()
            .contains("training_samples")
    );
    // the pod goes on as before
    assert_eq!(runpod.pods()[0].jobs[0].status, "running");
}

#[tokio::test]
async fn samples_are_chosen_by_step_and_prompt_and_told_to_a_model_that_can_t_see() {
    let dir = tempfile::tempdir().unwrap();
    let (nektar, runpod) = nektar_that_trains(dir.path()).await;
    // nothing yet
    let reply = gets_samples(&nektar, "qwen3:0.6b", "r0", &[json!({})]).await;
    let err = reply["steps"][0]["err"].as_str().unwrap();
    assert!(err.contains("nothing is trained now"), "{err}");

    training_at(&nektar, &runpod, 600).await;
    training_when(&nektar, "mira", "fetched", |t| t["samples"] == 12).await;
    let calls = [
        json!({"name": "mira", "steps": [300]}),
        json!({"name": "mira", "steps": [250], "prompt": 9}),
        json!({"name": "Mira", "steps": [0, 500], "prompt": 2}),
        // one of them again: it isn't in the reply twice
        json!({"name": "mira", "steps": 500, "prompt": 2}),
    ];
    let reply = gets_samples(&nektar, "qwen3:0.6b", "r1", &calls).await;
    let told = tool_answers(&nektar);
    let [step, prompt, two, _] = &told[told.len() - 4..] else {
        panic!("{told:?}");
    };
    assert!(step.contains("no samples of step 300"), "{step}");
    assert!(prompt.contains("step 250 has 4 samples"), "{prompt}");
    assert!(two.contains("You can't see pictures"), "{two}");
    let files = reply["files"].as_array().unwrap();
    let names: Vec<&str> = files.iter().map(|f| f["name"].as_str().unwrap()).collect();
    assert_eq!(
        names,
        ["mira-step-0-prompt-2.jpg", "mira-step-500-prompt-2.jpg"]
    );
    assert_eq!(shown_to_the_model(&nektar), Vec::<Value>::new());

    // a later answer knows of the call
    let start = turn_request(
        "chat",
        question("q2", Some("r1"), "Thanks"),
        "r2",
        json!({"model": "qwen3:0.6b"}),
    );
    whole_turn(&nektar, start).await;
    let sent = last_with_tools(&nektar)["messages"].to_string();
    assert!(
        sent.contains("2 of its sample pictures were put in that reply"),
        "{sent}"
    );
}
