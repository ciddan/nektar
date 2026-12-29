//! Documents: saved in versions, searched and read by the model, and proposed by it.

use super::*;

#[tokio::test]
async fn documents_are_saved_versioned_restored_and_moved_by_zip() {
    let nektar = nektar_with(Options::default()).await;
    let picture = upload_file(&nektar, "image/png", &png_picture()).await;
    let jenny = json!({"document_type": "character_bible", "topic": "Jenny",
        "document": {"aliases": ["Jen"], "look": "red hair"},
        "files": [{"name": "turnaround.png", "hash": picture, "mime": "image/png",
                   "description": "front and back"}]});
    let first = save_document(&nektar, "j", jenny.clone()).await;
    assert_eq!(first["version"], 1);
    assert!(first["files"][0]["size"].as_i64().unwrap() > 0);

    let mut changed = jenny.clone();
    changed["document"]["look"] = json!("blue hair");
    changed["base_version"] = json!(1);
    assert_eq!(
        save_document(&nektar, "j", changed.clone()).await["version"],
        2
    );
    // made from version 1 after version 2: refused, not saved over it
    let stale = call(&nektar, "PUT", "/store/documents/j", Some(changed), &PAGE).await;
    assert_eq!(stale.status, 400, "{}", stale.text());

    let versions = call(&nektar, "GET", "/store/documents/j/versions", None, &PAGE).await;
    assert_eq!(versions.json()[1]["document"]["look"], "red hair");
    let restored = call(
        &nektar,
        "POST",
        "/store/documents/j/restore",
        Some(json!({"version": 1})),
        &PAGE,
    )
    .await;
    assert_eq!(restored.json()["version"], 3);
    assert_eq!(restored.json()["document"]["look"], "red hair");

    let listed = call(&nektar, "GET", "/store/documents", None, &PAGE)
        .await
        .json();
    assert_eq!(listed[0]["topic"], "Jenny");
    assert_eq!(listed[0]["aliases"], json!(["Jen"]));
    assert_eq!(listed[0]["files"], 1);

    let export = call(
        &nektar,
        "GET",
        "/store/document-types/character_bible/export",
        None,
        &PAGE,
    )
    .await;
    assert_eq!(export.status, 200, "{}", export.text());
    assert!(
        export
            .header("content-disposition")
            .unwrap()
            .contains("character_bible-documents.zip")
    );
    let deleted = call(&nektar, "DELETE", "/store/documents/j", None, &PAGE).await;
    assert_eq!(deleted.status, 204);
    let headers = [PAGE[0], ("Content-Type", "application/zip")];
    let imported = call_raw(
        &nektar,
        "POST",
        "/store/documents",
        Some(&export.body),
        &headers,
    )
    .await;
    assert_eq!(
        imported.json(),
        json!({"document_type": "character_bible", "added": 1, "updated": 0})
    );
    let listed = call(&nektar, "GET", "/store/documents", None, &PAGE)
        .await
        .json();
    let id = listed[0]["id"].as_str().unwrap();
    let back = call(
        &nektar,
        "GET",
        &format!("/store/documents/{id}"),
        None,
        &PAGE,
    )
    .await;
    assert_eq!(back.json()["document"]["look"], "red hair");
    assert_eq!(back.json()["files"][0]["description"], "front and back");

    // only the page
    let outside = call(&nektar, "GET", "/store/documents", None, &[]).await;
    assert_eq!(outside.status, 403);
}

#[tokio::test]
async fn an_answer_has_the_documents_tools_only_when_there_are_documents() {
    let nektar = nektar_with(Options::default()).await;
    let start = turn_request(
        "chat",
        question("q1", None, "Hi"),
        "r1",
        json!({"model": "qwen3.6-hauhau:35b-a3b", "web": false}),
    );
    whole_turn(&nektar, start).await;
    let requests = nektar.flm.requests();
    assert!(
        requests
            .iter()
            .all(|r| !r.to_string().contains("find_documents")),
        "{requests:?}"
    );

    save_document(
        &nektar,
        "q",
        json!({"document_type": "recipe", "topic": "Quiche", "document": {}}),
    )
    .await;
    let start = turn_request(
        "chat2",
        question("q1", None, "Hi"),
        "r1",
        json!({"model": "qwen3.6-hauhau:35b-a3b", "web": false}),
    );
    whole_turn(&nektar, start).await;
    let second = last_with_tools(&nektar);
    let tools = second["tools"].to_string();
    assert!(
        tools.contains("find_documents") && tools.contains("read_document"),
        "{tools}"
    );
    assert!(tools.contains("\"enum\":[\"recipe\"]"), "{tools}");
    let system = second["messages"][0]["content"].as_str().unwrap();
    assert!(system.contains("The types are recipe."), "{system}");
}

