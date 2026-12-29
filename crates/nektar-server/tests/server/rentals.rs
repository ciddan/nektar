//! RunPod: set up from the page, and its pods rented, watched and ended.

use super::*;

#[tokio::test]
async fn runpod_is_set_up_from_the_page_and_its_key_kept_apart() {
    use std::os::unix::fs::PermissionsExt;

    let (nektar, runpod) = nektar_with_runpod().await;
    let before = call(&nektar, "GET", "/runpod", None, &PAGE).await.json();
    assert_eq!(before["has_key"], false);
    assert_eq!(before["settings"]["disk_gb"], 80);
    assert_eq!(before["settings"]["cap_usd"], 50);
    assert_eq!(before["settings"]["idle_minutes"], 10);
    assert_eq!(before["settings"]["gpus"].as_array().unwrap().len(), 2);
    // without a key, RunPod isn't asked
    let account = call(&nektar, "GET", "/runpod/account", None, &PAGE).await;
    assert_eq!(account.json()["problems"], json!([]));
    assert_eq!(runpod.requests(), Vec::<String>::new());

    let settings = json!({"template": RUNPOD_TEMPLATE, "gpus": ["NVIDIA GeForce RTX 5090"],
                          "disk_gb": 80, "cap_usd": 20, "idle_minutes": 10, "key": RUNPOD_KEY});
    let saved = call(&nektar, "POST", "/runpod/settings", Some(settings), &CHANGE).await;
    assert_eq!(saved.status, 200, "{}", saved.text());
    assert_eq!(saved.json()["has_key"], true);
    assert_eq!(saved.json()["settings"]["cap_usd"], 20);
    assert!(
        !saved.text().contains(RUNPOD_KEY),
        "the key never goes back to the page"
    );

    // what is the default isn't written, and the key is in a file of its own
    let config = fs::read_to_string(nektar.dir.path().join("config.toml")).unwrap();
    assert!(config.contains("[runpod]") && config.contains("cap_usd = 20"));
    assert!(!config.contains("disk_gb") && !config.contains(RUNPOD_KEY));
    let key_file = nektar.dir.path().join("runpod-api-key");
    assert_eq!(fs::read_to_string(&key_file).unwrap().trim(), RUNPOD_KEY);
    assert_eq!(
        fs::metadata(&key_file).unwrap().permissions().mode() & 0o777,
        0o600
    );

    let account = call(&nektar, "GET", "/runpod/account", None, &PAGE).await;
    assert!(!account.text().contains("RUNPOD_SECRET"), "no variables");
    let account = account.json();
    assert_eq!(account["problems"], json!([]));
    assert_eq!(account["balance"], 42.18);
    assert_eq!(account["template"]["image"], "ostris/aitoolkit:0.14.8");
    assert_eq!(account["template"]["volume_gb"], 20);
    // the Secure Cloud's NVIDIA cards only, the cheapest first
    let gpus: Vec<(&str, f64, &str)> = account["gpus"]
        .as_array()
        .unwrap()
        .iter()
        .map(|gpu| {
            (
                gpu["name"].as_str().unwrap(),
                gpu["price"].as_f64().unwrap(),
                gpu["stock"].as_str().unwrap(),
            )
        })
        .collect();
    assert_eq!(
        gpus,
        [
            ("RTX 5090", 1.39, "none"),
            ("RTX PRO 6000", 2.69, "low"),
            ("RTX PRO 6000 WK", 2.79, "high"),
        ]
    );

    // saved again without a key, it keeps the one there is; with null, it goes
    let again = json!({"template": RUNPOD_TEMPLATE});
    let status = call(&nektar, "POST", "/runpod/settings", Some(again), &CHANGE).await;
    assert_eq!(status.json()["has_key"], true);
    let without = json!({"key": null});
    let status = call(&nektar, "POST", "/runpod/settings", Some(without), &CHANGE).await;
    assert_eq!(status.json()["has_key"], false);
    assert!(!key_file.exists());
}

