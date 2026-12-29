//! Pictures the model makes with a skill's workflow: its slots, the pictures given to it, and what
//! comes of a run.

use super::*;

#[tokio::test]
async fn the_model_hands_a_workflow_the_user_s_picture_which_comfyui_is_sent() {
    let mut graph = small_workflow();
    graph["10"] = json!({"class_type": "LoadImage", "_meta": {"title": "Reference @image"},
                         "inputs": {"image": "example.png"}});
    // and a second picture the workflow can do without, saved with none
    graph["11"] = json!({"class_type": "LoadImage", "_meta": {"title": "@style=image"},
                         "inputs": {"image": null}});
    graph["12"] = json!({"class_type": "ImageStitch",
                         "inputs": {"image1": ["10", 0], "image2": ["11", 0]}});
    let (nektar, comfy) = nektar_with_workflow_of(graph).await;
    // the user's cat, 40×30
    let mut picture = std::io::Cursor::new(Vec::new());
    image::RgbImage::new(40, 30)
        .write_to(&mut picture, image::ImageFormat::Jpeg)
        .unwrap();
    let picture = picture.into_inner();
    let hash = upload_file(&nektar, "image/jpeg", &picture).await;
    let label = format!("picture {}", &hash[..6]);
    nektar
        .flm
        .call_tool("use_skill", json!({"name": "Portraits"}));
    nektar.flm.call_tool(
        "generate_image",
        json!({"wait": true, "skill": "Portraits", "file": "portrait.json", "slots": {"image": label}}),
    );
    let mut asked = question("q1", None, "Make this cat a painting");
    asked["images"] = json!([hash]);
    let start = turn_request(
        "chat",
        asked,
        "r1",
        json!({"model": "qwen3.6-hauhau:35b-a3b", "web": false}),
    );
    whole_turn(&nektar, start).await;

    // the model sees the picture's label and size with the user's message, and the slot's kind
    let sent = last_with_tools(&nektar);
    let user = sent["messages"]
        .as_array()
        .unwrap()
        .iter()
        .find(|m| m["role"] == "user")
        .unwrap()
        .to_string();
    assert!(
        user.contains(&format!("(Attached: {label} (40×30).)")),
        "{user}"
    );
    assert!(tool_answers(&nektar)[0].contains("image (a picture from this chat, by its label"));

    // ComfyUI was sent the picture, into its input folder, and the job loads it from there
    let uploads = comfy.state.lock().unwrap().uploads.clone();
    let name = format!("{}.jpg", &hash[..16]);
    assert_eq!(
        uploads,
        [(
            json!({"type": "input", "subfolder": "nektar", "overwrite": "true"}),
            name.clone(),
            picture
        )]
    );
    let prompts = comfy.state.lock().unwrap().prompts.clone();
    assert_eq!(
        prompts[0]["prompt"]["10"]["inputs"]["image"],
        format!("nektar/{name}")
    );
    // the one it left out bypassed, as the editor would
    assert!(prompts[0]["prompt"].get("11").is_none());
    assert_eq!(
        prompts[0]["prompt"]["12"]["inputs"],
        json!({"image1": ["10", 0]})
    );
    // the step says which picture, as the model named it
    let reply = finished_reply(&nektar, "chat", "r1").await;
    assert_eq!(reply["steps"][0]["slots"]["image"], json!(label));
}

