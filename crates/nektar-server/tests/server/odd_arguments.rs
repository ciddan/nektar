//! What each tool makes of its arguments, those a model gets wrong among them: a field that is
//! missing, or of another type than it should be, one no tool has, none at all. No tool is
//! stricter than it was, nor told otherwise: `odd_arguments.txt` has what the model is told of
//! each call, and the step the reply shows for it (written anew with `NEKTAR_WRITE_ARGUMENTS=1`,
//! which only a change to what the model is told calls for).

use std::sync::atomic::{AtomicUsize, Ordering};

use super::*;

const KEPT: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/tests/server/odd_arguments.txt"
);

/// A model that reads pictures, so that it may look at one.
pub(super) const MODEL: &str = "qwen3.6-hauhau:35b-a3b";

/// How many of the tools are tried at once.
const THREADS: usize = 4;

/// The tools, by the server each needs.
const TOOLS: [&str; 24] = [
    "run",
    "install_packages",
    "clone_repo",
    "train_loras",
    "training_samples",
    "save_lora",
    "download_file",
    "view_image",
    "generate_image",
    "search",
    "open",
    "show_map",
    "use_skill",
    "read_skill_file",
    "find_documents",
    "read_document",
    "propose_document",
    "find_loras",
    "comfy_nodes",
    "training_status",
    "stop_training",
    "save_memory",
    "read_memory",
    "forget_memory",
];

/// What a model may write in place of what a field takes.
fn odd_values() -> Vec<Value> {
    vec![
        json!(null),
        json!("  "),
        json!("2"),
        json!("true"),
        json!(2),
        json!(-1),
        json!(2.5),
        json!(true),
        json!(["nowhere"]),
        json!({"nowhere": 1}),
    ]
}

