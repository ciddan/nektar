//! Trained LoRAs put into ComfyUI, through a stand-in LoraManager that keeps its LoRAs in a
//! folder of the test's own.

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};

use axum::Json;
use axum::extract::{Multipart, Query, State};
use axum::http::StatusCode;
use axum::routing::{get, post};

use super::*;

#[derive(Clone)]
pub struct FakeLoraManager {
    url: String,
    state: Arc<Mutex<Manager>>,
}

#[derive(Default)]
struct Manager {
    roots: Vec<PathBuf>,
    /// what was found, by its path, with what it was said to be
    loras: BTreeMap<String, Value>,
    /// the previews replaced: which LoRA's, and with what
    previews: Vec<(String, Vec<u8>)>,
    /// it answers nothing but where its LoRAs are
    broken: bool,
}

impl Manager {
    fn scan(&mut self) {
        for root in self.roots.clone() {
            self.look_in(&root, &root);
        }
    }

    fn look_in(&mut self, root: &Path, folder: &Path) {
        for entry in fs::read_dir(folder).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                self.look_in(root, &path);
            } else if path.extension().is_some_and(|e| e == "safetensors") {
                let inside = path.parent().unwrap().strip_prefix(root).unwrap();
                let found = json!({
                    "file_name": path.file_stem().unwrap().to_str(), "file_path": path.to_str(),
                    "folder": inside.to_str(), "base_model": "Unknown", "exclude": false,
                });
                let path = path.to_str().unwrap().to_owned();
                self.loras.entry(path).or_insert(found);
            }
        }
    }
}

type Answer = Result<Json<Value>, StatusCode>;

impl FakeLoraManager {
    pub async fn start(roots: &[&Path]) -> Self {
        let state = Manager {
            roots: roots.iter().map(|root| root.to_path_buf()).collect(),
            ..Manager::default()
        };
        let state = Arc::new(Mutex::new(state));
        state.lock().unwrap().scan();
        let app = axum::Router::new()
            .route("/api/lm/loras/roots", get(Self::roots))
            .route("/api/lm/loras/folders", get(Self::folders))
            .route("/api/lm/loras/scan", get(Self::scan))
            .route("/api/lm/loras/list", get(Self::list))
            .route("/api/lm/loras/save-metadata", post(Self::describe))
            .route("/api/lm/loras/replace-preview", post(Self::preview))
            .with_state(state.clone());
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        Self { url, state }
    }

    async fn roots(State(state): State<Arc<Mutex<Manager>>>) -> Json<Value> {
        Json(json!({"success": true, "roots": state.lock().unwrap().roots}))
    }

    async fn folders(State(state): State<Arc<Mutex<Manager>>>) -> Json<Value> {
        let state = state.lock().unwrap();
        let mut folders: Vec<&Value> = state.loras.values().map(|lora| &lora["folder"]).collect();
        folders.dedup();
        Json(json!({"folders": folders}))
    }

    async fn scan(State(state): State<Arc<Mutex<Manager>>>) -> Answer {
        let mut state = state.lock().unwrap();
        if state.broken {
            return Err(StatusCode::INTERNAL_SERVER_ERROR);
        }
        state.scan();
        Ok(Json(json!({"status": "success"})))
    }

    async fn list(
        State(state): State<Arc<Mutex<Manager>>>,
        Query(query): Query<BTreeMap<String, String>>,
    ) -> Json<Value> {
        let state = state.lock().unwrap();
        let search = query.get("search").cloned().unwrap_or_default();
        let named = |lora: &&Value| lora["file_name"].as_str().unwrap().contains(&search);
        let items: Vec<&Value> = state.loras.values().filter(named).collect();
        Json(json!({"items": items, "total": items.len(), "total_pages": 1}))
    }

    async fn describe(State(state): State<Arc<Mutex<Manager>>>, Json(what): Json<Value>) -> Answer {
        let mut state = state.lock().unwrap();
        let path = what["file_path"].as_str().unwrap();
        let lora = state.loras.get_mut(path).ok_or(StatusCode::NOT_FOUND)?;
        for (key, value) in what.as_object().unwrap() {
            lora[key] = value.clone();
        }
        Ok(Json(json!({"success": true})))
    }

