//! Skills: exported and imported, loaded by the model with their files, and loaded again once they
//! changed.

use super::*;

/// A zip file's entries, in order, by path: each read through the central directory, checked
/// against its local header and its CRC, and stored as it is (the export compresses nothing).
fn unzip(zip: &[u8]) -> Vec<(String, Vec<u8>)> {
    let u16_at = |at: usize| usize::from(u16::from_le_bytes([zip[at], zip[at + 1]]));
    let u32_at = |at: usize| {
        u32::from_le_bytes(zip[at..at + 4].try_into().unwrap())
            .try_into()
            .unwrap()
    };
    // a CRC-32 worked out bit by bit, apart from the server's table
    let crc32 = |bytes: &[u8]| {
        let mut crc = !0u32;
        for &byte in bytes {
            crc ^= u32::from(byte);
            for _ in 0..8 {
                crc = if crc & 1 == 1 {
                    (crc >> 1) ^ 0xEDB8_8320
                } else {
                    crc >> 1
                };
            }
        }
        !crc
    };
    let end = zip.len() - 22;
    assert_eq!(
        &zip[end..end + 4],
        b"PK\x05\x06",
        "no comment after the directory"
    );
    let count = u16_at(end + 10);
    let mut at: usize = u32_at(end + 16);
    let mut entries = Vec::new();
    for _ in 0..count {
        assert_eq!(&zip[at..at + 4], b"PK\x01\x02");
        assert_eq!(u16_at(at + 8) & 1 << 11, 1 << 11, "a UTF-8 name");
        assert_eq!(u16_at(at + 10), 0, "stored");
        let crc: usize = u32_at(at + 16);
        let size: usize = u32_at(at + 24);
        assert_eq!(u32_at(at + 20), size);
        let name_len = u16_at(at + 28);
        let skip = name_len + u16_at(at + 30) + u16_at(at + 32);
        let name = String::from_utf8(zip[at + 46..at + 46 + name_len].to_vec()).unwrap();
        let local: usize = u32_at(at + 42);
        assert_eq!(&zip[local..local + 4], b"PK\x03\x04");
        assert_eq!(
            &zip[local + 30..local + 30 + u16_at(local + 26)],
            name.as_bytes()
        );
        let data = local + 30 + u16_at(local + 26) + u16_at(local + 28);
        let bytes = zip[data..data + size].to_vec();
        assert_eq!(crc32(&bytes) as usize, crc, "{name}");
        entries.push((name, bytes));
        at += 46 + skip;
    }
    entries
}