#[tokio::test]
async fn a_picture_code_wrote_goes_to_a_workflow_s_picture_slot_by_its_file_name() {
    let comfy = FakeComfy::start().await;
    let dir = tempfile::tempdir().unwrap();
    let config = format!("[llama_server]\ncomfyui = \"{}\"\n", comfy.url());
    let nektar = nektar_with(Options {
        config_file: Some(Box::leak(config.into_boxed_str())),
        podman: Some(fake_podman(dir.path())),
        ..Options::default()
    })
    .await;
    fs::write(dir.path().join("podman/image"), "").unwrap();
    let mut graph = small_workflow();
    graph["10"] = json!({"class_type": "LoadImage", "_meta": {"title": "@image"},
                         "inputs": {"image": "example.png"}});
    let workflow = graph.to_string();
    let hash = upload_file(&nektar, "application/json", workflow.as_bytes()).await;
    let skill = json!({"name": "Portraits", "description": "pictures of people",
        "text": "Write tags.", "updated": 1, "files": [
            {"name": "portrait.json", "hash": hash, "mime": "application/json",
             "description": "The portrait workflow."}]});
    call(
        &nektar,
        "PUT",
        "/store/skills/portraits",
        Some(skill),
        &PAGE,
    )
    .await;

    nektar
        .flm
        .call_tool("use_skill", json!({"name": "Portraits"}));
    // the user's picture, cropped by code (here, any bytes), then handed to the workflow
    nektar.flm.call_tool(
        "run",
        json!({"language": "bash", "code": "printf 'cropped bytes' > out/cropped.png"}),
    );
    nektar.flm.call_tool(
        "generate_image",
        json!({"wait": true, "skill": "Portraits", "file": "portrait.json",
               "slots": {"image": "cropped.png"}}),
    );
    turn_with_calls(&nektar).await;

    let answers = tool_answers(&nektar);
    assert!(
        answers[1].ends_with(
            "generate_image takes cropped.png by file name, in a slot that takes a picture.\n\n\
             19 of 20 runs left in this answer."
        ),
        "{answers:?}"
    );
    assert!(answers[2].starts_with("Made 1 picture"), "{answers:?}");
    let uploads = &comfy.state.lock().unwrap().uploads;
    assert_eq!(uploads.len(), 1);
    assert_eq!(uploads[0].2, b"cropped bytes");
}

#[tokio::test]
async fn the_scratch_folder_feeds_a_workflow_without_reaching_the_reply_and_goes_with_the_chat() {
    use base64::Engine as _;
    let comfy = FakeComfy::start().await;
    let dir = tempfile::tempdir().unwrap();
    let config = format!("[llama_server]\ncomfyui = \"{}\"\n", comfy.url());
    let nektar = nektar_with(Options {
        config_file: Some(Box::leak(config.into_boxed_str())),
        podman: Some(fake_podman(dir.path())),
        ..Options::default()
    })
    .await;
    fs::write(dir.path().join("podman/image"), "").unwrap();
    let mut graph = small_workflow();
    graph["10"] = json!({"class_type": "LoadImage", "_meta": {"title": "@image"},
                         "inputs": {"image": "example.png"}});
    let hash = upload_file(&nektar, "application/json", graph.to_string().as_bytes()).await;
    let skill = json!({"name": "Portraits", "description": "pictures of people",
        "text": "Write tags.", "updated": 1, "files": [
            {"name": "portrait.json", "hash": hash, "mime": "application/json",
             "description": "The portrait workflow."}]});
    call(
        &nektar,
        "PUT",
        "/store/skills/portraits",
        Some(skill),
        &PAGE,
    )
    .await;

    let crop = png_picture();
    let encoded = base64::engine::general_purpose::STANDARD.encode(&crop);
    let code = format!(
        "mkdir -p scratch/crops && echo {encoded} | base64 -d > scratch/crops/1.png\n\
         printf 'not a picture' > scratch/notes.txt\n\
         printf done > out/report.txt"
    );
    let flm = &nektar.flm;
    flm.call_tool("use_skill", json!({"name": "Portraits"}));
    flm.call_tool("run", json!({"language": "bash", "code": code}));
    let slot = |image: &str| {
        json!({"wait": true, "skill": "Portraits", "file": "portrait.json",
               "slots": {"image": image}})
    };
    flm.call_tool("generate_image", slot("/work/scratch/crops/1.png"));
    flm.call_tool("generate_image", slot("/work/scratch/notes.txt"));
    flm.call_tool("generate_image", slot("/work/scratch/none.png"));
    turn_with_calls(&nektar).await;

    // the reply has the file for the user, and the picture made; not the scratch folder's
    let reply = finished_reply(&nektar, "chat", "r1").await;
    let names: Vec<&str> = reply["files"]
        .as_array()
        .unwrap()
        .iter()
        .map(|f| f["name"].as_str().unwrap())
        .collect();
    assert!(names.contains(&"report.txt"), "{names:?}");
    assert!(
        !names
            .iter()
            .any(|n| n.contains("1.png") || n.contains("notes")),
        "{names:?}"
    );
    let image_steps: Vec<&Value> = reply["steps"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|s| s["kind"] == "image")
        .collect();
    assert_eq!(
        image_steps[0]["slots"]["image"],
        "/work/scratch/crops/1.png"
    );
    let uploads = comfy.state.lock().unwrap().uploads.clone();
    assert_eq!(uploads.len(), 1);
    assert_eq!(uploads[0].2, crop);
    let answers = tool_answers(&nektar);
    assert!(answers[2].starts_with("Made 1 picture"), "{answers:?}");
    assert!(
        answers[3].contains("/work/scratch/notes.txt isn't a PNG, JPEG or WebP"),
        "{answers:?}"
    );
    assert!(
        answers[4].contains("there is no /work/scratch/none.png"),
        "{answers:?}"
    );

    // kept for the chat's later answers, and gone with the chat
    let kept = nektar.dir.path().join("data/scratch/chat");
    assert_eq!(fs::read(kept.join("crops/1.png")).unwrap(), crop);
    assert_eq!(
        fs::read_to_string(kept.join("notes.txt")).unwrap(),
        "not a picture"
    );
    let deleted = call(&nektar, "DELETE", "/store/conversations/chat", None, &PAGE).await;
    assert_eq!(deleted.status, 204, "{}", deleted.text());
    assert!(!kept.exists());
}

