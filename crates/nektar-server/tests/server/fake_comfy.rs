//! A stand-in ComfyUI with LoraManager beside it, the pictures it makes, and Nektar with a skill
//! that carries a workflow for it.

use super::*;

/// A stand-in ComfyUI: its queue, busy or not, and the GPU memory its models hold, which
/// `POST /free` gives back.
#[derive(Clone, Default)]
pub(super) struct FakeComfy {
    pub(super) state: std::sync::Arc<std::sync::Mutex<ComfyState>>,
    served: Option<std::sync::Arc<Served>>,
}

#[derive(Default)]
pub(super) struct ComfyState {
    busy: bool,
    /// how often its queue was asked for
    asked: usize,
    vram: u64,
    frees: usize,
    /// the jobs queued, as sent
    pub(super) prompts: Vec<Value>,
    /// a job queued stays in the queue
    pub(super) hold: bool,
    /// the websocket tells the last job's node and steps
    pub(super) progress: bool,
    /// the picture it makes is a large one
    pub(super) large: bool,
    /// what was taken off the queue, and interrupted
    pub(super) deleted: Vec<Value>,
    pub(super) interrupted: Vec<Value>,
    /// the pictures put in its input folder: the form's fields, and the file's name and bytes
    pub(super) uploads: Vec<(Value, String, Vec<u8>)>,
    /// LoraManager's list of LoRAs, when it has LoraManager; and what the list was asked
    pub(super) loras: Option<Vec<Value>>,
    pub(super) lora_asks: Vec<String>,
    /// LoRA files added to those it has from the start, and how often /object_info was asked
    pub(super) added_loras: Vec<String>,
    pub(super) info_asks: usize,
}

/// The LoRA files the stand-in ComfyUI has, as its LoRA loader lists them.
const COMFY_LORAS: [&str; 4] = [
    "krea 2/style/FieldHush_SoloLoRA_Kr2v1.safetensors",
    "krea 2/fictional/CrunchyBanana_Character_Jenny2.safetensors",
    "ZiT/ZIMAGE_jenny_zit.safetensors",
    "mystery_jenny.safetensors",
];

/// What LoraManager says of those LoRAs: two for Krea 2, one for another base model, and one
/// whose base model it doesn't know; and one the stand-in ComfyUI doesn't have.
pub(super) fn lora_manager_list() -> Vec<Value> {
    vec![
        json!({"file_name": "FieldHush_SoloLoRA_Kr2v1", "model_name": "FieldHush SoloLoRA",
               "base_model": "Krea 2", "folder": "krea 2/style", "tags": ["illustration", "style"],
               "civitai": {"trainedWords": ["FieldHush style"]}, "notes": "", "usage_tips": "{}",
               "exclude": false}),
        json!({"file_name": "CrunchyBanana_Character_Jenny2",
               "model_name": "[KREA2] Fictional Character - Jenny", "base_model": "Krea 2",
               "folder": "krea 2/fictional", "tags": ["woman", "character"],
               "civitai": {"trainedWords": ["woman"]}, "notes": "Best in close ups.",
               "usage_tips": "{\"strength\": 0.8}", "exclude": false}),
        json!({"file_name": "ZIMAGE_jenny_zit", "model_name": "Jenny ZIT",
               "base_model": "ZImageTurbo", "folder": "ZiT", "tags": ["character"],
               "civitai": {}, "notes": "", "usage_tips": "{}", "exclude": false}),
        json!({"file_name": "mystery_jenny", "model_name": "mystery_jenny",
               "base_model": "Unknown", "folder": "", "tags": [], "civitai": {}, "notes": "",
               "usage_tips": "{}", "exclude": false}),
        json!({"file_name": "Jenny_gone_krea2", "model_name": "Jenny, deleted",
               "base_model": "Krea 2", "folder": "", "tags": [], "civitai": {}, "notes": "",
               "usage_tips": "{}", "exclude": false}),
    ]
}