#[tokio::test]
async fn a_runpod_key_without_a_permission_still_gets_the_rest() {
    let (nektar, runpod) = nektar_with_runpod().await;
    let settings = json!({"template": RUNPOD_TEMPLATE, "key": RUNPOD_KEY});
    call(&nektar, "POST", "/runpod/settings", Some(settings), &CHANGE).await;
    runpod.refuse("/templates/");
    let account = call(&nektar, "GET", "/runpod/account", None, &PAGE).await;
    let account = account.json();
    assert_eq!(
        account["problems"],
        json!(["The API key lacks a permission RunPod wants for this: templates:read."])
    );
    assert_eq!(account["template"], Value::Null);
    assert_eq!(account["balance"], 42.18);

    // a wrong key is refused for each, and told once
    let settings = json!({"template": RUNPOD_TEMPLATE, "key": "rpa_wrong"});
    call(&nektar, "POST", "/runpod/settings", Some(settings), &CHANGE).await;
    let account = call(&nektar, "GET", "/runpod/account", None, &PAGE).await;
    assert_eq!(
        account.json()["problems"],
        json!(["RunPod refused the API key."])
    );
}

#[tokio::test]
async fn runpod_settings_that_make_no_sense_are_refused_and_nothing_is_saved() {
    let (nektar, _runpod) = nektar_with_runpod().await;
    for (bad, why) in [
        (json!({"template": "../pods"}), "not a template's id"),
        (json!({"cap_usd": 0}), "The cap"),
        (json!({"disk_gb": 10}), "The disk"),
        (json!({"idle_minutes": 100_000}), "The idle minutes"),
        (json!({"key": "two words"}), "one word"),
        (json!({"key": 5}), "one word"),
    ] {
        let reply = call(
            &nektar,
            "POST",
            "/runpod/settings",
            Some(bad.clone()),
            &CHANGE,
        )
        .await;
        assert_eq!(reply.status, 400, "{bad}");
        assert!(reply.text().contains(why), "{bad}: {}", reply.text());
    }
    assert!(!nektar.dir.path().join("config.toml").exists());
    assert!(!nektar.dir.path().join("runpod-api-key").exists());
}

#[tokio::test]
async fn a_pod_is_rented_when_approved_and_ends_when_told() {
    let (nektar, runpod) = nektar_to_rent().await;
    let none = call(&nektar, "GET", "/runpod/pods", None, &PAGE).await;
    assert_eq!(none.json(), Value::Null);
    left_alone(&runpod).await;
    assert_eq!(runpod.requests(), Vec::<String>::new(), "nothing to tend");

    rent(&nektar, approval()).await;
    let ready = when_ready(&nektar).await;
    assert_eq!(ready["open"], true);
    assert_eq!(ready["pods"][0]["price"], 2.69);
    assert_eq!(ready["pods"][0]["data_center"], "US-NC-1");
    let pods = runpod.pods();
    assert_eq!(pods.len(), 1);
    let made = &pods[0].request;
    assert_eq!(made["cloud"], "SECURE");
    assert_eq!(made["disk"], 80);
    assert_eq!(made["gpu"]["count"], 1);
    assert!(pods[0].name.starts_with("nektar-"));
    let password = made["env"]["AI_TOOLKIT_AUTH"].as_str().unwrap();
    assert!(password.len() >= 32);
    // for the user to open AI Toolkit's own page with
    let toolkit = &ready["pods"][0]["toolkit"];
    assert_eq!(toolkit["password"], password);
    let address = toolkit["address"].as_str().unwrap();
    assert!(address.ends_with(&format!("/proxy/{}", pods[0].id)));

    // one at a time
    let again = call(&nektar, "POST", "/runpod/pods", Some(approval()), &CHANGE).await;
    assert_eq!(again.status, 409);

    end_rental(&nektar, &ready).await;
    let over = when_over(&nektar).await;
    assert_eq!(over["why"], "You ended it.");
    assert_eq!(state_of(&over), "gone");
    assert_eq!(over["pods"][0]["toolkit"], Value::Null);
    assert!(runpod.pods().is_empty());
    // and then RunPod is left alone
    comes_to_rest(
        "what RunPod is asked",
        Duration::from_millis(200),
        async || runpod.requests().len(),
    )
    .await;
}