#[tokio::test]
async fn settings_set_how_many_workflow_runs_an_answer_may_have() {
    let (nektar, comfy) = nektar_with_workflow().await;
    let settings = json!({"imageRuns": 1});
    let saved = call(&nektar, "PUT", "/store/settings", Some(settings), &PAGE).await;
    assert_eq!(saved.status, 204, "{}", saved.text());
    nektar
        .flm
        .call_tool("use_skill", json!({"name": "Portraits"}));
    let make = json!({"wait": true, "skill": "Portraits", "file": "portrait.json"});
    nektar.flm.call_tool("generate_image", make.clone());
    nektar.flm.call_tool("generate_image", make);
    let start = turn_request(
        "chat",
        question("q1", None, "Paint two cats"),
        "r1",
        json!({"model": "qwen3.6-hauhau:35b-a3b", "web": false}),
    );
    whole_turn(&nektar, start).await;

    let sent = last_with_tools(&nektar);
    let tools = sent["tools"].to_string();
    assert!(
        tools.contains("You may run a workflow once in one answer."),
        "{tools}"
    );
    assert_eq!(
        tool_answers(&nektar)[2],
        "Error: At most 1 workflow run an answer: answer now with what you made."
    );
    assert_eq!(comfy.state.lock().unwrap().prompts.len(), 1);
}