    async fn preview(State(state): State<Arc<Mutex<Manager>>>, mut form: Multipart) -> Answer {
        let field = form.next_field().await.unwrap().unwrap();
        assert_eq!(
            field.name(),
            Some("preview_file"),
            "the picture comes first"
        );
        let picture = field.bytes().await.unwrap().to_vec();
        let field = form.next_field().await.unwrap().unwrap();
        assert_eq!(field.name(), Some("model_path"));
        let path = field.text().await.unwrap();
        state.lock().unwrap().previews.push((path, picture));
        Ok(Json(json!({"success": true})))
    }

    fn lora(&self, path: &Path) -> Value {
        self.state.lock().unwrap().loras[path.to_str().unwrap()].clone()
    }
}

/// Nektar with that LoraManager and a sandbox, and mira trained, all of it here.
pub async fn with_mira(dir: &Path, manager: &FakeLoraManager) -> (Nektar, FakeRunPod, Value) {
    let runpod = FakeRunPod::start(0).await.unwrap();
    let config = format!("[llama_server]\ncomfyui = \"{}\"\n", manager.url);
    let nektar = nektar_with(Options {
        podman: Some(fake_podman(dir)),
        runpod_url: Some(runpod.url()),
        config_file: Some(Box::leak(config.into_boxed_str())),
        ..Options::default()
    })
    .await;
    fs::write(dir.join("podman/image"), "").unwrap();
    let on = json!({"advancedTools": true});
    call(&nektar, "PUT", "/store/settings", Some(on), &PAGE).await;
    let settings = json!({"template": RUNPOD_TEMPLATE, "key": RUNPOD_KEY,
                          "lora_folder": "krea 2/characters"});
    let saved = call(&nektar, "POST", "/runpod/settings", Some(settings), &CHANGE).await;
    assert_eq!(saved.status, 200, "{}", saved.text());
    training_at(&nektar, &runpod, 300).await;
    runpod.set_job("mira", |job| job.status = "completed".to_owned());
    let mira = all_here(&nektar, "mira").await;
    (nektar, runpod, mira)
}

async fn save(nektar: &Nektar, training: &Value, how: Value) -> Reply {
    let path = format!("/trainings/{}/comfyui", training["id"].as_str().unwrap());
    call(nektar, "POST", &path, Some(how), &CHANGE).await
}

fn of_step<'a>(files: &'a [Value], kind: &str, step: u64) -> &'a Value {
    let is = |file: &&Value| file["kind"] == kind && file["step"] == step;
    files.iter().find(is).unwrap()
}

fn names_in(folder: &Path) -> Vec<String> {
    let names = fs::read_dir(folder).unwrap();
    let mut names: Vec<String> = names
        .map(|entry| entry.unwrap().file_name().into_string().unwrap())
        .collect();
    names.sort();
    names
}

