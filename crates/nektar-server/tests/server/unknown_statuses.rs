//! A pod or a training in a state Nektar doesn't know: it goes on as it did, and what is said of
//! it, if it comes to nothing, names the word.

use super::*;

#[tokio::test]
async fn a_pod_in_a_state_nektar_doesn_t_know_is_kept_and_named_when_it_isn_t_up_in_time() {
    let (nektar, runpod) = nektar_to_rent().await;
    rent(&nektar, approval()).await;
    when_ready(&nektar).await;
    // one that is ready isn't ended for it
    let ready = runpod.pods()[0].id.clone();
    runpod.set_status("MIGRATING");
    a_few_looks().await;
    assert_eq!(runpod.pods()[0].id, ready);
    runpod.set_status("RUNNING");
    let rental = when_ready(&nektar).await;
    assert_eq!(rental["open"], true, "{rental}");
    end_rental(&nektar, &rental).await;
    when_over(&nektar).await;

    // and one that starts has its time
    runpod.toolkit(FakeToolkit::Down);
    rent(&nektar, approval()).await;
    while runpod.pods().is_empty() {
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    let first = runpod.pods()[0].id.clone();
    runpod.set_status("MIGRATING");
    a_few_looks().await;
    assert_eq!(runpod.pods()[0].id, first);
    nektar.server.pass_time(5 * MINUTE);
    let given_up = |r: &Value| r["open"] == true && r["pods"][0]["why"].is_string();
    let rental = rental_when(&nektar, "given up", given_up).await;
    assert_eq!(
        rental["pods"][0]["why"],
        "AI Toolkit wasn't up in time. RunPod gave its status as \"MIGRATING\", which Nektar \
         doesn't know."
    );
}

#[tokio::test]
async fn a_training_in_a_state_nektar_doesn_t_know_waits_and_is_named_when_nothing_comes_of_it() {
    let (nektar, runpod) = nektar_to_rent().await;
    runpod.downloaded(26_300_000_000, true);
    give_at_once(&nektar, 1).await;
    train(&nektar, &["mira"]).await;
    rent(&nektar, approval()).await;
    training_is(&nektar, "mira", "training").await;
    when_ready(&nektar).await;
    runpod.set_job("mira", |job| job.status = "resting".to_owned());
    a_few_looks().await;
    training_is(&nektar, "mira", "training").await;
    nektar.server.pass_time(30 * MINUTE);
    let failed = training_is(&nektar, "mira", "failed").await;
    assert_eq!(
        failed["why"],
        "Nothing came of it for 30 minutes. AI Toolkit gave its status as \"resting\", which \
         Nektar doesn't know."
    );
}
