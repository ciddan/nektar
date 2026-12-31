//! The llama-server Nektar runs: its settings, each model's options, and its end.

use super::*;

/// A nektar that starts llama-server (the stand-in), with `settings` in its config file's
/// `[llama_server]` table, after the command.
async fn nektar_starting_llama(settings: &str) -> Nektar {
    let config = format!(
        "[llama_server]\ncommand = \"{}\"\n{settings}",
        fake_llama_server().display()
    );
    nektar_with(Options {
        start_llama: true,
        config_file: Some(Box::leak(config.into_boxed_str())),
        ..Options::default()
    })
    .await
}

#[tokio::test]
async fn a_model_that_fails_to_load_says_why_as_the_router_s_log_does() {
    let nektar = nektar_starting_llama("").await;
    nektar.llama_serve_state("running").await;
    // the stand-in can't load "broken": it runs out of memory, and logs it
    let model = nektar.gguf_folder().join("gemma-4-26B-A4B-it-Q4_K_M.gguf");
    let reply = nektar
        .add_llama_model(json!({"id": "broken", "model": model}))
        .await;
    assert_eq!(reply.status, 200, "{}", reply.text());
    let log = nektar.dir.path().join("llama-server.log");
    let expected = format!(
        "llama-server couldn't load broken (exit code 1):\n\
         ggml_backend_cuda_buffer_type_alloc_buffer: allocating 9000.00 MiB on device 0: \
         cudaMalloc failed: out of memory\n\
         alloc_tensor_range: failed to allocate CUDA0 buffer of size 9437184000\n\
         llama_model_load: error loading model: unable to allocate CUDA0 buffer\n\
         The full log is in {}",
        log.display()
    );

    let mut body = llama_chat("broken");
    body["stream"] = json!(false);
    let reply = call(&nektar, "POST", "/v1/chat/completions", Some(body), &[]).await;
    assert_eq!(reply.status, 502, "{}", reply.text());
    assert_eq!(reply.json()["error"]["message"], expected.as_str());

    // and in a streamed reply, from the load after it
    let reply = call(
        &nektar,
        "POST",
        "/v1/chat/completions",
        Some(llama_chat("broken")),
        &[],
    )
    .await;
    let events = sse_events(&reply);
    assert_eq!(
        events.last().unwrap()["error"]["message"],
        expected.as_str()
    );
}

/// A turn that asks "Hello" of the stand-in's `model`, added first, followed to its end: its
/// events, its reply, and how many times the model was loaded.
async fn asked_of_llama(nektar: &Nektar, model: &str) -> (Vec<Value>, Value, usize) {
    nektar.llama_serve_state("running").await;
    let file = nektar.gguf_folder().join("gemma-4-26B-A4B-it-Q4_K_M.gguf");
    let reply = nektar
        .add_llama_model(json!({"id": model, "model": file}))
        .await;
    assert_eq!(reply.status, 200, "{}", reply.text());
    let start = turn_request(
        "chat",
        question("q1", None, "Hello"),
        "r1",
        json!({"model": model}),
    );
    let events = whole_turn(nektar, start).await;
    let reply = saved_message(nektar, "chat", "r1").await;
    let spawned = format!("spawning server instance with name={model} ");
    let loads = nektar.llama_log().matches(&spawned).count();
    (events, reply, loads)
}

#[tokio::test]
async fn a_reply_that_runs_the_gpu_out_of_memory_says_so_and_isn_t_asked_for_again() {
    let nektar = nektar_starting_llama("").await;
    let (events, reply, loads) = asked_of_llama(&nektar, OVERFULL).await;
    assert_eq!(reply["finish"], "error", "{reply}");
    assert_eq!(
        reply["error"],
        "Error: llama.cpp ran out of GPU memory while overfull was answering. To leave more \
         free, change the model's run options: keep more of it in system memory (--n-cpu-moe or \
         --n-gpu-layers in its extra arguments), or give it a smaller context."
    );
    assert_eq!(retried(&events), 0);
    assert_eq!(loads, 1);
}