#[tokio::test]
async fn a_picture_slot_refuses_a_picture_the_chat_doesnt_have() {
    let mut graph = small_workflow();
    graph["10"] = json!({"class_type": "LoadImage", "_meta": {"title": "@image"},
                         "inputs": {"image": "example.png"}});
    let (nektar, comfy) = nektar_with_workflow_of(graph).await;
    nektar
        .flm
        .call_tool("use_skill", json!({"name": "Portraits"}));
    nektar.flm.call_tool(
        "generate_image",
        json!({"wait": true, "skill": "Portraits", "file": "portrait.json", "slots": {"image": "picture 3f9a2c"}}),
    );
    let start = turn_request(
        "chat",
        question("q1", None, "Paint my cat"),
        "r1",
        json!({"model": "qwen3.6-hauhau:35b-a3b", "web": false}),
    );
    whole_turn(&nektar, start).await;
    assert_eq!(
        tool_answers(&nektar)[1],
        "Error: The slot image: this chat has no pictures to give it: the user can attach one."
    );
    assert!(comfy.state.lock().unwrap().uploads.is_empty());
    assert!(comfy.state.lock().unwrap().prompts.is_empty());
}

#[tokio::test]
async fn code_run_after_a_picture_in_the_same_answer_finds_it_in_work_in() {
    let comfy = FakeComfy::start().await;
    let dir = tempfile::tempdir().unwrap();
    let config = format!("[llama_server]\ncomfyui = \"{}\"\n", comfy.url());
    let nektar = nektar_with(Options {
        config_file: Some(Box::leak(config.into_boxed_str())),
        podman: Some(fake_podman(dir.path())),
        ..Options::default()
    })
    .await;
    fs::write(dir.path().join("podman/image"), "").unwrap();
    let on = json!({"advancedTools": true});
    let saved = call(&nektar, "PUT", "/store/settings", Some(on), &PAGE).await;
    assert_eq!(saved.status, 204, "{}", saved.text());
    let workflow = small_workflow().to_string();
    let hash = upload_file(&nektar, "application/json", workflow.as_bytes()).await;
    let skill = json!({"name": "Portraits", "description": "pictures of people",
        "text": "Write tags.", "updated": 1, "files": [
            {"name": "portrait.json", "hash": hash, "mime": "application/json",
             "description": "The portrait workflow."}]});
    call(
        &nektar,
        "PUT",
        "/store/skills/portraits",
        Some(skill),
        &PAGE,
    )
    .await;

    nektar
        .flm
        .call_tool("use_skill", json!({"name": "Portraits"}));
    // a run before the picture makes the turn's folder, which the picture joins after
    nektar
        .flm
        .call_tool("run", json!({"language": "bash", "code": "ls in"}));
    let make = json!({"skill": "Portraits", "file": "portrait.json", "wait": true});
    nektar.flm.call_tool("generate_image", make);
    let ls = "ls in; wc -c < in/nektar_00001_.png";
    nektar
        .flm
        .call_tool("run", json!({"language": "bash", "code": ls}));
    turn_with_calls(&nektar).await;

    let answers = tool_answers(&nektar);
    // the model is told where the code finds the picture
    assert!(
        answers[2].starts_with("Made 1 picture")
            && answers[2].ends_with("\n\n(In /work/in: nektar_00001_.png.)"),
        "{answers:?}"
    );
    let reply = finished_reply(&nektar, "chat", "r1").await;
    let picture = reply["files"]
        .as_array()
        .unwrap()
        .iter()
        .find(|f| f["name"] == "nektar_00001_.png")
        .expect("the picture, on the reply");
    let size = picture["size"].as_u64().unwrap();
    let runs: Vec<&Value> = reply["steps"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|s| s["kind"] == "run")
        .collect();
    assert_eq!(runs[0]["stdout"], "skills\n", "{runs:?}");
    assert_eq!(
        runs[1]["stdout"],
        format!("nektar_00001_.png\nskills\n{size}\n"),
        "{runs:?}"
    );
}