#[tokio::test]
async fn a_checkpoint_is_put_into_comfyui_with_its_preview_and_what_it_is() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("loras");
    fs::create_dir_all(root.join("krea 2")).unwrap();
    fs::write(root.join("krea 2/nova.safetensors"), "another").unwrap();
    let manager = FakeLoraManager::start(&[&root]).await;
    let (nektar, _runpod, mira) = with_mira(dir.path(), &manager).await;

    let places = call(&nektar, "GET", "/trainings/comfyui", None, &PAGE).await;
    assert_eq!(
        places.json(),
        json!({"roots": [root], "folders": ["krea 2"], "folder": "krea 2/characters",
               "problem": null})
    );
    let files = files_of(&nektar, &mira).await;
    let (lora, sample) = (of_step(&files, "lora", 750), of_step(&files, "sample", 750));
    let how = json!({
        "run": 1, "name": lora["name"], "as": "mira v1", "root": root,
        "folder": "krea 2/characters", "preview": {"run": 1, "name": sample["name"]},
    });
    let saved = save(&nektar, &mira, how.clone()).await;
    assert_eq!(saved.status, 200, "{}", saved.text());
    let folder = root.join("krea 2/characters");
    let path = folder.join("mira v1.safetensors");
    let saved = saved.json();
    assert_eq!(saved["notice"], Value::Null);
    let listed = saved["files"].as_array().unwrap();
    assert_eq!(of_step(listed, "lora", 750)["comfy"], json!(path));
    assert_eq!(of_step(listed, "lora", 1000)["comfy"], Value::Null);
    assert_eq!(names_in(&folder), ["mira v1.jpg", "mira v1.safetensors"]);
    let size = fs::metadata(&path).unwrap().len();
    assert_eq!(json!(size), lora["size"]);
    let known = manager.lora(&path);
    assert_eq!(known["base_model"], "Krea 2");
    assert_eq!(known["civitai"]["trainedWords"], json!(["mira"]));
    assert_eq!(
        known["notes"],
        "Trained with Nektar: mira, step 750 of 1000."
    );

    // its name is taken now
    let again = save(&nektar, &mira, how).await;
    assert_eq!(again.status, 409);
    assert!(
        again.text().contains("already has mira v1.safetensors"),
        "{}",
        again.text()
    );
    // but not in another folder, where the user is told of it
    let elsewhere =
        json!({"run": 1, "name": lora["name"], "as": "nova", "folder": "", "preview": null});
    let elsewhere = save(&nektar, &mira, elsewhere).await.json();
    assert!(
        elsewhere["notice"]
            .as_str()
            .unwrap()
            .contains("krea 2/nova.safetensors"),
        "{elsewhere}"
    );
    assert_eq!(names_in(&root), ["krea 2", "nova.safetensors"]);

    // another preview, of the one saved last
    let other = of_step(&files, "sample", 250);
    let body =
        json!({"run": 1, "name": lora["name"], "preview": {"run": 1, "name": other["name"]}});
    let path = format!(
        "/trainings/{}/comfyui/preview",
        mira["id"].as_str().unwrap()
    );
    let changed = call(&nektar, "POST", &path, Some(body), &CHANGE).await;
    assert_eq!(changed.status, 200, "{}", changed.text());
    let (of, picture) = manager.state.lock().unwrap().previews.remove(0);
    assert_eq!(of, root.join("nova.safetensors").to_str().unwrap());
    assert_eq!(json!(picture.len()), other["size"]);

    // gone from ComfyUI, it can be saved anew
    fs::remove_file(root.join("nova.safetensors")).unwrap();
    let files = files_of(&nektar, &mira).await;
    assert_eq!(of_step(&files, "lora", 750)["comfy"], Value::Null);
}

