//! Nektar with a runner's stand-in beside FLM's: the models it has, pulls and lists.

use super::*;

pub(super) fn model_ids(reply: &Reply) -> Vec<String> {
    reply.json()["data"]
        .as_array()
        .unwrap()
        .iter()
        .map(|m| m["id"].as_str().unwrap().to_owned())
        .collect()
}

pub(super) const PULL_MODEL: &str = "qwen3.6-oga-hipep:27b";
pub(super) const REMOVE_MODEL: &str = "qwen3:0.6b";

pub(super) async fn nektar_with_cli() -> Nektar {
    nektar_with(Options {
        flm_cli: true,
        ..Options::default()
    })
    .await
}

impl Nektar {
    pub(super) fn models_dir(&self) -> PathBuf {
        self.dir.path().join("models")
    }

    /// Has FLM's removal of the small model wait until the file answered is taken away, which is
    /// there once it has begun.
    pub(super) fn hold_removal(&self) -> PathBuf {
        let sign = self.dir.path().join("removing");
        self.edit_catalog(|models| models["qwen3"]["0.6b"]["fake_remove_held"] = json!(sign));
        sign
    }

    /// Changes the catalog: `change` gets its "models".
    pub(super) fn edit_catalog(&self, change: impl FnOnce(&mut Value)) {
        let path = self.dir.path().join("model_list.json");
        let mut data: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
        change(&mut data["models"]);
        fs::write(&path, data.to_string()).unwrap();
    }

    pub(super) async fn picker(&self) -> Vec<String> {
        let models = call(self, "GET", "/v1/models", None, &[]).await.json();
        models["data"]
            .as_array()
            .unwrap()
            .iter()
            .map(|m| m["id"].as_str().unwrap().to_owned())
            .collect()
    }

    pub(super) async fn library_model(&self, tag: &str) -> Value {
        let listing = call(self, "GET", "/flm/models", None, &PAGE).await.json();
        listing["models"]
            .as_array()
            .unwrap()
            .iter()
            .find(|m| m["tag"] == tag)
            .unwrap()
            .clone()
    }

    pub(super) async fn start_pull(&self) -> Value {
        let reply = call(
            self,
            "POST",
            "/flm/pull",
            Some(json!({"model": PULL_MODEL})),
            &PAGE,
        )
        .await;
        assert_eq!(reply.status, 202, "{}", reply.text());
        reply.json()
    }

    /// A download's snapshots, until it ends.
    pub(super) async fn follow_pull(&self, job: &Value) -> Vec<Value> {
        let path = format!("/flm/pull?id={}", job["id"].as_str().unwrap());
        let reply = call(self, "GET", &path, None, &PAGE).await;
        assert_eq!(reply.status, 200);
        sse_events(&reply)
    }

    pub(super) async fn remove(&self, body: Value) -> Reply {
        call(self, "POST", "/flm/remove", Some(body), &PAGE).await
    }
}

impl Nektar {
    pub(super) async fn serve_status(&self) -> Value {
        let reply = call(self, "GET", "/flm/serve", None, &PAGE).await;
        assert_eq!(reply.status, 200, "{}", reply.text());
        reply.json()
    }

    /// flm serve's status, once it's in `state`.
    pub(super) async fn serve_state(&self, state: &str) -> Value {
        eventually(format!("flm serve is {state}"), async || {
            let status = self.serve_status().await;
            found_if(status["state"] == state, status)
        })
        .await
    }

    pub(super) fn serve_log(&self) -> String {
        fs::read_to_string(self.dir.path().join("flm-serve.log")).unwrap_or_default()
    }
}

/// A nektar with the stand-in llama.cpp router beside the stand-in FLM.
pub(super) async fn nektar_with_llama(options: Options) -> (Nektar, FakeLlama) {
    let llama = FakeLlama::start(0).await.unwrap();
    let nektar = nektar_with(Options {
        llama_url: Some(llama.url()),
        ..options
    })
    .await;
    (nektar, llama)
}

pub(super) fn llama_chat(model: &str) -> Value {
    json!({"model": model, "messages": [{"role": "user", "content": "hi"}],
           "enable_thinking": false, "max_completion_tokens": 64, "stream": true,
           "stream_options": {"include_usage": true}})
}

pub(super) fn content_of(reply: &Reply) -> String {
    sse_events(reply)
        .iter()
        .filter_map(|event| {
            event
                .pointer("/choices/0/delta/content")?
                .as_str()
                .map(str::to_owned)
        })
        .collect()
}

/// A GGUF file's start: a header saying its architecture and name, and no tensors.
fn write_gguf(path: &Path, architecture: &str, name: &str) {
    let mut bytes = b"GGUF".to_vec();
    bytes.extend(3u32.to_le_bytes());
    bytes.extend(0u64.to_le_bytes());
    bytes.extend(2u64.to_le_bytes());
    for (key, value) in [
        ("general.architecture", architecture),
        ("general.name", name),
    ] {
        bytes.extend((key.len() as u64).to_le_bytes());
        bytes.extend(key.as_bytes());
        bytes.extend(8u32.to_le_bytes());
        bytes.extend((value.len() as u64).to_le_bytes());
        bytes.extend(value.as_bytes());
    }
    fs::write(path, bytes).unwrap();
}

