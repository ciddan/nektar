//! Nektar with a stand-in RunPod: pods rented and trainings put on them, until they are as a test
//! needs them.

use super::*;

pub(super) async fn nektar_with_runpod() -> (Nektar, FakeRunPod) {
    let runpod = FakeRunPod::start(0).await.unwrap();
    let options = Options {
        runpod_url: Some(runpod.url()),
        ..Options::default()
    };
    (nektar_with(options).await, runpod)
}

/// The GPUs of an approval, as the page sends them, at the stand-in's prices.
pub(super) fn approval() -> Value {
    json!({"cap_usd": 20, "gpus": [
        {"id": "NVIDIA RTX PRO 6000 Blackwell Server Edition", "price": 2.69},
        {"id": "NVIDIA RTX PRO 6000 Blackwell Workstation Edition", "price": 2.79},
    ]})
}

/// Nektar with RunPod set up, ready to rent.
pub(super) async fn nektar_to_rent() -> (Nektar, FakeRunPod) {
    let (nektar, runpod) = nektar_with_runpod().await;
    let settings = json!({"template": RUNPOD_TEMPLATE, "key": RUNPOD_KEY});
    let saved = call(&nektar, "POST", "/runpod/settings", Some(settings), &CHANGE).await;
    assert_eq!(saved.status, 200);
    (nektar, runpod)
}

/// Has a pod given this many trainings at once.
pub(super) async fn give_at_once(nektar: &Nektar, trainings: u32) {
    let settings = json!({"template": RUNPOD_TEMPLATE, "at_once": trainings});
    let saved = call(nektar, "POST", "/runpod/settings", Some(settings), &CHANGE).await;
    assert_eq!(saved.status, 200, "{}", saved.text());
}

pub(super) async fn rent(nektar: &Nektar, approval: Value) -> Value {
    let reply = call(nektar, "POST", "/runpod/pods", Some(approval), &CHANGE).await;
    assert_eq!(reply.status, 200, "{}", reply.text());
    reply.json()
}

pub(super) async fn end_rental(nektar: &Nektar, rental: &Value) {
    let path = format!("/runpod/pods/{}/end", rental["id"].as_str().unwrap());
    let reply = call(nektar, "POST", &path, Some(json!({})), &CHANGE).await;
    assert_eq!(reply.status, 200, "{}", reply.text());
}

/// The rental, once `done` says so of it.
pub(super) async fn rental_when(
    nektar: &Nektar,
    what: &str,
    done: impl Fn(&Value) -> bool,
) -> Value {
    eventually(format!("the rental is {what}"), async || {
        let rental = call(nektar, "GET", "/runpod/pods", None, &PAGE).await;
        let rental = rental.json();
        found_if(done(&rental), rental)
    })
    .await
}

pub(super) async fn when_ready(nektar: &Nektar) -> Value {
    rental_when(nektar, "ready", |r| state_of(r) == "ready").await
}

pub(super) async fn when_over(nektar: &Nektar) -> Value {
    rental_when(nektar, "over", |r| r["open"] == false).await
}

/// The state of the rental's latest pod.
pub(super) fn state_of(rental: &Value) -> &str {
    let pods = rental["pods"].as_array().map_or(&[][..], Vec::as_slice);
    pods.last()
        .and_then(|pod| pod["state"].as_str())
        .unwrap_or_default()
}

/// When RunPod stops the pod by itself, once that is another time than `first`.
pub(super) async fn lease_moved(runpod: &FakeRunPod, first: &str) -> String {
    eventually("the pod's lease is moved", async || {
        let stop_at = runpod.pods()[0].stop_at.clone();
        found_if(stop_at != first, stop_at)
    })
    .await
}

/// Lets the watcher look a few times at the pod there is. A look asks RunPod for the pod, and at
/// most three times more, so that at least two have been made whole since this was called.
pub(super) async fn a_few_looks(runpod: &FakeRunPod) {
    let asked = || {
        let requests = runpod.requests();
        let of_pods = requests.iter().filter(|r| r.contains(" /v2/pods"));
        of_pods.count()
    };
    let enough = asked() + 12;
    eventually("the watcher looks a few times", async || {
        found_if(asked() >= enough, format!("{} of {enough}", asked()))
    })
    .await;
}

