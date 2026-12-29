//! The routes for other apps: their keys, the skills offered to them, and the runs and pictures
//! that are theirs.

use super::*;

#[tokio::test]
async fn an_app_learns_the_version_and_the_workflows_the_skills_carry() {
    let (nektar, _comfy) = nektar_with_workflow_of(small_workflow()).await;
    let auth = bearer(&nektar, "Loom", &["portraits"]).await;
    let me = [("Authorization", auth.as_str())];
    let version = call(&nektar, "GET", "/apps", None, &me).await;
    assert_eq!(version.status, 200);
    assert_eq!(version.json(), json!({"version": 5, "app": "Loom"}));

    let listed = call(&nektar, "GET", "/apps/workflows", None, &me).await;
    assert_eq!(listed.status, 200);
    assert_eq!(
        listed.json(),
        json!({"comfyui": true, "workflows": [{
            "skill": "Portraits", "skill_id": "portraits", "manual": false,
            "file": "portrait.json",
            "slots": [{"name": "prompt", "default": "a cat", "takes": "text",
                       "kind": {"type": "text"}}],
            "base_models": [],
        }]})
    );
}

#[tokio::test]
async fn an_app_learns_the_base_models_a_workflow_s_loras_are_for() {
    // from the LoRAs its list names, as LoraManager knows them
    let (nektar, comfy) =
        nektar_with_workflow_of(lora_workflow(&["FieldHush_SoloLoRA_Kr2v1"])).await;
    comfy.state.lock().unwrap().loras = Some(lora_manager_list());
    let auth = bearer(&nektar, "Loom", &["portraits"]).await;
    let me = [("Authorization", auth.as_str())];
    let listed = call(&nektar, "GET", "/apps/workflows", None, &me)
        .await
        .json();
    assert_eq!(
        listed["workflows"][0]["base_models"],
        json!(["Krea 2"]),
        "{listed}"
    );

    // from its description, which wins, with no list of LoRAs at all and no LoraManager
    let described = "The portrait workflow.\nBase model: ZImageTurbo";
    let (nektar, _comfy) = nektar_with_workflow_described(small_workflow(), described).await;
    let auth = bearer(&nektar, "Loom", &["portraits"]).await;
    let me = [("Authorization", auth.as_str())];
    let listed = call(&nektar, "GET", "/apps/workflows", None, &me)
        .await
        .json();
    assert_eq!(
        listed["workflows"][0]["base_models"],
        json!(["ZImageTurbo"]),
        "{listed}"
    );
}

#[tokio::test]
async fn an_app_runs_a_skill_s_workflow_follows_it_and_fetches_its_pictures() {
    let (nektar, comfy) = nektar_with_workflow_of(small_workflow()).await;
    let auth = bearer(&nektar, "Loom", &["portraits"]).await;
    let me = [("Authorization", auth.as_str())];
    comfy.state.lock().unwrap().progress = true;
    let asked =
        json!({"skill": "portraits", "file": "Portrait.json", "slots": {"prompt": "a dog"}});
    let started = call(&nektar, "POST", "/apps/runs", Some(asked), &me).await;
    assert_eq!(started.status, 200, "{}", started.text());
    let started = started.json();
    assert_eq!(started["slots"], json!({"prompt": "a dog"}));
    let run = started["run"].as_str().unwrap().to_owned();
    // ComfyUI got the workflow with the app's value in its slot
    let sent = comfy.state.lock().unwrap().prompts[0].clone();
    assert_eq!(sent["prompt"]["6"]["inputs"]["text"], "a dog");

    // the events end once the run does, with its pictures
    let events = call(
        &nektar,
        "GET",
        &format!("/apps/runs/{run}/events"),
        None,
        &me,
    )
    .await;
    assert_eq!(events.header("content-type"), Some("text/event-stream"));
    let events = sse_events(&events);
    let url = format!("/apps/runs/{run}/pictures/0");
    assert_eq!(
        events.last().unwrap(),
        &json!({"state": "done", "pictures": [
            {"name": "nektar_00001_.png", "mime": "image/png", "size": png_picture().len(),
             "url": url}]})
    );
    let picture = call(&nektar, "GET", &url, None, &me).await;
    assert_eq!(picture.status, 200);
    assert_eq!(picture.header("content-type"), Some("image/png"));
    assert_eq!(picture.body, png_picture());
    // and again, until the run is dropped; a picture it didn't make isn't there
    assert_eq!(call(&nektar, "GET", &url, None, &me).await.status, 200);
    let none = format!("/apps/runs/{run}/pictures/1");
    assert_eq!(call(&nektar, "GET", &none, None, &me).await.status, 404);
    assert_eq!(
        call(&nektar, "GET", "/apps/runs/nope/events", None, &me)
            .await
            .status,
        404
    );
}