#[tokio::test]
async fn a_skill_exports_as_a_zip_of_its_fields_and_files() {
    let nektar = nektar().await;
    let missing = call(&nektar, "GET", "/store/skills/none/export", None, &LINK).await;
    assert_eq!(missing.status, 404);
    assert_eq!(missing.json()["error"], "Skill not found.");

    // a skill with no files: skill.json alone
    let bare = json!({"name": "Image prompts", "description": "for an image generator",
                      "text": "Describe the subject,\nthen the light.", "updated": 1_797_083_131_000_i64});
    call(&nektar, "PUT", "/store/skills/bare", Some(bare), &PAGE).await;
    let export = call(&nektar, "GET", "/store/skills/bare/export", None, &LINK).await;
    assert_eq!(export.status, 200);
    assert_eq!(export.header("content-type"), Some("application/zip"));
    assert_eq!(export.header("cache-control"), Some("no-store"));
    assert_eq!(
        export.header("content-disposition"),
        Some(
            "attachment; filename=\"image-prompts-skill.zip\"; \
             filename*=UTF-8''image%2Dprompts%2Dskill%2Ezip"
        )
    );
    let entries = unzip(&export.body);
    assert_eq!(entries.len(), 1);
    assert_eq!(entries[0].0, "skill.json");
    let manifest: Value = serde_json::from_slice(&entries[0].1).unwrap();
    assert_eq!(
        manifest,
        json!({
            "format": "nektar-skill",
            "version": 1,
            "skill": {"id": "bare", "name": "Image prompts", "description": "for an image generator",
                      "instructions": "Describe the subject,\nthen the light.",
                      "updated": 1_797_083_131_000_i64},
            "files": [],
        })
    );

    // files, two of them binary, with names that need making safe to unzip
    let upload = async |bytes: &[u8], mime: &str| {
        let headers = [PAGE[0], ("Content-Type", mime)];
        let stored = call_raw(&nektar, "POST", "/store/files", Some(bytes), &headers).await;
        stored.json()["hash"].as_str().unwrap().to_owned()
    };
    let carried: [(&str, &[u8], &str, &str); 6] = [
        (
            "portrait.json",
            br#"{"6": {"class_type": "CLIPTextEncode"}}"#,
            "application/json",
            "The portrait workflow.\n`prompt` takes tags.",
        ),
        ("a:b.txt", b"colon", "text/plain", ""),
        ("a?b.txt", b"question", "text/plain", "the second a_b"),
        (
            "CON.txt",
            b"a device's name",
            "text/plain",
            "Windows keeps it",
        ),
        (
            "trailing.",
            &[0, 159, 255, 10, 13],
            "application/octet-stream",
            "binary",
        ),
        ("Größe.png", &[137, 80, 78, 71, 0, 0], "image/png", "größer"),
    ];
    let mut files = Vec::new();
    for (name, bytes, mime, description) in carried {
        let hash = upload(bytes, mime).await;
        files.push(json!({"name": name, "hash": hash, "mime": mime, "description": description}));
    }
    let skill = json!({"name": "Größe & Co.", "description": "", "text": "Use the files.",
                       "updated": 5, "files": files});
    assert_eq!(
        call(&nektar, "PUT", "/store/skills/files", Some(skill), &PAGE)
            .await
            .status,
        204
    );
    let export = call(&nektar, "GET", "/store/skills/files/export", None, &LINK).await;
    assert_eq!(
        export.header("content-disposition"),
        Some(
            "attachment; filename=\"gr-e-co-skill.zip\"; \
             filename*=UTF-8''gr%C3%B6%C3%9Fe%2Dco%2Dskill%2Ezip"
        )
    );
    let entries = unzip(&export.body);
    let paths: Vec<&str> = entries.iter().map(|(path, _)| path.as_str()).collect();
    let safe = [
        "files/portrait.json",
        "files/a_b.txt",
        "files/a_b (2).txt",
        "files/_CON.txt",
        "files/trailing_",
        "files/Größe.png",
    ];
    assert_eq!(paths[0], "skill.json");
    assert_eq!(paths[1..], safe);
    let manifest: Value = serde_json::from_slice(&entries[0].1).unwrap();
    assert_eq!(
        manifest["skill"],
        json!({"id": "files", "name": "Größe & Co.", "description": "",
               "instructions": "Use the files.", "updated": 5})
    );
    let listed = manifest["files"].as_array().unwrap();
    assert_eq!(listed.len(), carried.len());
    for (i, (name, bytes, mime, description)) in carried.iter().enumerate() {
        assert_eq!(
            listed[i],
            json!({"name": name, "path": safe[i], "description": description, "mime": mime,
                   "size": bytes.len(), "sha256": files[i]["hash"]}),
        );
        assert_eq!(entries[i + 1].1, *bytes, "{name}");
    }
}