#[tokio::test]
async fn a_reply_whose_server_stops_for_another_reason_is_asked_for_again() {
    let nektar = nektar_starting_llama("").await;
    let (events, reply, loads) = asked_of_llama(&nektar, UNSTEADY).await;
    assert_eq!(reply["finish"], "stop", "{reply}");
    assert_eq!(reply["content"], "Hello from llama");
    assert_eq!(retried(&events), 1);
    assert_eq!(loads, 2);
}

#[tokio::test]
async fn starts_llama_server_with_the_presets_and_stops_it_on_exit() {
    let nektar = nektar_starting_llama("idle_minutes = 5\nextra_args = \"-ngl 99\"\n").await;
    let status = nektar.llama_serve_state("running").await;
    assert_eq!(status["available"], true);
    assert_eq!(status["applied"], true);
    assert_eq!(status["command"], json!(fake_llama_server()));
    let url = status["url"].as_str().unwrap().to_owned();
    let port = url.rsplit(':').next().unwrap();
    let presets = nektar.dir.path().join("llama-models.ini");
    assert!(
        nektar.llama_log().contains(&format!(
            "started with --models-preset {} --models-max 1 --no-models-autoload \
             --host 127.0.0.1 --port {port} --sleep-idle-seconds 300 -ngl 99 \
             --slot-save-path {}",
            presets.display(),
            nektar.dir.path().join("data/llama-slots").display()
        )),
        "{}",
        nektar.llama_log()
    );
    assert_eq!(nektar.llama_listing().await["managed"], true);

    // a model added is given to the router, which starts again to read it
    let model = nektar.gguf_folder().join("gemma-4-26B-A4B-it-Q4_K_M.gguf");
    let reply = nektar
        .add_llama_model(json!({"id": "gemma-4-26b-a4b", "model": model}))
        .await;
    assert_eq!(reply.status, 200, "{}", reply.text());
    let listing = nektar.llama_listing().await;
    assert_eq!(listing["router_error"], Value::Null);
    assert_eq!(listing["models"][0]["in_router"], true, "{listing}");
    assert_eq!(listing["router_models"], json!([]));

    let reply = call(
        &nektar,
        "POST",
        "/v1/chat/completions",
        Some(llama_chat("gemma-4-26b-a4b")),
        &[],
    )
    .await;
    assert_eq!(reply.status, 200, "{}", reply.text());
    assert!(!content_of(&reply).is_empty());

    // removed, it's gone from the router too
    let body = json!({"id": "gemma-4-26b-a4b"});
    let reply = call(&nektar, "POST", "/llama/models/remove", Some(body), &PAGE).await;
    assert_eq!(reply.status, 200, "{}", reply.text());
    let api = call(&nektar, "GET", "/v1/models", None, &[]).await;
    assert!(!model_ids(&api).contains(&"gemma-4-26b-a4b".to_owned()));

    nektar.server.shutdown().await;
    assert!(!answers(&url).await);
}

