//! Trainings of LoRAs on a rented pod: queued, sent, stopped and moved to the next pod.

use super::*;

async fn stop_training(nektar: &Nektar, training: &Value) {
    let path = format!("/trainings/{}/stop", training["id"].as_str().unwrap());
    let reply = call(nektar, "POST", &path, Some(json!({})), &CHANGE).await;
    assert_eq!(reply.status, 200, "{}", reply.text());
}

#[tokio::test]
async fn trainings_wait_for_a_pod_and_are_trained_one_after_another() {
    let (nektar, runpod) = nektar_to_rent().await;
    runpod.downloaded(26_300_000_000, true);
    give_at_once(&nektar, 2).await;
    train(&nektar, &["mira", "nova", "orla"]).await;
    left_alone(&runpod).await;
    assert_eq!(runpod.requests(), Vec::<String>::new(), "they rent nothing");
    let waiting = training_is(&nektar, "mira", "waiting").await;
    assert_eq!(waiting["pictures"], 2);
    assert_eq!(waiting["excluded"], 1);
    assert_eq!(waiting["steps"], 1000);

    rent(&nektar, approval()).await;
    training_is(&nektar, "mira", "training").await;
    training_is(&nektar, "nova", "queued").await;
    training_is(&nektar, "orla", "waiting").await;
    let pod = runpod.pods().remove(0);
    assert_eq!(pod.training_folder, "/workspace/output");
    assert_eq!(pod.jobs.len(), 2, "one more than the one that runs");
    let sent = ["mira-01.jpg", "mira-01.txt", "mira-02.jpg", "mira-02.txt"];
    let mut there = pod.datasets["mira"].clone();
    there.sort();
    assert_eq!(there, sent, "and nothing of excluded/");
    let config = &pod.jobs[0].config["config"];
    assert_eq!(config["name"], "mira");
    let process = &config["process"][0];
    assert_eq!(process["train"]["steps"], 1000);
    let folder = &process["datasets"][0]["folder_path"];
    assert_eq!(folder, "/app/ai-toolkit/datasets/mira");

    runpod.set_job("mira", |job| {
        job.step = 430;
        job.info = "Training".to_owned();
    });
    let seen = training_when(&nektar, "mira", "at 430", |t| t["step"] == 430).await;
    assert_eq!(seen["info"], "Training");
    runpod.set_job("mira", |job| job.status = "completed".to_owned());
    let done = training_is(&nektar, "mira", "done").await;
    assert_eq!(done["step"], 1000);
    training_is(&nektar, "nova", "training").await;
    training_is(&nektar, "orla", "queued").await;

    // the rest by themselves, and one more of a name there is already: sent when Settings lets a
    // pod have more
    train(&nektar, &["Mira"]).await;
    a_few_looks(&runpod).await;
    training_is(&nektar, "Mira_2", "waiting").await;
    give_at_once(&nektar, 3).await;
    // through a restart, as with a newer Nektar: the pod and what it trains are taken up again
    let had = runpod.pods().remove(0);
    let nektar = nektar.restart().await;
    training_is(&nektar, "Mira_2", "queued").await;
    training_is(&nektar, "nova", "training").await;
    training_is(&nektar, "orla", "queued").await;
    // (what mira made is fetched before it goes from the pod)
    let on_pod = |name: &str| runpod.pods()[0].jobs.iter().any(|job| job.name == name);
    eventually("mira has gone from the pod", async || !on_pod("mira")).await;
    let pods = runpod.pods();
    assert_eq!((pods.len(), &pods[0].id), (1, &had.id));
    let jobs: Vec<&str> = pods[0].jobs.iter().map(|job| job.name.as_str()).collect();
    assert_eq!(jobs, ["nova", "orla", "Mira_2"], "each once, in its turn");
    runpod.train(true);
    training_is(&nektar, "Mira_2", "done").await;
    training_is(&nektar, "orla", "done").await;
    // and the pod isn't kept for nothing
    when_ready(&nektar).await;
    a_few_looks(&runpod).await;
    nektar.server.pass_time(10 * MINUTE);
    assert_eq!(when_over(&nektar).await["why"], "It had nothing to train.");
}