#[tokio::test]
async fn the_model_finds_and_reads_a_document_and_its_code_gets_the_files() {
    let dir = tempfile::tempdir().unwrap();
    let nektar = nektar_with(Options {
        podman: Some(fake_podman(dir.path())),
        ..Options::default()
    })
    .await;
    fs::write(dir.path().join("podman/image"), "").unwrap();
    let picture = upload_file(&nektar, "image/png", &png_picture()).await;
    save_document(
        &nektar,
        "j",
        json!({"document_type": "character_bible", "topic": "Jenny",
            "document": {"aliases": ["the pilot"], "look": "red hair",
                         "prompting": {"tags": "1girl, red hair, freckles"}},
            "files": [{"name": "turnaround.png", "hash": picture, "mime": "image/png",
                       "description": "front and back"}]}),
    )
    .await;
    save_document(
        &nektar,
        "q",
        json!({"document_type": "recipe", "topic": "Quiche", "document": {"steps": []}}),
    )
    .await;

    let flm = &nektar.flm;
    flm.call_tool("find_documents", json!({"query": "pilot"}));
    flm.call_tool(
        "read_document",
        json!({"document_type": "character_bible", "topic": "Jen", "path": "$.prompting"}),
    );
    flm.call_tool(
        "read_document",
        json!({"document_type": "character_bible", "topic": "the pilot"}),
    );
    flm.call_tool(
        "read_document",
        json!({"document_type": "character_bible", "topic": "Bob"}),
    );
    flm.call_tool(
        "run",
        json!({"language": "bash", "code": "ls in/documents/character_bible/Jenny"}),
    );
    turn_with_calls(&nektar).await;

    let answers = tool_answers(&nektar);
    assert_eq!(
        answers[0],
        "The documents that match \"pilot\":\n- character_bible \"Jenny\" (also the pilot): look, \
         prompting; 1 file\nRead one with read_document."
    );
    assert!(
        answers[1]
            .starts_with("Error: There is no character_bible \"Jen\". Its topics are \"Jenny\""),
        "an alias, not the start of a topic: {}",
        answers[1]
    );
    assert!(
        answers[2].starts_with("The character_bible \"Jenny\" (version 1):\n{"),
        "{}",
        answers[2]
    );
    assert!(answers[2].contains("\"tags\": \"1girl, red hair, freckles\""));
    assert!(
        answers[2].contains(
            "Its files:\n- turnaround.png (image/png, 1 KB): front and back\nCode you run finds \
             them in /work/in/documents/character_bible/Jenny/."
        ) || answers[2].contains("- turnaround.png (image/png, "),
        "{}",
        answers[2]
    );
    assert!(answers[2].contains("/work/in/documents/character_bible/Jenny/"));
    assert!(
        answers[3].contains("There is no character_bible \"Bob\""),
        "{}",
        answers[3]
    );
    assert!(answers[4].contains("turnaround.png"), "{}", answers[4]);

    let reply = finished_reply(&nektar, "chat", "r1").await;
    let steps: Vec<&Value> = reply["steps"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|s| s["kind"] == "document")
        .collect();
    assert_eq!(steps[0]["action"], "find");
    assert_eq!(steps[0]["found"], 1);
    assert_eq!(steps[2]["action"], "read");
    assert_eq!(steps[2]["topic"], "Jenny", "as the store has it");
    assert_eq!(steps[2]["id"], "j");
    assert_eq!(steps[3]["state"], "err");
}

#[tokio::test]
async fn settings_set_how_many_times_an_answer_may_search_and_read_documents() {
    let nektar = nektar_with(Options::default()).await;
    save_document(
        &nektar,
        "q",
        json!({"document_type": "recipe", "topic": "Quiche", "document": {"steps": ["bake"]}}),
    )
    .await;
    let settings = json!({"documentReads": 1, "documentsReadChars": 1000});
    call(&nektar, "PUT", "/store/settings", Some(settings), &PAGE).await;
    nektar.flm.call_tool("find_documents", json!({}));
    nektar.flm.call_tool(
        "read_document",
        json!({"document_type": "recipe", "topic": "Quiche"}),
    );
    turn_with_calls(&nektar).await;
    let answers = tool_answers(&nektar);
    assert!(
        answers[0].starts_with("The documents:\n- recipe \"Quiche\""),
        "{answers:?}"
    );
    assert_eq!(
        answers[1],
        "Error: At most 1 searches and reads of documents an answer: answer now with what you \
         read."
    );
}