#[tokio::test]
async fn the_model_makes_a_picture_with_a_skill_s_workflow() {
    let (nektar, comfy) = nektar_with_workflow().await;
    without_memories(&nektar).await;
    nektar
        .flm
        .call_tool("use_skill", json!({"name": "Portraits"}));
    nektar.flm.call_tool(
        "generate_image",
        json!({"wait": true, "skill": "portraits", "file": "portrait.json", "slots": {"prompt": "a fox, {\"x\": 1}"}}),
    );
    let start = turn_request(
        "chat",
        question("q1", None, "A fox, please"),
        "r1",
        json!({"model": "qwen3.6-hauhau:35b-a3b", "web": false}),
    );
    whole_turn(&nektar, start).await;

    let sent = last_with_tools(&nektar);
    let tools: Vec<&str> = sent["tools"]
        .as_array()
        .unwrap()
        .iter()
        .map(|t| t["function"]["name"].as_str().unwrap())
        .collect();
    assert_eq!(
        tools,
        [
            "use_skill",
            "read_skill_file",
            "generate_image",
            "find_loras",
            "comfy_nodes"
        ]
    );
    let answers = tool_answers(&nektar);
    // the model is told the file is a workflow, and what its slots take
    assert!(
        answers[0].contains(
            ":\n  ComfyUI workflow for generate_image. Slots: prompt (text).\n  The portrait \
             workflow."
        ),
        "{}",
        answers[0]
    );
    // each picture by its label, for the model to hand it to a workflow again
    let (head, rest) = answers[1].split_once("- picture ").unwrap();
    assert_eq!(
        head,
        "Made 1 picture with portrait.json in 0 s, shown to the user in your reply:\n"
    );
    let (label, rest) = rest.split_at(6);
    assert!(label.chars().all(|c| c.is_ascii_hexdigit()), "{label}");
    assert_eq!(
        rest,
        ": nektar_00001_.png (64×48)\nSlots set: prompt = \"a fox, {\\\"x\\\": 1}\"."
    );

    // ComfyUI ran the file's graph with the slot set, and nothing else changed
    let prompts = comfy.state.lock().unwrap().prompts.clone();
    assert_eq!(prompts.len(), 1);
    let mut expected = small_workflow();
    expected["6"]["inputs"]["text"] = json!("a fox, {\"x\": 1}");
    assert_eq!(prompts[0]["prompt"], expected);
    assert_eq!(prompts[0]["client_id"], "r1");

    // the picture: in the store, on the reply, and a step
    let reply = finished_reply(&nektar, "chat", "r1").await;
    let file = &reply["files"][0];
    assert_eq!(
        (&file["name"], &file["mime"], &file["size"]),
        (
            &json!("nektar_00001_.png"),
            &json!("image/png"),
            &json!(png_picture().len())
        )
    );
    let hash = file["hash"].as_str().unwrap();
    let path = format!("/store/attachments/{hash}");
    assert_eq!(
        call(&nektar, "GET", &path, None, &PAGE).await.body,
        png_picture()
    );
    let step = &reply["steps"][0];
    assert_eq!(
        (&step["kind"], &step["skill"], &step["file"], &step["state"]),
        (
            &json!("image"),
            &json!("Portraits"),
            &json!("portrait.json"),
            &json!("ok")
        ),
        "{step}"
    );
    assert_eq!(step["slots"], json!({"prompt": "a fox, {\"x\": 1}"}));
    assert_eq!(step["pictures"], json!([hash]));
    // ComfyUI shares the GPU side by side, so it could have been made in the background: the
    // model waited for it
    assert_eq!(
        (&step["waited"], &step["background"]),
        (&json!(true), &Value::Null)
    );

    // a model that reads pictures is shown them, after the tool's answer
    let messages = sent["messages"].as_array().unwrap();
    let shown = messages.last().unwrap();
    assert_eq!(shown["role"], "user");
    let said = shown["content"][0]["text"].as_str().unwrap();
    assert!(
        said.starts_with("This message is from Nektar, not from the user"),
        "{said}"
    );
    let url = shown["content"][1]["image_url"]["url"].as_str().unwrap();
    assert!(url.starts_with("data:image/png;base64,"), "{url}");
}

