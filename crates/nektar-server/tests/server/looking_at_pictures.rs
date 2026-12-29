//! Pictures the model looks at in the sandbox, with view_image.

use super::*;

/// A wide PNG, wider than a picture is shown to a model, in one color: small as a file.
fn wide_png() -> Vec<u8> {
    let mut png = std::io::Cursor::new(Vec::new());
    image::RgbImage::from_pixel(2000, 100, image::Rgb([30, 90, 200]))
        .write_to(&mut png, image::ImageFormat::Png)
        .unwrap();
    png.into_inner()
}

#[tokio::test]
async fn settings_set_how_many_pictures_the_model_may_look_at_in_an_answer() {
    let dir = tempfile::tempdir().unwrap();
    let nektar = sandboxed(dir.path()).await;
    let saved = call(
        &nektar,
        "PUT",
        "/store/settings",
        Some(json!({"codeViews": 1})),
        &PAGE,
    )
    .await;
    assert_eq!(saved.status, 204, "{}", saved.text());
    let photo = png_picture();
    let photo_hash = upload_file(&nektar, "image/png", &photo).await;
    let mut asked = question("q1", None, "Look at my photo twice");
    asked["files"] = json!([{"name": "photo.png", "hash": photo_hash, "mime": "image/png", "size": photo.len()}]);
    let flm = &nektar.flm;
    flm.call_tool("view_image", json!({"path": "photo.png"}));
    flm.call_tool("view_image", json!({"path": "photo.png"}));
    let model = json!({"model": "qwen3.6-hauhau:35b-a3b"});
    whole_turn(&nektar, turn_request("chat", asked, "r1", model)).await;

    let tools = last_with_tools(&nektar)["tools"].to_string();
    assert!(
        tools.contains("At most 1 picture in one answer."),
        "{tools}"
    );
    let answers = tool_answers(&nektar);
    assert!(
        answers[0].ends_with("0 of 1 views left in this answer."),
        "{}",
        answers[0]
    );
    assert_eq!(
        answers[1],
        "Error: At most 1 picture can be viewed in one answer: answer with what you've seen."
    );
}