#[tokio::test]
async fn an_exported_skill_imports_as_a_new_one_with_its_files() {
    let nektar = nektar().await;
    let zip_headers = [PAGE[0], ("Content-Type", "application/zip")];
    let refused = call_raw(&nektar, "POST", "/store/skills", Some(b"PK"), &[]).await;
    assert_eq!(refused.status, 403, "the page's only");
    let refused = call(&nektar, "POST", "/store/skills", Some(json!({})), &PAGE).await;
    assert_eq!(refused.status, 415);
    let refused = call_raw(
        &nektar,
        "POST",
        "/store/skills",
        Some(b"not a zip"),
        &zip_headers,
    )
    .await;
    assert_eq!(refused.status, 400);
    assert_eq!(refused.json()["error"], "The file isn't a zip file.");

    let file_headers = [PAGE[0], ("Content-Type", "image/png")];
    let picture: &[u8] = &[137, 80, 78, 71, 0, 0, 255];
    let stored = call_raw(
        &nektar,
        "POST",
        "/store/files",
        Some(picture),
        &file_headers,
    )
    .await;
    let hash = stored.json()["hash"].as_str().unwrap().to_owned();
    let skill = json!({"name": "Größe", "description": "when it's big", "text": "Scale it.",
                       "updated": 5, "files": [{"name": "a?b.png", "hash": hash,
                       "mime": "image/png", "description": "a reference"}]});
    call(&nektar, "PUT", "/store/skills/big", Some(skill), &PAGE).await;
    let zip = call(&nektar, "GET", "/store/skills/big/export", None, &PAGE)
        .await
        .body;

    let imported = call_raw(&nektar, "POST", "/store/skills", Some(&zip), &zip_headers).await;
    assert_eq!(imported.status, 200);
    let imported = imported.json();
    let id = imported["id"].as_str().unwrap();
    assert_ne!(id, "big");
    assert!(imported["updated"].as_i64().unwrap() > 5, "now");
    assert_eq!(
        imported,
        json!({"id": id, "name": "Größe (imported)", "description": "when it's big",
               "text": "Scale it.", "updated": imported["updated"],
               "files": [{"name": "a?b.png", "hash": hash, "mime": "image/png",
                          "size": picture.len(), "description": "a reference"}]})
    );
    let listed = call(&nektar, "GET", "/store/skills", None, &PAGE)
        .await
        .json();
    assert_eq!(listed[0], imported, "first, as the newest");
    assert_eq!(listed.as_array().unwrap().len(), 2);

    // its files are its own: deleting the skill it came from leaves them
    call(&nektar, "DELETE", "/store/skills/big", None, &PAGE).await;
    let file = call(
        &nektar,
        "GET",
        &format!("/store/attachments/{hash}"),
        None,
        &PAGE,
    )
    .await;
    assert_eq!(file.body, picture);
}

#[tokio::test]
async fn a_skill_changed_since_it_was_loaded_loads_again_when_asked_for() {
    let nektar = nektar().await;
    let save =
        |text: &str| json!({"name": "Haiku", "description": "Poems", "text": text, "updated": 1});
    call(
        &nektar,
        "PUT",
        "/store/skills/haiku",
        Some(save("Write in 5-7-5.")),
        &PAGE,
    )
    .await;
    let meta =
        json!({"title": "Poems", "created": 1, "updated": 1, "promptId": null, "leaf": "a1"});
    call(
        &nektar,
        "PUT",
        "/store/conversations/poems",
        Some(meta),
        &PAGE,
    )
    .await;
    let loaded = json!([{"name": "Haiku", "text": "Write in 5-7-5.", "chosen": false}]);
    for m in [
        json!({"id": "q1", "parent": null, "created": 1, "role": "user", "content": "A poem"}),
        json!({"id": "a1", "parent": "q1", "created": 2, "role": "assistant",
               "content": "Old pond", "skills": loaded}),
    ] {
        let path = format!(
            "/store/conversations/poems/messages/{}",
            m["id"].as_str().unwrap()
        );
        assert_eq!(
            call(&nektar, "PUT", &path, Some(m), &PAGE).await.status,
            204
        );
    }
    let ask = |n: u32, parent: &str| {
        let mut start = turn_request(
            "poems",
            question(&format!("q{n}"), Some(parent), "Another"),
            &format!("a{n}"),
            json!({"model": "qwen3:0.6b"}),
        );
        start["conversation"]["title"] = json!("Poems");
        start
    };
    // the model's answer to the call, in the request after it
    let answered = |nektar: &Nektar| {
        let requests = nektar.flm.requests();
        requests
            .iter()
            .rev()
            .find_map(|r| {
                let last = r["messages"].as_array().unwrap().last().unwrap().clone();
                (last["role"] == "tool").then_some(last["content"].as_str().unwrap().to_owned())
            })
            .unwrap()
    };

    // unchanged: what the model has stands
    nektar.flm.call_tool("use_skill", json!({"name": "Haiku"}));
    let events = whole_turn(&nektar, ask(2, "a1")).await;
    // while the model writes its call, the page is told so
    let phases: Vec<&str> = events
        .iter()
        .filter(|e| e["type"] == "phase")
        .map(|e| e["phase"].as_str().unwrap())
        .collect();
    assert!(phases.contains(&"calling"), "{phases:?}");
    assert_eq!(
        answered(&nektar),
        "The skill \"Haiku\" is already loaded: follow its instructions."
    );
    let reply = finished_reply(&nektar, "poems", "a2").await;
    assert_eq!(reply["skills"], Value::Null);

    // changed: the new instructions, in place of the earlier ones, kept on the reply
    call(
        &nektar,
        "PUT",
        "/store/skills/haiku",
        Some(save("Write in 3-5-3.")),
        &PAGE,
    )
    .await;
    // the turn gives it to the model again before it asks, so asking finds it loaded
    nektar.flm.call_tool("use_skill", json!({"name": "Haiku"}));
    whole_turn(&nektar, ask(3, "a2")).await;
    let first = nektar.flm.requests()[2]["messages"].clone();
    let given = first.as_array().unwrap().last().unwrap()["content"]
        .as_str()
        .unwrap()
        .to_owned();
    assert!(
        given.starts_with("The skill \"Haiku\" has changed since it was loaded earlier"),
        "{given}"
    );
    assert!(given.ends_with("Write in 3-5-3."), "{given}");
    assert_eq!(
        answered(&nektar),
        "The skill \"Haiku\" is already loaded: follow its instructions."
    );
    let reply = finished_reply(&nektar, "poems", "a3").await;
    assert_eq!(
        reply["skills"],
        json!([{"name": "Haiku", "text": "Write in 3-5-3."}])
    );
}

