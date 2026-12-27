//! The limits on trainings and their pods, as Settings has them.

use super::*;

async fn set(nektar: &Nektar, limits: Value) -> Reply {
    let settings = json!({"template": RUNPOD_TEMPLATE, "limits": limits});
    call(nektar, "POST", "/runpod/settings", Some(settings), &CHANGE).await
}

async fn limit(nektar: &Nektar, limits: Value) {
    let saved = set(nektar, limits).await;
    assert_eq!(saved.status, 200, "{}", saved.text());
}

#[tokio::test]
async fn limits_are_saved_with_the_settings_and_those_that_make_no_sense_refused() {
    let (nektar, _runpod) = nektar_to_rent().await;
    let status = call(&nektar, "GET", "/runpod", None, &PAGE).await.json();
    let limits = &status["settings"]["limits"];
    assert_eq!(
        *limits,
        json!({
            "judged_minutes": 5, "ready_minutes": 10, "pods_tried": 3, "gpu_wait_minutes": 10,
            "stuck_minutes": 30, "fetch_minutes": 60, "off_minutes": 120,
            "off_unknown_minutes": 180, "cap_notice_hours": 2, "trainings_asked": 20,
            "file_mb": 50, "set_mb": 500,
        })
    );
    limit(&nektar, json!({"stuck_minutes": 45, "pods_tried": 3})).await;
    let config = || fs::read_to_string(nektar.dir.path().join("config.toml")).unwrap();
    assert!(config().contains("stuck_minutes = 45"), "{}", config());
    assert!(
        !config().contains("pods_tried"),
        "the default isn't written"
    );
    for (bad, why) in [
        (json!({"pods_tried": 0}), "must be between 1 and 10"),
        (json!({"file_mb": 200}), "must be between 1 and 95"),
        (json!({"judged_minutes": 20}), "can't be judged after 20"),
        (
            json!({"ready_minutes": 60, "off_unknown_minutes": 60}),
            "without Nektar for at least 90",
        ),
        (json!({"set_mb": "lots"}), "must be a whole number"),
        (json!(5), "as a JSON object"),
    ] {
        let reply = set(&nektar, bad.clone()).await;
        assert_eq!(reply.status, 400, "{bad}");
        assert!(reply.text().contains(why), "{bad}: {}", reply.text());
    }
    assert!(config().contains("stuck_minutes = 45"));
}

#[tokio::test]
async fn a_slow_pod_gets_the_minutes_and_the_tries_settings_give() {
    let (nektar, runpod) = nektar_to_rent().await;
    limit(&nektar, json!({"pods_tried": 1})).await;
    runpod.toolkit(FakeToolkit::Down);
    rent(&nektar, approval()).await;
    rental_when(&nektar, "starting", |r| state_of(r) == "starting").await;
    // given longer while it starts
    let longer = json!({"pods_tried": 1, "judged_minutes": 20, "ready_minutes": 30});
    limit(&nektar, longer).await;
    nektar.server.pass_time(19 * MINUTE);
    a_few_looks().await;
    assert_eq!(runpod.pods().len(), 1);
    nektar.server.pass_time(MINUTE);
    let over = when_over(&nektar).await;
    assert_eq!(over["why"], "The one pod tried didn't get ready.");
    assert_eq!(over["pods_tried"], 1);
}

#[tokio::test]
async fn a_change_moves_the_time_runpod_stops_the_pod_there_is() {
    let (nektar, runpod) = nektar_to_rent().await;
    limit(&nektar, json!({"off_unknown_minutes": 60})).await;
    rent(&nektar, approval()).await;
    when_ready(&nektar).await;
    let first = runpod.pods()[0].stop_at.clone();
    limit(&nektar, json!({"off_unknown_minutes": 180})).await;
    let moved = loop {
        let stop_at = runpod.pods()[0].stop_at.clone();
        if stop_at != first {
            break stop_at;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    };
    let minutes = |at: &str| {
        let part = |from: usize| at[from..from + 2].parse::<i64>().unwrap();
        part(11) * 60 + part(14)
    };
    let further = (minutes(&moved) - minutes(&first)).rem_euclid(24 * 60);
    assert!((119..=121).contains(&further), "{further} minutes");
}

#[tokio::test]
async fn trainings_are_held_to_the_limits_there_were_when_they_were_asked_for() {
    let (nektar, runpod) = nektar_to_rent().await;
    runpod.downloaded(26_300_000_000, true);
    // a picture of 1.5 MB
    let mut large = b"\xFF\xD8\xFF\xE0".to_vec();
    large.resize(1_572_864, 7);
    let zip = training_zip(
        "mira",
        &[
            ("images/mira-03.jpg", large.as_slice()),
            ("images/mira-03.txt", b"mira up close"),
        ],
    );
    let file = upload_file(&nektar, "application/zip", &zip).await;
    let one = json!({"file": file, "name": "mira"});
    limit(&nektar, json!({"file_mb": 1, "trainings_asked": 1})).await;
    let two = ask_to_train(&nektar, json!({"trainings": [one, one]})).await;
    assert_eq!(two.json()["error"], "Ask for 1 to 1 trainings at a time.");
    let refused = ask_to_train(&nektar, json!({"trainings": [one]})).await;
    let why = "images/mira-03.jpg is more than the 1 MB Settings allows, in RunPod's limits.";
    assert_eq!(refused.json()["error"], why);

    limit(&nektar, json!({"file_mb": 2, "stuck_minutes": 5})).await;
    let taken = ask_to_train(&nektar, json!({"trainings": [one]})).await;
    assert_eq!(taken.status, 200, "{}", taken.text());
    // one that was let in is still sent
    limit(&nektar, json!({"file_mb": 1, "stuck_minutes": 5})).await;
    rent(&nektar, approval()).await;
    training_is(&nektar, "mira", "training").await;
    when_ready(&nektar).await;
    nektar.server.pass_time(5 * MINUTE);
    let failed = training_is(&nektar, "mira", "failed").await;
    assert_eq!(failed["why"], "Nothing came of it for 5 minutes.");
}
