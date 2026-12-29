//! What the trainings made: checkpoints fetched as they come, and the last of them from a pod that
//! ends.

use super::*;

/// The steps of the checkpoints among `files`.
fn lora_steps(files: &[Value]) -> Vec<u64> {
    let loras = files.iter().filter(|file| file["kind"] == "lora");
    loras.map(|file| file["step"].as_u64().unwrap()).collect()
}

fn file_path(training: &Value, file: &Value) -> String {
    let (id, name) = (&training["id"], &file["name"]);
    let (id, name) = (id.as_str().unwrap(), name.as_str().unwrap());
    format!("/trainings/{id}/files/{}/{name}", file["run"])
}

#[tokio::test]
async fn what_a_training_makes_is_fetched_as_it_goes_and_chosen_from() {
    let (nektar, runpod) = nektar_to_rent().await;
    // more than is asked for at once
    runpod.checkpoint_size(20_000_000);
    training_at(&nektar, &runpod, 300).await;
    let mira = training_when(&nektar, "mira", "fetched", |t| {
        t["loras"] == 1 && t["samples"] == 8
    })
    .await;
    assert_eq!(lora_steps(&files_of(&nektar, &mira).await), [250]);
    // one that is on its way there isn't taken for whole
    runpod.set_job("mira", |job| job.step = 500);
    a_few_looks(&runpod).await;
    assert_eq!(lora_steps(&files_of(&nektar, &mira).await), [250]);
    runpod.set_job("mira", |job| job.status = "completed".to_owned());
    let mira = all_here(&nektar, "mira").await;
    let files = files_of(&nektar, &mira).await;
    assert_eq!(lora_steps(&files), [250, 500, 750, 1000]);
    assert_eq!(
        mira["samples"], 20,
        "of four prompts, one before the training"
    );
    assert!(files.iter().all(|file| file["kind"] != "optimizer"));
    // the pod's small disk is free for the next
    let pod = runpod.pods().remove(0);
    assert!(pod.files.is_empty() && pod.jobs.is_empty() && pod.datasets.is_empty());

    // the LoRA is as it was there, and only for the page
    let last = files.iter().find(|file| file["name"] == "mira.safetensors");
    let path = file_path(&mira, last.unwrap());
    let link = [("Sec-Fetch-Site", "same-origin")];
    let saved = call(&nektar, "GET", &format!("{path}?save=true"), None, &link).await;
    assert_eq!(saved.status, 200, "{}", saved.text());
    assert_eq!(saved.body.len(), 20_000_000);
    assert!(saved.body.ends_with(&[232, 232, 232]), "step 1000's bytes");
    let attached = saved.header("Content-Disposition").unwrap();
    assert!(attached.contains("mira.safetensors"), "{attached}");
    let elsewhere = [("Sec-Fetch-Site", "cross-site")];
    let refused = call(&nektar, "GET", &path, None, &elsewhere).await;
    assert_eq!(refused.status, 403);
    let sample = files.iter().find(|file| file["kind"] == "sample").unwrap();
    let shown = call(&nektar, "GET", &file_path(&mira, sample), None, &link).await;
    assert_eq!(shown.header("Content-Type"), Some("image/jpeg"));

    // those not kept go, and stay gone
    let others: Vec<&Value> = files.iter().filter(|file| file["step"] != 750).collect();
    let path = format!("/trainings/{}/files/delete", mira["id"].as_str().unwrap());
    let unknown = json!({"files": [others[0], {"run": 1, "name": "../set.zip"}]});
    let refused = call(&nektar, "POST", &path, Some(unknown), &CHANGE).await;
    assert_eq!(refused.status, 404);
    assert_eq!(files_of(&nektar, &mira).await.len(), 24, "all or none");
    let deleted = call(
        &nektar,
        "POST",
        &path,
        Some(json!({"files": others})),
        &CHANGE,
    )
    .await;
    assert_eq!(deleted.status, 200, "{}", deleted.text());
    assert_eq!(deleted.json()[0]["loras"], 1);
    let nektar = nektar.restart().await;
    a_few_looks(&runpod).await;
    let kept = files_of(&nektar, &mira).await;
    assert_eq!((lora_steps(&kept), kept.len()), (vec![750], 5));
    let folder = nektar.dir.path().join("data/trainings");
    let folder = folder.join(mira["id"].as_str().unwrap());
    assert!(!folder.join("set.zip").exists());
    assert_eq!(fs::read_dir(folder.join("run-1")).unwrap().count(), 5);
}