#[tokio::test]
async fn a_skill_lists_its_files_when_loaded_and_the_model_reads_its_text_files() {
    let nektar = nektar().await;
    without_memories(&nektar).await;
    let workflow = br#"{"6": {"class_type": "CLIPTextEncode"}}"#;
    let workflow_hash = upload_file(&nektar, "application/json", workflow).await;
    let picture_hash = upload_file(&nektar, "image/png", b"\x89PNG\r\n\x1a\n\0\0").await;
    let skill = json!({"name": "Portraits", "description": "pictures of people",
    "text": "Use the workflow.", "updated": 1, "files": [
        {"name": "portrait.json", "hash": workflow_hash, "mime": "application/json",
         "description": "The portrait workflow.\n`prompt`: tags, subject first."},
        {"name": "face.png", "hash": picture_hash, "mime": "image/png", "description": ""},
    ]});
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
    nektar.flm.call_tool(
        "read_skill_file",
        json!({"skill": "portraits", "file": "PORTRAIT.json"}),
    );
    nektar.flm.call_tool(
        "read_skill_file",
        json!({"skill": "Portraits", "file": "face.png"}),
    );
    nektar.flm.call_tool(
        "read_skill_file",
        json!({"skill": "Portraits", "file": "x.txt"}),
    );

    let start = turn_request(
        "chat",
        question("q1", None, "A portrait, please"),
        "r1",
        json!({"model": "qwen3:0.6b", "web": false}),
    );
    whole_turn(&nektar, start).await;

    let sent = last_with_tools(&nektar);
    let tools: Vec<&str> = sent["tools"]
        .as_array()
        .unwrap()
        .iter()
        .map(|t| t["function"]["name"].as_str().unwrap())
        .collect();
    assert_eq!(tools, ["use_skill", "read_skill_file"]);
    let answers = tool_answers(&nektar);
    // the skill's files, each with its description, not their contents
    assert!(
        answers[0].ends_with(
            "Use the workflow.\n\nThis skill carries these files. Read a text file with \
             read_skill_file; with the run tool, they are in /work/in/skills/Portraits/.\n\
             - portrait.json (application/json, 39 bytes):\n  The portrait workflow.\n  \
             `prompt`: tags, subject first.\n\
             - face.png (image/png, 10 bytes)"
        ),
        "{}",
        answers[0]
    );
    assert_eq!(
        answers[1],
        format!(
            "The file \"portrait.json\" of the skill \"Portraits\":\n\n{}",
            String::from_utf8_lossy(workflow)
        )
    );
    assert_eq!(
        answers[2],
        "Error: \"face.png\" isn't a text file (image/png): it can't be read as text."
    );
    assert_eq!(
        answers[3],
        "Error: The skill \"Portraits\" carries no file named \"x.txt\". \
         Its files are \"portrait.json\", \"face.png\"."
    );

    // the reply keeps the files as they were, and a step for each file read
    let reply = finished_reply(&nektar, "chat", "r1").await;
    let kept = &reply["skills"][0]["files"];
    assert_eq!(kept[0]["hash"], workflow_hash);
    assert_eq!(kept[0]["size"], workflow.len());
    let steps = reply["steps"].as_array().unwrap();
    assert_eq!(
        steps[0],
        json!({"kind": "read", "skill": "Portraits", "file": "portrait.json", "state": "ok",
               "chars": workflow.len()})
    );
    assert_eq!(steps[1]["state"], "err");
    assert_eq!(steps.len(), 3);

    // the skill no longer carries the workflow: a later turn tells the model it changed, and
    // the file is gone
    let without = json!({"name": "Portraits", "description": "pictures of people",
        "text": "Use the workflow.", "updated": 2, "files": []});
    call(
        &nektar,
        "PUT",
        "/store/skills/portraits",
        Some(without),
        &PAGE,
    )
    .await;
    nektar.flm.call_tool(
        "read_skill_file",
        json!({"skill": "Portraits", "file": "portrait.json"}),
    );
    whole_turn(
        &nektar,
        turn_request(
            "chat",
            question("q2", Some("r1"), "Again"),
            "r2",
            json!({"model": "qwen3:0.6b", "web": false}),
        ),
    )
    .await;
    let answers = tool_answers(&nektar);
    assert!(
        answers
            .last()
            .unwrap()
            .starts_with("The skill \"Portraits\" has changed"),
        "{answers:?}"
    );
    // with no files left to read, the model isn't offered the tool that reads them
    let tools = last_with_tools(&nektar)["tools"].to_string();
    assert!(!tools.contains("read_skill_file"), "{tools}");
}