#[tokio::test]
async fn a_model_s_run_options_go_into_its_preset_and_the_router_reads_them() {
    let nektar = nektar_starting_llama("").await;
    nektar.llama_serve_state("running").await;
    let folder = nektar.gguf_folder();
    let reply = nektar
        .add_llama_model(json!({
            "id": "gemma", "model": folder.join("gemma-4-26B-A4B-it-Q4_K_M.gguf"),
            "draft": folder.join("mtp-gemma-4.gguf"),
        }))
        .await;
    assert_eq!(reply.status, 200, "{}", reply.text());
    // read by the router without starting it again
    let started = |log: &str| log.matches("started with").count();
    assert_eq!(started(&nektar.llama_log()), 1);
    let listing = nektar.llama_listing().await;
    assert_eq!(listing["models"][0]["in_router"], true, "{listing}");
    assert_eq!(
        listing["models"][0]["options"],
        json!({"context": 16384, "kv_cache": "f16", "device": "gpu", "speculative": false,
               "extra": [], "extra_args": ""})
    );

    // loaded, so the new options unload it
    let reply = call(
        &nektar,
        "POST",
        "/v1/chat/completions",
        Some(llama_chat("gemma")),
        &[],
    )
    .await;
    assert_eq!(reply.status, 200, "{}", reply.text());
    let set = |options: Value| {
        let mut body = json!({"id": "gemma", "context": 8192, "kv_cache": "q8_0",
                              "device": "cpu", "speculative": true, "extra_args": ""});
        body.as_object_mut()
            .unwrap()
            .extend(options.as_object().unwrap().clone());
        call(&nektar, "POST", "/llama/models/options", Some(body), &PAGE)
    };
    let reply = set(json!({"extra_args": "--temp=0.6 -ngl 99 --no-jinja"})).await;
    assert_eq!(reply.status, 200, "{}", reply.text());
    assert_eq!(
        reply.json()["model"]["options"]["extra_args"],
        "--temp 0.6 -ngl 99 --no-jinja"
    );
    let presets = fs::read_to_string(nektar.dir.path().join("llama-models.ini")).unwrap();
    let section = format!(
        "[gemma]\nmodel = {}\nctx-size = 8192\ncache-type-k = q8_0\ncache-type-v = q8_0\n\
         device = none\nspec-type = draft-mtp\nspec-draft-model = {}\ntemp = 0.6\nngl = 99\n\
         no-jinja = true\n",
        folder.join("gemma-4-26B-A4B-it-Q4_K_M.gguf").display(),
        folder.join("mtp-gemma-4.gguf").display(),
    );
    assert!(presets.ends_with(&section), "{presets}");
    let api = call(&nektar, "GET", "/v1/models", None, &[]).await.json();
    let gemma = api["data"]
        .as_array()
        .unwrap()
        .iter()
        .find(|m| m["id"] == "gemma")
        .unwrap()
        .clone();
    assert_eq!(
        gemma["context_length"], 8192,
        "the router's preset: {gemma}"
    );
    assert_eq!(gemma["loaded"], false, "unloaded for its new preset");
    assert_eq!(started(&nektar.llama_log()), 1);

    // refused, and nothing changes
    for (options, why) in [
        (json!({"extra_args": "--top-z 3"}), "no option --top-z"),
        (json!({"extra_args": "-c 4096"}), "context size above"),
        (
            json!({"extra_args": "--port 1"}),
            "how it talks to llama-server",
        ),
        (json!({"context": 100}), "between 512"),
        // what only the config file may set, for the router and so for every model
        (
            json!({"extra_args": "--temp 0.6 --log-file /tmp/x"}),
            "--log-file can't be set here: it names a file",
        ),
        (
            json!({"extra_args": "--tools all"}),
            "--tools can't be set here: it has the runner start programs",
        ),
        (
            json!({"extra_args": "--mcp-servers-json {}"}),
            "extra_args under [llama_server]",
        ),
    ] {
        let reply = set(options).await;
        assert_eq!(reply.status, 400, "{}", reply.text());
        assert!(reply.text().contains(why), "{}", reply.text());
    }
    assert_eq!(
        fs::read_to_string(nektar.dir.path().join("llama-models.ini")).unwrap(),
        presets
    );
    let body = json!({"id": "nobody", "context": 8192, "kv_cache": "f16", "device": "gpu",
                      "speculative": false});
    let reply = call(
        &nektar,
        "POST",
        "/llama/models/options",
        Some(body.clone()),
        &PAGE,
    )
    .await;
    assert_eq!(reply.status, 404);
    let reply = call(&nektar, "POST", "/llama/models/options", Some(body), &[]).await;
    assert_eq!(reply.status, 403, "the page's only");
    let body = json!({"id": "gemma", "context": 8192, "kv_cache": "q2", "device": "gpu",
                      "speculative": false});
    let reply = call(&nektar, "POST", "/llama/models/options", Some(body), &PAGE).await;
    assert_eq!(reply.status, 400);
    nektar.server.shutdown().await;
}