/// Passes `time`, and lets a look under way end: one that began before it, and finds the pod as it
/// is made to be after, would keep that with the time before.
pub(super) async fn pass_time_there(nektar: &Nektar, runpod: &FakeRunPod, time: Duration) {
    nektar.server.pass_time(time);
    a_few_looks(runpod).await;
}

/// Checks that RunPod is asked nothing where nothing is rented, which gives no sign.
pub(super) async fn left_alone(runpod: &FakeRunPod) {
    let had = runpod.requests();
    let asked = async || runpod.requests() != had;
    never_within("RunPod is asked", Duration::from_millis(200), asked).await;
}

pub(super) const MINUTE: Duration = Duration::from_mins(1);

/// A zip as the user's skill makes it, of a training named `name`, with `files` besides.
pub(super) fn training_zip(name: &str, files: &[(&str, &[u8])]) -> Vec<u8> {
    const JPEG: &[u8] = b"\xFF\xD8\xFF\xE0 a picture";
    let mut config = include_str!("../ostris_config.yml")
        .replace("<run_name>", name)
        .replace("<trigger>", "mira");
    for n in 1..=4 {
        config = config.replace(&format!("<prompt_{n}>"), "a portrait of mira");
    }
    let mut all: Vec<(&str, &[u8])> = vec![
        ("ostris_config.yml", config.as_bytes()),
        ("excluded/blurred.jpg", JPEG),
        ("images/mira-01.jpg", JPEG),
        ("images/mira-01.txt", b"mira at sea"),
        ("images/mira-02.jpg", JPEG),
        ("images/mira-02.txt", b"mira in a red coat"),
    ];
    all.extend(files);
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("set.zip");
    let mut listed = Vec::new();
    for (name, bytes) in all {
        let file = dir.path().join(name);
        fs::create_dir_all(file.parent().unwrap()).unwrap();
        fs::write(file, bytes).unwrap();
        listed.push(name.to_owned());
    }
    // as Python makes it, which is what the skill's code does: deflated
    let script = "import sys, zipfile\n\
                  with zipfile.ZipFile(sys.argv[1], 'w', zipfile.ZIP_DEFLATED) as z:\n    \
                  for name in sys.argv[2:]: z.write(name)";
    let made = std::process::Command::new("python3")
        .args(["-I", "-c", script])
        .arg(&path)
        .args(&listed)
        .current_dir(dir.path())
        .status()
        .unwrap();
    assert!(made.success());
    fs::read(path).unwrap()
}

pub(super) async fn ask_to_train(nektar: &Nektar, asked: Value) -> Reply {
    call(nektar, "POST", "/trainings", Some(asked), &CHANGE).await
}

/// Puts a training of each name in the queue.
pub(super) async fn train(nektar: &Nektar, names: &[&str]) {
    let mut asked = Vec::new();
    for name in names {
        let zip = upload_file(nektar, "application/zip", &training_zip(name, &[])).await;
        asked.push(json!({"file": zip}));
    }
    let asked = json!({"trainings": asked, "overrides": {"train.steps": 1000}});
    let reply = ask_to_train(nektar, asked).await;
    assert_eq!(reply.status, 200, "{}", reply.text());
}

/// The training `name`, once `done` says so of it.
pub(super) async fn training_when(
    nektar: &Nektar,
    name: &str,
    what: &str,
    done: impl Fn(&Value) -> bool,
) -> Value {
    eventually(format!("{name} is {what}"), async || {
        let all = call(nektar, "GET", "/trainings", None, &PAGE).await.json();
        let all = all.as_array().unwrap();
        let training = all.iter().find(|t| t["name"] == name).unwrap().clone();
        found_if(done(&training), training)
    })
    .await
}

pub(super) async fn training_is(nektar: &Nektar, name: &str, state: &str) -> Value {
    training_when(nektar, name, state, |t| t["state"] == state).await
}