#[tokio::test]
async fn what_cannot_go_into_comfyui_says_why_and_leaves_nothing_there() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("loras");
    fs::create_dir_all(&root).unwrap();
    let outside = dir.path().join("outside");
    fs::create_dir_all(&outside).unwrap();
    std::os::unix::fs::symlink(&outside, root.join("link")).unwrap();
    let manager = FakeLoraManager::start(&[&root]).await;
    let (nektar, _runpod, mira) = with_mira(dir.path(), &manager).await;
    let files = files_of(&nektar, &mira).await;
    let lora = of_step(&files, "lora", 250);
    let asked = |change: Value| {
        let mut how = json!({"run": 1, "name": lora["name"], "as": "mira", "root": null,
                             "folder": "", "preview": null});
        for (key, value) in change.as_object().unwrap() {
            how[key] = value.clone();
        }
        how
    };
    for (change, why) in [
        (json!({"as": "../mira"}), "can't be a LoRA's name"),
        (json!({"as": ""}), "can't be a LoRA's name"),
        (json!({"as": ".mira"}), "can't be a LoRA's name"),
        (
            json!({"folder": "../outside"}),
            "can't be a folder of LoRAs",
        ),
        (json!({"folder": "/tmp"}), "can't be a folder of LoRAs"),
        (json!({"folder": "a/./b"}), "can't be a folder of LoRAs"),
        (
            json!({"folder": "link/new"}),
            "leads out of ComfyUI's LoRAs",
        ),
        (json!({"root": outside}), "has no such folder"),
        (json!({"name": "optimizer.pt"}), "no such LoRA"),
        (
            json!({"preview": {"run": 1, "name": lora["name"]}}),
            "no such sample",
        ),
    ] {
        let refused = save(&nektar, &mira, asked(change.clone())).await;
        assert_eq!(refused.status, 409, "{change}");
        assert!(refused.text().contains(why), "{change}: {}", refused.text());
    }
    assert_eq!(names_in(&root), ["link"]);
    assert!(names_in(&outside).is_empty());

    // LoraManager fails once it is there: it is said, and the LoRA stays
    manager.state.lock().unwrap().broken = true;
    let saved = save(&nektar, &mira, asked(json!({}))).await;
    assert_eq!(saved.status, 200, "{}", saved.text());
    let notice = saved.json()["notice"].as_str().unwrap().to_owned();
    assert!(
        notice.starts_with("The LoRA is in its folder, but"),
        "{notice}"
    );
    assert_eq!(names_in(&root), ["link", "mira.safetensors"]);

    // a ComfyUI on another machine
    manager.state.lock().unwrap().roots = vec![PathBuf::from("/nowhere/loras")];
    let places = call(&nektar, "GET", "/trainings/comfyui", None, &PAGE)
        .await
        .json();
    let problem = places["problem"].as_str().unwrap();
    assert!(
        problem.contains("isn't on the machine Nektar runs on"),
        "{problem}"
    );
    let refused = save(&nektar, &mira, asked(json!({"as": "mira2"}))).await;
    assert_eq!(refused.status, 409);
}

#[tokio::test]
async fn the_model_saves_a_lora_when_asked_in_a_folder_there_is() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("loras");
    fs::create_dir_all(root.join("krea 2")).unwrap();
    fs::write(root.join("krea 2/nova.safetensors"), "another").unwrap();
    let manager = FakeLoraManager::start(&[&root]).await;
    let (nektar, _runpod, _mira) = with_mira(dir.path(), &manager).await;
    for args in [
        json!({"name": "mira"}),
        json!({"name": "mira", "step": 750, "folder": "krea2"}),
        json!({"name": "mira", "step": 750, "preview": 9}),
        json!({"name": "Mira", "step": 750, "preview": 2}),
    ] {
        nektar.flm.call_tool("save_lora", args);
    }
    let start = turn_request(
        "chat",
        question("q", None, "Save step 750 of mira"),
        "r",
        json!({"model": "qwen3:0.6b"}),
    );
    whole_turn(&nektar, start).await;
    let told = tool_answers(&nektar);
    let [which, folder, preview, saved] = &told[..] else {
        panic!("{told:?}");
    };
    assert!(which.contains("there are 250, 500, 750, 1000"), "{which}");
    assert!(
        folder.contains("no folder krea2") && folder.contains("krea 2"),
        "{folder}"
    );
    assert!(preview.contains("it has 4 samples"), "{preview}");
    assert_eq!(
        saved,
        "The checkpoint of step 750 is in the folder krea 2/characters of ComfyUI's LoRAs now, as mira."
    );
    // the folder in Settings is made
    let folder = root.join("krea 2/characters");
    assert_eq!(names_in(&folder), ["mira.jpg", "mira.safetensors"]);
    let reply = finished_reply(&nektar, "chat", "r").await;
    let step = &reply["steps"][3];
    assert_eq!(
        (&step["action"], &step["name"]),
        (&json!("save"), &json!("mira"))
    );
    assert_eq!(
        step["lora"],
        json!({"step": 750, "as": "mira", "folder": "krea 2/characters", "preview": 2})
    );

    // and the next turn's model still knows
    let start = turn_request(
        "chat",
        question("q2", Some("r"), "Thanks"),
        "r2",
        json!({"model": "qwen3:0.6b"}),
    );
    whole_turn(&nektar, start).await;
    let sent = last_with_tools(&nektar)["messages"].to_string();
    assert!(
        sent.contains("The checkpoint of step 750 is in the folder"),
        "{sent}"
    );
}