#[tokio::test]
async fn new_llama_settings_start_it_again_and_move_the_models() {
    let nektar = nektar_starting_llama("").await;
    let status = nektar.llama_serve_state("running").await;
    assert!(!nektar.llama_log().contains("--sleep-idle-seconds"));

    let mut settings = status["settings"].clone();
    settings["idle_minutes"] = json!(2);
    settings["extra_args"] = json!("--flash-attn on");
    let saved = call(
        &nektar,
        "POST",
        "/llama/serve/settings",
        Some(settings.clone()),
        &PAGE,
    )
    .await;
    assert_eq!(saved.status, 200, "{}", saved.text());
    nektar.llama_serve_state("running").await;
    let log = nektar.llama_log();
    assert!(
        log.contains("--sleep-idle-seconds 120 --flash-attn on"),
        "{log}"
    );
    let file = fs::read_to_string(nektar.dir.path().join("config.toml")).unwrap();
    assert!(file.contains("idle_minutes = 2"), "{file}");

    // another models folder lists the models there
    let model = nektar.gguf_folder().join("gemma-4-26B-A4B-it-Q4_K_M.gguf");
    let reply = nektar
        .add_llama_model(json!({"id": "gemma-4-26b-a4b", "model": model}))
        .await;
    assert_eq!(reply.status, 200);
    let elsewhere = nektar.dir.path().join("other-models");
    settings["models_dir"] = json!(elsewhere);
    let saved = call(
        &nektar,
        "POST",
        "/llama/serve/settings",
        Some(settings.clone()),
        &PAGE,
    )
    .await;
    assert_eq!(saved.status, 200, "{}", saved.text());
    assert_eq!(saved.json()["models_dir"], json!(elsewhere));
    let listing = nektar.llama_listing().await;
    assert_eq!(listing["store"], json!(elsewhere));
    assert_eq!(listing["models"], json!([]));

    for (field, wrong) in [
        ("extra_args", json!("--port 1")),
        ("models_dir", json!("relative")),
    ] {
        let mut settings = settings.clone();
        settings[field] = wrong;
        let refused = call(
            &nektar,
            "POST",
            "/llama/serve/settings",
            Some(settings),
            &PAGE,
        )
        .await;
        assert_eq!(refused.status, 400, "{field}");
    }
}

#[tokio::test]
async fn a_llama_server_that_fails_or_isn_t_there_says_why() {
    let nektar = nektar_starting_llama("extra_args = \"--fake-fail\"\n").await;
    let status = nektar.llama_serve_state("failed").await;
    let error = status["error"].as_str().unwrap();
    assert!(
        error.starts_with("llama-server stopped (exit status: 1)."),
        "{error}"
    );
    assert!(error.ends_with("failing, as asked"), "{error}");
    let listing = nektar.llama_listing().await;
    let trouble = listing["router_error"].as_str().unwrap();
    assert!(trouble.contains("Settings → llama.cpp"), "{trouble}");

    let nektar = nektar_with(Options {
        start_llama: true,
        config_file: Some("[llama_server]\ncommand = \"/nowhere/no-llama-server\"\n"),
        ..Options::default()
    })
    .await;
    let status = nektar.llama_serve_state("failed").await;
    assert!(
        status["command_error"]
            .as_str()
            .unwrap()
            .contains("isn't a program"),
        "{status}"
    );
    // the rest of nektar works
    let reply = call(&nektar, "GET", "/v1/models", None, &[]).await;
    assert_eq!(reply.status, 200);
}