/// A page of LoraManager's list, as `query` asks: those of its base models whose name, title
/// (or tags, with search_tags) have each word searched for.
fn lora_manager_page(loras: &[Value], query: &str) -> Value {
    let url = reqwest::Url::parse(&format!("http://comfy/?{query}")).unwrap();
    let pairs: Vec<(String, String)> = url.query_pairs().into_owned().collect();
    let asked = |key: &str| pairs.iter().find(|(k, _)| k == key).map(|(_, v)| v.clone());
    let bases: Vec<&String> = pairs
        .iter()
        .filter(|(k, _)| k == "base_model")
        .map(|(_, v)| v)
        .collect();
    let search = asked("search").unwrap_or_default().to_lowercase();
    let tags = asked("search_tags").as_deref() == Some("true");
    let found: Vec<Value> = loras
        .iter()
        .filter(|lora| bases.is_empty() || bases.iter().any(|b| lora["base_model"] == b.as_str()))
        .filter(|lora| {
            let mut text = format!("{} {}", lora["file_name"], lora["model_name"]);
            if tags {
                text.push_str(&lora["tags"].to_string());
            }
            let text = text.to_lowercase();
            search.split_whitespace().all(|word| text.contains(word))
        })
        .cloned()
        .collect();
    json!({"items": found, "total": found.len(), "page": 1, "page_size": 100, "total_pages": 1})
}

/// A PNG of 64×48, for its size to be read.
pub(super) fn png_picture() -> Vec<u8> {
    let mut png = std::io::Cursor::new(Vec::new());
    image::RgbaImage::new(64, 48)
        .write_to(&mut png, image::ImageFormat::Png)
        .unwrap();
    png.into_inner()
}

/// A noisy PNG of 1600×900, megabytes as ComfyUI's are.
pub(super) fn large_picture() -> Vec<u8> {
    let mut seed = 9u32;
    let noisy = image::RgbImage::from_fn(1600, 900, |_, _| {
        seed = seed.wrapping_mul(1_103_515_245).wrapping_add(12345);
        let [a, b, c, _] = seed.to_le_bytes();
        image::Rgb([a, b, c])
    });
    let mut png = std::io::Cursor::new(Vec::new());
    noisy.write_to(&mut png, image::ImageFormat::Png).unwrap();
    png.into_inner()
}

