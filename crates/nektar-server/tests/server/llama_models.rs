//! llama.cpp's registry: GGUF files on this computer, added to its models and removed.

use super::*;

#[tokio::test]
async fn files_on_this_computer_are_registered_and_given_to_the_router() {
    let (nektar, _llama) = nektar_with_llama(Options::default()).await;
    let folder = nektar.gguf_folder();
    let model = folder.join("gemma-4-26B-A4B-it-Q4_K_M.gguf");
    let projector = folder.join("mmproj-gemma-4-BF16.gguf");
    let reply = nektar
        .add_llama_model(json!({
            "id": "gemma-4-26b-a4b", "model": model, "projector": projector,
            "draft": folder.join("mtp-gemma-4.gguf"),
        }))
        .await;
    assert_eq!(reply.status, 200, "{}", reply.text());
    assert_eq!(reply.json()["model"]["name"], "Gemma 4 26B A4B");

    let presets = fs::read_to_string(nektar.dir.path().join("llama-models.ini")).unwrap();
    assert!(
        presets.contains(&format!(
            "[gemma-4-26b-a4b]\nmodel = {}\nmmproj = {}\nctx-size = 16384\n",
            model.display(),
            projector.display()
        )),
        "{presets}"
    );

    let listing = call(&nektar, "GET", "/llama/models", None, &PAGE)
        .await
        .json();
    assert_eq!(listing["configured"], true);
    assert_eq!(listing["presets_current"], true);
    let models = listing["models"].as_array().unwrap();
    assert_eq!(models.len(), 1);
    assert_eq!(models[0]["id"], "gemma-4-26b-a4b");
    assert_eq!(models[0]["installed"], true);
    assert_eq!(models[0]["in_router"], true, "the stand-in router lists it");
    assert_eq!(models[0]["loaded"], false);
    assert_eq!(models[0]["source"], json!({"kind": "local"}));
    let roles: Vec<&Value> = models[0]["files"]
        .as_array()
        .unwrap()
        .iter()
        .map(|f| &f["role"])
        .collect();
    assert_eq!(
        roles,
        [&json!("model"), &json!("projector"), &json!("draft")]
    );
    // the router's models nektar didn't register
    let others: Vec<&Value> = listing["router_models"]
        .as_array()
        .unwrap()
        .iter()
        .map(|m| &m["id"])
        .collect();
    assert_eq!(others, [&json!("qwen3-4b"), &json!("broken")]);

    // the API's list gives it the name it was registered under
    let api = call(&nektar, "GET", "/v1/models", None, &[]).await.json();
    let gemma = api["data"]
        .as_array()
        .unwrap()
        .iter()
        .find(|m| m["id"] == "gemma-4-26b-a4b")
        .unwrap();
    assert_eq!(gemma["name"], "Gemma 4 26B A4B");
}

#[tokio::test]
async fn adding_a_llama_model_is_for_the_page_and_refuses_flm_s_names() {
    let (nektar, _llama) = nektar_with_llama(Options::default()).await;
    let model = nektar.gguf_folder().join("gemma-4-26B-A4B-it-Q4_K_M.gguf");
    let body = json!({"id": "gemma", "model": model});
    let elsewhere = call(&nektar, "POST", "/llama/models/add", Some(body), &[]).await;
    assert_eq!(elsewhere.status, 403);

    let reply = nektar
        .add_llama_model(json!({"id": "qwen3:0.6b", "model": model}))
        .await;
    assert_eq!(reply.status, 400);
    assert!(
        reply
            .text()
            .contains("FastFlowLM has a model called qwen3:0.6b"),
        "{}",
        reply.text()
    );
    let reply = nektar
        .add_llama_model(json!({"id": "x", "model": "/nowhere/x.gguf"}))
        .await;
    assert_eq!(reply.status, 400);
    assert!(
        reply.text().contains("Couldn't read /nowhere/x.gguf"),
        "{}",
        reply.text()
    );
    let listing = call(&nektar, "GET", "/llama/models", None, &PAGE)
        .await
        .json();
    assert_eq!(listing["models"], json!([]));
}

#[tokio::test]
async fn removing_a_llama_model_frees_it_and_keeps_its_files() {
    let (nektar, llama) = nektar_with_llama(Options::default()).await;
    let model = nektar.gguf_folder().join("gemma-4-26B-A4B-it-Q4_K_M.gguf");
    let reply = nektar
        .add_llama_model(json!({"id": "gemma-4-26b-a4b", "model": model}))
        .await;
    assert_eq!(reply.status, 200);
    llama.set_loaded("gemma-4-26b-a4b");

    let body = json!({"id": "gemma-4-26b-a4b"});
    let reply = call(
        &nektar,
        "POST",
        "/llama/models/remove",
        Some(body.clone()),
        &PAGE,
    )
    .await;
    assert_eq!(reply.status, 200, "{}", reply.text());
    assert_eq!(llama.unloads(), ["gemma-4-26b-a4b"]);
    assert!(model.exists(), "the file stays where it is");
    let presets = fs::read_to_string(nektar.dir.path().join("llama-models.ini")).unwrap();
    assert!(!presets.contains("[gemma-4-26b-a4b]"));
    let listing = call(&nektar, "GET", "/llama/models", None, &PAGE)
        .await
        .json();
    assert_eq!(listing["models"], json!([]));

    let again = call(&nektar, "POST", "/llama/models/remove", Some(body), &PAGE).await;
    assert_eq!(again.status, 404);
}

#[tokio::test]
async fn a_folder_s_gguf_files_are_listed_with_what_they_look_like() {
    let (nektar, _llama) = nektar_with_llama(Options::default()).await;
    let folder = nektar.gguf_folder();
    fs::create_dir(folder.join("more")).unwrap();
    let path = format!("/llama/files?dir={}", folder.display());
    let reply = call(&nektar, "GET", &path, None, &PAGE).await;
    assert_eq!(reply.status, 200, "{}", reply.text());
    let listing = reply.json();
    assert_eq!(listing["dirs"], json!(["more"]));
    let files: Vec<(&str, &str, &str)> = listing["files"]
        .as_array()
        .unwrap()
        .iter()
        .map(|f| {
            (
                f["name"].as_str().unwrap(),
                f["role"].as_str().unwrap(),
                f["suggested_id"].as_str().unwrap(),
            )
        })
        .collect();
    assert_eq!(
        files,
        [
            (
                "gemma-4-26B-A4B-it-Q4_K_M.gguf",
                "model",
                "gemma-4-26b-a4b-it-q4_k_m"
            ),
            (
                "mmproj-gemma-4-BF16.gguf",
                "projector",
                "mmproj-gemma-4-bf16"
            ),
            ("mtp-gemma-4.gguf", "draft", "mtp-gemma-4"),
        ]
    );
    let relative = call(&nektar, "GET", "/llama/files?dir=gguf", None, &PAGE).await;
    assert_eq!(relative.status, 400);
    let elsewhere = call(&nektar, "GET", &path, None, &[]).await;
    assert_eq!(
        elsewhere.status, 403,
        "GETs too: it lists this computer's files"
    );
}