#[tokio::test]
async fn a_skill_with_no_files_offers_no_file_reading() {
    let nektar = nektar().await;
    without_memories(&nektar).await;
    let skill = json!({"name": "Haiku", "description": "Poems", "text": "Write in 5-7-5.",
                       "updated": 1});
    call(&nektar, "PUT", "/store/skills/haiku", Some(skill), &PAGE).await;
    whole_turn(
        &nektar,
        turn_request(
            "chat",
            question("q1", None, "Hi"),
            "r1",
            json!({"model": "qwen3:0.6b", "web": false}),
        ),
    )
    .await;
    let sent = last_with_tools(&nektar);
    assert_eq!(sent["tools"].as_array().unwrap().len(), 1);
    assert_eq!(sent["tools"][0]["function"]["name"], "use_skill");
}

#[tokio::test]
async fn the_sandbox_has_the_files_of_the_skills_loaded() {
    let dir = tempfile::tempdir().unwrap();
    let nektar = sandboxed(dir.path()).await;
    let hash = upload_file(&nektar, "text/plain", b"blurry, extra fingers").await;
    let skill = json!({"name": "Portraits", "description": "pictures of people",
        "text": "Keep the negatives.", "updated": 1, "files": [
            {"name": "negatives.txt", "hash": hash, "mime": "text/plain", "description": ""}]});
    call(
        &nektar,
        "PUT",
        "/store/skills/portraits",
        Some(skill),
        &PAGE,
    )
    .await;
    // a run before the skill is loaded doesn't have them; one after does
    let code = "import os\nprint(os.path.exists('in/skills/Portraits/negatives.txt'))";
    nektar
        .flm
        .call_tool("run", json!({"language": "python", "code": code}));
    nektar
        .flm
        .call_tool("use_skill", json!({"name": "Portraits"}));
    let read = "print(open('in/skills/Portraits/negatives.txt').read())";
    nektar
        .flm
        .call_tool("run", json!({"language": "python", "code": read}));

    let start = turn_request(
        "chat",
        question("q1", None, "Check the negatives"),
        "r1",
        json!({"model": "qwen3:0.6b"}),
    );
    whole_turn(&nektar, start).await;
    let reply = finished_reply(&nektar, "chat", "r1").await;
    let steps = reply["steps"].as_array().unwrap();
    assert_eq!(steps[0]["stdout"], "False\n", "{reply}");
    assert_eq!(steps[1]["stdout"], "blurry, extra fingers\n", "{reply}");
}