#[tokio::test]
async fn the_model_looks_at_pictures_in_the_sandbox_that_the_reply_doesn_t_show() {
    use base64::Engine as _;
    let dir = tempfile::tempdir().unwrap();
    let nektar = sandboxed(dir.path()).await;
    let photo = png_picture();
    let photo_hash = upload_file(&nektar, "image/png", &photo).await;
    let mut asked = question("q1", None, "Crop my photo into a banner");
    asked["files"] = json!([{"name": "photo.png", "hash": photo_hash, "mime": "image/png", "size": photo.len()}]);
    // the code writes a banner; the model looks at it, at the user's photo, and at a path
    // the tool doesn't read
    let banner = wide_png();
    let encoded = base64::engine::general_purpose::STANDARD.encode(&banner);
    let code = format!("echo {encoded} | base64 -d > out/banner.png");
    let flm = &nektar.flm;
    flm.call_tool("run", json!({"language": "bash", "code": code}));
    flm.call_tool("view_image", json!({"path": "/work/out/banner.png"}));
    flm.call_tool("view_image", json!({"path": "photo.png"}));
    flm.call_tool("view_image", json!({"path": "/tmp/banner.png"}));
    let model = json!({"model": "qwen3.6-hauhau:35b-a3b"});
    let start = turn_request("chat", asked, "r1", model.clone());
    whole_turn(&nektar, start).await;
    let reply = finished_reply(&nektar, "chat", "r1").await;
    assert_eq!(reply["finish"], "stop", "{reply}");

    // the steps say what it looked at; the reply's files are only what the code wrote
    let files = reply["files"].as_array().unwrap();
    assert_eq!(files.len(), 1, "{files:?}");
    assert_eq!(files[0]["name"], "banner.png");
    let banner_hash = files[0]["hash"].as_str().unwrap();
    let steps = reply["steps"].as_array().unwrap();
    assert_eq!(
        steps[1],
        json!({"kind": "view", "path": "/work/out/banner.png", "state": "ok",
               "size": [2000, 100], "shown": [1280, 64], "hash": banner_hash})
    );
    assert_eq!(
        steps[2],
        json!({"kind": "view", "path": "/work/in/photo.png", "state": "ok", "size": [64, 48],
               "hash": photo_hash})
    );
    assert_eq!(steps[3]["state"], "err");
    assert!(
        steps[3]["err"]
            .as_str()
            .unwrap()
            .contains("save the picture to /work/scratch with run first"),
        "{}",
        steps[3]
    );

    // each round's pictures come after its results, in a message of Nektar's; they stay for
    // the answer's later rounds
    let answers = tool_answers(&nektar);
    assert_eq!(
        answers[1],
        "/work/out/banner.png (2000×100, shown at 1280×64), shown to you in the next message. It \
         isn't added to your reply. 49 of 50 views left in this answer."
    );
    assert!(
        answers[3]
            .starts_with("Error: /tmp/banner.png isn't in /work/scratch, /work/out or /work/in")
    );
    let sent = last_with_tools(&nektar);
    let messages = sent["messages"].as_array().unwrap();
    let shown: Vec<&Value> = messages
        .iter()
        .filter(|m| m["role"] == "user" && m["content"].is_array())
        .collect();
    assert_eq!(shown.len(), 2, "one message for each round that viewed one");
    let parts = shown[0]["content"].as_array().unwrap();
    assert!(
        parts[0]["text"]
            .as_str()
            .unwrap()
            .starts_with("This message is from Nektar, not from the user")
    );
    assert_eq!(
        parts[1]["text"],
        "/work/out/banner.png (2000×100, shown at 1280×64)"
    );
    let url = parts[2]["image_url"]["url"].as_str().unwrap();
    assert!(
        url.starts_with("data:image/jpeg;base64,"),
        "scaled, as JPEG"
    );
    let parts = shown[1]["content"].as_array().unwrap();
    let url = parts[2]["image_url"]["url"].as_str().unwrap();
    let as_sent = base64::engine::general_purpose::STANDARD
        .decode(url.strip_prefix("data:image/png;base64,").unwrap())
        .unwrap();
    assert_eq!(as_sent, photo, "small enough to go as it is");
    let tools: Vec<&str> = sent["tools"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|t| t["function"]["name"].as_str())
        .collect();
    assert!(tools.contains(&"view_image"), "{tools:?}");

    // the next answer is told what was looked at, and not shown it again
    let next = turn_request("chat", question("q2", Some("r1"), "Thanks"), "r2", model);
    whole_turn(&nektar, next).await;
    let sent = nektar.flm.requests().pop().unwrap();
    let messages = sent["messages"].as_array().unwrap();
    let viewed = messages
        .iter()
        .position(|m| m["tool_calls"][0]["id"] == "call_step_1_1")
        .expect("the first answer's view, sent again");
    assert_eq!(
        messages[viewed]["tool_calls"][0]["function"]["arguments"],
        json!({"path": "/work/out/banner.png"}).to_string()
    );
    assert_eq!(
        messages[viewed + 1]["content"],
        "You looked at it in that answer (2000×100). Pictures viewed aren't kept in the \
         conversation: view it again to see it."
    );
    let pictures = messages
        .iter()
        .filter_map(|m| m["content"].as_array())
        .flatten()
        .filter(|part| part["type"] == "image_url")
        .count();
    assert_eq!(
        pictures, 0,
        "the user's photo is a file, not a picture, and none viewed"
    );
}

#[tokio::test]
async fn a_model_that_can_t_see_pictures_isn_t_offered_view_image() {
    let dir = tempfile::tempdir().unwrap();
    let nektar = sandboxed(dir.path()).await;
    let models = [
        ("blind", "qwen3:0.6b", false),
        ("seeing", "qwen3.6-hauhau:35b-a3b", true),
    ];
    for (chat, model, seeing) in models {
        let asked = question("q1", None, "Chart it");
        let start = turn_request(chat, asked, "r1", json!({"model": model}));
        whole_turn(&nektar, start).await;
        let sent = last_with_tools(&nektar);
        let offered: Vec<&str> = sent["tools"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(|t| t["function"]["name"].as_str())
            .collect();
        assert!(offered.contains(&"run"), "{offered:?}");
        assert_eq!(
            offered.contains(&"view_image"),
            seeing,
            "{model}: {offered:?}"
        );
    }
}
