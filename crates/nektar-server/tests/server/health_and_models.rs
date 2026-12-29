//! `/health`, with the GPU it reads, and `/v1/models`.

use super::*;

/// The stand-in NVML library (fake-nvml), built once.
fn fake_nvml() -> PathBuf {
    static PATH: OnceLock<PathBuf> = OnceLock::new();
    PATH.get_or_init(|| {
        let output = std::process::Command::new(env!("CARGO"))
            .args([
                "build",
                "--quiet",
                "--message-format=json",
                "-p",
                "fake-nvml",
            ])
            .output()
            .expect("cargo runs");
        assert!(output.status.success(), "fake-nvml builds");
        String::from_utf8_lossy(&output.stdout)
            .lines()
            .filter_map(|line| serde_json::from_str::<Value>(line).ok())
            .filter(|message| message["target"]["name"] == "fake_nvml")
            .find_map(|message| {
                let files = message["filenames"].as_array()?.clone();
                files
                    .iter()
                    .filter_map(Value::as_str)
                    .find(|file| file.ends_with(".so"))
                    .map(PathBuf::from)
            })
            .expect("cargo names the library")
    })
    .clone()
}

#[tokio::test]
async fn health_answers_when_flm_does() {
    let nektar = nektar().await;
    let reply = call(&nektar, "GET", "/health", None, &[]).await;
    assert_eq!(reply.status, 200);
    let health = reply.json();
    assert_eq!(health["arch"], "FastFlowLM");
    assert_eq!(health["kv_slots"], 1);
    assert_eq!(health["context_compaction"], false);
    assert_eq!(health["scheduler"]["capacity"], 1);
    assert!(health["system"]["ram_total_gb"].as_f64().unwrap() > 0.0);
    assert!(
        health["system"].get("gpu_busy_pct").is_none(),
        "no GPU listed"
    );

    // the GPU, as the amdgpu driver lists it
    let device = nektar.dir.path().join("drm/card1/device");
    fs::create_dir_all(&device).unwrap();
    for (file, text) in [
        ("gpu_busy_percent", "37"),
        ("mem_info_gtt_used", "12884901888"),
        ("mem_info_gtt_total", "25769803776"),
    ] {
        fs::write(device.join(file), text).unwrap();
    }
    let health = call(&nektar, "GET", "/health", None, &[]).await.json();
    assert_eq!(health["system"]["gpu_busy_pct"], 37.0);
    assert_eq!(health["system"]["gpu_mem_gb"], 12.0);
    assert_eq!(health["system"]["gpu_mem_total_gb"], 24.0);
    assert_eq!(health["system"]["gpu_own_memory"], false);
}

#[tokio::test]
async fn an_nvidia_card_is_the_gpu_even_beside_one_that_draws_the_screen() {
    let nektar = nektar_with(Options {
        nvml: Some(fake_nvml().display().to_string()),
        ..Options::default()
    })
    .await;
    // the processor's own graphics, as amdgpu lists them, drawing the screen
    let device = nektar.dir.path().join("drm/card0/device");
    fs::create_dir_all(&device).unwrap();
    for (file, text) in [
        ("gpu_busy_percent", "5"),
        ("mem_info_gtt_total", "33000000000"),
        ("mem_info_vram_total", "500000000"),
    ] {
        fs::write(device.join(file), text).unwrap();
    }

    // the card, through the stand-in NVML: 3 GB of its own 16 in use, 42% busy
    let health = call(&nektar, "GET", "/health", None, &[]).await.json();
    assert_eq!(health["system"]["gpu_busy_pct"], 42.0);
    assert_eq!(health["system"]["gpu_mem_gb"], 3.0);
    assert_eq!(health["system"]["gpu_mem_total_gb"], 16.0);
    assert_eq!(health["system"]["gpu_own_memory"], true);

    let listing = call(&nektar, "GET", "/llama/models", None, &PAGE).await;
    assert_eq!(listing.status, 200);
    let listing = listing.json();
    assert_eq!(listing["gpu_memory"], (16u64 << 30) as f64);
    assert_eq!(listing["gpu_own_memory"], true);
    assert!(listing["ram"].as_f64().unwrap() > 0.0);
}

#[tokio::test]
async fn health_is_502_when_flm_is_down() {
    let nektar = nektar_with(Options {
        flm_url: Some(nowhere()),
        ..Options::default()
    })
    .await;
    let reply = call(&nektar, "GET", "/health", None, &[]).await;
    assert_eq!(reply.status, 502);
    assert!(
        reply.json()["error"]["message"]
            .as_str()
            .unwrap()
            .contains("not reachable")
    );
}

#[tokio::test]
async fn health_context_follows_the_chosen_model() {
    let nektar = nektar().await;
    call(
        &nektar,
        "POST",
        "/v1/chat/completions",
        Some(chat_body("hi")),
        &[],
    )
    .await;
    assert_eq!(
        call(&nektar, "GET", "/health", None, &[]).await.json()["context_tokens"],
        8192
    );
}

#[tokio::test]
async fn ctx_option_overrides_the_catalog() {
    let nektar = nektar_with(Options {
        ctx: 65536,
        ..Options::default()
    })
    .await;
    assert_eq!(
        call(&nektar, "GET", "/health", None, &[]).await.json()["context_tokens"],
        65536
    );
}

#[tokio::test]
async fn models_lists_only_installed_ones() {
    let nektar = nektar().await;
    let reply = call(&nektar, "GET", "/v1/models", None, &[]).await;
    assert_eq!(reply.status, 200);
    assert_eq!(model_ids(&reply), ["qwen3.6-hauhau:35b-a3b", "qwen3:0.6b"]);
}

#[tokio::test]
async fn models_lift_input_modalities() {
    let nektar = nektar().await;
    let data = call(&nektar, "GET", "/v1/models", None, &[]).await.json()["data"].clone();
    assert_eq!(data[0]["input_modalities"], json!(["text", "image"]));
    assert_eq!(data[1]["input_modalities"], json!(["text"]));
}

#[tokio::test]
async fn all_models_option_lists_everything() {
    let nektar = nektar_with(Options {
        all_models: true,
        ..Options::default()
    })
    .await;
    assert_eq!(
        model_ids(&call(&nektar, "GET", "/v1/models", None, &[]).await).len(),
        3
    );
}