#[tokio::test]
async fn a_checkpoint_cut_short_is_left_and_the_optimizer_is_kept_when_asked_for() {
    let (nektar, runpod) = nektar_to_rent().await;
    runpod.downloaded(26_300_000_000, true);
    let zip = upload_file(&nektar, "application/zip", &training_zip("mira", &[])).await;
    let asked = json!({"trainings": [{"file": zip, "keep_optimizer": true}]});
    assert_eq!(ask_to_train(&nektar, asked).await.status, 200);
    rent(&nektar, approval()).await;
    training_is(&nektar, "mira", "training").await;
    runpod.set_job("mira", |job| job.step = 500);
    training_when(&nektar, "mira", "at 500", |t| t["loras"] == 1).await;
    // it was stopped as it wrote that
    runpod.set_file("mira_000000500.safetensors", |bytes| bytes.truncate(30_000));
    runpod.set_job("mira", |job| job.status = "stopped".to_owned());
    training_is(&nektar, "mira", "stopped").await;
    a_few_looks(&runpod).await;
    let mira = training_is(&nektar, "mira", "stopped").await;
    assert_eq!(mira["coming"], true, "it may still be whole");
    nektar.server.pass_time(2 * MINUTE);
    let mira = all_here(&nektar, "mira").await;
    assert_eq!(lora_steps(&files_of(&nektar, &mira).await), [250]);

    let asked = json!({"trainings": [{"file": zip, "name": "nova", "keep_optimizer": true}]});
    assert_eq!(ask_to_train(&nektar, asked).await.status, 200);
    training_is(&nektar, "nova", "training").await;
    runpod.set_job("nova", |job| job.status = "completed".to_owned());
    let nova = all_here(&nektar, "nova").await;
    let files = files_of(&nektar, &nova).await;
    assert!(files.iter().any(|file| file["kind"] == "optimizer"));
}

#[tokio::test]
async fn a_pod_that_ends_gives_what_was_trained_first() {
    let (nektar, runpod) = nektar_to_rent().await;
    training_at(&nektar, &runpod, 300).await;
    // near its cap, how far it is is saved too: $20 are 7 hours 26 minutes
    nektar.server.pass_time(7 * 60 * MINUTE + 22 * MINUTE);
    let over = when_over(&nektar).await;
    assert!(over["why"].as_str().unwrap().contains("$20"), "{over}");
    assert!(runpod.pods().is_empty());
    let mira = training_is(&nektar, "mira", "waiting").await;
    let files = files_of(&nektar, &mira).await;
    assert_eq!(lora_steps(&files), [250, 300]);

    // it begins anew, beside what it made before
    rent(&nektar, approval()).await;
    training_is(&nektar, "mira", "training").await;
    runpod.set_job("mira", |job| job.step = 260);
    let mira = training_when(&nektar, "mira", "fetched", |t| t["loras"] == 3).await;
    let files = files_of(&nektar, &mira).await;
    let runs: Vec<&Value> = files.iter().map(|file| &file["run"]).collect();
    assert!(runs.contains(&&json!(1)) && runs.contains(&&json!(2)));
}