#[tokio::test]
async fn a_lora_a_document_is_anchored_on_points_the_model_at_it_and_a_slot_takes_its_picture() {
    let mut graph = lora_workflow(&["FieldHush_SoloLoRA_Kr2v1"]);
    graph["10"] = json!({"class_type": "LoadImage", "_meta": {"title": "@image"},
                         "inputs": {"image": "example.png"}});
    let (nektar, comfy) = nektar_with_workflow_of(graph).await;
    comfy.state.lock().unwrap().loras = Some(lora_manager_list());
    let picture = png_picture();
    let hash = upload_file(&nektar, "image/png", &picture).await;
    save_document(
        &nektar,
        "j",
        json!({"document_type": "character_bible", "topic": "Jenny",
            "document": {"anchors": ["lora:CrunchyBanana_Character_Jenny2"]},
            "files": [{"name": "face.png", "hash": hash, "mime": "image/png", "description": ""}]}),
    )
    .await;

    let flm = &nektar.flm;
    let file = json!({"skill": "Portraits", "file": "portrait.json"});
    flm.call_tool("use_skill", json!({"name": "Portraits"}));
    let mut names = file.clone();
    names["names_only"] = json!(true);
    flm.call_tool("find_loras", names);
    let jenny = json!({"CrunchyBanana_Character_Jenny2": 0.8});
    let make = json!({"wait": true, "skill": "Portraits", "file": "portrait.json",
        "slots": {"loras": jenny, "image": "/work/in/documents/character_bible/Jenny/face.png"}});
    flm.call_tool("generate_image", make.clone());
    flm.call_tool(
        "read_document",
        json!({"document_type": "character_bible", "topic": "Jenny"}),
    );
    flm.call_tool("generate_image", make);
    let mut missing = json!({"wait": true, "skill": "Portraits", "file": "portrait.json",
        "slots": {"image": "/work/in/documents/character_bible/Jenny/back.png"}});
    flm.call_tool("generate_image", missing.clone());
    missing["slots"]["image"] = json!("/work/in/documents/character_bible/Nobody/face.png");
    flm.call_tool("generate_image", missing);
    turn_with_calls(&nektar).await;

    let answers = tool_answers(&nektar);
    let note = "The user keeps a document on the LoRA CrunchyBanana_Character_Jenny2: \
                character_bible \"Jenny\". Read it with read_document before you prompt for \
                it, and follow it.";
    assert!(answers[1].ends_with(note), "{}", answers[1]);
    assert!(answers[2].starts_with("Made 1 picture"), "{}", answers[2]);
    assert!(answers[2].ends_with(note), "{}", answers[2]);
    assert!(
        answers[3].contains(
            "A picture slot of generate_image takes one of its pictures by its path, as \
             /work/in/documents/character_bible/Jenny/face.png."
        ),
        "{}",
        answers[3]
    );
    assert!(!answers[4].contains(note), "read by then: {}", answers[4]);
    assert!(
        answers[5].contains("carries no file named \"back.png\". Its files are face.png."),
        "{}",
        answers[5]
    );
    assert!(
        answers[6].contains("there is no character_bible \"Nobody\""),
        "{}",
        answers[6]
    );
    let uploads = comfy.state.lock().unwrap().uploads.clone();
    assert_eq!(uploads.len(), 2);
    assert_eq!(uploads[0].2, picture);
}

