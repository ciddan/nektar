//! The Models section: FLM's models listed, pulled and removed.

use super::*;

#[tokio::test]
async fn model_library_joins_ready_on_disk_and_loaded_states() {
    let nektar = nektar_with_cli().await;
    let body = with(chat_body("hi"), json!({"stream": false}));
    call(&nektar, "POST", "/v1/chat/completions", Some(body), &[]).await;
    let listing = call(&nektar, "GET", "/flm/models", None, &PAGE).await;
    assert_eq!(listing.status, 200);
    let listing = listing.json();
    assert_eq!(listing["cli_error"], Value::Null);
    assert_eq!(listing["loaded_known"], true);
    let qwen = nektar.library_model("qwen3:0.6b").await;
    assert_eq!(
        (&qwen["installed"], &qwen["loaded"], &qwen["on_disk"]),
        (&json!(true), &json!(true), &json!(true))
    );
    let partial = nektar.library_model(PULL_MODEL).await;
    assert_eq!(partial["vision"], true);
    assert_eq!(partial["on_disk"], true);
    assert_eq!(partial["installed"], false);
    assert_eq!(partial["disk_bytes"], "{}partial".len());
    assert_eq!(listing["disk_bytes"], "{}{}{}partial".len());
    assert!(listing["free_bytes"].as_u64().unwrap() > 0);
    assert_eq!(listing["pull"], Value::Null);
    assert_eq!(listing["pull_error"], Value::Null);
}