#[tokio::test]
async fn a_pod_runpod_stopped_is_started_again_for_what_is_on_it() {
    let (nektar, runpod) = nektar_to_rent().await;
    training_at(&nektar, &runpod, 300).await;
    training_when(&nektar, "mira", "fetched", |t| t["loras"] == 1).await;
    // it was done, and stopped, before Nektar looked again
    runpod.toolkit(FakeToolkit::Down);
    runpod.set_job("mira", |job| job.status = "completed".to_owned());
    runpod.set_status("EXITED");
    runpod.toolkit(FakeToolkit::Up);
    let done = training_is(&nektar, "mira", "done").await;
    assert_eq!(runpod.pods()[0].starts, 1);
    let steps = eventually("four LoRAs are fetched", async || {
        let steps = lora_steps(&files_of(&nektar, &done).await);
        let all = steps.len() == 4;
        all.then_some(steps.clone()).ok_or(format!("{steps:?}"))
    })
    .await;
    assert_eq!(steps, [250, 500, 750, 1000]);
    // AI Toolkit may be unsteady at first: the pod isn't ended on its first word
    a_few_looks(&runpod).await;
    assert_eq!(runpod.pods().len(), 1);
    nektar.server.pass_time(2 * MINUTE);
    let over = when_over(&nektar).await;
    assert_eq!(over["why"], "RunPod stopped the pod.");
    assert!(runpod.pods().is_empty());
    let done = training_is(&nektar, "mira", "done").await;
    assert_eq!(
        (&done["coming"], &done["lost"]),
        (&json!(false), &json!(false))
    );
}

#[tokio::test]
async fn files_that_can_t_be_had_are_the_user_s_to_give_up() {
    let dir = tempfile::tempdir().unwrap();
    let (nektar, runpod) = nektar_that_trains(dir.path()).await;
    let step = chat_asks_to_train(&nektar, "chat", &["mira"], 1000).await;
    let approved = approve_ask(&nektar, &step, json!({"rent": approval()})).await;
    assert_eq!(approved.status, 200, "{}", approved.text());
    messages_when(&nektar, "chat", 4).await;
    training_is(&nektar, "mira", "training").await;
    runpod.set_job("mira", |job| job.step = 300);
    training_when(&nektar, "mira", "fetched", |t| t["loras"] == 1).await;
    // it stops, and once more when it was started again
    runpod.toolkit(FakeToolkit::Down);
    runpod.set_status("EXITED");
    eventually("the pod is started again", async || {
        runpod.pods()[0].starts > 0
    })
    .await;
    nektar.server.pass_time(5 * MINUTE);
    runpod.set_status("EXITED");
    let stuck = rental_when(&nektar, "stuck", |r| r["stuck"] == true).await;
    assert_eq!((&stuck["open"], state_of(&stuck)), (&json!(true), "ending"));
    let trouble = stuck["trouble"].as_str().unwrap();
    assert!(trouble.contains("of mira"), "{trouble}");
    let messages = messages_when(&nektar, "chat", 5).await;
    assert_eq!(messages[4]["what"], "stuck");
    // it costs nothing but its disk, and nothing happens to it by itself
    nektar.server.pass_time(5 * 60 * MINUTE);
    a_few_looks(&runpod).await;
    let still = rental_when(&nektar, "stuck", |r| r["stuck"] == true).await;
    assert_eq!(still["spent"], stuck["spent"]);
    assert_eq!((runpod.pods().len(), runpod.pods()[0].starts), (1, 1));

    // the user has it tried again, and then gives them up
    let path = format!("/runpod/pods/{}", stuck["id"].as_str().unwrap());
    let again = Some(json!({"cap_usd": 25}));
    let again = call(&nektar, "POST", &format!("{path}/fetch"), again, &CHANGE).await;
    assert_eq!(again.status, 200, "{}", again.text());
    assert_eq!(again.json()["cap_usd"], 25);
    eventually("the pod is started once more", async || {
        runpod.pods()[0].starts > 1
    })
    .await;
    let without = Some(json!({"without_files": true}));
    let ended = call(&nektar, "POST", &format!("{path}/end"), without, &CHANGE).await;
    assert_eq!(ended.status, 200, "{}", ended.text());
    when_over(&nektar).await;
    assert!(runpod.pods().is_empty());
    training_is(&nektar, "mira", "waiting").await;
}