/// A tool to try: its arguments as they should be, then others to try besides the odd ones made
/// of those.
pub(super) struct Tried {
    pub(super) before: Vec<(&'static str, Value)>,
    pub(super) good: Value,
    others: Vec<Value>,
}

/// What a server has that a tool needs, kept for as long as it is asked.
pub(super) struct Served {
    pub(super) nektar: Nektar,
    host: Option<GitHost>,
    _registry: Option<Registry>,
    _runpod: Option<FakeRunPod>,
    _others: Vec<Box<dyn std::any::Any>>,
    /// the files a question comes with
    pub(super) files: Value,
    files_port: u16,
    loras: Option<PathBuf>,
}

pub(super) async fn set(nektar: &Nektar, settings: Value) {
    let saved = call(nektar, "PATCH", "/store/settings", Some(settings), &PAGE).await;
    assert_eq!(saved.status, 204, "{}", saved.text());
}

/// A server that has all a tool may need: every stand-in there is, but for those that take a
/// while and only `tool` needs.
pub(super) async fn served(dir: &Path, tool: &str) -> Served {
    let trains = ["training_samples", "training_status", "stop_training"].contains(&tool);
    let (searx, searches, _searches) = fake_searx().await;
    let pictures: SocketAddr = searx.trim_start_matches("http://").parse().unwrap();
    let (files, downloads) = fake_files().await;
    let (places, _asked, maps) = fake_places().await;
    let comfy = FakeComfy::start().await;
    comfy.state.lock().unwrap().loras = Some(lora_manager_list());
    let config = format!("[llama_server]\ncomfyui = \"{}\"\n", comfy.url());
    let runpod = FakeRunPod::start(0).await.unwrap();
    let host = (tool == "clone_repo").then(|| GitHost::start(dir));
    let registry = (tool == "install_packages").then(Registry::start);
    let site = format!("http://places.test:{}", places.port());
    let nektar = nektar_with(Options {
        searx: Some(searx),
        config_file: Some(Box::leak(config.into_boxed_str())),
        podman: Some(fake_podman(dir)),
        runpod_url: Some(runpod.url()),
        git_ca: host.as_ref().map(|host| host.ca.clone()),
        registries: registry.as_ref().map(Registry::registries),
        registry_ca: registry.as_ref().map(Registry::ca),
        web_resolve: vec![
            ("pics.test".to_owned(), pictures),
            ("files.test".to_owned(), files),
            ("places.test".to_owned(), places),
        ],
        map_services: Some(nektar_server::MapServices {
            nominatim: format!("{site}/nominatim"),
            photon: format!("{site}/photon"),
            wikipedia: format!("{site}/wiki/{{lang}}"),
            nominatim_every: Duration::ZERO,
        }),
        ..Options::default()
    })
    .await;
    fs::write(dir.join("podman/image"), "").unwrap();
    let own = host.as_ref().map(|h| format!("127.0.0.1:{}", h.port));
    set(
        &nektar,
        json!({"advancedTools": true, "gitHosts": own.into_iter().collect::<Vec<_>>()}),
    )
    .await;
    if let Some(host) = &host {
        host.commit("tools", &[("README.md", b"Tools.")]);
        host.branch("tools", "next", &[("docs/x.md", b"Next.")]);
    }
    let rents = json!({"template": RUNPOD_TEMPLATE, "key": RUNPOD_KEY});
    let saved = call(&nektar, "POST", "/runpod/settings", Some(rents), &CHANGE).await;
    assert_eq!(saved.status, 200, "{}", saved.text());
    if trains {
        training_at(&nektar, &runpod, 600).await;
        training_when(&nektar, "mira", "fetched", |t| {
            t["samples"] == 12 && t["loras"] == 2
        })
        .await;
    }

    let photo = upload_file(&nektar, "image/png", &png_picture()).await;
    let zip = upload_file(&nektar, "application/zip", &training_zip("nova", &[])).await;
    let files_with = json!([
        {"name": "photo.png", "hash": photo, "mime": "image/png", "size": 9},
        {"name": "nova.zip", "hash": zip, "mime": "application/zip", "size": 9},
    ]);
    stored(&nektar).await;
    Served {
        nektar,
        host,
        _registry: registry,
        _runpod: Some(runpod),
        _others: vec![Box::new([searches, downloads, maps]), Box::new(comfy)],
        files: files_with,
        files_port: files.port(),
        loras: None,
    }
}

/// The skills, documents and memories the tools are asked for.
async fn stored(nektar: &Nektar) {
    let notes = upload_file(nektar, "text/plain", b"One.\nTwo.\nThree.").await;
    let graph = lora_workflow(&["FieldHush_SoloLoRA_Kr2v1"]).to_string();
    let graph = upload_file(nektar, "application/json", graph.as_bytes()).await;
    let portraits = json!({"name": "Portraits", "description": "people", "text": "Write tags.",
        "updated": 1, "files": [
            {"name": "portrait.json", "hash": graph, "mime": "application/json",
             "description": "A portrait."},
            {"name": "notes.txt", "hash": notes, "mime": "text/plain",
             "description": "The notes."}]});
    save_skill(nektar, "portraits", portraits).await;
    let recipes = json!({"name": "Recipes", "description": "cooking", "text": "It has steps.",
                         "updated": 1, "document_type": "recipe"});
    save_skill(nektar, "recipes", recipes).await;
    let quiche = json!({"document_type": "recipe", "topic": "Quiche", "aliases": ["Tart"],
                        "updated": 1, "document": {"serves": 4, "steps": ["mix", "bake"]}});
    save_document(nektar, "quiche", quiche).await;
    let look = json!({"document_type": "look", "topic": "Noir", "updated": 1,
                      "document": {"light": "low"}});
    save_document(nektar, "noir", look).await;
    for line in ["Drinks tea", "Has two cats"] {
        let memory = json!({"line": line, "details": format!("More of: {line}.")});
        let added = call(nektar, "POST", "/store/memories", Some(memory), &PAGE).await;
        assert_eq!(added.status, 200, "{}", added.text());
    }
}

/// The server of the tool that saves LoRAs, which needs one that has them, trained.
async fn saving(dir: &Path) -> Served {
    let root = dir.join("loras");
    fs::create_dir_all(&root).unwrap();
    let manager = save_lora::FakeLoraManager::start(&[&root]).await;
    let (nektar, runpod, _mira) = save_lora::with_mira(dir, &manager).await;
    Served {
        nektar,
        host: None,
        _registry: None,
        _runpod: Some(runpod),
        _others: vec![Box::new(manager)],
        files: json!([]),
        files_port: 0,
        loras: Some(root),
    }
}

/// How each tool is tried, its arguments as they should be first.
pub(super) fn tried(tool: &str, served: &Served) -> Tried {
    let skill = |name: &str| ("use_skill", json!({"name": name}));
    let file = |path: &str| format!("http://files.test:{}/{path}", served.files_port);
    let repo = |name: &str| served.host.as_ref().map(|host| host.url(name));
    let mut before = Vec::new();
    let mut others = Vec::new();
    let good = match tool {
        "search" => {
            others.extend([
                json!({"q": "many"}),
                json!({"query": " many ", "q": "gallery"}),
                json!({"query": 2, "q": "many"}),
                json!({"query": "many", "page": "2"}),
                json!({"query": "many", "page": " 2 "}),
                json!({"query": "many", "page": "2.0"}),
                json!({"query": "many", "page": 2.0}),
                json!({"query": "many", "engine": " brave "}),
                json!({"query": "many", "engine": "yahoo"}),
                json!({"query": "gallery", "kind": "images"}),
                json!({"query": "gallery", "kind": "images", "count": 2}),
                json!({"query": "gallery", "kind": "images", "count": "2"}),
                json!({"query": "gallery", "kind": "images", "count": 0}),
                json!({"query": "gallery", "kind": "images", "count": -2}),
                json!({"query": "gallery", "kind": "images", "count": 2.5}),
                json!({"query": "gallery", "kind": "images", "count": [2]}),
                json!({"query": "gallery", "kind": "Images"}),
                json!({"query": "gallery", "kind": " images"}),
                json!({"query": "", "kind": "images"}),
            ]);
            json!({"query": "many", "kind": "web", "engine": "bing", "page": 1, "count": 3})
        }
        "open" => {
            others.push(json!({"url": format!(" {} ", file("data/towns.csv"))}));
            json!({"url": file("data/towns.csv")})
        }
        "show_map" => {
            let places = [
                json!("Kalmar"),
                json!(" Kalmar "),
                json!({"name": "Kalmar"}),
                json!([{"name": "Kalmar slott", "label": "The castle"}]),
                json!([{"query": "Kalmar slott"}]),
                json!([{"name": 2, "query": "Kalmar"}]),
                json!([{"name": "Kalmar", "label": 2}]),
                json!([{"lat": 56.6, "lon": 16.3, "label": "Here"}]),
                json!([{"lat": "56.6", "lon": " 16.3 "}]),
                json!([{"lat": 56, "lon": 16}]),
                json!([{"lat": 56.6}]),
                json!([{"lat": 156.6, "lon": 16.3}]),
                json!([{"lat": "north", "lon": 16.3}]),
                json!([{"name": "Kalmar", "lat": 56.6, "lon": 16.3}]),
                json!([2, null, "Kalmar", ["Kalmar"]]),
            ];
            others.extend(places.map(|places| json!({"places": places})));
            others.extend([
                json!({"place": "Kalmar"}),
                json!({"places": ["Kalmar"], "language": "sv"}),
                json!({"places": ["Kalmar"], "language": " SV "}),
                json!({"places": ["Kalmar"], "zoom": "12"}),
                json!({"places": ["Kalmar"], "zoom": 40}),
            ]);
            json!({"places": ["Kalmar", {"name": "Kalmar slott", "label": "The castle"}],
                   "language": "en", "zoom": 12})
        }
        "use_skill" => {
            others.push(json!({"name": " portraits "}));
            json!({"name": "Recipes"})
        }
        "read_skill_file" => {
            before.push(skill("Portraits"));
            others.push(json!({"skill": " portraits ", "file": " notes.txt "}));
            others.push(json!({"skill": "Recipes", "file": "notes.txt"}));
            json!({"skill": "Portraits", "file": "notes.txt"})
        }
        "find_documents" => json!({"query": "quiche", "document_type": "recipe"}),
        "read_document" => {
            let quiche =
                |more: Value| with(json!({"document_type": "recipe", "topic": "Quiche"}), more);
            others.extend([
                quiche(json!({})),
                quiche(json!({"topic": " tart "})),
                quiche(json!({"document_type": " Recipe "})),
                quiche(json!({"path": "$"})),
                quiche(json!({"path": " $.steps "})),
                quiche(json!({"start": 5})),
                quiche(json!({"start": "5"})),
                quiche(json!({"start": 5.0})),
                quiche(json!({"start": 5000})),
            ]);
            json!({"document_type": "recipe", "topic": "Quiche", "path": "$.steps", "start": 2})
        }
        "propose_document" => {
            before.push(skill("Recipes"));
            let whole = |more: Value| {
                with(
                    json!({"document_type": "recipe", "topic": "Quiche", "why": "you said so"}),
                    more,
                )
            };
            others.extend([
                whole(json!({})),
                whole(json!({"document": {"serves": 6}})),
                whole(json!({"document": "{\"serves\": 6}"})),
                whole(json!({"document": {"serves": 6}, "topic": " Pie "})),
                whole(json!({"changes": {"path": "$.serves", "value": 6}})),
                whole(json!({"changes": [{"path": "$.serves"}]})),
                whole(json!({"changes": [{"value": 6}]})),
                whole(json!({"changes": [{"path": 2, "value": 6}]})),
                whole(json!({"changes": [{"path": " $.serves ", "value": null}]})),
                whole(json!({"changes": [{"path": "$.serves", "remove": true}]})),
                whole(json!({"changes": [{"path": "$.serves", "remove": "true"}]})),
                whole(json!({"changes": [{"path": "$.serves", "remove": false}]})),
                whole(json!({"changes": [2, "x"]})),
                whole(json!({"changes": [{"path": "$.serves", "value": 6}],
                             "document": {"serves": 7}})),
                whole(json!({"files": [{"path": "/work/in/photo.png"}]})),
                whole(
                    json!({"files": [{"path": "/work/in/photo.png", "name": "a.png",
                                        "description": "A photo"}]}),
                ),
                whole(json!({"files": [{"path": "/work/in/photo.png", "name": 2,
                                        "description": 2}]})),
                whole(json!({"files": [{"name": "a.png", "remove": true}]})),
                whole(json!({"files": [{"name": "a.png", "remove": "true"}]})),
                whole(json!({"files": [{"path": 2}]})),
                whole(json!({"files": {"path": "/work/in/photo.png"}})),
                // what a model fills in of a file it has none of, and a picture it only plans
                whole(json!({"document": {"serves": 6}, "files": [
                    {"path": "", "name": "", "description": "", "remove": false}]})),
                whole(json!({"document": {"serves": 6}, "files": [
                    {"name": "crust.png", "description": "The crust"}]})),
                whole(json!({"document": {"serves": 6}, "files": [{"description": "The crust"}]})),
                whole(json!({"files": [{"remove": true}]})),
            ]);
            whole(json!({"changes": [{"path": "$.serves", "value": 6}], "files": []}))
        }
        "generate_image" => {
            before.push(skill("Portraits"));
            let made =
                |more: Value| with(json!({"skill": "Portraits", "file": "portrait.json"}), more);
            others.extend([
                made(json!({})),
                made(json!({"slots": "{\"prompt\": \"a fox\"}"})),
                made(json!({"slots": {"prompt": 2}})),
                made(json!({"slots": {"nowhere": "a fox"}})),
                made(json!({"slots": {"loras": "jenny"}})),
                made(json!({"skill": " portraits ", "file": " portrait.json "})),
            ]);
            json!({"skill": "Portraits", "file": "portrait.json", "slots": {"prompt": "a fox"},
                   "wait": true})
        }
        "find_loras" => {
            before.push(skill("Portraits"));
            json!({"skill": "Portraits", "file": "portrait.json", "query": "jenny",
                   "names_only": true})
        }
        "comfy_nodes" => {
            others.push(json!({"node": "LoadImage"}));
            others.push(json!({"node": " LoadImage "}));
            others.push(json!({"search": "image"}));
            json!({"node": "SaveImage", "search": "image"})
        }
        "run" => {
            // what it leaves is there for the next run, unless that is a fresh one
            before.push(("run", json!({"language": "python", "code": "kept = 1"})));
            let shells = ["bash", " sh ", "shell"].map(|language| (language, "echo 1"));
            // code that says nothing, as what runs it differs between machines
            let others_have = ["python3", "py", "node", "nodejs", "js", "Python"];
            let others_have = others_have.map(|language| (language, "1"));
            others.extend(
                (shells.into_iter().chain(others_have))
                    .map(|(language, code)| json!({"language": language, "code": code})),
            );
            json!({"language": "python", "code": "print('kept' in globals())", "fresh": true})
        }
        "clone_repo" => {
            others.push(json!({"url": format!(" {} ", repo("tools").unwrap())}));
            others.push(json!({"url": repo("tools"), "ref": " next "}));
            json!({"url": repo("tools"), "ref": "next"})
        }
        "install_packages" => {
            let hello = json!("nektar-hello==1.0");
            others.extend([
                json!({"packages": hello, "language": "python"}),
                json!({"packages": "nektar-hello==1.0, nektar-hello", "language": "python"}),
                json!({"packages": [hello, 2, null, " "], "language": "python"}),
                json!({"packages": [hello], "language": "python3"}),
                json!({"packages": [hello], "language": " pip "}),
                json!({"packages": [hello], "language": "Python"}),
                json!({"packages": [hello]}),
                json!({"manifest": "/work/in/nowhere.toml"}),
                json!({"manifest": " ", "packages": [hello], "language": "python"}),
            ]);
            json!({"packages": [hello], "language": "python"})
        }
        "download_file" => {
            others.push(json!({"url": format!(" {} ", file("data/towns.csv"))}));
            others.push(json!({"url": file("data/towns.csv"), "name": " a.csv "}));
            others.push(json!({"url": "ftp://files.test/a"}));
            json!({"url": file("data/towns.csv"), "name": "towns.csv"})
        }
        "view_image" => {
            others.extend([
                json!({"path": " /work/in/photo.png "}),
                json!({"path": "photo.png"}),
                json!({"picture": "nowhere", "path": "/work/in/photo.png"}),
                json!({"picture": " ", "path": "/work/in/photo.png"}),
            ]);
            json!({"path": "/work/in/photo.png"})
        }
        "train_loras" => {
            let job = |more: Value| with(json!({"dataset": "/work/in/nova.zip"}), more);
            let jobs = [
                json!([job(json!({"name": 2}))]),
                json!([job(json!({"name": " "}))]),
                json!([job(json!({"overrides": {"train.steps": 500}}))]),
                json!([job(json!({"overrides": "{\"train.steps\": 500}"}))]),
                json!([job(json!({"overrides": "500"}))]),
                json!([job(json!({"overrides": ""}))]),
                json!([job(json!({"overrides": [500]}))]),
                json!([job(json!({"keep_optimizer": "true"}))]),
                json!([job(json!({"keep_optimizer": true}))]),
                json!([{"dataset": 2}]),
                json!([{"dataset": " /work/in/nova.zip "}]),
                json!(["/work/in/nova.zip"]),
                job(json!({})),
                json!("/work/in/nova.zip"),
            ];
            others.extend(jobs.map(|jobs| json!({"jobs": jobs})));
            let overrides = [
                json!("{\"train.steps\": 500}"),
                json!("null"),
                json!("{\"train.steps\": \"many\"}"),
            ];
            others.extend(overrides.map(|all| json!({"jobs": [job(json!({}))], "overrides": all})));
            json!({"jobs": [job(json!({"name": "nova"}))], "overrides": {"train.steps": 750},
                   "gpu": "NVIDIA RTX PRO 6000 Blackwell Server Edition"})
        }
        "training_status" => {
            others.push(json!({"name": " Mira "}));
            json!({"name": "mira"})
        }
        "stop_training" => json!({"name": "nova", "pod": false}),
        "training_samples" => {
            others.extend([
                json!({"name": " Mira ", "steps": 500, "prompt": 2}),
                json!({"steps": [0, 500], "prompt": 2}),
                json!({"steps": ["500"], "prompt": 2}),
                json!({"steps": "500", "prompt": 2}),
                json!({"steps": 500, "prompt": "2"}),
                json!({"steps": [500, null]}),
                json!({"steps": []}),
                json!({"steps": ""}),
                json!({"steps": 0}),
                json!({"steps": 500, "prompt": 9}),
            ]);
            json!({"name": "mira", "steps": [250], "prompt": 1})
        }
        "save_lora" => {
            others.push(json!({"name": "mira", "step": 500, "preview": 0}));
            others.push(json!({"name": "mira", "step": 500, "as": "", "folder": "nowhere"}));
            json!({"name": "mira", "step": 500, "as": "mira v1", "folder": "", "preview": 2})
        }
        "save_memory" => {
            others.extend([
                json!({"line": "Drinks tea"}),
                json!({"line": "Drinks tea", "new": "true"}),
                json!({"line": "Drinks tea", "new": true}),
                json!({"line": "Drinks tea daily", "id": "m1"}),
                json!({"line": "Drinks tea daily", "id": " M1 "}),
                json!({"line": "Drinks tea daily", "id": 1}),
                json!({"line": "Drinks tea daily", "id": "1", "details": null}),
                json!({"line": "Drinks tea daily", "id": "1", "details": ""}),
                json!({"line": "Drinks tea daily", "id": "m99"}),
                json!({"line": "Drinks tea daily", "id": ""}),
            ]);
            json!({"line": "Likes the sea", "details": "Since a child.", "id": "m2",
                   "new": false, "everywhere": true})
        }
        "read_memory" => {
            others.extend([
                json!({"id": " M1 "}),
                json!({"id": 1}),
                json!({"id": "1"}),
                json!({"id": "m99"}),
                json!({"query": "tea"}),
                json!({"query": " tea "}),
                json!({"id": "nowhere", "query": "tea"}),
            ]);
            json!({"id": "m1", "query": "cats"})
        }
        "forget_memory" => {
            others.push(json!({"id": 1}));
            json!({"id": "m2"})
        }
        _ => unreachable!("{tool}"),
    };
    Tried {
        before,
        good,
        others,
    }
}

/// Every way `tool` is called, as its arguments are written.
fn calls(tool: &str, tried: &Tried) -> Vec<String> {
    let good = tried.good.as_object().unwrap();
    // the good one last: some tools change what the next is told
    let mut all: Vec<String> = ["", "null", "{}"].map(str::to_owned).to_vec();
    for field in good.keys() {
        let mut without = good.clone();
        without.shift_remove(field);
        all.push(Value::Object(without).to_string());
        for odd in odd_values() {
            let mut call = good.clone();
            // Python says what is wrong with it in words that differ between its versions
            if tool == "run" && field == "code" && odd == "true" {
                continue;
            }
            call[field] = odd;
            all.push(Value::Object(call).to_string());
        }
    }
    all.extend(tried.others.iter().map(Value::to_string));
    let mut more = good.clone();
    more.insert("nowhere".to_owned(), json!(["what"]));
    all.push(Value::Object(more).to_string());
    all.push(tried.good.to_string());
    all
}

/// `text` with `by` for what stands between each `before` and the first of `after` then.
fn between(text: &mut String, before: &str, after: &[&str], by: &str) {
    let mut from = 0;
    while let Some(at) = text[from..].find(before) {
        let at = from + at + before.len();
        let found = after.iter().filter_map(|after| text[at..].find(after));
        let end = found.min().unwrap();
        text.replace_range(at..at + end, by);
        from = at;
    }
}

/// `text` without what differs from one run of the test to the next: the ports of the stand-ins,
/// the test's folder, long ids, and times.
fn steady(text: &str, dir: &str) -> String {
    let mut out = String::new();
    let own = format!("nektar-sandbox-{}", std::process::id());
    let mut text = text.replace(dir, "(dir)").replace(&own, "nektar-sandbox");
    // which Python uv found, as it says before what went wrong
    while let Some(at) = text.find("Using CPython") {
        let end = text[at..].find("error:").unwrap();
        text.replace_range(at..at + end, "");
    }
    // what a rented pod has cost and how long its cap leaves it: a cent more and a tenth of an
    // hour less within seconds of its start, so on a slow machine within the test
    between(&mut text, "It cost $", &[" so far"], "(cost)");
    between(&mut text, "it ends in ", &[" minute", " hour"], "(time)");
    let mut rest = &*text;
    while let Some(first) = rest.chars().next() {
        let hex = rest.find(|c: char| !c.is_ascii_hexdigit() || c.is_uppercase());
        let hex = hex.unwrap_or(rest.len());
        let digits = rest
            .find(|c: char| !c.is_ascii_digit())
            .unwrap_or(rest.len());
        let port = out.ends_with("127.0.0.1:") || out.ends_with(".test:");
        let random = ["\"proposal\":\"", "\"change\":\""];
        let random = random.iter().any(|field| out.ends_with(field));
        let (written, length) = match () {
            () if port && digits > 0 => ("(port)", digits),
            // of a repository, with the files git makes for itself
            () if out.ends_with("\"size\":") && digits > 0 => ("(size)", digits),
            () if out.ends_with("\"seconds\":") => ("(time)", rest.find([',', '}']).unwrap()),
            () if random && !rest.starts_with('"') => ("(id)", rest.find('"').unwrap()),
            () if hex >= 16 => ("(id)", hex),
            () if digits >= 12 => ("(time)", digits),
            () if hex.max(digits) > 0 => (&rest[..hex.max(digits)], hex.max(digits)),
            () => (&rest[..first.len_utf8()], first.len_utf8()),
        };
        out.push_str(written);
        rest = &rest[length..];
    }
    out
}

/// The reply `id` of the conversation of its name, once the pictures it left to be made are.
async fn once_made(nektar: &Nektar, id: &str) -> Value {
    let made = |reply: &Value| {
        let pictures = steps_of(reply, "image");
        pictures.iter().all(|s| s["state"] != "run")
    };
    let reply = once_saved(nektar, id, id, made).await;
    all_quiet(nektar).await;
    reply
}

/// What came of every call of `tool`, as text: a call that comes to the same as one before it is
/// only said to.
async fn all_of(tool: &'static str) -> String {
    let dir = tempfile::tempdir().unwrap();
    let served = match tool {
        "save_lora" => saving(dir.path()).await,
        _ => served(dir.path(), tool).await,
    };
    let nektar = &served.nektar;
    nektar.flm.set_delay(Duration::ZERO);
    let folder = dir.path().to_str().unwrap();
    let tried = tried(tool, &served);
    let mut seen: Vec<(String, String)> = Vec::new();
    let mut out = format!("==== {tool}\n");
    for (n, args) in calls(tool, &tried).into_iter().enumerate() {
        for (name, args) in &tried.before {
            nektar.flm.call_tool(name, args.clone());
        }
        nektar.flm.call_tool_badly(tool, &args);
        let id = format!("{tool}-{n}");
        let mut asked = question(&format!("{id}-q"), None, "Go.");
        asked["files"] = served.files.clone();
        let settings = json!({"model": MODEL, "web": true});
        nektar.flm.take_requests();
        let started = turn_request(&id, asked, &id, settings);
        let mut reply = ended_reply(&whole_turn(nektar, started).await);
        assert_eq!(reply["finish"], "stop", "{tool} {args}: {reply}");
        // the turn's last request, not that of the look at a picture made meanwhile, which has
        // the turn's answer after its results
        let requests = nektar.flm.take_requests();
        let own = |request: &&Value| {
            let messages = request["messages"].as_array().unwrap();
            let mut after = messages.iter().rev().take_while(|m| m["role"] != "tool");
            after.all(|m| m["role"] != "assistant")
        };
        let results = |request: &Value| -> Vec<String> {
            let messages = request["messages"].as_array().unwrap().iter();
            let results = messages.filter(|m| m["role"] == "tool");
            let of =
                |m: &Value| (m["name"] == tool).then(|| m["content"].as_str().map(str::to_owned));
            results.filter_map(|m| of(m).flatten()).collect()
        };
        let told = requests
            .iter()
            .rev()
            .filter(own)
            .map(results)
            .find(|r| !r.is_empty());
        let mut told = told.unwrap_or_else(|| panic!("{tool} {args} isn't answered"));
        if tool == "generate_image" {
            reply = once_made(nektar, &id).await;
        }
        let steps = reply["steps"].as_array().cloned().unwrap_or_default();
        let mut came: String = (steps.iter())
            .map(|step| format!("  step: {step}\n"))
            .collect();
        came.insert_str(0, &format!("  told: {}\n", json!(told.pop())));
        let (args, came) = (steady(&args, folder), steady(&came, folder));
        let args = match args.as_str() {
            "" => "(nothing)".to_owned(),
            _ => args,
        };
        out.push_str(&format!("{args}\n"));
        match seen.iter().find(|(_, before)| *before == came) {
            Some((as_args, _)) => out.push_str(&format!("  as {as_args}\n")),
            None => {
                out.push_str(&came);
                seen.push((args, came));
            }
        }
        if let Some(loras) = &served.loras {
            fs::remove_dir_all(loras).unwrap();
            fs::create_dir_all(loras).unwrap();
        }
    }
    out
}

#[test]
fn every_tool_makes_of_odd_arguments_what_it_did() {
    need("uv");
    let next = AtomicUsize::new(0);
    let taking = || {
        let mut runtime = tokio::runtime::Builder::new_current_thread();
        let runtime = runtime.enable_all().build().unwrap();
        let own = std::iter::repeat_with(|| next.fetch_add(1, Ordering::Relaxed));
        own.map_while(|n| Some((n, *TOOLS.get(n)?)))
            .map(|(n, tool)| (n, runtime.block_on(all_of(tool))))
            .collect::<Vec<_>>()
    };
    let mut all: Vec<_> = std::thread::scope(|scope| {
        let threads: Vec<_> = (0..THREADS).map(|_| scope.spawn(taking)).collect();
        let done = threads.into_iter().map(|thread| thread.join().unwrap());
        done.flatten().collect()
    });
    all.sort();
    let now: String = all.into_iter().map(|(_, text)| text).collect();
    if std::env::var_os("NEKTAR_WRITE_ARGUMENTS").is_some() {
        fs::write(KEPT, &now).unwrap();
    }
    let kept = fs::read_to_string(KEPT).unwrap();
    for (n, (now, kept)) in now.lines().zip(kept.lines()).enumerate() {
        assert_eq!(now, kept, "line {}", n + 1);
    }
    assert_eq!(now.len(), kept.len());
}