#[tokio::test]
async fn chat_picker_uses_the_cli_readiness() {
    let nektar = nektar_with_cli().await;
    // The files are all there, but for a newer FLM: the command says it isn't ready.
    let config = nektar.models_dir().join("Qwen3-0.6B-NPU2/config.json");
    fs::write(config, r#"{"flm_version": "1.0.15"}"#).unwrap();
    assert_eq!(nektar.picker().await, ["qwen3.6-hauhau:35b-a3b"]);
    let qwen = nektar.library_model("qwen3:0.6b").await;
    assert_eq!(qwen["installed"], false);
    assert_eq!(
        qwen["availability_error"],
        "The downloaded config targets FastFlowLM 1.0.15. This installation runs 1.0.14."
    );
}

#[tokio::test]
async fn model_library_shows_the_catalog_when_cli_is_missing() {
    let nektar = nektar().await;
    let listing = call(&nektar, "GET", "/flm/models", None, &PAGE).await;
    assert_eq!(listing.status, 200);
    let listing = listing.json();
    assert!(listing["cli_error"].as_str().unwrap().contains("no-flm"));
    assert!(
        listing["models"]
            .as_array()
            .unwrap()
            .iter()
            .all(|m| m["installed"].is_null())
    );
    assert_eq!(
        nektar.picker().await,
        ["qwen3.6-hauhau:35b-a3b", "qwen3:0.6b"]
    );
}

#[tokio::test]
async fn model_routes_are_only_for_the_page() {
    let nektar = nektar_with_cli().await;
    for headers in [
        [("Host", "example.com"), ("X-Nektar-UI", "1")],
        [("Origin", "https://example.com"), ("X-Nektar-UI", "1")],
    ] {
        for path in ["/flm/models", "/flm/pull", "/flm/remove?model=qwen3%3A0.6b"] {
            assert_eq!(
                call(&nektar, "GET", path, None, &headers).await.status,
                403,
                "{path}"
            );
        }
    }
    let pull = json!({"model": PULL_MODEL});
    assert_eq!(
        call(&nektar, "POST", "/flm/pull", Some(pull.clone()), &[])
            .await
            .status,
        403
    );
    assert_eq!(
        call(&nektar, "DELETE", "/flm/pull?id=missing", None, &[])
            .await
            .status,
        403
    );
    let wrong_type = call_raw(
        &nektar,
        "POST",
        "/flm/pull",
        None,
        &[
            ("X-Nektar-UI", "1"),
            ("Content-Type", "text/plain"),
            ("Content-Length", "0"),
        ],
    )
    .await;
    assert_eq!(wrong_type.status, 403);
    let remove = json!({"model": REMOVE_MODEL});
    assert_eq!(
        call(&nektar, "POST", "/flm/remove", Some(remove.clone()), &[])
            .await
            .status,
        403
    );
    let foreign = [("X-Nektar-UI", "1"), ("Origin", "https://example.com")];
    assert_eq!(
        call(&nektar, "POST", "/flm/remove", Some(remove), &foreign)
            .await
            .status,
        403
    );

    // From the page, but not a model.
    let flag = call(
        &nektar,
        "POST",
        "/flm/pull",
        Some(json!({"model": "--help"})),
        &PAGE,
    )
    .await;
    assert_eq!(flag.status, 404);
    let nothing = call(
        &nektar,
        "POST",
        "/flm/pull",
        Some(json!({"tag": "x"})),
        &PAGE,
    )
    .await;
    assert_eq!(nothing.status, 400);
    assert_eq!(
        call(&nektar, "GET", "/flm/pull", None, &PAGE).await.json(),
        Value::Null
    );
    assert!(nektar.models_dir().join("Qwen3-0.6B-NPU2").is_dir());
}

#[tokio::test]
async fn model_pull_reports_progress_and_updates_picker() {
    let nektar = nektar_with_cli().await;
    let job = nektar.start_pull().await;
    assert_eq!(job["phase"], "downloading");
    let listing = call(&nektar, "GET", "/flm/models", None, &PAGE)
        .await
        .json();
    assert_eq!(listing["pull"]["id"], job["id"]);
    let again = call(
        &nektar,
        "POST",
        "/flm/pull",
        Some(json!({"model": PULL_MODEL})),
        &PAGE,
    )
    .await;
    assert_eq!(again.status, 409);
    assert!(!nektar.picker().await.contains(&PULL_MODEL.to_owned()));

    let events = nektar.follow_pull(&job).await;
    let started = job["bytes_done"].as_u64().unwrap();
    assert!(events.iter().any(|e| {
        let (done, total) = (e["bytes_done"].as_u64().unwrap(), e["bytes_total"].as_u64());
        total.is_some_and(|total| started < done && done < total)
    }));
    assert!(events.iter().all(
        |e| e["bytes_total"].is_null() || e["bytes_done"].as_u64() <= e["bytes_total"].as_u64()
    ));
    let last = events.last().unwrap();
    assert_eq!(last["phase"], "done");
    assert_eq!(last["bytes_done"], 147456);
    assert_eq!(last["bytes_total"], 147456);
    assert!(nektar.picker().await.contains(&PULL_MODEL.to_owned()));
}

#[tokio::test]
async fn model_pull_stop_keeps_the_partial_files_and_a_stale_stop_is_refused() {
    let nektar = nektar_with_cli().await;
    let job = nektar.start_pull().await;
    let path = format!("/flm/pull?id={}", job["id"].as_str().unwrap());
    assert_eq!(
        call(&nektar, "DELETE", &path, None, &PAGE).await.status,
        202
    );
    assert_eq!(
        nektar.follow_pull(&job).await.last().unwrap()["phase"],
        "cancelled"
    );
    assert!(
        nektar
            .models_dir()
            .join("Qwen3.6-27B_gpuep/weights.bin.part")
            .is_file()
    );
    assert!(!nektar.picker().await.contains(&PULL_MODEL.to_owned()));

    let retry = nektar.start_pull().await;
    assert_ne!(retry["id"], job["id"]);
    assert!(retry["bytes_done"].as_u64() >= job["bytes_done"].as_u64());
    assert_eq!(
        call(&nektar, "DELETE", &path, None, &PAGE).await.status,
        404
    );
    assert_eq!(
        nektar.follow_pull(&retry).await.last().unwrap()["phase"],
        "done"
    );
}

#[tokio::test]
async fn model_pull_counts_the_missing_base() {
    let nektar = nektar_with_cli().await;
    nektar.edit_catalog(|models| {
        let target = models["qwen3.6-oga-hipep"]["27b"].clone();
        models["qwen-base"] = json!({"27b": with(target, json!({"name": "Qwen-Base"}))});
        models["qwen3.6-oga-hipep"]["27b"]["base_model"] = json!("qwen-base:27b");
    });
    let job = nektar.start_pull().await;
    let events = nektar.follow_pull(&job).await;
    assert!(
        events
            .iter()
            .any(|e| e["bytes_done"].as_u64() > Some(0) && e["bytes_total"].is_null())
    );
    let last = events.last().unwrap();
    assert_eq!(last["phase"], "done");
    assert_eq!(last["bytes_done"], 294914);
    assert_eq!(last["bytes_total"], 294914);
}

#[tokio::test]
async fn model_pull_reports_incompatibility_when_flm_refuses_the_new_config() {
    let nektar = nektar_with_cli().await;
    nektar.edit_catalog(|models| {
        let target = &mut models["qwen3.6-oga-hipep"]["27b"];
        target["files"] = json!(["config.json"]);
        target["fake_config_version"] = json!("1.0.15");
    });
    fs::remove_file(nektar.models_dir().join("Qwen3.6-27B_gpuep/config.json")).unwrap();
    let job = nektar.start_pull().await;
    let last = nektar.follow_pull(&job).await.pop().unwrap();
    assert_eq!(last["phase"], "incompatible");
    assert!(
        last["message"]
            .as_str()
            .unwrap()
            .contains("downloaded config targets FastFlowLM 1.0.15")
    );
    let model = nektar.library_model(PULL_MODEL).await;
    assert_eq!(model["installed"], false);
    assert_eq!(model["availability_error"], last["message"]);
    let again = call(
        &nektar,
        "POST",
        "/flm/pull",
        Some(json!({"model": PULL_MODEL})),
        &PAGE,
    )
    .await;
    assert_eq!(again.status, 409);
    assert!(!nektar.picker().await.contains(&PULL_MODEL.to_owned()));
}

#[tokio::test]
async fn model_pull_needs_a_fresh_inventory_when_flm_list_fails() {
    let nektar = nektar_with_cli().await;
    nektar.edit_catalog(|models| {
        let target = &mut models["qwen3.6-oga-hipep"]["27b"];
        target["files"] = json!(["config.json"]);
        target["fake_inventory_unavailable"] = json!(true);
    });
    fs::remove_file(nektar.models_dir().join("Qwen3.6-27B_gpuep/config.json")).unwrap();
    let job = nektar.start_pull().await;
    assert_eq!(
        nektar.follow_pull(&job).await.last().unwrap()["phase"],
        "unconfirmed"
    );
    assert!(!nektar.picker().await.contains(&PULL_MODEL.to_owned()));

    fs::remove_file(nektar.models_dir().join(".inventory-unavailable")).unwrap();
    let refreshed = call(&nektar, "GET", "/flm/models?refresh=1", None, &PAGE)
        .await
        .json();
    let model = refreshed["models"]
        .as_array()
        .unwrap()
        .iter()
        .find(|m| m["tag"] == PULL_MODEL)
        .unwrap()
        .clone();
    assert_eq!(model["installed"], true);
    assert!(nektar.picker().await.contains(&PULL_MODEL.to_owned()));
}

#[tokio::test]
async fn model_pull_needs_the_model_ready_after_flm_exits_0() {
    let nektar = nektar_with_cli().await;
    nektar.edit_catalog(|models| {
        models["qwen3.6-oga-hipep"]["27b"]["fake_pull_unready"] = json!(true)
    });
    let job = nektar.start_pull().await;
    let last = nektar.follow_pull(&job).await.pop().unwrap();
    assert_eq!(last["phase"], "failed");
    let message = last["message"].as_str().unwrap();
    assert!(
        message.contains("did not report this model as ready"),
        "{message}"
    );
    assert!(
        message.contains("the file was left incomplete"),
        "{message}"
    );
}

#[tokio::test]
async fn model_pull_keeps_the_integrity_error_in_the_failure() {
    let nektar = nektar_with_cli().await;
    nektar.edit_catalog(|models| {
        models["qwen3.6-oga-hipep"]["27b"]["fake_pull_failure"] = json!(true)
    });
    let folder = nektar.models_dir().join("Qwen3.6-27B_gpuep");
    fs::remove_file(folder.join("config.json")).unwrap();
    fs::remove_file(folder.join("weights.bin.part")).unwrap();
    let job = nektar.start_pull().await;
    let last = nektar.follow_pull(&job).await.pop().unwrap();
    assert_eq!(last["phase"], "failed");
    let message = last["message"].as_str().unwrap();
    assert!(
        message
            .lines()
            .next()
            .unwrap()
            .contains("expected size or hash"),
        "{message}"
    );
    assert!(
        message.contains("[FLM]  Downloaded file size or hash did not match."),
        "{message}"
    );
    assert_eq!(nektar.library_model(PULL_MODEL).await["on_disk"], false);
}

#[tokio::test]
async fn model_removal_names_shared_and_dependent_models_and_keeps_dependants() {
    let nektar = nektar_with_cli().await;
    nektar.edit_catalog(|models| {
        let base = models["qwen3"]["0.6b"].clone();
        models["qwen-shared"] = json!({"0.6b": base.clone()});
        let draft = with(
            base,
            json!({"name": "Qwen-Draft", "base_model": "qwen3:0.6b"}),
        );
        models["qwen-draft"] = json!({"0.6b": draft});
    });
    let draft = nektar.models_dir().join("Qwen-Draft");
    fs::create_dir(&draft).unwrap();
    fs::write(draft.join("config.json"), "{}").unwrap();
    nektar.flm.set_loaded(Some("qwen-shared:0.6b"));

    let preview = call(
        &nektar,
        "GET",
        "/flm/remove?model=qwen3%3A0.6b",
        None,
        &PAGE,
    )
    .await;
    assert_eq!(preview.status, 200, "{}", preview.text());
    let preview = preview.json();
    assert_eq!(
        preview,
        json!({"disk_bytes": 2, "shared": ["qwen-shared:0.6b"], "dependants": ["qwen-draft:0.6b"],
               "loaded": ["qwen-shared:0.6b"]})
    );
    assert_eq!(
        nektar.remove(json!({"model": REMOVE_MODEL})).await.status,
        409
    );
    let confirmed =
        json!({"model": REMOVE_MODEL, "affected_models": ["qwen-shared:0.6b", "qwen-draft:0.6b"]});
    assert_eq!(nektar.remove(confirmed.clone()).await.status, 409);
    let removed = nektar
        .remove(with(confirmed, json!({"loaded": true})))
        .await;
    assert_eq!(removed.status, 200, "{}", removed.text());
    assert_eq!(
        removed.json()["affected"],
        json!(["qwen-draft:0.6b", "qwen-shared:0.6b", "qwen3:0.6b"])
    );
    assert!(!nektar.models_dir().join("Qwen3-0.6B-NPU2").exists());
    assert_eq!(fs::read_to_string(draft.join("config.json")).unwrap(), "{}");
    assert!(!nektar.picker().await.contains(&REMOVE_MODEL.to_owned()));
}

#[tokio::test]
async fn model_removal_refuses_a_chat_or_responses_in_flight() {
    let nektar = nektar_with_cli().await;
    nektar.flm.set_delay(Duration::from_millis(20));
    let requests = [
        ("/v1/chat/completions", chat_body("slow reply")),
        (
            "/v1/responses",
            json!({"model": "qwen3:0.6b", "input": "slow reply", "stream": true}),
        ),
    ];
    for (path, body) in requests {
        let _held = nektar.flm.hold_answer(1);
        let body = body.to_string();
        let mut stream = TcpStream::connect(nektar.server.addr).await.unwrap();
        stream
            .write_all(&request_bytes(
                nektar.port(),
                "POST",
                path,
                Some(body.as_bytes()),
                &[],
            ))
            .await
            .unwrap();
        let mut head = [0; 12];
        let begun = stream.read_exact(&mut head);
        in_time("the reply begins", begun).await.unwrap();
        assert_eq!(&head, b"HTTP/1.1 200", "{path}");

        let refused = nektar
            .remove(json!({"model": REMOVE_MODEL, "loaded": true}))
            .await;
        assert_eq!(refused.status, 409, "{path}");
        assert!(
            nektar
                .models_dir()
                .join("Qwen3-0.6B-NPU2/config.json")
                .is_file()
        );
        stream.set_zero_linger().unwrap();
    }
}

#[tokio::test]
async fn model_removal_refuses_new_replies_while_it_runs() {
    let nektar = nektar_with_cli().await;
    let held = nektar.hold_removal();
    let removing = tokio::spawn({
        let port = nektar.port();
        let addr = nektar.server.addr;
        async move {
            let body = json!({"model": REMOVE_MODEL}).to_string();
            let mut stream = TcpStream::connect(addr).await.unwrap();
            stream
                .write_all(&request_bytes(
                    port,
                    "POST",
                    "/flm/remove",
                    Some(body.as_bytes()),
                    &PAGE,
                ))
                .await
                .unwrap();
            let mut raw = Vec::new();
            let answer = stream.read_to_end(&mut raw);
            in_time("the removal's answer", answer).await.unwrap();
            String::from_utf8_lossy(&raw).into_owned()
        }
    });
    eventually("the removal has begun", async || held.exists()).await;
    let pull = call(
        &nektar,
        "POST",
        "/flm/pull",
        Some(json!({"model": PULL_MODEL})),
        &PAGE,
    )
    .await;
    assert_eq!(pull.status, 409);
    let namespaced = with(chat_body("hi"), json!({"model": "namespace/qwen3"}));
    assert_eq!(
        call(
            &nektar,
            "POST",
            "/v1/chat/completions",
            Some(namespaced),
            &[]
        )
        .await
        .status,
        409
    );
    let responses = json!({"model": "qwen3:0.6b", "input": "hello"});
    assert_eq!(
        call(&nektar, "POST", "/v1/responses", Some(responses), &[])
            .await
            .status,
        409
    );
    let other = with(
        chat_body("hi"),
        json!({"model": "qwen3.6-hauhau:35b-a3b", "stream": false}),
    );
    assert_eq!(
        call(&nektar, "POST", "/v1/chat/completions", Some(other), &[])
            .await
            .status,
        200
    );
    fs::remove_file(&held).unwrap();
    let answer = removing.await.unwrap();
    assert!(answer.starts_with("HTTP/1.1 200"), "{answer}");
}

#[tokio::test]
async fn model_removal_refuses_a_loaded_model_while_flm_is_busy() {
    let nektar = nektar_with_cli().await;
    nektar.flm.set_loaded(Some(REMOVE_MODEL));
    nektar.flm.set_npu_active(1);
    let refused = nektar
        .remove(json!({"model": REMOVE_MODEL, "loaded": true}))
        .await;
    assert_eq!(refused.status, 409);
    assert!(refused.json()["error"].as_str().unwrap().contains("busy"));
}

#[tokio::test]
async fn model_removal_reports_a_folder_left_behind() {
    let nektar = nektar_with_cli().await;
    nektar.edit_catalog(|models| models["qwen3"]["0.6b"]["fake_remove_failure"] = json!(true));
    let failed = nektar.remove(json!({"model": REMOVE_MODEL})).await;
    assert_eq!(failed.status, 502);
    assert!(
        failed.json()["error"]
            .as_str()
            .unwrap()
            .contains("Failed to remove model directory")
    );
    assert!(
        nektar
            .models_dir()
            .join("Qwen3-0.6B-NPU2/config.json")
            .is_file()
    );
}