#[tokio::test]
async fn trainings_with_anything_wrong_are_all_refused_with_what_it_is() {
    let (nektar, runpod) = nektar_to_rent().await;
    let good = upload_file(&nektar, "application/zip", &training_zip("mira", &[])).await;
    let bare = training_zip("nova", &[("images/nova-03.png", b"\x89PNG\r\n\x1a\n..")]);
    let bare = upload_file(&nektar, "application/zip", &bare).await;
    let asked = json!({"trainings": [
        {"file": good, "name": "mira", "overrides": {"train.stesp": 10}},
        {"file": bare},
        {"file": "0".repeat(64)},
    ]});
    let reply = ask_to_train(&nektar, asked).await;
    assert_eq!(reply.status, 400);
    let problems = reply.json()["problems"].clone();
    let problems: Vec<&str> = problems
        .as_array()
        .unwrap()
        .iter()
        .map(|p| p.as_str().unwrap())
        .collect();
    assert_eq!(problems.len(), 3, "{problems:?}");
    assert!(problems[0].starts_with("mira: ") && problems[0].contains("Did you mean train.steps"));
    assert_eq!(problems[1], "Training 2: No caption for nova-03.png.");
    assert_eq!(problems[2], "Training 3: Attachment not found.");

    let none = ask_to_train(&nektar, json!({"trainings": []})).await;
    assert_eq!(none.status, 400);
    let text = upload_file(&nektar, "text/plain", b"not a zip").await;
    let reply = ask_to_train(&nektar, json!({"trainings": [{"file": text}]})).await;
    assert_eq!(reply.json()["error"], "The zip isn't a zip file.");
    let all = call(&nektar, "GET", "/trainings", None, &PAGE).await;
    assert_eq!(all.json(), json!([]));
    assert!(!nektar.dir.path().join("data/trainings").exists());
    assert_eq!(runpod.requests(), Vec::<String>::new());
}

#[tokio::test]
async fn a_training_is_sent_once_however_unsteady_the_pod_or_nektar() {
    let (nektar, runpod) = nektar_to_rent().await;
    runpod.downloaded(26_300_000_000, true);
    train(&nektar, &["mira"]).await;
    // as AI Toolkit does at first; the two that see whether it is up come before
    runpod.toolkit_answers([200, 404, 401, 404, 500]);
    rent(&nektar, approval()).await;
    training_is(&nektar, "mira", "training").await;
    let nektar = nektar.restart().await;
    runpod.set_job("mira", |job| job.step = 10);
    training_when(&nektar, "mira", "at 10", |t| t["step"] == 10).await;
    assert_eq!(runpod.pods()[0].jobs.len(), 1);
    // refused for good, it doesn't keep the pod
    end_rental(&nektar, &when_ready(&nektar).await).await;
    when_over(&nektar).await;
    training_is(&nektar, "mira", "waiting").await;
}

#[tokio::test]
async fn a_failed_training_says_why_and_a_pod_where_all_failed_ends() {
    let (nektar, runpod) = nektar_to_rent().await;
    train(&nektar, &["mira", "nova"]).await;
    rent(&nektar, approval()).await;
    training_is(&nektar, "mira", "training").await;
    runpod.set_job("mira", |job| {
        job.status = "error".to_owned();
        job.info = "Job failed".to_owned();
        job.log = "huggingface_hub.errors.GatedRepoError: 403".to_owned();
    });
    let failed = training_is(&nektar, "mira", "failed").await;
    let why = failed["why"].as_str().unwrap();
    assert!(
        why.contains("krea/Krea-2-Raw. Accept the model's terms"),
        "{why}"
    );
    training_is(&nektar, "nova", "training").await;
    runpod.set_job("nova", |job| {
        job.status = "error".to_owned();
        job.info = "No such optimizer".to_owned();
    });
    let failed = training_is(&nektar, "nova", "failed").await;
    assert_eq!(failed["why"], "No such optimizer");
    // though the base model never came: that isn't the pod's slowness
    let over = when_over(&nektar).await;
    assert_eq!(over["why"], "Every training on it failed.");
    assert_eq!(over["pods"].as_array().unwrap().len(), 1);
}

