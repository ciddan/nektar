//! What the page is told of a service that doesn't do as it should: ComfyUI and its LoraManager,
//! Hugging Face, Kokoro, a llama.cpp server and RunPod, each when it isn't there, hangs up,
//! refuses, answers with something else, and breaks off. The page shows these as they are, so
//! each must stay the same to the letter (`service_errors.txt`; written anew with
//! `NEKTAR_WRITE_SERVICE_ERRORS=1`, which only a change to what is said calls for).

use fake_flm::{Broken, BrokenService};

use super::*;

const KEPT: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/tests/server/service_errors.txt"
);

/// The ways a service fails, as the kept file names them.
const WAYS: [(&str, Option<Broken>); 6] = [
    ("isn't there", None),
    ("hangs up", Some(Broken::HangsUp)),
    (
        "refuses",
        Some(Broken::Answers(
            500,
            r#"{"error": "it is broken", "detail": "it is broken", "message": "it is broken"}"#,
        )),
    ),
    ("refuses without a word", Some(Broken::Answers(403, ""))),
    (
        "answers something else",
        Some(Broken::Answers(200, "<html>")),
    ),
    ("breaks off", Some(Broken::BreaksOff)),
];

/// What is asked of Nektar, by the service that has to answer it.
const ASKED: [(&str, &str, &str, Option<&str>); 7] = [
    ("ComfyUI", "GET", "/apps/workflows", None),
    ("LoraManager", "GET", "/apps/loras", None),
    ("Hugging Face", "GET", "/llama/hf?repo=me/tiny", None),
    ("Kokoro's voices", "GET", "/v1/audio/voices", None),
    (
        "Kokoro",
        "POST",
        "/v1/audio/speech",
        Some(r#"{"input": "Hello."}"#),
    ),
    ("llama.cpp", "GET", "/llama/models", None),
    ("RunPod", "GET", "/runpod/account", None),
];

#[tokio::test]
async fn what_is_said_of_a_service_that_fails_stays_as_it_is() {
    let service = BrokenService::start(Broken::HangsUp).unwrap();
    let mut now = String::new();
    for (way, how) in WAYS {
        if let Some(how) = how {
            service.now(how);
        }
        let url = how.map_or_else(|| "http://127.0.0.1:9".to_owned(), |_| service.url());
        let nektar = nektar_with(Options {
            hf_url: Some(url.clone()),
            kokoro_url: Some(url.clone()),
            llama_url: Some(url.clone()),
            runpod_url: Some(format!("{url}/v2")),
            ..Options::default()
        })
        .await;
        fs::write(
            nektar.dir.path().join("config.toml"),
            format!("[llama_server]\ncomfyui = \"{url}\"\n"),
        )
        .unwrap();
        fs::write(nektar.dir.path().join("runpod-api-key"), "a key").unwrap();
        // the file is read again as Nektar starts
        let nektar = nektar.restart().await;
        let auth = bearer(&nektar, "Loom", &[]).await;
        for (service, method, path, body) in ASKED {
            let body = body.map(|text| serde_json::from_str(text).unwrap());
            let (page, app) = (PAGE, [("Authorization", auth.as_str())]);
            let headers: &[_] = if path.starts_with("/apps") {
                &app
            } else {
                &page
            };
            let reply = call(&nektar, method, path, body, headers).await;
            let text = reply.text().replace(&url, "URL");
            let text = said(&text).unwrap_or(text);
            now += &format!(
                "## {service} {way}\n{} {}\n\n",
                reply.status,
                text.trim_end()
            );
        }
    }
    if std::env::var_os("NEKTAR_WRITE_SERVICE_ERRORS").is_some() {
        fs::write(KEPT, &now).unwrap();
    }
    let kept = fs::read_to_string(KEPT).unwrap();
    for (n, (now, kept)) in now.lines().zip(kept.lines()).enumerate() {
        assert_eq!(now, kept, "line {}", n + 1);
    }
    assert_eq!(now.len(), kept.len());
}

/// The parts of an answer that say what went wrong, where the rest of it is of this machine.
fn said(text: &str) -> Option<String> {
    let whole: Value = serde_json::from_str(text).ok()?;
    let part = ["router_error", "error"]
        .iter()
        .find(|part| !whole[**part].is_null())?;
    Some(json!({*part: whole[*part]}).to_string())
}