/// What the store recognizes in file `hash`.
async fn recognized(nektar: &Nektar, hash: String) -> Value {
    let path = format!("/store/attachments/{hash}/recognized");
    call(nektar, "GET", &path, None, &PAGE).await.json()
}

#[tokio::test]
async fn a_skill_file_is_recognized_as_a_workflow_with_what_its_slots_take() {
    let workflow = small_workflow().to_string();

    // without ComfyUI's address, a guess from the file, and why
    let alone = nektar().await;
    let hash = upload_file(&alone, "application/json", workflow.as_bytes()).await;
    assert_eq!(
        recognized(&alone, hash).await,
        json!({"recognized": "ComfyUI workflow: prompt (text) (ComfyUI's address isn't set in \
               Settings, so what each slot takes is a guess from the file)"})
    );

    let (nektar, _llama, _comfy) = nektar_sharing_the_gpu("").await;
    let hash = upload_file(&nektar, "application/json", workflow.as_bytes()).await;
    assert_eq!(
        recognized(&nektar, hash).await,
        json!({"recognized": "ComfyUI workflow: prompt (text)"})
    );
    // a workflow ComfyUI can't run, and the editor's form, are warned of
    let mut custom = small_workflow();
    custom["9"]["class_type"] = json!("SaveAnimatedWEBP");
    let hash = upload_file(&nektar, "application/json", custom.to_string().as_bytes()).await;
    let warning = recognized(&nektar, hash).await;
    assert!(
        warning["warning"]
            .as_str()
            .unwrap()
            .contains("SaveAnimatedWEBP"),
        "{warning}"
    );
    let editor = br#"{"nodes": [], "links": []}"#;
    let hash = upload_file(&nektar, "application/json", editor).await;
    assert!(
        recognized(&nektar, hash).await["warning"]
            .as_str()
            .unwrap()
            .contains("Export (API)")
    );
    // anything else is nothing in particular
    let hash = upload_file(&nektar, "text/plain", b"blurry").await;
    assert_eq!(recognized(&nektar, hash).await, json!({}));
}

