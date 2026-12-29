//! The stand-ins refuse what the real services would, so that a test that passes with them says
//! something.

use super::*;

#[tokio::test]
async fn runpod_s_stand_in_makes_one_pod_of_a_request_that_comes_twice_and_none_without_a_key() {
    let runpod = FakeRunPod::start(0).await.unwrap();
    let create = async |key: Option<&str>| {
        let body = json!({
            "name": "nektar-1", "cloud": "SECURE", "stopAt": "2030-01-01T00:00:00Z",
            "templateId": RUNPOD_TEMPLATE, "env": {"AI_TOOLKIT_AUTH": "secret"},
        });
        let mut asked = reqwest::Client::new()
            .post(format!("{}/pods", runpod.url()))
            .bearer_auth(RUNPOD_KEY)
            .header("content-type", "application/json")
            .body(body.to_string());
        if let Some(key) = key {
            asked = asked.header("Idempotency-Key", key);
        }
        let answer = asked.send().await.unwrap();
        let status = answer.status().as_u16();
        let body: Value = serde_json::from_str(&answer.text().await.unwrap()).unwrap();
        (status, body["id"].clone())
    };
    assert_eq!(create(None).await.0, 422);
    assert_eq!(create(Some("another")).await.0, 422);
    assert!(runpod.pods().is_empty());
    let first = create(Some("nektar-1")).await;
    assert_eq!(first.0, 201);
    assert_eq!(create(Some("nektar-1")).await, first);
    assert_eq!(runpod.pods().len(), 1);
}

#[test]
fn podman_s_stand_in_refuses_what_it_does_not_know() {
    let dir = tempfile::tempdir().unwrap();
    let podman = fake_podman(dir.path());
    fs::write(dir.path().join("podman/image"), "").unwrap();
    let there = dir.path().display();
    let refused = |args: &str| {
        let mut run = std::process::Command::new(&podman);
        let run = run.args(["run", "--detach", "--name", "one"]);
        let run = run.args(args.split_whitespace());
        let output = run.args(["localhost/nektar-sandbox:4", "wait"]).output();
        let output = output.unwrap();
        let said = String::from_utf8(output.stderr).unwrap();
        (!output.status.success()).then(|| said.lines().next().unwrap_or_default().to_owned())
    };
    for (args, why) in [
        ("--privileged", "unknown flag: --privileged"),
        ("--network=host", "unknown flag: --network=host"),
        ("--memory=lots", "invalid size: 'lots'"),
        ("--pids-limit=few", "invalid syntax"),
        ("--tmpfs /tmp:rw,exec", "invalid tmpfs option"),
        (
            "--security-opt seccomp=unconfined",
            "invalid --security-opt",
        ),
        (
            "-v /nowhere/at/all:/work/in:ro,z",
            "no such file or directory",
        ),
        (&format!("-v {there}:/work/in:ro"), "invalid option type"),
        (&format!("-v {there}:/etc:ro,z"), "mounts nothing there"),
    ] {
        let said = refused(args).unwrap_or_else(|| panic!("{args} is taken"));
        assert!(said.contains(why), "{args}: {said}");
    }
    let good = format!("--read-only --memory=2g --pids-limit=256 -v {there}:/work/in:ro,z");
    assert_eq!(refused(&good), None);
    let again = refused(&good).expect("its name is taken");
    assert!(again.contains("already in use"), "{again}");
}
