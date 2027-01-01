//! The files a proposal gives its document, as a model writes them: those that mean no harm are
//! read as they were meant, and a file there isn't is refused with what to give.

use super::*;

#[tokio::test]
async fn a_proposal_takes_its_files_as_a_model_writes_them_and_says_what_a_missing_one_needs() {
    let nektar = nektar_with(Options::default()).await;
    save_skill(
        &nektar,
        "recipes",
        json!({"name": "Recipes", "description": "cooking", "text": "A recipe has steps.",
               "updated": 1, "document_type": "recipe"}),
    )
    .await;
    let crust = upload_file(&nektar, "image/png", &png_picture()).await;
    save_document(
        &nektar,
        "q",
        json!({"document_type": "recipe", "topic": "Quiche", "document": {"serves": 4},
            "files": [{"name": "crust.png", "hash": crust, "mime": "image/png",
                       "description": "the crust"}]}),
    )
    .await;
    let mut photo = std::io::Cursor::new(Vec::new());
    image::RgbImage::new(40, 30)
        .write_to(&mut photo, image::ImageFormat::Jpeg)
        .unwrap();
    let photo = upload_file(&nektar, "image/jpeg", &photo.into_inner()).await;
    let label = format!("picture {}", &photo[..6]);
    let kept = format!("picture-{}.jpg", &photo[..6]);

    let flm = &nektar.flm;
    let propose = |topic: &str, more: Value| {
        let mut args = json!({"document_type": "recipe", "topic": topic, "why": "you said so"});
        args.as_object_mut()
            .unwrap()
            .extend(more.as_object().unwrap().clone());
        flm.call_tool("propose_document", args);
    };
    let blank = json!({"path": "", "name": "", "description": "", "remove": false});
    flm.call_tool("use_skill", json!({"name": "Recipes"}));
    // every field filled in, with nothing: no file is asked for
    propose(
        "Tart",
        json!({"document": {"serves": 2}, "files": [blank.clone()]}),
    );
    // a file the document has, named again with what it is
    propose(
        "Quiche",
        json!({"files": [blank, {"name": "crust.png", "description": "the crust, baked"}]}),
    );
    // only the path, and the path written as the name
    propose(
        "Pie",
        json!({"document": {"serves": 6}, "files": [label.clone()]}),
    );
    propose(
        "Flan",
        json!({"document": {"serves": 1}, "files": {"name": label.clone(), "description": "it"}}),
    );
    // a picture there isn't yet
    propose(
        "Cake",
        json!({"document": {"serves": 8},
               "files": [{"name": "cake.png", "description": "the cake, iced"}]}),
    );
    let mut asked = question("q1", None, "Keep these");
    asked["images"] = json!([photo]);
    let start = turn_request(
        "chat",
        asked,
        "r1",
        json!({"model": "qwen3.6-hauhau:35b-a3b", "web": false}),
    );
    whole_turn(&nektar, start).await;

    let answers = tool_answers(&nektar);
    assert!(
        answers[1].starts_with("Proposed a new recipe \"Tart\". It waits"),
        "{}",
        answers[1]
    );
    assert!(
        answers[2].starts_with("Proposed a change to the recipe \"Quiche\"; files: crust.png."),
        "{}",
        answers[2]
    );
    for (answer, topic) in [(&answers[3], "Pie"), (&answers[4], "Flan")] {
        let proposed = format!("Proposed a new recipe \"{topic}\"; files: {kept}.");
        assert!(answer.starts_with(&proposed), "{answer}");
    }
    assert_eq!(
        answers[5],
        format!(
            "Error: the file \"cake.png\" is given without its path. Each of files is a file \
             there is, given by path: /work/scratch/<file> for one your code wrote, \
             /work/in/documents/<type>/<topic>/<file> for a document's, or a picture's label \
             (this chat has {label}). With none to add, leave files out: the document is \
             proposed without them."
        )
    );

    let pending = call(&nektar, "GET", "/store/proposals", None, &PAGE)
        .await
        .json();
    let of = |topic: &str| {
        let all = pending.as_array().unwrap().iter();
        all.clone().find(|p| p["topic"] == topic).cloned()
    };
    assert_eq!(of("Tart").unwrap()["files"], json!([]));
    let quiche = of("Quiche").unwrap();
    assert_eq!(quiche["files"][0]["hash"], crust.as_str());
    assert_eq!(quiche["files"][0]["description"], "the crust, baked");
    assert_eq!(of("Pie").unwrap()["files"][0]["hash"], photo.as_str());
    let flan = of("Flan").unwrap();
    assert_eq!(flan["files"][0]["name"], kept.as_str());
    assert_eq!(flan["files"][0]["description"], "it");
    assert_eq!(of("Cake"), None);
}