#[tokio::test]
async fn a_run_an_app_asks_for_is_checked_as_the_model_s_and_refused_with_why() {
    let (nektar, comfy) = nektar_with_workflow_of(small_workflow()).await;
    let auth = bearer(&nektar, "Loom", &["portraits"]).await;
    let me = [("Authorization", auth.as_str())];
    let refused = |asked: Value| {
        let (nektar, me) = (&nektar, &me);
        async move {
            let reply = call(nektar, "POST", "/apps/runs", Some(asked), me).await;
            (reply.status, reply.json()["error"]["message"].clone())
        }
    };
    assert_eq!(
        refused(json!({"skill": "Portraits", "file": "portrait.json", "slots": {"prompt": 5}}))
            .await,
        (400, json!("The slot prompt takes text."))
    );
    assert_eq!(
        refused(json!({"skill": "Landscapes", "file": "portrait.json"})).await,
        (404, json!("There is no skill \"Landscapes\"."))
    );
    assert_eq!(
        refused(json!({"skill": "Portraits", "file": "landscape.json"})).await,
        (
            404,
            json!("The skill \"Portraits\" carries no file \"landscape.json\".")
        )
    );
    assert_eq!(
        refused(json!({"file": "portrait.json"})).await,
        (400, json!("Name the skill and its file."))
    );
    assert!(comfy.state.lock().unwrap().prompts.is_empty());
}

#[tokio::test]
async fn an_app_stops_a_run_comfyui_still_has_queued() {
    let (nektar, comfy) = nektar_with_workflow_of(small_workflow()).await;
    let auth = bearer(&nektar, "Loom", &["portraits"]).await;
    let me = [("Authorization", auth.as_str())];
    comfy.state.lock().unwrap().hold = true;
    let asked = json!({"skill": "Portraits", "file": "portrait.json"});
    let run = call(&nektar, "POST", "/apps/runs", Some(asked), &me)
        .await
        .json()["run"]
        .as_str()
        .unwrap()
        .to_owned();
    let stopped = call(
        &nektar,
        "POST",
        &format!("/apps/runs/{run}/stop"),
        None,
        &me,
    )
    .await;
    assert_eq!(stopped.status, 204);
    let events = call(
        &nektar,
        "GET",
        &format!("/apps/runs/{run}/events"),
        None,
        &me,
    )
    .await;
    assert_eq!(
        sse_events(&events).last().unwrap(),
        &json!({"state": "stopped"})
    );
    // taken off ComfyUI's queue
    assert_eq!(
        comfy.state.lock().unwrap().deleted,
        vec![json!({"delete": ["job-1"]})]
    );
}