#[tokio::test]
async fn the_command_and_what_could_run_or_write_are_the_config_file_s_to_set() {
    let nektar = nektar_starting_llama(
        "idle_minutes = 30\nextra_args = \"-ngl 99 --log-file /tmp/nektar-test.log\"\n",
    )
    .await;
    nektar.llama_serve_state("running").await;
    let command = json!(fake_llama_server());
    let save = |settings: Value| {
        call(
            &nektar,
            "POST",
            "/llama/serve/settings",
            Some(settings),
            &PAGE,
        )
    };
    let as_saved = config_text;
    let started = |log: &str| log.matches("started with").count();

    // another command is refused, whatever else is sent, and nothing is saved or started
    let before = as_saved(&nektar);
    for other in [json!("/bin/sh"), json!(null), json!("")] {
        let reply = save(json!({"command": other, "idle_minutes": 5})).await;
        assert_eq!(reply.status, 400, "{}", reply.text());
        let why = reply.json()["error"]["message"]
            .as_str()
            .unwrap()
            .to_owned();
        assert!(
            why.starts_with("The llama-server command can't be set here"),
            "{why}"
        );
        assert!(
            why.contains("config.toml, as command under [llama_server]"),
            "{why}"
        );
    }
    assert_eq!(as_saved(&nektar), before);
    assert_eq!(started(&nektar.llama_log()), 1);

    // so are arguments that have llama-server run programs, or name a place of the caller's
    for (extra_args, why) in [
        (
            "-ngl 99 --log-file /home/me/.bashrc",
            "--log-file can't be set here",
        ),
        ("--log-file=/tmp/other.log", "--log-file can't be set here"),
        ("--tools all", "--tools can't be set here"),
        (
            "--mcp-servers-json '{\"a\": {\"command\": \"sh\"}}'",
            "--mcp-servers-json can't",
        ),
        (
            "--video-ffmpeg-dir /tmp/bin",
            "--video-ffmpeg-dir can't be set here",
        ),
        ("--agent", "--agent can't be set here"),
        (
            "--some-new-option /etc/passwd",
            "--some-new-option can't be set here",
        ),
    ] {
        let reply = save(json!({"idle_minutes": 30, "extra_args": extra_args})).await;
        assert_eq!(reply.status, 400, "{extra_args}: {}", reply.text());
        let text = reply.text();
        assert!(text.contains(why), "{text}");
        assert!(text.contains("extra_args under [llama_server]"), "{text}");
    }
    assert_eq!(as_saved(&nektar), before);
    assert_eq!(started(&nektar.llama_log()), 1);

    // the parameters around them are Settings' to set, with the command named as it is or
    // not at all, and a model's own files among them
    let reply = save(json!({
        "command": command,
        "idle_minutes": 10,
        "extra_args": "--log-file /tmp/nektar-test.log -ngl 20 --threads 8 --lora /models/a.gguf",
    }))
    .await;
    assert_eq!(reply.status, 200, "{}", reply.text());
    let status = reply.json();
    assert_eq!(status["settings"]["command"], command);
    assert_eq!(status["settings"]["idle_minutes"], 10);
    assert_eq!(
        status["config_file"],
        json!(nektar.dir.path().join("config.toml"))
    );
    let reply = save(json!({"extra_args": "-ngl 20 --log-file=/tmp/nektar-test.log"})).await;
    assert_eq!(reply.status, 200, "{}", reply.text());
    assert_eq!(
        reply.json()["settings"]["command"],
        command,
        "kept, unnamed"
    );
    let file = as_saved(&nektar);
    assert!(
        file.contains(&format!("command = {command}")),
        "the command stays in {file}"
    );

    // one of the file's can be taken away here, and then not put back
    let reply = save(json!({"extra_args": "-ngl 20"})).await;
    assert_eq!(reply.status, 200, "{}", reply.text());
    let file = as_saved(&nektar);
    assert!(file.contains("extra_args = \"-ngl 20\"\n"), "{file}");
    let reply = save(json!({"extra_args": "-ngl 20 --log-file /tmp/nektar-test.log"})).await;
    assert_eq!(reply.status, 400, "{}", reply.text());

    // the file says so instead, and a start from Settings takes it up
    let config = format!(
        "[llama_server]\ncommand = \"{}\"\nextra_args = \"-ngl 5 --log-file /tmp/nektar-test.log\"\n",
        fake_llama_server().display()
    );
    fs::write(nektar.dir.path().join("config.toml"), config).unwrap();
    let restart = call(
        &nektar,
        "POST",
        "/llama/serve/restart",
        Some(json!({})),
        &PAGE,
    )
    .await;
    assert_eq!(restart.status, 200, "{}", restart.text());
    let status = nektar.llama_serve_state("running").await;
    assert_eq!(
        status["settings"]["extra_args"],
        "-ngl 5 --log-file /tmp/nektar-test.log"
    );
    let log = nektar.llama_log();
    assert!(
        log.contains("-ngl 5 --log-file /tmp/nektar-test.log"),
        "{log}"
    );

    // a command set there isn't undone by a save from Settings before that start
    let other = nektar.dir.path().join("another-llama-server");
    let config = format!("[llama_server]\ncommand = \"{}\"\n", other.display());
    fs::write(nektar.dir.path().join("config.toml"), config).unwrap();
    let reply = save(json!({"command": command, "idle_minutes": 20})).await;
    assert_eq!(
        reply.status,
        400,
        "the page's is the old one: {}",
        reply.text()
    );
    let reply = save(json!({"idle_minutes": 20})).await;
    assert_eq!(reply.status, 200, "{}", reply.text());
    assert_eq!(reply.json()["settings"]["command"], json!(other));
    let file = as_saved(&nektar);
    assert!(
        file.contains("another-llama-server") && file.contains("idle_minutes = 20"),
        "{file}"
    );
    let config = format!(
        "[llama_server]\ncommand = \"{}\"\nextra_args = \"-ngl 5 --log-file /tmp/nektar-test.log\"\n",
        fake_llama_server().display()
    );
    fs::write(nektar.dir.path().join("config.toml"), config).unwrap();
    let restart = call(
        &nektar,
        "POST",
        "/llama/serve/restart",
        Some(json!({})),
        &PAGE,
    )
    .await;
    assert_eq!(restart.status, 200, "{}", restart.text());
    nektar.llama_serve_state("running").await;

    // a file that can no longer be read leaves the settings, and says why
    fs::write(nektar.dir.path().join("config.toml"), "[llama_server\n").unwrap();
    let restart = call(
        &nektar,
        "POST",
        "/llama/serve/restart",
        Some(json!({})),
        &PAGE,
    )
    .await;
    assert_eq!(restart.status, 200, "{}", restart.text());
    let status = restart.json();
    assert!(status["settings_error"].is_string(), "{status}");
    assert_eq!(
        status["settings"]["extra_args"],
        "-ngl 5 --log-file /tmp/nektar-test.log"
    );
}