/// The training, once all it made is here.
pub(super) async fn all_here(nektar: &Nektar, name: &str) -> Value {
    training_when(nektar, name, "all here", |t| {
        t["ended"].is_i64() && t["coming"] == false
    })
    .await
}

/// The files of a training that are here.
pub(super) async fn files_of(nektar: &Nektar, training: &Value) -> Vec<Value> {
    let path = format!("/trainings/{}/files", training["id"].as_str().unwrap());
    let reply = call(nektar, "GET", &path, None, &PAGE).await;
    assert_eq!(reply.status, 200, "{}", reply.text());
    reply.json()["files"].as_array().unwrap().clone()
}

/// A pod that trains mira, at `step`.
pub(super) async fn training_at(nektar: &Nektar, runpod: &FakeRunPod, step: u64) {
    runpod.downloaded(26_300_000_000, true);
    train(nektar, &["mira"]).await;
    rent(nektar, approval()).await;
    when_ready(nektar).await;
    training_is(nektar, "mira", "training").await;
    runpod.set_job("mira", |job| job.step = step);
    training_when(nektar, "mira", "further", |t| t["step"] == step).await;
}

/// Nektar with RunPod set up and the sandbox, so that a chat's model may ask to train.
pub(super) async fn nektar_that_trains(dir: &Path) -> (Nektar, FakeRunPod) {
    let runpod = FakeRunPod::start(0).await.unwrap();
    let nektar = nektar_with(Options {
        podman: Some(fake_podman(dir)),
        runpod_url: Some(runpod.url()),
        ..Options::default()
    })
    .await;
    fs::write(dir.join("podman/image"), "").unwrap();
    let on = json!({"advancedTools": true});
    let saved = call(&nektar, "PUT", "/store/settings", Some(on), &PAGE).await;
    assert_eq!(saved.status, 204, "{}", saved.text());
    let settings = json!({"template": RUNPOD_TEMPLATE, "key": RUNPOD_KEY});
    let saved = call(&nektar, "POST", "/runpod/settings", Some(settings), &CHANGE).await;
    assert_eq!(saved.status, 200);
    runpod.downloaded(26_300_000_000, true);
    (nektar, runpod)
}

/// A turn in which the model asks to train LoRAs of these names, from zips the user attached.
/// Answers its step.
pub(super) async fn chat_asks_to_train(
    nektar: &Nektar,
    chat: &str,
    names: &[&str],
    steps: u32,
) -> Value {
    let start = request_to_train(nektar, chat, "Train these, please", names, steps).await;
    whole_turn(nektar, start).await;
    let reply = finished_reply(nektar, chat, &format!("{chat}-r")).await;
    assert_eq!(reply["finish"], "stop", "{reply}");
    reply["steps"][0].clone()
}

/// The start of that turn, for the question `words`; its reply is `<chat>-r`.
pub(super) async fn request_to_train(
    nektar: &Nektar,
    chat: &str,
    words: &str,
    names: &[&str],
    steps: u32,
) -> Value {
    let (mut files, mut jobs) = (Vec::new(), Vec::new());
    for name in names {
        let hash = upload_file(nektar, "application/zip", &training_zip(name, &[])).await;
        let file = format!("{name}.zip");
        jobs.push(json!({"dataset": format!("/work/in/{file}")}));
        files.push(json!({"name": file, "hash": hash, "mime": "application/zip", "size": 9}));
    }
    nektar.flm.call_tool(
        "train_loras",
        json!({"jobs": jobs, "overrides": {"train.steps": steps}}),
    );
    let mut asked = question(&format!("{chat}-q"), None, words);
    asked["files"] = json!(files);
    let model = json!({"model": "qwen3:0.6b"});
    turn_request(chat, asked, &format!("{chat}-r"), model)
}

pub(super) async fn approve_ask(nektar: &Nektar, step: &Value, approving: Value) -> Reply {
    let path = format!("/trainings/asks/{}/approve", step["ask"].as_str().unwrap());
    call(nektar, "POST", &path, Some(approving), &CHANGE).await
}
