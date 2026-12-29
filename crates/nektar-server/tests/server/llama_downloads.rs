//! llama.cpp's models from Hugging Face: a repository's files, listed and downloaded.

use super::*;

#[tokio::test]
async fn a_repository_s_files_are_listed_grouped() {
    let root = tempfile::tempdir().unwrap();
    hf_repo(root.path());
    let hf = FakeHf::start(0, root.path().to_owned()).await.unwrap();
    let nektar = nektar_with_hf(&hf).await;

    let path = "/llama/hf?repo=https://huggingface.co/unsloth/tiny-GGUF/tree/main";
    let reply = call(&nektar, "GET", path, None, &PAGE).await;
    assert_eq!(reply.status, 200, "{}", reply.text());
    let repo = reply.json();
    assert_eq!(repo["repo"], "unsloth/tiny-GGUF");
    assert_eq!(repo["revision"], HF_COMMIT);
    assert_eq!(repo["suggested_id"], "tiny");
    let labels: Vec<&str> = repo["quantizations"]
        .as_array()
        .unwrap()
        .iter()
        .map(|q| q["label"].as_str().unwrap())
        .collect();
    assert_eq!(labels, ["Q4_K_M", "Q8_0"]);
    assert_eq!(repo["projectors"][0]["path"], "mmproj-BF16.gguf");
    assert_eq!(repo["drafts"][0]["path"], "MTP/mtp-tiny.gguf");
    assert_eq!(
        repo["quantizations"][0]["files"][0]["sha256"]
            .as_str()
            .unwrap()
            .len(),
        64
    );
    assert!(repo["disk_free"].as_u64().is_some_and(|n| n > 0));

    let missing = call(
        &nektar,
        "GET",
        "/llama/hf?repo=someone/nothing",
        None,
        &PAGE,
    )
    .await;
    assert_eq!(missing.status, 404);
    assert!(missing.text().contains("HF_TOKEN"), "{}", missing.text());
    let wrong = call(&nektar, "GET", "/llama/hf?repo=nothing", None, &PAGE).await;
    assert_eq!(wrong.status, 400);
}

#[tokio::test]
async fn a_download_continues_after_a_broken_connection_and_installs_the_model() {
    let root = tempfile::tempdir().unwrap();
    hf_repo(root.path());
    let hf = FakeHf::start(0, root.path().to_owned()).await.unwrap();
    hf.break_after(10_000);
    let nektar = nektar_with_hf(&hf).await;

    let reply = call(
        &nektar,
        "POST",
        "/llama/pull",
        Some(nektar.tiny_pull("tiny")),
        &PAGE,
    )
    .await;
    assert_eq!(reply.status, 202, "{}", reply.text());
    assert_eq!(reply.json()["phase"], "downloading");
    let pull = nektar.pull_ended().await;
    assert_eq!(pull["phase"], "done", "{pull}");
    assert_eq!(pull["bytes_done"], pull["bytes_total"]);

    // each file broke off once, and went on from where it stopped
    let downloads = hf.downloads();
    let model = "unsloth/tiny-GGUF/tiny-Q4_K_M.gguf";
    assert_eq!(
        downloads
            .iter()
            .filter(|(file, _)| file == model)
            .map(|(_, from)| *from)
            .collect::<Vec<_>>(),
        [0, 10_000]
    );

    let listing = nektar.llama_listing().await;
    let tiny = &listing["models"][0];
    assert_eq!(tiny["id"], "tiny");
    assert_eq!(tiny["name"], "Tiny");
    assert_eq!(tiny["installed"], true, "{tiny}");
    assert_eq!(
        tiny["source"],
        json!({"kind": "huggingface", "repo": "unsloth/tiny-GGUF", "revision": HF_COMMIT})
    );
    let store = nektar.dir.path().join("llama-store");
    assert_eq!(
        tiny["files"][0]["path"],
        json!(store.join("tiny/tiny-Q4_K_M.gguf"))
    );
    assert_eq!(
        tiny["files"][2]["path"],
        json!(store.join("tiny/mtp-tiny.gguf"))
    );
    assert_eq!(tiny["files"][2]["architecture"], "llama-assistant");
    assert!(tiny["files"][0]["sha256"].is_string());
    assert!(!store.join("tiny.partial").exists());
    assert!(!store.join("tiny/pull.json").exists());
    let presets = fs::read_to_string(nektar.dir.path().join("llama-models.ini")).unwrap();
    assert!(presets.contains("[tiny]"), "{presets}");

    // the same id again is refused
    let again = call(
        &nektar,
        "POST",
        "/llama/pull",
        Some(nektar.tiny_pull("tiny")),
        &PAGE,
    )
    .await;
    assert_eq!(again.status, 400);
    assert!(again.text().contains("already a model called tiny"));

    // removed, its files go too
    let body = json!({"id": "tiny"});
    let reply = call(&nektar, "POST", "/llama/models/remove", Some(body), &PAGE).await;
    assert_eq!(reply.status, 200, "{}", reply.text());
    assert!(!store.join("tiny").exists());
}

#[tokio::test]
async fn a_file_that_doesn_t_match_its_checksum_is_deleted_and_the_download_fails() {
    let root = tempfile::tempdir().unwrap();
    hf_repo(root.path());
    let hf = FakeHf::start(0, root.path().to_owned()).await.unwrap();
    hf.corrupt("unsloth/tiny-GGUF/mmproj-BF16.gguf");
    let nektar = nektar_with_hf(&hf).await;

    let reply = call(
        &nektar,
        "POST",
        "/llama/pull",
        Some(nektar.tiny_pull("tiny")),
        &PAGE,
    )
    .await;
    assert_eq!(reply.status, 202, "{}", reply.text());
    let pull = nektar.pull_ended().await;
    assert_eq!(pull["phase"], "failed");
    assert!(
        pull["message"]
            .as_str()
            .unwrap()
            .contains("mmproj-BF16.gguf didn't match its checksum"),
        "{pull}"
    );
    let partial = nektar.dir.path().join("llama-store/tiny.partial");
    assert!(
        partial.join("tiny-Q4_K_M.gguf").exists(),
        "kept, to go on from"
    );
    assert!(!partial.join("mmproj-BF16.gguf").exists());
    assert_eq!(nektar.llama_listing().await["models"], json!([]));

    // a file the repository hasn't, and a request from elsewhere, are refused
    let mut wrong = nektar.tiny_pull("other");
    wrong["model"] = json!(["README.md"]);
    let reply = call(&nektar, "POST", "/llama/pull", Some(wrong), &PAGE).await;
    assert_eq!(reply.status, 400);
    assert!(reply.text().contains("isn't a GGUF"));
    let reply = call(
        &nektar,
        "POST",
        "/llama/pull",
        Some(nektar.tiny_pull("other")),
        &[],
    )
    .await;
    assert_eq!(reply.status, 403);
}