#[tokio::test]
async fn the_model_proposes_documents_its_skills_describe_and_nothing_changes_until_approved() {
    let nektar = nektar_with(Options::default()).await;
    save_skill(
        &nektar,
        "recipes",
        json!({"name": "Recipes", "description": "cooking", "text": "A recipe has steps.",
               "updated": 1, "document_type": "recipe"}),
    )
    .await;
    save_skill(
        &nektar,
        "bibles",
        json!({"name": "Bibles", "description": "characters", "text": "A bible has a look.",
               "updated": 2, "document_type": "character_bible", "manual": true}),
    )
    .await;
    // a type has one skill
    let taken = call(
        &nektar,
        "PUT",
        "/store/skills/other",
        Some(
            json!({"name": "Other", "description": "", "text": "x", "updated": 3,
                    "document_type": "recipe"}),
        ),
        &PAGE,
    )
    .await;
    assert_eq!(taken.status, 400, "{}", taken.text());

    let flm = &nektar.flm;
    let quiche = json!({"document_type": "recipe", "topic": "Quiche",
        "document": {"serves": 4, "steps": ["bake"]}, "why": "you described it"});
    flm.call_tool("propose_document", quiche.clone());
    flm.call_tool("use_skill", json!({"name": "Recipes"}));
    flm.call_tool("propose_document", quiche);
    flm.call_tool(
        "propose_document",
        json!({"document_type": "character_bible", "topic": "Jenny",
               "document": {}, "why": "x"}),
    );
    turn_with_calls(&nektar).await;

    let sent = last_with_tools(&nektar);
    let tools = sent["tools"].to_string();
    assert!(
        tools.contains("\"name\":\"propose_document\"") && tools.contains("[\"recipe\"]"),
        "only the type a skill it can load describes: {tools}"
    );
    assert!(
        !tools.contains("Bibles"),
        "a manual skill isn't offered: {tools}"
    );
    let system = sent["messages"][0]["content"].as_str().unwrap();
    assert!(
        system.contains("- Recipes: cooking (it describes the documents of type recipe"),
        "{system}"
    );
    assert!(!system.contains("- Bibles:"), "not in the skills: {system}");
    assert!(
        system.contains(
            "The character_bible documents are written with the skill \"Bibles\", which only \
             the user chooses"
        ),
        "{system}"
    );
    let answers = tool_answers(&nektar);
    assert!(
        answers[0].contains("load the skill \"Recipes\" with use_skill first"),
        "{}",
        answers[0]
    );
    assert!(
        answers[2]
            .starts_with("Proposed a new recipe \"Quiche\". It waits for the user's approval"),
        "{}",
        answers[2]
    );
    assert!(
        answers[3].contains("no skill describes documents of type \"character_bible\""),
        "{}",
        answers[3]
    );

    // nothing changed: the proposal waits
    let documents = call(&nektar, "GET", "/store/documents", None, &PAGE).await;
    assert_eq!(documents.json(), json!([]));
    let pending = call(&nektar, "GET", "/store/proposals", None, &PAGE)
        .await
        .json();
    assert_eq!(pending.as_array().unwrap().len(), 1);
    let id = pending[0]["id"].as_str().unwrap().to_owned();
    let reply = finished_reply(&nektar, "chat", "r1").await;
    let step = reply["steps"]
        .as_array()
        .unwrap()
        .iter()
        .find(|s| s["kind"] == "proposal" && s["state"] == "ok")
        .unwrap();
    assert_eq!(step["proposal"], id.as_str());
    assert_eq!(step["new"], true);

    let approve = format!("/store/proposals/{id}/approve");
    let approved = call(&nektar, "POST", &approve, Some(json!({})), &PAGE).await;
    assert_eq!(approved.status, 200, "{}", approved.text());
    let approved = approved.json();
    assert_eq!(approved["proposal"]["state"], "approved");
    assert_eq!(approved["document"]["document"]["serves"], 4);
    let again = call(&nektar, "POST", &approve, Some(json!({})), &PAGE).await;
    assert_eq!(again.status, 400);

    // the next question tells the model, once; the proposal is sent again as it was answered
    let mut next = question("q2", Some("r1"), "And now?");
    next["created"] = json!(i64::MAX / 2);
    let start = turn_request(
        "chat",
        next,
        "r2",
        json!({"model": "qwen3.6-hauhau:35b-a3b", "web": false}),
    );
    whole_turn(&nektar, start).await;
    let sent = nektar.flm.requests().into_iter().last().unwrap();
    let messages = sent["messages"].as_array().unwrap();
    let asked = messages.last().unwrap()["content"].to_string();
    assert!(
        asked.contains(
            "(Nektar: since your last answer, the user approved your proposal of the recipe \
             \\\"Quiche\\\": it is version 1 now.)"
        ),
        "{asked}"
    );
    let replayed: Vec<&Value> = messages
        .iter()
        .filter(|m| m["name"] == "propose_document")
        .collect();
    assert_eq!(replayed.len(), 1, "the one proposed: {messages:?}");
    assert!(
        replayed[0]["content"]
            .as_str()
            .unwrap()
            .starts_with("Proposed a new recipe \"Quiche\".")
    );
}