#[tokio::test]
async fn llama_server_waits_when_its_settings_say_so() {
    let nektar = nektar_starting_llama("start = false\n").await;
    let started = async || nektar.llama_serve_status().await["state"] != "stopped";
    never_within(
        "llama-server is started",
        Duration::from_millis(300),
        started,
    )
    .await;
    assert_eq!(nektar.llama_serve_status().await["state"], "stopped");
    let trouble = nektar.llama_listing().await["router_error"].clone();
    assert!(
        trouble.as_str().unwrap().contains("isn't running"),
        "{trouble}"
    );
    // the page's button starts it
    let start = call(
        &nektar,
        "POST",
        "/llama/serve/restart",
        Some(json!({})),
        &PAGE,
    )
    .await;
    assert_eq!(start.status, 200, "{}", start.text());
    nektar.llama_serve_state("running").await;
}

#[tokio::test]
async fn llama_server_is_the_page_s_to_manage_and_only_where_it_may_be() {
    let nektar = nektar().await;
    let status = nektar.llama_serve_status().await;
    assert_eq!(status["available"], false);
    assert!(status["reason"].as_str().unwrap().contains("--start-llama"));
    let restart = call(
        &nektar,
        "POST",
        "/llama/serve/restart",
        Some(json!({})),
        &PAGE,
    )
    .await;
    assert_eq!(restart.status, 409);

    let foreign = [("Host", "example.com")];
    let reply = call(&nektar, "GET", "/llama/serve", None, &foreign).await;
    assert_eq!(reply.status, 403);
    for path in ["/llama/serve/settings", "/llama/serve/restart"] {
        let reply = call(&nektar, "POST", path, Some(json!({})), &[]).await;
        assert_eq!(reply.status, 403, "{path}");
    }

    // one started elsewhere is used, and left alone
    let (nektar, llama) = nektar_with_llama(Options {
        start_llama: true,
        ..Options::default()
    })
    .await;
    let status = nektar.llama_serve_status().await;
    assert_eq!(status["state"], "external");
    assert_eq!(status["url"], json!(llama.url()));
    let restart = call(
        &nektar,
        "POST",
        "/llama/serve/restart",
        Some(json!({})),
        &PAGE,
    )
    .await;
    assert_eq!(restart.status, 409);
    assert!(
        restart.json()["error"]["message"]
            .as_str()
            .unwrap()
            .contains("outside Nektar")
    );
    assert_eq!(nektar.llama_log(), "");
}

