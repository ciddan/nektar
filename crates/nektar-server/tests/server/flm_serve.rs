//! The `flm serve` Nektar starts: its settings, its state and its end.

use super::*;

/// A nektar that starts flm serve (the stand-in) at `flm_url`, with `config` in its config file.
async fn nektar_starting_flm(flm_url: String, config: Option<&'static str>) -> Nektar {
    nektar_with(Options {
        flm_cli: true,
        start_flm: true,
        flm_url: Some(flm_url),
        config_file: config,
        ..Options::default()
    })
    .await
}

#[tokio::test]
async fn starts_flm_serve_with_the_settings_and_stops_it_on_exit() {
    let flm_url = nowhere();
    let config = "[flm_serve]\nmodel = \"qwen3:0.6b\"\nctx_len = 4096\npower_mode = \"turbo\"\n";
    let nektar = nektar_starting_flm(flm_url.clone(), Some(config)).await;
    let status = nektar.serve_state("running").await;
    assert_eq!(status["applied"], true);
    assert_eq!(status["settings"]["ctx_len"], 4096);
    assert_eq!(
        status["models"],
        json!(["qwen3.6-hauhau:35b-a3b", "qwen3:0.6b"])
    );
    let port = flm_url.rsplit(':').next().unwrap();
    assert!(
        nektar.serve_log().contains(&format!(
            "serve qwen3:0.6b --port {port} --ctx-len 4096 --pmode turbo"
        )),
        "{}",
        nektar.serve_log()
    );
    // the chat reaches it, and /health tells the context it was started with
    let health = call(&nektar, "GET", "/health", None, &[]).await;
    assert_eq!(health.status, 200);
    assert_eq!(health.json()["context_tokens"], 4096);

    let Nektar { server, dir, .. } = nektar;
    server.shutdown().await;
    assert!(!answers(&flm_url).await);
    assert!(
        fs::read_to_string(dir.path().join("flm-serve.log"))
            .unwrap()
            .ends_with("[FLM]  Stopped\n")
    );
}

#[tokio::test]
async fn leaves_an_flm_serve_it_did_not_start() {
    let nektar = nektar_with(Options {
        flm_cli: true,
        start_flm: true,
        ..Options::default()
    })
    .await;
    let flm_url = nektar.flm.url();
    let status = nektar.serve_state("external").await;
    assert_eq!(status["applied"], false);
    let restart = call(
        &nektar,
        "POST",
        "/flm/serve/restart",
        Some(json!({})),
        &PAGE,
    )
    .await;
    assert_eq!(restart.status, 409);
    assert!(
        restart.json()["error"]
            .as_str()
            .unwrap()
            .contains("started outside Nektar")
    );
    assert_eq!(nektar.serve_log(), "");

    let Nektar { server, flm, .. } = nektar;
    server.shutdown().await;
    assert!(answers(&flm_url).await);
    drop(flm);
}

#[tokio::test]
async fn new_settings_are_saved_and_a_restart_applies_them() {
    let nektar = nektar_starting_flm(nowhere(), None).await;
    nektar.serve_state("running").await;
    let settings = json!({"start": true, "model": null, "ctx_len": 8192, "power_mode": "balanced",
                          "extra_args": "--prefix-slots 4"});
    let saved = call(
        &nektar,
        "POST",
        "/flm/serve/settings",
        Some(settings),
        &PAGE,
    )
    .await;
    assert_eq!(saved.status, 200, "{}", saved.text());
    assert_eq!(saved.json()["applied"], false);
    let file = fs::read_to_string(nektar.dir.path().join("config.toml")).unwrap();
    assert!(file.contains("ctx_len = 8192"), "{file}");

    let restart = call(
        &nektar,
        "POST",
        "/flm/serve/restart",
        Some(json!({})),
        &PAGE,
    )
    .await;
    assert_eq!(restart.status, 200, "{}", restart.text());
    let status = nektar.serve_state("running").await;
    assert_eq!(status["applied"], true);
    assert!(
        nektar
            .serve_log()
            .contains("--ctx-len 8192 --pmode balanced --prefix-slots 4")
    );

    let wrong = json!({"extra_args": "--port 1"});
    let refused = call(&nektar, "POST", "/flm/serve/settings", Some(wrong), &PAGE).await;
    assert_eq!(refused.status, 400);
}