#[tokio::test]
async fn an_approval_that_makes_no_sense_rents_nothing() {
    let (nektar, _runpod) = nektar_with_runpod().await;
    let reply = call(&nektar, "POST", "/runpod/pods", Some(approval()), &CHANGE).await;
    assert_eq!(reply.status, 409, "no key yet: {}", reply.text());

    let (nektar, runpod) = nektar_to_rent().await;
    for (field, bad) in [
        ("gpus", json!([])),
        ("gpus", json!([{"id": "a", "price": 0}])),
        ("cap_usd", json!(0)),
        ("cap_usd", json!(5000)),
    ] {
        let mut approval = approval();
        approval[field] = bad;
        let reply = call(&nektar, "POST", "/runpod/pods", Some(approval), &CHANGE).await;
        assert_eq!(reply.status, 400, "{field}: {}", reply.text());
    }
    left_alone(&runpod).await;
    assert_eq!(runpod.requests(), Vec::<String>::new());
}

#[tokio::test]
async fn a_pod_whose_answer_was_lost_is_found_by_its_name_and_not_made_twice() {
    let (nektar, runpod) = nektar_to_rent().await;
    runpod.creates([Create::MadeButLost]);
    rent(&nektar, approval()).await;
    when_ready(&nektar).await;
    assert_eq!(runpod.pods().len(), 1);
    let creates = |requests: Vec<String>| requests.iter().filter(|r| *r == "POST /v2/pods").count();
    assert_eq!(creates(runpod.requests()), 1);
}

#[tokio::test]
async fn a_pod_that_was_never_made_is_looked_for_a_while_and_then_asked_for_again() {
    let (nektar, runpod) = nektar_to_rent().await;
    runpod.creates([Create::Lost]);
    rent(&nektar, approval()).await;
    a_few_looks(&runpod).await;
    assert!(runpod.pods().is_empty(), "it may still come");
    nektar.server.pass_time(3 * MINUTE);
    let ready = when_ready(&nektar).await;
    assert_eq!(ready["pods"].as_array().unwrap().len(), 2);
    assert_eq!(runpod.pods().len(), 1);
}

#[tokio::test]
async fn a_server_cut_off_while_making_a_pod_goes_on_with_it() {
    let (nektar, runpod) = nektar_to_rent().await;
    runpod.creates([Create::MadeAndSilent]);
    rent(&nektar, approval()).await;
    rental_when(&nektar, "asked for", |r| state_of(r) == "creating").await;
    eventually("a pod is made", async || !runpod.pods().is_empty()).await;
    let nektar = nektar.restart().await;
    let ready = when_ready(&nektar).await;
    assert_eq!(runpod.pods().len(), 1);

    // cut off again with the pod told to end, which RunPod wouldn't do yet
    runpod.undying(true);
    end_rental(&nektar, &ready).await;
    let ending = rental_when(&nektar, "in trouble", |r| r["trouble"].is_string()).await;
    assert_eq!(state_of(&ending), "ending");
    let name = runpod.pods()[0].name.clone();
    assert!(ending["trouble"].as_str().unwrap().contains(&name));
    let nektar = nektar.restart().await;
    a_few_looks(&runpod).await;
    assert_eq!(runpod.pods().len(), 1);
    runpod.undying(false);
    when_over(&nektar).await;
    assert!(runpod.pods().is_empty());
}