impl FakeComfy {
    pub(super) async fn start() -> Self {
        use axum::extract::State;
        use axum::routing::{get, post};
        let comfy = Self::default();
        let app = axum::Router::new()
            .route(
                "/queue",
                get(|State(comfy): State<Self>| async move {
                    let mut state = comfy.state.lock().unwrap();
                    state.asked += 1;
                    let running = if state.busy {
                        json!([[0, "a-prompt", {}, {}, []]])
                    } else {
                        json!([])
                    };
                    // a job taken off the queue is no longer listed
                    let taken_off = |id: &str| {
                        state.deleted.iter().any(|body| {
                            body["delete"].as_array().is_some_and(|ids| ids.iter().any(|d| d == id))
                        })
                    };
                    let pending: Vec<Value> = if state.hold {
                        (1..=state.prompts.len())
                            .map(|n| format!("job-{n}"))
                            .filter(|id| !taken_off(id))
                            .enumerate()
                            .map(|(n, id)| json!([n + 1, id, {}, {}, []]))
                            .collect()
                    } else {
                        Vec::new()
                    };
                    axum::Json(json!({"queue_running": running, "queue_pending": pending}))
                })
                .post(|State(comfy): State<Self>, body: String| async move {
                    let body: Value = serde_json::from_str(&body).unwrap();
                    comfy.state.lock().unwrap().deleted.push(body);
                }),
            )
            .route(
                "/prompt",
                post(|State(comfy): State<Self>, body: String| async move {
                    let mut state = comfy.state.lock().unwrap();
                    state.prompts.push(serde_json::from_str(&body).unwrap());
                    axum::Json(json!({"prompt_id": format!("job-{}", state.prompts.len())}))
                }),
            )
            .route(
                "/history/{id}",
                get(|State(comfy): State<Self>, axum::extract::Path(id): axum::extract::Path<String>| async move {
                    if comfy.state.lock().unwrap().hold {
                        return axum::Json(json!({}));
                    }
                    let images = json!([{"filename": "nektar_00001_.png", "subfolder": "", "type": "output"}]);
                    let mut history = serde_json::Map::new();
                    history.insert(id, json!({"status": {"status_str": "success", "completed": true},
                                              "outputs": {"9": {"images": images}}}));
                    axum::Json(Value::Object(history))
                }),
            )
            .route(
                "/view",
                get(|State(comfy): State<Self>| async move {
                    let large = comfy.state.lock().unwrap().large;
                    if large { large_picture() } else { png_picture() }
                }),
            )
            .route(
                "/upload/image",
                post(|State(comfy): State<Self>, mut form: axum::extract::Multipart| async move {
                    let mut fields = serde_json::Map::new();
                    let (mut name, mut bytes) = (String::new(), Vec::new());
                    while let Some(field) = form.next_field().await.unwrap() {
                        let key = field.name().unwrap_or_default().to_owned();
                        if key == "image" {
                            name = field.file_name().unwrap_or_default().to_owned();
                            bytes = field.bytes().await.unwrap().to_vec();
                        } else {
                            fields.insert(key, json!(field.text().await.unwrap()));
                        }
                    }
                    let answer = json!({"name": name, "subfolder": fields["subfolder"], "type": "input"});
                    comfy.state.lock().unwrap().uploads.push((Value::Object(fields), name, bytes));
                    axum::Json(answer)
                }),
            )
            .route(
                "/ws",
                get(|ws: axum::extract::ws::WebSocketUpgrade, State(comfy): State<Self>| async move {
                    ws.on_upgrade(move |socket| comfy.tell_progress(socket))
                }),
            )
            .route(
                "/interrupt",
                post(|State(comfy): State<Self>, body: String| async move {
                    let body: Value = serde_json::from_str(&body).unwrap();
                    comfy.state.lock().unwrap().interrupted.push(body);
                }),
            )
            .route(
                "/free",
                post(|State(comfy): State<Self>| async move {
                    let mut state = comfy.state.lock().unwrap();
                    state.frees += 1;
                    state.vram = 0;
                }),
            )
            .route(
                "/object_info",
                get(|State(comfy): State<Self>| async move {
                    let mut state = comfy.state.lock().unwrap();
                    state.info_asks += 1;
                    let mut loras: Vec<&str> = COMFY_LORAS.to_vec();
                    loras.extend(state.added_loras.iter().map(String::as_str));
                    axum::Json(json!({
                        "CLIPTextEncode": {"input": {"required": {
                            "text": ["STRING", {"multiline": true}], "clip": ["CLIP"]}}},
                        "SaveImage": {"input": {"required": {"images": ["IMAGE"]}}},
                        "LoadImage": {"input": {"required": {
                            "image": [["example.png"], {"image_upload": true}]}}},
                        "ImageStitch": {"input": {"required": {"image1": ["IMAGE"]},
                                                  "optional": {"image2": ["IMAGE"]}}},
                        "LoraLoader": {"input": {"required": {"lora_name": [loras]}}},
                        "Lora Stacker (LoraManager)": {"input": {"required": {
                            "text": ["AUTOCOMPLETE_TEXT_LORAS", {}]}}},
                    }))
                }),
            )
            .route(
                "/api/lm/loras/list",
                get(|State(comfy): State<Self>, axum::extract::RawQuery(query): axum::extract::RawQuery| async move {
                    let query = query.unwrap_or_default();
                    let mut state = comfy.state.lock().unwrap();
                    state.lora_asks.push(query.clone());
                    match &state.loras {
                        Some(loras) => Ok(axum::Json(lora_manager_page(loras, &query))),
                        None => Err(axum::http::StatusCode::NOT_FOUND),
                    }
                }),
            )
            .route(
                "/system_stats",
                get(|State(comfy): State<Self>| async move {
                    let vram = comfy.state.lock().unwrap().vram;
                    axum::Json(json!({"devices": [{"name": "cuda:0", "torch_vram_total": vram}]}))
                }),
            )
            .with_state(comfy.clone());
        let served = serve(0, app).await.unwrap();
        Self {
            served: Some(served.into()),
            ..comfy
        }
    }