#[tokio::test]
async fn a_skill_chosen_again_after_it_changed_gives_the_model_its_new_files() {
    let (nektar, comfy) = nektar_with_workflow().await;
    nektar
        .flm
        .call_tool("use_skill", json!({"name": "Portraits"}));
    nektar.flm.call_tool(
        "generate_image",
        json!({"wait": true, "skill": "Portraits", "file": "portrait.json", "slots": {"prompt": "a fox"}}),
    );
    let start = turn_request(
        "chat",
        question("q1", None, "A fox, please"),
        "r1",
        json!({"model": "qwen3.6-hauhau:35b-a3b", "web": false}),
    );
    whole_turn(&nektar, start).await;

    // the workflow is replaced by a new file
    let mut graph = small_workflow();
    graph["6"]["inputs"]["text"] = json!("a dog");
    let hash = upload_file(&nektar, "application/json", graph.to_string().as_bytes()).await;
    let skill = json!({"name": "Portraits", "description": "pictures of people",
        "text": "Write tags. Use portrait-v2.json.", "updated": 2, "files": [
            {"name": "portrait-v2.json", "hash": hash, "mime": "application/json",
             "description": "The portrait workflow, again."}]});
    call(
        &nektar,
        "PUT",
        "/store/skills/portraits",
        Some(skill),
        &PAGE,
    )
    .await;

    // chosen for the next question, its new file is the one the model can run
    nektar.flm.call_tool(
        "generate_image",
        json!({"wait": true, "skill": "Portraits", "file": "portrait-v2.json", "slots": {"prompt": "a hen"}}),
    );
    let mut start = turn_request(
        "chat",
        question("q2", Some("r1"), "Now a hen"),
        "r2",
        json!({"model": "qwen3.6-hauhau:35b-a3b", "web": false}),
    );
    start["skill"] = json!("portraits");
    whole_turn(&nektar, start).await;
    let answers = tool_answers(&nektar);
    assert!(
        answers
            .last()
            .unwrap()
            .starts_with("Made 1 picture with portrait-v2.json"),
        "{answers:?}"
    );
    let prompts = comfy.state.lock().unwrap().prompts.clone();
    assert_eq!(prompts.len(), 2);
    assert_eq!(prompts[1]["prompt"]["6"]["inputs"]["text"], "a hen");
}

#[tokio::test]
async fn a_skill_that_changed_since_the_model_loaded_it_is_given_again() {
    let (nektar, comfy) = nektar_with_workflow().await;
    nektar
        .flm
        .call_tool("use_skill", json!({"name": "Portraits"}));
    nektar.flm.call_tool(
        "generate_image",
        json!({"wait": true, "skill": "Portraits", "file": "portrait.json", "slots": {"prompt": "a fox"}}),
    );
    let settings = json!({"model": "qwen3.6-hauhau:35b-a3b", "web": false});
    let start = turn_request(
        "chat",
        question("q1", None, "A fox"),
        "r1",
        settings.clone(),
    );
    whole_turn(&nektar, start).await;

    let mut graph = small_workflow();
    graph["6"]["inputs"]["text"] = json!("a dog");
    let hash = upload_file(&nektar, "application/json", graph.to_string().as_bytes()).await;
    let skill = json!({"name": "Portraits", "description": "pictures of people",
        "text": "Write tags. Use portrait-v2.json.", "updated": 2, "files": [
            {"name": "portrait-v2.json", "hash": hash, "mime": "application/json",
             "description": "The portrait workflow, again."}]});
    call(
        &nektar,
        "PUT",
        "/store/skills/portraits",
        Some(skill),
        &PAGE,
    )
    .await;

    // the next question doesn't choose it, and the model doesn't load it again: it's told
    nektar.flm.call_tool(
        "generate_image",
        json!({"wait": true, "skill": "Portraits", "file": "portrait-v2.json", "slots": {"prompt": "a hen"}}),
    );
    let start = turn_request(
        "chat",
        question("q2", Some("r1"), "A hen"),
        "r2",
        settings.clone(),
    );
    whole_turn(&nektar, start).await;
    let told = |request: &Value| {
        request["messages"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|m| {
                m["content"]
                    .as_str()
                    .is_some_and(|c| c.contains("has changed since it was loaded earlier"))
            })
            .count()
    };
    let sent = last_with_tools(&nektar);
    assert_eq!(told(&sent), 1);
    assert!(
        sent.to_string()
            .contains("portrait-v2.json (application/json")
    );
    let answers = tool_answers(&nektar);
    assert!(
        answers
            .last()
            .unwrap()
            .starts_with("Made 1 picture with portrait-v2.json"),
        "{answers:?}"
    );
    let prompts = comfy.state.lock().unwrap().prompts.clone();
    assert_eq!(prompts[1]["prompt"]["6"]["inputs"]["text"], "a hen");

    // told once: the turn after has it as loaded, in its place
    let start = turn_request("chat", question("q3", Some("r2"), "Thanks"), "r3", settings);
    whole_turn(&nektar, start).await;
    let sent = nektar.flm.last().unwrap();
    assert_eq!(told(&sent), 0);
}