#[tokio::test]
async fn a_sleeping_llama_model_is_loaded_again_and_timed() {
    let (nektar, llama) = nektar_with_llama(Options::default()).await;
    llama.set_loaded("qwen3-4b");
    llama.set_sleeping("qwen3-4b");
    let reply = call(
        &nektar,
        "POST",
        "/v1/chat/completions",
        Some(llama_chat("qwen3-4b")),
        &[],
    )
    .await;
    assert_eq!(reply.status, 200, "{}", reply.text());
    assert_eq!(llama.unloads(), ["qwen3-4b"]);
    assert_eq!(llama.loads(), ["qwen3-4b"]);
    let loading = sse_events(&reply)
        .into_iter()
        .any(|event| event["object"] == "nektar.load");
    assert!(loading, "the page is told it loads");
}

#[tokio::test]
async fn the_servers_nektar_started_stop_when_it_is_killed() {
    let dir = tempfile::tempdir().unwrap();
    let config = dir.path().join("config.toml");
    let settings = format!(
        "[llama_server]\ncommand = \"{}\"\n",
        fake_llama_server().display()
    );
    fs::write(&config, settings).unwrap();
    let mut nektar = tokio::process::Command::new(env!("CARGO_BIN_EXE_nektar-server"))
        .args(["--port", "0", "--backend", &nowhere(), "--start-llama"])
        .env("NEKTAR_CONFIG", &config)
        .env("XDG_STATE_HOME", dir.path().join("state"))
        .env("NEKTAR_DATA", dir.path().join("data"))
        .env("NEKTAR_LLAMA_MODELS", dir.path().join("store"))
        .env_remove("NEKTAR_LLAMA_URL")
        .stdout(std::process::Stdio::piped())
        .kill_on_drop(true)
        .spawn()
        .unwrap();
    let mut out = nektar.stdout.take().unwrap();
    let mut said = Vec::new();
    let url = loop {
        let mut piece = [0u8; 256];
        let more = out.read(&mut piece);
        let n = in_time("nektar-server says where it is", more)
            .await
            .unwrap();
        assert!(
            n > 0,
            "nektar-server said: {}",
            String::from_utf8_lossy(&said)
        );
        said.extend(&piece[..n]);
        let text = String::from_utf8_lossy(&said);
        if let Some(rest) = text.strip_prefix("nektar: ")
            && let Some(url) = rest.split_whitespace().next()
            && text.contains('\n')
        {
            break url.to_owned();
        }
    };

    let client = reqwest::Client::new();
    let router = eventually("the router runs", async || {
        let body = client
            .get(format!("{url}/llama/serve"))
            .header("X-Nektar-UI", "1")
            .send()
            .await
            .unwrap()
            .bytes()
            .await
            .unwrap();
        let status: Value = serde_json::from_slice(&body).unwrap();
        found_if(status["state"] == "running", status)
    })
    .await;
    let router = router["url"].as_str().unwrap();
    assert!(answers(router).await, "the router runs");

    // killed outright: nektar can't stop it, but the router hears of it
    nektar.start_kill().unwrap();
    in_time("nektar-server ends", nektar.wait()).await.unwrap();
    eventually("the router ends with nektar", async || {
        !answers(router).await
    })
    .await;
}