    /// Once `progress` is set and a job is queued: that the job is on node 6, and 3 of its 20
    /// steps are done.
    async fn tell_progress(self, mut socket: axum::extract::ws::WebSocket) {
        use axum::extract::ws::Message;
        let job = loop {
            let jobs = {
                let state = self.state.lock().unwrap();
                state.prompts.len() * usize::from(state.progress)
            };
            if jobs > 0 {
                break format!("job-{jobs}");
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        };
        for message in [
            json!({"type": "executing", "data": {"node": "6", "prompt_id": job}}),
            json!({"type": "progress", "data": {"value": 3, "max": 20, "node": "6", "prompt_id": job}}),
        ] {
            let _ = socket.send(Message::Text(message.to_string().into())).await;
        }
        while let Some(Ok(_)) = socket.recv().await {}
    }

    pub(super) fn set_busy(&self, busy: bool, vram: u64) {
        let mut state = self.state.lock().unwrap();
        state.busy = busy;
        state.vram = vram;
    }

    pub(super) fn frees(&self) -> usize {
        self.state.lock().unwrap().frees
    }

    pub(super) fn url(&self) -> String {
        self.served.as_ref().unwrap().url()
    }

    /// How often it was asked for its queue.
    pub(super) fn asked(&self) -> usize {
        self.state.lock().unwrap().asked
    }
}

/// A nektar with llama.cpp and ComfyUI sharing the GPU, as `sharing` (the config's lines) says.
pub(super) async fn nektar_sharing_the_gpu(sharing: &str) -> (Nektar, FakeLlama, FakeComfy) {
    let comfy = FakeComfy::start().await;
    let config = format!("[llama_server]\ncomfyui = \"{}\"\n{sharing}", comfy.url());
    let (nektar, llama) = nektar_with_llama(Options {
        config_file: Some(Box::leak(config.into_boxed_str())),
        ..Options::default()
    })
    .await;
    (nektar, llama, comfy)
}

/// A workflow with one slot, `prompt`, in API form.
pub(super) fn small_workflow() -> Value {
    json!({
        "6": {"class_type": "CLIPTextEncode", "_meta": {"title": "Positive @prompt"},
              "inputs": {"text": "a cat", "clip": ["4", 1]}},
        "9": {"class_type": "SaveImage", "_meta": {"title": "Save"},
              "inputs": {"filename_prefix": "nektar", "images": ["8", 0]}},
    })
}

/// A nektar whose settings name a stand-in ComfyUI, with a skill that carries a workflow:
/// "Portraits", with portrait.json, whose slot is `prompt`.
pub(super) async fn nektar_with_workflow() -> (Nektar, FakeComfy) {
    nektar_with_workflow_of(small_workflow()).await
}

/// nektar with the stand-in ComfyUI, and the skill Portraits carrying `graph` as portrait.json.
pub(super) async fn nektar_with_workflow_of(graph: Value) -> (Nektar, FakeComfy) {
    nektar_with_workflow_described(graph, "The portrait workflow.").await
}

/// nektar with the stand-in ComfyUI, and the skill Portraits carrying `graph` as portrait.json,
/// which `description` describes.
pub(super) async fn nektar_with_workflow_described(
    graph: Value,
    description: &str,
) -> (Nektar, FakeComfy) {
    let comfy = FakeComfy::start().await;
    let config = format!("[llama_server]\ncomfyui = \"{}\"\n", comfy.url());
    let nektar = nektar_with(Options {
        config_file: Some(Box::leak(config.into_boxed_str())),
        ..Options::default()
    })
    .await;
    let workflow = graph.to_string();
    let hash = upload_file(&nektar, "application/json", workflow.as_bytes()).await;
    let skill = json!({"name": "Portraits", "description": "pictures of people",
        "text": "Write tags.", "updated": 1, "files": [
            {"name": "portrait.json", "hash": hash, "mime": "application/json",
             "description": description}]});
    call(
        &nektar,
        "PUT",
        "/store/skills/portraits",
        Some(skill),
        &PAGE,
    )
    .await;
    (nektar, comfy)
}

/// A workflow with LoraManager's stacker as its slot `loras`, naming `own`, each off.
pub(super) fn lora_workflow(own: &[&str]) -> Value {
    let list: Vec<Value> = own
        .iter()
        .map(|name| {
            json!({"name": name, "strength": 1, "active": false, "expanded": false,
                   "clipStrength": 1, "selected": false, "locked": false})
        })
        .collect();
    let mut graph = small_workflow();
    graph["64"] = json!({"class_type": "Lora Stacker (LoraManager)", "_meta": {"title": "@loras"},
                         "inputs": {"text": "", "loras": {"__value__": list}}});
    graph
}

/// The jobs not over yet, in a conversation.
pub(super) async fn jobs_in(nektar: &Nektar, conversation: &str) -> Vec<Value> {
    let path = format!("/jobs?conversation={conversation}");
    call(nektar, "GET", &path, None, &PAGE)
        .await
        .json()
        .as_array()
        .cloned()
        .unwrap()
}