impl Nektar {
    /// A folder of GGUF files: a model, its projector and an MTP draft.
    pub(super) fn gguf_folder(&self) -> PathBuf {
        let folder = self.dir.path().join("gguf");
        fs::create_dir_all(&folder).unwrap();
        write_gguf(
            &folder.join("gemma-4-26B-A4B-it-Q4_K_M.gguf"),
            "gemma4",
            "Gemma 4 26B A4B",
        );
        write_gguf(
            &folder.join("mmproj-gemma-4-BF16.gguf"),
            "clip",
            "Gemma 4 projector",
        );
        write_gguf(
            &folder.join("mtp-gemma-4.gguf"),
            "gemma4-assistant",
            "Gemma 4 draft",
        );
        folder
    }

    pub(super) async fn add_llama_model(&self, body: Value) -> Reply {
        call(self, "POST", "/llama/models/add", Some(body), &PAGE).await
    }
}

impl Nektar {
    pub(super) async fn llama_serve_status(&self) -> Value {
        let reply = call(self, "GET", "/llama/serve", None, &PAGE).await;
        assert_eq!(reply.status, 200, "{}", reply.text());
        reply.json()
    }

    /// llama-server's status, once it's in `state`.
    pub(super) async fn llama_serve_state(&self, state: &str) -> Value {
        eventually(format!("llama-server is {state}"), async || {
            let status = self.llama_serve_status().await;
            found_if(status["state"] == state, status)
        })
        .await
    }

    pub(super) fn llama_log(&self) -> String {
        fs::read_to_string(self.dir.path().join("llama-server.log")).unwrap_or_default()
    }

    pub(super) async fn llama_listing(&self) -> Value {
        call(self, "GET", "/llama/models", None, &PAGE).await.json()
    }
}

/// A repository on the stand-in Hugging Face, `unsloth/tiny-GGUF`: two quantizations of a
/// model, a projector, an MTP draft in a folder, and a README. Each GGUF is a header and 64 KiB.
pub(super) fn hf_repo(root: &Path) -> PathBuf {
    let repo = root.join("unsloth/tiny-GGUF");
    fs::create_dir_all(repo.join("MTP")).unwrap();
    for (file, architecture, name) in [
        ("tiny-Q4_K_M.gguf", "llama", "Tiny"),
        ("tiny-Q8_0.gguf", "llama", "Tiny"),
        ("mmproj-BF16.gguf", "clip", "Tiny projector"),
        ("MTP/mtp-tiny.gguf", "llama-assistant", "Tiny draft"),
    ] {
        let path = repo.join(file);
        write_gguf(&path, architecture, name);
        let mut bytes = fs::read(&path).unwrap();
        let padding = if file.contains("Q8") { 128 } else { 64 } << 10;
        bytes.extend(std::iter::repeat_n(7u8, padding));
        fs::write(&path, bytes).unwrap();
    }
    fs::write(repo.join("README.md"), "# Tiny").unwrap();
    repo
}

pub(super) async fn nektar_with_hf(hf: &FakeHf) -> Nektar {
    nektar_with(Options {
        hf_url: Some(hf.url()),
        ..Options::default()
    })
    .await
}

impl Nektar {
    /// The last Hugging Face download, once it has ended.
    pub(super) async fn pull_ended(&self) -> Value {
        eventually("the download ends", async || {
            let pull = call(self, "GET", "/llama/pull", None, &PAGE).await.json();
            let goes_on = ["downloading", "verifying", "cancelling"];
            let ended = !goes_on.iter().any(|phase| pull["phase"] == *phase);
            found_if(ended, pull)
        })
        .await
    }

    pub(super) fn tiny_pull(&self, id: &str) -> Value {
        json!({
            "repo": "unsloth/tiny-GGUF", "revision": HF_COMMIT, "id": id,
            "model": ["tiny-Q4_K_M.gguf"], "projector": "mmproj-BF16.gguf",
            "draft": "MTP/mtp-tiny.gguf",
        })
    }
}

/// nektar with the stand-in OpenAI-compatible API beside the stand-in FLM, and its key.
pub(super) async fn nektar_with_remote() -> (Nektar, FakeOpenAi) {
    let api = FakeOpenAi::start(0).await.unwrap();
    let nektar = nektar_with(Options {
        remote_url: Some(api.url()),
        remote_key: Some(OPENAI_KEY.to_owned()),
        ..Options::default()
    })
    .await;
    (nektar, api)
}

pub(super) fn remote_chat(model: &str) -> Value {
    with(chat_body("hi"), json!({"model": model}))
}

/// The stand-in llama-server's model with an 8k context, given levels of its own.
pub(super) async fn llama_with_levels() -> (Nektar, FakeLlama) {
    let (nektar, llama) = nektar_with_llama(Options::default()).await;
    llama.set_template_caps(
        "gemma-4-26b-a4b",
        json!({"reasoning_effort_levels": ["low", "medium", "high"]}),
        Some("high"),
    );
    (nektar, llama)
}