#[tokio::test]
async fn slow_pods_are_thrown_away_and_three_are_tried_under_one_approval() {
    let (nektar, runpod) = nektar_to_rent().await;
    runpod.toolkit(FakeToolkit::Down);
    rent(&nektar, approval()).await;
    for tried in 1..=3 {
        rental_when(&nektar, "starting", |r| {
            state_of(r) == "starting" && r["pods"].as_array().unwrap().len() == tried
        })
        .await;
        let pods = runpod.pods();
        assert_eq!(pods.len(), 1, "one at a time");
        // elsewhere than where the first was slow, while there is somewhere else
        let center = if tried == 2 { "EU-RO-1" } else { "US-NC-1" };
        assert_eq!(pods[0].data_center, center);
        a_few_looks(&runpod).await;
        assert_eq!(runpod.pods()[0].id, pods[0].id, "it has its five minutes");
        nektar.server.pass_time(5 * MINUTE);
    }
    let over = when_over(&nektar).await;
    assert_eq!(over["why"], "3 pods were tried, and none got ready.");
    assert_eq!(over["pods"][2]["why"], "AI Toolkit wasn't up in time.");
    assert!(runpod.pods().is_empty());
}

#[tokio::test]
async fn a_pod_for_a_base_model_is_ready_once_the_model_is_there() {
    let (nektar, runpod) = nektar_to_rent().await;
    runpod.downloaded(12_000_000_000, false);
    train(&nektar, &["mira"]).await;
    rent(&nektar, approval()).await;
    let seen = rental_when(&nektar, "downloading", |r| {
        r["pods"][0]["download"]["done_bytes"] == 12_000_000_000_u64
    })
    .await;
    assert_eq!(state_of(&seen), "starting");
    runpod.downloaded(26_300_000_000, true);
    when_ready(&nektar).await;
}

#[tokio::test]
async fn gpus_are_tried_in_order_and_never_above_the_price_approved() {
    let (nektar, runpod) = nektar_to_rent().await;
    runpod.creates([Create::Refused(400, "no capacity")]);
    let rental = rent(&nektar, approval()).await;
    let ready = when_ready(&nektar).await;
    assert_eq!(ready["pods"].as_array().unwrap().len(), 1);
    assert_eq!(ready["pods"][0]["price"], 2.79);
    end_rental(&nektar, &rental).await;
    when_over(&nektar).await;

    // no money: the next GPU isn't asked for
    runpod.creates([Create::Refused(402, "insufficient balance")]);
    rent(&nektar, approval()).await;
    let over = when_over(&nektar).await;
    assert_eq!(over["why"], "The RunPod account hasn't enough money.");
    assert_eq!(over["pods"], json!([]));

    // dearer than when it was approved
    runpod.set_price(3.5);
    let mut one = approval();
    one["gpus"].as_array_mut().unwrap().truncate(1);
    rent(&nektar, one).await;
    let over = when_over(&nektar).await;
    let why = "RunPod's price has gone up since you approved it.";
    assert_eq!(over["why"], why);
    assert!(runpod.pods().is_empty());

    // and none free: it waits, says so, and doesn't wait for ever
    let mut busy = approval();
    busy["gpus"] = json!([{"id": "NVIDIA GeForce RTX 5090", "price": 1.39}]);
    rent(&nektar, busy).await;
    let waiting = rental_when(&nektar, "waiting", |r| r["trouble"].is_string()).await;
    assert_eq!(waiting["open"], true);
    nektar.server.pass_time(10 * MINUTE);
    let over = when_over(&nektar).await;
    assert!(over["why"].as_str().unwrap().starts_with("No pod could"));
}

#[tokio::test]
async fn an_idle_pod_ends_after_the_minutes_in_settings() {
    let (nektar, runpod) = nektar_to_rent().await;
    rent(&nektar, approval()).await;
    when_ready(&nektar).await;
    a_few_looks(&runpod).await;
    nektar.server.pass_time(9 * MINUTE);
    a_few_looks(&runpod).await;
    assert_eq!(runpod.pods().len(), 1);
    nektar.server.pass_time(MINUTE);
    let over = when_over(&nektar).await;
    assert_eq!(over["why"], "It had nothing to train.");
    assert!(runpod.pods().is_empty());
}