#[tokio::test]
async fn a_large_picture_made_has_its_preview_at_once_and_both_go_with_the_chat() {
    let (nektar, comfy) = nektar_with_workflow().await;
    comfy.state.lock().unwrap().large = true;
    nektar
        .flm
        .call_tool("use_skill", json!({"name": "Portraits"}));
    nektar.flm.call_tool(
        "generate_image",
        json!({"wait": true, "skill": "portraits", "file": "portrait.json", "slots": {"prompt": "a fox"}}),
    );
    let start = turn_request(
        "chat",
        question("q1", None, "A fox, please"),
        "r1",
        // a model that can't see: one that can is sent the preview, which makes it too
        json!({"model": "qwen3:0.6b", "web": false}),
    );
    whole_turn(&nektar, start).await;
    let reply = finished_reply(&nektar, "chat", "r1").await;
    let hash = reply["files"][0]["hash"].as_str().unwrap();

    // before anything asked for it
    let data = nektar.dir.path().join("data");
    let original = data.join("attachments").join(hash);
    let preview = data.join("previews").join(hash);
    assert_eq!(fs::read(&original).unwrap(), large_picture());
    let read = image::load_from_memory(&fs::read(&preview).unwrap()).unwrap();
    assert_eq!((read.width(), read.height()), (1280, 720));

    let path = "/store/conversations/chat";
    let deleted = call(&nektar, "DELETE", path, None, &PAGE).await;
    assert_eq!(deleted.status, 204, "{}", deleted.text());
    assert!(!original.exists());
    assert!(!preview.exists());
}

#[tokio::test]
async fn a_workflow_run_the_model_asks_for_wrongly_is_refused_with_why() {
    let (nektar, comfy) = nektar_with_workflow().await;
    // not loaded yet
    nektar.flm.call_tool(
        "generate_image",
        json!({"wait": true, "skill": "Portraits", "file": "portrait.json"}),
    );
    nektar
        .flm
        .call_tool("use_skill", json!({"name": "Portraits"}));
    nektar.flm.call_tool(
        "generate_image",
        json!({"wait": true, "skill": "Portraits", "file": "portrait.json", "slots": {"cfg": 4}}),
    );
    nektar.flm.call_tool(
        "generate_image",
        json!({"wait": true, "skill": "Portraits", "file": "portrait.json", "slots": {"prompt": 3}}),
    );
    whole_turn(
        &nektar,
        turn_request(
            "chat",
            question("q1", None, "A fox"),
            "r1",
            json!({"model": "qwen3:0.6b", "web": false}),
        ),
    )
    .await;
    let answers = tool_answers(&nektar);
    assert_eq!(
        answers[0],
        "Error: The skill \"Portraits\" isn't loaded: load it with use_skill first."
    );
    assert_eq!(
        answers[2],
        "Error: The workflow has no slot \"cfg\". Its slots are prompt."
    );
    assert_eq!(answers[3], "Error: The slot prompt takes text.");
    assert!(
        comfy.state.lock().unwrap().prompts.is_empty(),
        "nothing ran"
    );
    let reply = finished_reply(&nektar, "chat", "r1").await;
    let states: Vec<&Value> = reply["steps"]
        .as_array()
        .unwrap()
        .iter()
        .map(|s| &s["state"])
        .collect();
    assert_eq!(states, [&json!("err"), &json!("err"), &json!("err")]);
    assert_eq!(reply["files"], Value::Null);
}