#[tokio::test]
async fn an_app_stops_a_run_it_follows() {
    let (nektar, comfy) = nektar_with_workflow_of(small_workflow()).await;
    let auth = bearer(&nektar, "Loom", &["portraits"]).await;
    let me = [("Authorization", auth.as_str())];
    {
        // it runs for as long as it is let to, and says how far it is
        let mut state = comfy.state.lock().unwrap();
        (state.hold, state.progress) = (true, true);
    }
    let asked = json!({"skill": "Portraits", "file": "portrait.json"});
    let started = call(&nektar, "POST", "/apps/runs", Some(asked), &me).await;
    let run = format!("/apps/runs/{}", started.json()["run"].as_str().unwrap());
    let reading = reqwest::Client::new()
        .get(format!("{}{run}/events", nektar.server.url()))
        .header(me[0].0, me[0].1);
    let mut events = in_time("the run's events", reading.send()).await.unwrap();
    let mut told = String::new();
    let running = async {
        while !told.contains("[3,20]") {
            let more = events.chunk().await.unwrap().expect("the run goes on");
            told.push_str(&String::from_utf8_lossy(&more));
        }
    };
    in_time("3 of its 20 steps are done", running).await;

    let stopped = call(&nektar, "POST", &format!("{run}/stop"), None, &me).await;
    assert_eq!(stopped.status, 204);
    let rest = in_time("the events end", events.text()).await.unwrap();
    assert!(rest.contains(r#"{"state":"stopped"}"#), "{rest}");
    let state = comfy.state.lock().unwrap();
    assert_eq!(state.deleted, [json!({"delete": ["job-1"]})]);
}

#[tokio::test]
async fn an_app_s_key_is_asked_for_by_apps_always_and_by_the_api_from_elsewhere() {
    let nektar = nektar_with(Options {
        allowed_hosts: vec!["nektar.example.dev".to_owned()],
        ..Options::default()
    })
    .await;
    // on this machine, the API as before; /apps not without a key
    assert_eq!(
        call(&nektar, "GET", "/v1/models", None, &[]).await.status,
        200
    );
    let refused = call(&nektar, "GET", "/apps", None, &[]).await;
    assert_eq!(refused.status, 401);
    assert_eq!(refused.header("www-authenticate"), Some("Bearer"));
    let why = refused.json()["error"]["message"]
        .as_str()
        .unwrap()
        .to_owned();
    assert!(why.contains("has no apps yet"), "{why}");

    let auth = bearer(&nektar, "Loom", &[]).await;
    let key = [("Authorization", auth.as_str())];
    let version = call(&nektar, "GET", "/apps", None, &key).await;
    assert_eq!(version.json(), json!({"version": 5, "app": "Loom"}));
    let refused = call(
        &nektar,
        "GET",
        "/apps",
        None,
        &[("Authorization", "Bearer nk_nope")],
    )
    .await;
    assert_eq!(refused.status, 401);
    let why = refused.json()["error"]["message"]
        .as_str()
        .unwrap()
        .to_owned();
    assert!(why.contains("no app's"), "{why}");
    // the key may come as X-Api-Key too
    let key_header = auth.trim_start_matches("Bearer ");
    let reply = call(&nektar, "GET", "/apps", None, &[("X-Api-Key", key_header)]).await;
    assert_eq!(reply.status, 200);

    // through a proxy here, from elsewhere: the key, but not for the page
    let proxied = [("Host", "nektar.example.dev")];
    assert_eq!(
        call(&nektar, "GET", "/v1/models", None, &proxied)
            .await
            .status,
        401
    );
    let keyed = [
        ("Host", "nektar.example.dev"),
        ("Authorization", auth.as_str()),
    ];
    assert_eq!(
        call(&nektar, "GET", "/v1/models", None, &keyed)
            .await
            .status,
        200
    );
    let as_page = [("Host", "nektar.example.dev"), ("X-Nektar-UI", "1")];
    assert_eq!(
        call(&nektar, "GET", "/v1/models", None, &as_page)
            .await
            .status,
        200
    );
    // the page's header alone doesn't open /apps
    assert_eq!(call(&nektar, "GET", "/apps", None, &PAGE).await.status, 401);

    // a key made anew: the old one is refused, the new one taken
    let apps = call(&nektar, "GET", "/store/apps", None, &PAGE)
        .await
        .json();
    let id = apps[0]["id"].as_str().unwrap();
    let renewed = call(
        &nektar,
        "POST",
        &format!("/store/apps/{id}/key"),
        Some(json!({})),
        &PAGE,
    )
    .await
    .json();
    let new = format!("Bearer {}", renewed["key"].as_str().unwrap());
    assert_eq!(call(&nektar, "GET", "/apps", None, &key).await.status, 401);
    let new_key = [("Authorization", new.as_str())];
    assert_eq!(
        call(&nektar, "GET", "/apps", None, &new_key).await.status,
        200
    );
    // the page lists the app by name and the key's last four characters, never the key
    let listed = call(&nektar, "GET", "/store/apps", None, &PAGE).await;
    assert!(!listed.text().contains(new.trim_start_matches("Bearer ")));
    assert_eq!(listed.json()[0]["keyHint"], json!(&new[new.len() - 4..]));
    // and only the page manages them
    assert_eq!(
        call(&nektar, "GET", "/store/apps", None, &key).await.status,
        403
    );
}

#[tokio::test]
async fn an_app_sees_and_runs_only_the_skills_offered_to_it_and_follows_only_its_runs() {
    let (nektar, comfy) = nektar_with_workflow_of(small_workflow()).await;
    comfy.state.lock().unwrap().hold = true;
    let loom = bearer(&nektar, "Loom", &["portraits"]).await;
    let other = bearer(&nektar, "Other", &[]).await;
    let (loom, other) = (
        [("Authorization", loom.as_str())],
        [("Authorization", other.as_str())],
    );

    let listed = call(&nektar, "GET", "/apps/workflows", None, &other).await;
    assert_eq!(listed.json()["workflows"], json!([]));
    let asked = json!({"skill": "Portraits", "file": "portrait.json"});
    let refused = call(&nektar, "POST", "/apps/runs", Some(asked.clone()), &other).await;
    assert_eq!(refused.status, 404);
    assert!(comfy.state.lock().unwrap().prompts.is_empty());

    let run = call(&nektar, "POST", "/apps/runs", Some(asked), &loom)
        .await
        .json()["run"]
        .as_str()
        .unwrap()
        .to_owned();
    for (method, path) in [
        ("GET", format!("/apps/runs/{run}/events")),
        ("GET", format!("/apps/runs/{run}/pictures/0")),
        ("POST", format!("/apps/runs/{run}/stop")),
    ] {
        let reply = call(&nektar, method, &path, None, &other).await;
        assert_eq!(reply.status, 404, "{path}");
    }
    let stopped = call(
        &nektar,
        "POST",
        &format!("/apps/runs/{run}/stop"),
        None,
        &loom,
    )
    .await;
    assert_eq!(stopped.status, 204);
}

#[tokio::test]
async fn an_app_lists_the_loras_comfyui_has_with_their_trigger_words() {
    let (nektar, comfy) = nektar_with_workflow().await;
    let auth = bearer(&nektar, "Loom", &[]).await;
    let me = [("Authorization", auth.as_str())];
    // without LoraManager, why
    let refused = call(&nektar, "GET", "/apps/loras", None, &me).await;
    assert_eq!(refused.status, 502, "{}", refused.text());
    assert!(
        refused.text().contains("LoraManager didn't answer"),
        "{}",
        refused.text()
    );

    let mut loras = lora_manager_list();
    loras[2]["exclude"] = json!(true);
    comfy.state.lock().unwrap().loras = Some(loras);
    let listed = call(&nektar, "GET", "/apps/loras", None, &me).await;
    assert_eq!(listed.status, 200, "{}", listed.text());
    let listed = listed.json();
    let names: Vec<&str> = listed["loras"]
        .as_array()
        .unwrap()
        .iter()
        .map(|lora| lora["name"].as_str().unwrap())
        .collect();
    // the one the user excludes is left out
    assert!(!names.contains(&"ZIMAGE_jenny_zit"), "{names:?}");
    assert_eq!(
        listed["loras"][0],
        json!({"name": "FieldHush_SoloLoRA_Kr2v1", "title": "FieldHush SoloLoRA",
               "base_model": "Krea 2", "folder": "krea 2/style",
               "trigger_words": ["FieldHush style"], "tags": ["illustration", "style"],
               "usage_tips": ""})
    );
}

/// A nektar whose Portraits skill carries a workflow with a picture slot, `image`, offered to the
/// app Loom: the nektar, the stand-in ComfyUI, and Loom's Authorization header.
async fn nektar_with_picture_slot() -> (Nektar, FakeComfy, String) {
    let mut graph = small_workflow();
    graph["10"] = json!({"class_type": "LoadImage", "_meta": {"title": "@image"},
                         "inputs": {"image": "example.png"}});
    let (nektar, comfy) = nektar_with_workflow_of(graph).await;
    let auth = bearer(&nektar, "Loom", &["portraits"]).await;
    (nektar, comfy, auth)
}

/// Sends `bytes` to `/apps/pictures` as the app whose Authorization header `auth` is.
async fn send_picture(nektar: &Nektar, auth: &str, bytes: &[u8]) -> Reply {
    let headers = [("Authorization", auth), ("Content-Type", "image/png")];
    call_raw(nektar, "POST", "/apps/pictures", Some(bytes), &headers).await
}

#[tokio::test]
async fn an_app_sends_a_picture_and_a_run_gives_it_to_a_picture_slot() {
    let (nektar, comfy, auth) = nektar_with_picture_slot().await;
    let me = [("Authorization", auth.as_str())];
    let listed = call(&nektar, "GET", "/apps/workflows", None, &me)
        .await
        .json();
    let slot = &listed["workflows"][0]["slots"][1];
    assert_eq!(slot["name"], "image");
    assert!(
        slot["takes"]
            .as_str()
            .unwrap()
            .contains("POST /apps/pictures"),
        "{slot}"
    );

    let png = png_picture();
    let sent = send_picture(&nektar, &auth, &png).await;
    assert_eq!(sent.status, 200, "{}", sent.text());
    let sent = sent.json();
    let id = sent["picture"].as_str().unwrap().to_owned();
    assert_eq!(id.len(), 64);
    assert!(sent["expires"].as_i64().unwrap() > 0);

    let asked = json!({"skill": "Portraits", "file": "portrait.json",
                       "slots": {"prompt": "a dog", "image": id}});
    let started = call(&nektar, "POST", "/apps/runs", Some(asked), &me).await;
    assert_eq!(started.status, 200, "{}", started.text());
    assert_eq!(started.json()["slots"]["image"], json!(id));
    {
        let state = comfy.state.lock().unwrap();
        assert_eq!(state.uploads.len(), 1);
        assert_eq!(state.uploads[0].2, png);
        let name = format!("nektar/{}.png", &id[..16]);
        assert_eq!(
            state.prompts[0]["prompt"]["10"]["inputs"]["image"],
            json!(name)
        );
    }

    // left out, its node is bypassed
    let asked = json!({"skill": "Portraits", "file": "portrait.json", "slots": {}});
    let started = call(&nektar, "POST", "/apps/runs", Some(asked), &me).await;
    assert_eq!(started.status, 200, "{}", started.text());
    let state = comfy.state.lock().unwrap();
    assert!(state.prompts[1]["prompt"].get("10").is_none());
    assert_eq!(state.uploads.len(), 1);
}

#[tokio::test]
async fn a_picture_an_app_sends_is_checked_and_found_only_by_that_app() {
    let (nektar, _comfy, auth) = nektar_with_picture_slot().await;
    let me = [("Authorization", auth.as_str())];
    let not_one = send_picture(&nektar, &auth, b"GIF89a not a png").await;
    assert_eq!(not_one.status, 400);
    assert!(
        not_one.text().contains("isn't a PNG, JPEG or WebP"),
        "{}",
        not_one.text()
    );
    let empty = send_picture(&nektar, &auth, b"").await;
    assert_eq!(empty.status, 400);

    // an id Nektar doesn't have, or another app's picture
    let run = |id: String, headers: Vec<(&'static str, String)>| {
        let nektar = &nektar;
        async move {
            let headers: Vec<(&str, &str)> =
                headers.iter().map(|(k, v)| (*k, v.as_str())).collect();
            let asked = json!({"skill": "Portraits", "file": "portrait.json",
                               "slots": {"image": id}});
            call(nektar, "POST", "/apps/runs", Some(asked), &headers).await
        }
    };
    let unknown = run("0".repeat(64), vec![("Authorization", auth.clone())]).await;
    assert_eq!(unknown.status, 400);
    assert!(
        unknown.text().contains("Nektar has no picture")
            && unknown.text().contains("Send it to /apps/pictures again"),
        "{}",
        unknown.text()
    );
    let id = send_picture(&nektar, &auth, &png_picture()).await.json()["picture"]
        .as_str()
        .unwrap()
        .to_owned();
    let other = bearer(&nektar, "Other", &["portraits"]).await;
    let theirs = run(id.clone(), vec![("Authorization", other)]).await;
    assert_eq!(theirs.status, 400, "{}", theirs.text());
    assert!(theirs.text().contains("Nektar has no picture"));
    assert_eq!(
        run(id, me.iter().map(|(k, v)| (*k, (*v).to_owned())).collect())
            .await
            .status,
        200
    );

    // the largest picture is a setting
    let saved = call(
        &nektar,
        "PUT",
        "/store/settings",
        Some(json!({"appPictureMegabytes": 1})),
        &PAGE,
    )
    .await;
    assert!(saved.status < 300, "{}", saved.text());
    let mut large = png_picture();
    large.resize(1024 * 1024 + 1, 0);
    let refused = send_picture(&nektar, &auth, &large).await;
    assert_eq!(refused.status, 413);
    assert!(
        refused.text().contains("larger than 1 MB"),
        "{}",
        refused.text()
    );
}

#[tokio::test]
async fn an_app_s_key_goes_no_further_than_nektar() {
    let nektar = nektar_with(Options {
        flm_key: Some("flm-secret"),
        ..Options::default()
    })
    .await;
    let auth = bearer(&nektar, "Loom", &[]).await;
    let reply = call(
        &nektar,
        "POST",
        "/v1/chat/completions",
        Some(chat_body("hi")),
        &[("Authorization", auth.as_str())],
    )
    .await;
    assert_eq!(reply.status, 200, "{}", reply.text());
    // FLM gets its own key in the app's place, as the page's requests do
    assert_eq!(
        nektar.flm.authorizations(),
        [Some("Bearer flm-secret".to_owned())]
    );
    // a request with a mark of its own gets nothing for it
    let marked = call(
        &nektar,
        "POST",
        "/v1/chat/completions",
        Some(chat_body("hi")),
        &[("X-Nektar-App", "1")],
    )
    .await;
    assert_eq!(marked.status, 200, "{}", marked.text());
    assert_eq!(nektar.flm.authorizations()[1], None);
}