#[tokio::test]
async fn a_pod_is_leased_a_while_at_a_time_and_ends_at_its_cap() {
    let (nektar, runpod) = nektar_with_runpod().await;
    // no pod is idle for so long here
    let settings = json!({"template": RUNPOD_TEMPLATE, "key": RUNPOD_KEY, "idle_minutes": 240});
    call(&nektar, "POST", "/runpod/settings", Some(settings), &CHANGE).await;
    let mut approval = approval();
    approval["cap_usd"] = json!(10); // 3 hours 43 minutes of it
    rent(&nektar, approval).await;
    when_ready(&nektar).await;
    let first = runpod.pods()[0].stop_at.clone();
    nektar.server.pass_time(10 * MINUTE);
    a_few_looks(&runpod).await;
    assert_eq!(runpod.pods()[0].stop_at, first, "not for a few minutes");
    nektar.server.pass_time(55 * MINUTE);
    let moved = lease_moved(&runpod, &first).await;
    // to the end of the cap, which is sooner than three hours on
    assert!(moved > first);
    nektar.server.pass_time(90 * MINUTE);
    a_few_looks(&runpod).await;
    assert_eq!(runpod.pods()[0].stop_at, moved, "never past the cap");
    nektar.server.pass_time(65 * MINUTE);
    let over = when_over(&nektar).await;
    assert_eq!(over["why"], "It reached its cap of $10.");
    let spent = over["spent"].as_f64().unwrap();
    assert!(spent > 9.0 && spent <= 10.0, "{spent}");
    assert!(runpod.pods().is_empty());
}

#[tokio::test]
async fn a_pod_runpod_ended_or_lets_anyone_into_is_not_kept() {
    let (nektar, runpod) = nektar_to_rent().await;
    rent(&nektar, approval()).await;
    when_ready(&nektar).await;
    runpod.lose_pods();
    let over = when_over(&nektar).await;
    assert_eq!(over["why"], "RunPod ended the pod.");
    assert_eq!(over["pods"].as_array().unwrap().len(), 1, "no other");

    // stopped at the end of its lease, as while Nektar was off: its disk still costs
    rent(&nektar, approval()).await;
    when_ready(&nektar).await;
    runpod.set_status("EXITED");
    let over = when_over(&nektar).await;
    assert_eq!(over["why"], "RunPod stopped the pod.");
    assert!(runpod.pods().is_empty());

    runpod.toolkit(FakeToolkit::Open);
    rent(&nektar, approval()).await;
    let over = when_over(&nektar).await;
    let why = over["why"].as_str().unwrap();
    assert!(why.contains("without the password"), "{why}");
    assert!(runpod.pods().is_empty());
}

#[tokio::test]
async fn pods_nektar_did_not_make_are_shown_and_left_alone() {
    let (nektar, runpod) = nektar_to_rent().await;
    runpod.add_pod("nektar-from-elsewhere");
    runpod.add_pod("the user's own");
    let account = call(&nektar, "GET", "/runpod/account", None, &PAGE).await;
    assert_eq!(account.json()["strays"], json!(["nektar-from-elsewhere"]));
    let rental = rent(&nektar, approval()).await;
    when_ready(&nektar).await;
    end_rental(&nektar, &rental).await;
    when_over(&nektar).await;
    let left: Vec<String> = runpod.pods().into_iter().map(|pod| pod.name).collect();
    assert_eq!(left, ["nektar-from-elsewhere", "the user's own"]);
}

#[tokio::test]
async fn the_key_that_can_end_a_pod_is_kept_while_there_is_one() {
    let (nektar, runpod) = nektar_to_rent().await;
    let rental = rent(&nektar, approval()).await;
    when_ready(&nektar).await;
    let change = async |key: Value| {
        let settings = json!({"template": RUNPOD_TEMPLATE, "key": key});
        let path = "/runpod/settings";
        call(&nektar, "POST", path, Some(settings), &CHANGE)
            .await
            .status
    };
    assert_eq!(change(Value::Null).await, 409);
    assert_eq!(change(json!("rpa_wrong")).await, 409);
    assert_eq!(change(json!(RUNPOD_KEY)).await, 200);
    end_rental(&nektar, &rental).await;
    when_over(&nektar).await;
    assert!(runpod.pods().is_empty());
    assert_eq!(change(Value::Null).await, 200);
}