#[tokio::test]
async fn a_training_is_stopped_wherever_it_is() {
    let (nektar, runpod) = nektar_to_rent().await;
    runpod.downloaded(26_300_000_000, true);
    give_at_once(&nektar, 2).await;
    train(&nektar, &["mira", "nova", "orla"]).await;
    rent(&nektar, approval()).await;
    let running = training_is(&nektar, "mira", "training").await;
    let queued = training_is(&nektar, "nova", "queued").await;
    let waiting = training_is(&nektar, "orla", "waiting").await;
    stop_training(&nektar, &waiting).await;
    training_is(&nektar, "orla", "stopped").await;
    // one that is queued on the pod is taken away, as it would still get its turn
    stop_training(&nektar, &queued).await;
    training_is(&nektar, "nova", "stopped").await;
    let names = |runpod: &FakeRunPod| -> Vec<String> {
        let jobs = &runpod.pods()[0].jobs;
        jobs.iter().map(|job| job.name.clone()).collect()
    };
    assert_eq!(names(&runpod), ["mira"]);
    stop_training(&nektar, &running).await;
    let stopped = training_is(&nektar, "mira", "stopped").await;
    assert_eq!(stopped["why"], "You stopped it.");
    all_here(&nektar, "mira").await;
    assert_eq!(names(&runpod), Vec::<String>::new());
    let reply = call(
        &nektar,
        "POST",
        "/trainings/x/stop",
        Some(json!({})),
        &CHANGE,
    )
    .await;
    assert_eq!(reply.status, 404);
    // the sets of those over go when the server starts, and only theirs
    train(&nektar, &["pia"]).await;
    let nektar = nektar.restart().await;
    let sets = nektar.dir.path().join("data/trainings");
    assert_eq!(fs::read_dir(sets).unwrap().count(), 1);
    training_is(&nektar, "pia", "training").await;
}

#[tokio::test]
async fn what_a_lost_pod_had_yet_to_train_goes_to_the_next() {
    let (nektar, runpod) = nektar_to_rent().await;
    runpod.downloaded(26_300_000_000, true);
    train(&nektar, &["mira", "nova", "orla"]).await;
    rent(&nektar, approval()).await;
    training_is(&nektar, "mira", "training").await;
    runpod.set_job("mira", |job| job.status = "completed".to_owned());
    training_is(&nektar, "nova", "training").await;
    let orla = training_is(&nektar, "orla", "queued").await;
    stop_training(&nektar, &orla).await;
    runpod.lose_pods();
    when_over(&nektar).await;
    training_is(&nektar, "mira", "done").await;
    training_is(&nektar, "orla", "stopped").await;
    let back = training_is(&nektar, "nova", "waiting").await;
    assert_eq!(back["step"], 0);
    rent(&nektar, approval()).await;
    training_is(&nektar, "nova", "training").await;
}

#[tokio::test]
async fn a_pod_that_trains_is_kept_until_nothing_comes_of_it() {
    let (nektar, runpod) = nektar_to_rent().await;
    runpod.downloaded(26_300_000_000, true);
    train(&nektar, &["mira", "nova"]).await;
    rent(&nektar, approval()).await;
    when_ready(&nektar).await;
    training_is(&nektar, "mira", "training").await;
    let first = runpod.pods()[0].stop_at.clone();
    for step in [100, 200, 300] {
        pass_time_there(&nektar, &runpod, 20 * MINUTE).await;
        runpod.set_job("mira", |job| job.step = step);
        training_when(&nektar, "mira", "further", |t| t["step"] == step).await;
    }
    // 12 s a step: 700 and nova's 1000 take 5.7 hours, and two more; the cap comes before
    a_few_looks(&runpod).await;
    assert_eq!(runpod.pods().len(), 1, "it isn't idle");
    let stop_at = runpod.pods()[0].stop_at.clone();
    // the ISO times of one day or the next, in minutes
    let minutes = |at: &str| {
        let part = |from: usize| at[from..from + 2].parse::<i64>().unwrap();
        part(11) * 60 + part(14)
    };
    let further = (minutes(&stop_at) - minutes(&first)).rem_euclid(24 * 60);
    // 7 hours 26 minutes for $20, of which three were leased
    assert!((260..=270).contains(&further), "{further} minutes");

    nektar.server.pass_time(30 * MINUTE);
    let failed = training_is(&nektar, "mira", "failed").await;
    assert_eq!(failed["why"], "Nothing came of it for 30 minutes.");
    // the one after it wasn't to blame
    training_is(&nektar, "nova", "training").await;
}