#[tokio::test]
async fn a_failed_start_says_why() {
    let config = "[flm_serve]\nextra_args = \"--fake-fail\"\n";
    let nektar = nektar_starting_flm(nowhere(), Some(config)).await;
    let status = nektar.serve_state("failed").await;
    let error = status["error"].as_str().unwrap();
    assert!(
        error.starts_with("flm serve stopped (exit status: 1)."),
        "{error}"
    );
    assert!(error.ends_with("[FLM]  Error: the NPU is busy"), "{error}");
}

#[tokio::test]
async fn flm_serve_waits_when_its_settings_say_so() {
    let nektar = nektar_starting_flm(nowhere(), Some("[flm_serve]\nstart = false\n")).await;
    let started = async || nektar.serve_status().await["state"] != "stopped";
    never_within("flm serve is started", Duration::from_millis(300), started).await;
    assert_eq!(nektar.serve_status().await["state"], "stopped");
    // the page's button starts it
    let start = call(
        &nektar,
        "POST",
        "/flm/serve/restart",
        Some(json!({})),
        &PAGE,
    )
    .await;
    assert_eq!(start.status, 200, "{}", start.text());
    nektar.serve_state("running").await;
}

#[tokio::test]
async fn flm_serve_is_the_page_s_to_manage_and_only_where_it_may_be() {
    let nektar = nektar_with_cli().await;
    let status = nektar.serve_status().await;
    assert_eq!(status["available"], false);
    assert!(status["reason"].as_str().unwrap().contains("--start-flm"));
    let restart = call(
        &nektar,
        "POST",
        "/flm/serve/restart",
        Some(json!({})),
        &PAGE,
    )
    .await;
    assert_eq!(restart.status, 409);

    let foreign = [("Host", "example.com")];
    assert_eq!(
        call(&nektar, "GET", "/flm/serve", None, &foreign)
            .await
            .status,
        403
    );
    for path in ["/flm/serve/settings", "/flm/serve/restart"] {
        let reply = call(&nektar, "POST", path, Some(json!({})), &[]).await;
        assert_eq!(reply.status, 403, "{path}");
    }
}

#[tokio::test]
async fn flm_serve_s_arguments_that_name_a_place_are_the_config_file_s_too() {
    let nektar = nektar_starting_flm(
        nowhere(),
        Some("[flm_serve]\nextra_args = \"--prefix-slots 4 --socket /run/flm.sock\"\n"),
    )
    .await;
    let save = |extra_args: &str| {
        call(
            &nektar,
            "POST",
            "/flm/serve/settings",
            Some(json!({"extra_args": extra_args})),
            &PAGE,
        )
    };
    for extra_args in [
        "--prefix-slots 4 --socket /tmp/other.sock",
        "--log-file flm.log",
        "--run-script x",
        "--cors https://example.com",
    ] {
        let reply = save(extra_args).await;
        assert_eq!(reply.status, 400, "{extra_args}: {}", reply.text());
        let text = reply.text();
        assert!(text.contains("can't be set here"), "{text}");
        assert!(text.contains("extra_args under [flm_serve]"), "{text}");
    }
    let file = config_text(&nektar);
    assert!(
        file.contains("extra_args = \"--prefix-slots 4 --socket /run/flm.sock\""),
        "{file}"
    );
    for extra_args in [
        "--prefix-slots 16 --socket /run/flm.sock --cors 1",
        "--prefix-slots 16",
    ] {
        let reply = save(extra_args).await;
        assert_eq!(reply.status, 200, "{extra_args}: {}", reply.text());
        assert_eq!(reply.json()["settings"]["extra_args"], extra_args);
    }
}
