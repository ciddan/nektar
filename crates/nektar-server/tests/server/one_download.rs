//! One model download at a time, of whichever kind: FastFlowLM's and Hugging Face's, started at
//! the same moment, don't both run.

use super::*;

/// Stops download `job`, of the kind asked for at `path`, and waits until it has stopped.
async fn stop(nektar: &Nektar, path: &str, job: &Value) {
    let this = format!("{path}?id={}", job["id"].as_str().unwrap());
    let stopping = call(nektar, "DELETE", &this, None, &PAGE).await;
    assert_eq!(stopping.status, 202, "{}", stopping.text());
    for _ in 0..500 {
        let last = call(nektar, "GET", path, None, &PAGE).await.json();
        if last["phase"] == "cancelled" {
            return;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    panic!("the download didn't stop");
}

#[tokio::test]
async fn a_download_of_each_kind_started_at_once_leaves_one_running() {
    let root = tempfile::tempdir().unwrap();
    hf_repo(root.path());
    let hf = FakeHf::start(0, root.path().to_owned()).await.unwrap();
    // slowly, so that neither has ended when both have their answer
    hf.pace(20_000);
    let nektar = nektar_with(Options {
        flm_cli: true,
        hf_url: Some(hf.url()),
        ..Options::default()
    })
    .await;

    let from_hf = nektar.tiny_pull("tiny");
    let from_flm = json!({"model": PULL_MODEL});
    let (hf_said, flm_said) = tokio::join!(
        call(&nektar, "POST", "/llama/pull", Some(from_hf.clone()), &PAGE),
        call(&nektar, "POST", "/flm/pull", Some(from_flm.clone()), &PAGE),
    );
    let (started, refused, never) = match (hf_said.status, flm_said.status) {
        (202, 409) => (("/llama/pull", hf_said), flm_said, "/flm/pull"),
        (409, 202) => (("/flm/pull", flm_said), hf_said, "/llama/pull"),
        both => panic!("one starts and one is refused, not {both:?}"),
    };
    assert_eq!(
        refused.json()["error"],
        "A model download is already running."
    );
    // the one refused never began
    let none = call(&nektar, "GET", never, None, &PAGE).await.json();
    assert_eq!(none, Value::Null);

    // the one that started is stopped, and then the other kind can start
    let (path, job) = (started.0, started.1.json());
    assert_eq!(job["phase"], "downloading", "{job}");
    stop(&nektar, path, &job).await;
    let asked = if never == "/flm/pull" {
        from_flm
    } else {
        from_hf
    };
    let other = call(&nektar, "POST", never, Some(asked), &PAGE).await;
    assert_eq!(other.status, 202, "{}", other.text());
    stop(&nektar, never, &other.json()).await;
}
