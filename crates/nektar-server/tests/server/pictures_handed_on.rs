//! The pictures a workflow may be handed grow as an answer goes on: those that came with a message
//! that steers it join them, and so do the samples it got of a training.

use super::odd_arguments::{MODEL, served};
use super::*;

/// Keeps the skill "Pictures", whose workflow takes a picture.
async fn takes_a_picture(nektar: &Nektar) {
    let mut graph = small_workflow();
    graph["10"] = json!({"class_type": "LoadImage", "_meta": {"title": "@image"},
                         "inputs": {"image": "example.png"}});
    let graph = upload_file(nektar, "application/json", graph.to_string().as_bytes()).await;
    let skill = json!({
        "name": "Pictures", "description": "for pictures", "text": "Do it.", "updated": 1,
        "files": [{"name": "again.json", "hash": graph, "mime": "application/json",
                   "description": "The picture again."}],
    });
    save_skill(nektar, "pictures", skill).await;
}

/// The call that hands the workflow the picture of that hash.
fn hand_on(hash: &str) -> (&'static str, Value) {
    let slots = json!({"image": format!("picture {}", &hash[..6])});
    let args = json!({"wait": true, "skill": "Pictures", "file": "again.json", "slots": slots});
    ("generate_image", args)
}

fn load() -> (&'static str, Value) {
    ("use_skill", json!({"name": "Pictures"}))
}

#[tokio::test]
async fn a_workflow_is_handed_a_picture_that_came_with_the_message_that_steered() {
    let pages = SlowPages::start().await;
    let (comfy, _task) = FakeComfy::start().await;
    let config = format!("[llama_server]\ncomfyui = \"{}\"\n", comfy.url);
    let nektar = nektar_with(Options {
        config_file: Some(Box::leak(config.into_boxed_str())),
        web_resolve: vec![("gated.test".to_owned(), pages.address)],
        ..Options::default()
    })
    .await;
    takes_a_picture(&nektar).await;
    let picture = upload_file(&nektar, "image/png", &png_picture()).await;
    nektar.flm.call_tools(&[load(), open_page("a")]);
    nektar.flm.call_tools(&[hand_on(&picture)]);
    let turn = start_steerable(&nektar, "q1", None, "r1").await;
    pages.asked_for(1).await;
    steer_with(&nektar, "n1", "r1", json!({"images": [picture]})).await;
    pages.let_go.add_permits(100);

    let reply = ended_reply(&followed(&nektar, &turn).await);
    assert_eq!(reply["steps"][0]["kind"], "image", "{reply}");
    assert_eq!(reply["steps"][0]["state"], "ok", "{reply}");
    let uploads = comfy.state.lock().unwrap().uploads.len();
    assert_eq!(uploads, 1);
}

#[tokio::test]
async fn a_workflow_is_handed_a_sample_the_answer_got_of_a_training() {
    let dir = tempfile::tempdir().unwrap();
    let served = served(dir.path(), "training_samples").await;
    let nektar = &served.nektar;
    takes_a_picture(nektar).await;
    let sample = (
        "training_samples",
        json!({"name": "mira", "steps": [250], "prompt": 1}),
    );
    let answered = async |chat: &str| {
        let asked = question(&format!("{chat}-q"), None, "Go.");
        let settings = json!({"model": MODEL, "web": false});
        let start = turn_request(chat, asked, chat, settings);
        ended_reply(&whole_turn(nektar, start).await)
    };
    // which one it is, as another chat gets it
    nektar.flm.call_tools(std::slice::from_ref(&sample));
    let got = answered("first").await;
    let hash = got["steps"][0]["samples"]["pictures"][0].as_str().unwrap();

    nektar.flm.call_tools(&[load(), sample]);
    nektar.flm.call_tools(&[hand_on(hash)]);
    let reply = answered("second").await;
    let made = reply["steps"].as_array().unwrap().last().unwrap();
    assert_eq!(made["kind"], "image", "{reply}");
    assert_eq!(made["state"], "ok", "{reply}");
}