#[tokio::test]
async fn stopping_the_reply_takes_the_picture_off_comfyui_s_queue() {
    let (nektar, comfy) = nektar_with_workflow().await;
    comfy.state.lock().unwrap().hold = true;
    nektar
        .flm
        .call_tool("use_skill", json!({"name": "Portraits"}));
    nektar.flm.call_tool(
        "generate_image",
        json!({"wait": true, "skill": "Portraits", "file": "portrait.json"}),
    );
    let start = turn_request(
        "chat",
        question("q1", None, "A fox"),
        "r1",
        json!({"model": "qwen3:0.6b", "web": false}),
    );
    let started = call(&nektar, "POST", "/turns", Some(start), &PAGE).await;
    let turn = started.json()["turn"].as_str().unwrap().to_owned();
    // queued, behind nothing
    once_saved(&nektar, "chat", "r1", |r| {
        r["steps"][0]["state"] == "queued" && r["steps"][0]["ahead"] == 0
    })
    .await;

    // running, as ComfyUI's websocket tells: the node by its title, and its steps
    comfy.state.lock().unwrap().progress = true;
    let positive = |r: &Value| r["steps"][0]["node"] == "Positive";
    once_saved(&nektar, "chat", "r1", positive).await;
    let stepped = |e: &Value| e["fields"]["steps"][0]["progress"] == json!([3, 20]);
    once_told(&nektar, &turn, "3 of its 20 steps are done", stepped).await;

    let stopped = call(&nektar, "POST", &format!("/turns/{turn}/stop"), None, &PAGE).await;
    assert_eq!(stopped.status, 204);
    let reply = finished_reply(&nektar, "chat", "r1").await;
    assert_eq!(reply["finish"], "aborted");
    assert_eq!(reply["steps"][0]["state"], "stopped");
    assert_eq!(
        reply["steps"][0].get("node"),
        None,
        "what no longer holds is gone"
    );
    let events = call(
        &nektar,
        "GET",
        &format!("/turns/{turn}/events"),
        None,
        &PAGE,
    )
    .await;
    let steps: Vec<Value> = turn_events(&events)
        .into_iter()
        .filter_map(|(_, e)| {
            e["fields"]["steps"][0]
                .as_object()
                .cloned()
                .map(Value::Object)
        })
        .collect();
    let running = steps
        .iter()
        .find(|s| s["progress"] == json!([3, 20]))
        .unwrap();
    assert_eq!(
        (&running["state"], &running["node"], running.get("ahead")),
        (&json!("running"), &json!("Positive"), None),
        "{running}"
    );
    let state = comfy.state.lock().unwrap();
    assert_eq!(state.deleted, [json!({"delete": ["job-1"]})]);
    assert!(state.interrupted.is_empty());
}

#[tokio::test]
async fn the_model_looks_up_comfyui_s_nodes_by_a_search_and_one_by_one() {
    let (nektar, comfy) =
        nektar_with_workflow_of(lora_workflow(&["FieldHush_SoloLoRA_Kr2v1"])).await;
    nektar
        .flm
        .call_tool("comfy_nodes", json!({"search": "image"}));
    nektar
        .flm
        .call_tool("comfy_nodes", json!({"node": "CLIPTextEncode"}));
    nektar
        .flm
        .call_tool("comfy_nodes", json!({"node": "LensBlur"}));
    turn_with_calls(&nektar).await;

    // offered beside the skills' tools, with ComfyUI set
    let sent = &nektar.flm.requests()[0];
    let names: Vec<&str> = sent["tools"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|tool| tool["function"]["name"].as_str())
        .collect();
    assert!(names.contains(&"comfy_nodes"), "{names:?}");

    let answers = tool_answers(&nektar);
    assert_eq!(
        answers[0],
        "3 of ComfyUI's nodes match \"image\":\n- ImageStitch\n- LoadImage\n- SaveImage\nAsk \
         for one by its class name, the first on its line, to see its inputs."
    );
    assert_eq!(
        answers[1],
        "- CLIPTextEncode\n\nInputs:\n- text: text, many lines\n- clip: CLIP, from another \
         node\n\nOutputs:\n- none"
    );
    assert!(
        answers[2].starts_with("Error: ComfyUI has no node \"LensBlur\": it isn't installed"),
        "{}",
        answers[2]
    );
    // the node list is asked once, and kept
    assert_eq!(comfy.state.lock().unwrap().info_asks, 1);
}
