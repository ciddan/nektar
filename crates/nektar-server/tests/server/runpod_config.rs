//! A config file that can't be read, with a pod rented: the pod keeps the limits the file had
//! when it last could be read, and none are made up for it when it never could.

use super::*;

async fn limit(nektar: &Nektar, limits: Value) {
    let settings = json!({"template": RUNPOD_TEMPLATE, "limits": limits});
    let saved = call(nektar, "POST", "/runpod/settings", Some(settings), &CHANGE).await;
    assert_eq!(saved.status, 200, "{}", saved.text());
}

/// Waits until the watcher has asked RunPod a few times more: it has looked at the pod since.
async fn looked_again(runpod: &FakeRunPod) {
    let asked = runpod.requests().len();
    for _ in 0..500 {
        if runpod.requests().len() >= asked + 3 {
            return;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    panic!("the watcher didn't look at the pod again");
}

/// Puts a mistake in the config file, in a table that isn't RunPod's. Answers the file as it was.
fn mistype(nektar: &Nektar) -> String {
    let file = nektar.dir.path().join("config.toml");
    let text = fs::read_to_string(&file).unwrap();
    fs::write(&file, format!("{text}\n[llama_server\n")).unwrap();
    text
}

#[tokio::test]
async fn a_pod_keeps_the_limits_it_had_when_the_config_file_can_no_longer_be_read() {
    let (nektar, runpod) = nektar_to_rent().await;
    let longer = json!({"pods_tried": 1, "judged_minutes": 20, "ready_minutes": 30});
    limit(&nektar, longer).await;
    runpod.toolkit(FakeToolkit::Down);
    rent(&nektar, approval()).await;
    rental_when(&nektar, "starting", |r| state_of(r) == "starting").await;

    mistype(&nektar);
    // by the defaults it would be given up after 5 minutes, and two more tried after it
    nektar.server.pass_time(19 * MINUTE);
    looked_again(&runpod).await;
    let waiting = call(&nektar, "GET", "/runpod/pods", None, &PAGE)
        .await
        .json();
    assert_eq!(state_of(&waiting), "starting", "{waiting}");
    assert_eq!(waiting["pods"].as_array().unwrap().len(), 1, "{waiting}");
    nektar.server.pass_time(MINUTE);
    let over = when_over(&nektar).await;
    assert_eq!(over["why"], "The one pod tried didn't get ready.");
    assert_eq!(over["pods"].as_array().unwrap().len(), 1, "{over}");
}

#[tokio::test]
async fn a_pod_is_left_as_it_is_while_a_config_file_never_read_can_t_be() {
    let (nektar, runpod) = nektar_to_rent().await;
    rent(&nektar, approval()).await;
    when_ready(&nektar).await;

    // the server starts again with a mistake in the file: it has no limits to go by
    let text = mistype(&nektar);
    let nektar = nektar.restart().await;
    let left = rental_when(&nektar, "said why", |r| r["trouble"].is_string()).await;
    let why = left["trouble"].as_str().unwrap();
    assert!(
        why.starts_with("The config file can't be read, so the pod is left as it is"),
        "{why}"
    );
    assert!(why.contains("config.toml is not valid TOML"), "{why}");
    assert_eq!(left["open"], true, "{left}");
    assert_eq!(state_of(&left), "ready", "{left}");
    assert_eq!(runpod.pods().len(), 1);

    // mended, the pod is tended again
    fs::write(nektar.dir.path().join("config.toml"), text).unwrap();
    let tended = rental_when(&nektar, "tended", |r| r["trouble"].is_null()).await;
    assert_eq!(state_of(&tended), "ready", "{tended}");
}
