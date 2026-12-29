//! Code the model runs in the sandbox: the files it reads and writes, and how it is stopped.

use super::*;

#[tokio::test]
async fn settings_build_the_sandbox_and_follow_the_build() {
    let without = nektar().await;
    let status = call(&without, "GET", "/sandbox", None, &PAGE).await.json();
    assert_eq!(
        (status["podman"].as_bool(), status["image"].as_bool()),
        (Some(false), Some(false))
    );
    let refused = call(&without, "POST", "/sandbox/build", Some(json!({})), &PAGE).await;
    assert_eq!(refused.status, 409);
    assert!(
        refused.json()["error"]
            .as_str()
            .unwrap()
            .contains("Podman isn't installed")
    );

    let dir = tempfile::tempdir().unwrap();
    let nektar = nektar_with(Options {
        podman: Some(fake_podman(dir.path())),
        ..Options::default()
    })
    .await;
    let status = call(&nektar, "GET", "/sandbox", None, &PAGE).await.json();
    assert_eq!(
        (status["podman"].as_bool(), status["image"].as_bool()),
        (Some(true), Some(false))
    );
    assert_eq!(
        call(&nektar, "POST", "/sandbox/build", Some(json!({})), &[])
            .await
            .status,
        403
    );

    let started = call(&nektar, "POST", "/sandbox/build", Some(json!({})), &PAGE).await;
    assert_eq!(started.status, 202);
    let status = eventually("the build ends", async || {
        let status = call(&nektar, "GET", "/sandbox", None, &PAGE).await.json();
        found_if(status["building"] == false, status)
    })
    .await;
    assert_eq!(status["image"], true);
    assert_eq!(status["failed"], Value::Null);
    assert_eq!(
        status["output"].as_array().unwrap().last().unwrap(),
        "COMMIT localhost/nektar-sandbox:4"
    );
    assert!(
        status["inventory"]
            .as_str()
            .unwrap()
            .starts_with("Python 3.13")
    );
}

#[tokio::test]
async fn the_model_runs_code_on_the_attached_files_and_the_user_gets_what_it_writes() {
    let dir = tempfile::tempdir().unwrap();
    let nektar = sandboxed(dir.path()).await;
    let headers = [PAGE[0], ("Content-Type", "text/plain")];
    let notes = b"The NPU is fast.";
    let stored = call_raw(&nektar, "POST", "/store/files", Some(notes), &headers).await;
    let hash = stored.json()["hash"].as_str().unwrap().to_owned();
    let mut asked = question("q1", None, "What do my notes say?");
    asked["files"] = json!([{"name": "notes.txt", "hash": hash, "mime": "text/plain", "size": 16}]);
    let code = "print(open('in/notes.txt').read())\nopen('out/answer.txt', 'w').write('42')";
    nektar
        .flm
        .call_tool("run", json!({"language": "python", "code": code}));

    let start = turn_request("chat", asked, "r1", json!({"model": "qwen3:0.6b"}));
    let started = call(&nektar, "POST", "/turns", Some(start), &PAGE).await;
    assert_eq!(started.status, 200, "{}", started.text());
    let reply = finished_reply(&nektar, "chat", "r1").await;
    assert_eq!(reply["finish"], "stop", "{reply}");
    assert_eq!(reply["content"], "Hello there!");
    // where the round of tool calls ended, for the page to draw the work in order: nothing
    // written before the call, then its one step; the answer after
    assert_eq!(
        reply["rounds"],
        json!([{"reasoning": 0, "content": 0, "steps": 1}])
    );
    assert!(reply["stats"]["took"].as_f64().unwrap() > 0.0, "{reply}");

    // the step, for the page
    let step = &reply["steps"][0];
    assert_eq!(
        (
            &step["kind"],
            &step["language"],
            &step["code"],
            &step["state"]
        ),
        (&json!("run"), &json!("python"), &json!(code), &json!("ok")),
        "{step}"
    );
    assert_eq!(step["exit"], 0);
    // and the last line's value, as a notebook shows it: what write answers
    assert_eq!(step["stdout"], "The NPU is fast.\n2\n");
    assert_eq!(step["files"], json!(["answer.txt"]));
    // the file written, in the store, named on the reply
    let file = &reply["files"][0];
    assert_eq!(
        (&file["name"], &file["mime"], &file["size"]),
        (&json!("answer.txt"), &json!("text/plain"), &json!(2))
    );
    let path = format!("/store/attachments/{}", file["hash"].as_str().unwrap());
    assert_eq!(call(&nektar, "GET", &path, None, &PAGE).await.body, b"42");

    // the model: told of the tool, the sandbox and the file, then given what the run printed
    let requests = nektar.flm.requests();
    let first = &requests[0];
    let tool = first["tools"]
        .as_array()
        .unwrap()
        .iter()
        .find(|t| t["function"]["name"] == "run")
        .expect("the run tool offered");
    let description = tool["function"]["description"].as_str().unwrap();
    assert!(description.contains("Python 3.13 (fake), with Pillow."));
    let asked = first["messages"].as_array().unwrap().last().unwrap();
    assert_eq!(
        asked["content"],
        "What do my notes say?\n\n(In /work/in: notes.txt.)"
    );
    let system = first["messages"][0]["content"].as_str().unwrap();
    assert!(system.contains("run tool"), "{system}");
    let answered = requests[1]["messages"].as_array().unwrap().last().unwrap();
    assert_eq!(answered["role"], "tool");
    assert_eq!(
        answered["content"],
        "Exit code 0.\n\nOutput:\nThe NPU is fast.\n2\n\n\nFiles in /work/out: answer.txt (2 bytes, \
         written now).\n\nThe user can download: answer.txt.\n\n19 of 20 runs left in this \
         answer."
    );
    // the turn's folder goes with it, once the conversation is named
    let folder = dir.path().join("data/sandbox/r1");
    eventually("the turn's folder is gone", async || !folder.exists()).await;

    // the next question's code finds the file written, and the model what it ran
    nektar.flm.call_tool(
        "run",
        json!({"language": "bash", "code": "cat in/answer.txt; ls in"}),
    );
    let next = turn_request(
        "chat",
        question("q2", Some("r1"), "And now?"),
        "r2",
        json!({"model": "qwen3:0.6b"}),
    );
    let started = call(&nektar, "POST", "/turns", Some(next), &PAGE).await;
    assert_eq!(started.status, 200, "{}", started.text());
    let reply = finished_reply(&nektar, "chat", "r2").await;
    assert_eq!(reply["steps"][0]["stdout"], "42answer.txt\nnotes.txt\n");
    let sent = nektar
        .flm
        .requests()
        .into_iter()
        .rfind(|r| r["messages"].as_array().unwrap().last().unwrap()["content"] == "And now?")
        .unwrap();
    // the tools as they were, for the model to go on from what it has read: the file written
    // named with the run that wrote it
    assert_eq!(sent["tools"], first["tools"]);
    let messages = sent["messages"].as_array().unwrap();
    let ran = messages
        .iter()
        .position(|m| m["tool_calls"][0]["id"] == "call_step_1_0")
        .expect("the first answer's run, sent again");
    assert_eq!(
        messages[ran]["tool_calls"][0]["function"]["arguments"],
        json!({"language": "python", "code": code}).to_string()
    );
    assert_eq!(
        messages[ran + 1]["content"],
        "Exit code 0.\n\nOutput:\nThe NPU is fast.\n2\n\n\nIt wrote: answer.txt.\n\nLater code \
         finds them in /work/in: answer.txt."
    );
    assert_eq!(messages[ran + 2]["content"], "Hello there!");
}

#[tokio::test]
async fn code_is_run_only_with_the_setting_on_and_the_sandbox_built() {
    let dir = tempfile::tempdir().unwrap();
    let nektar = sandboxed(dir.path()).await;
    // the reply's request, not the title's after it
    let offered = |nektar: &Nektar| {
        let requests = nektar.flm.requests();
        let sent = requests
            .iter()
            .rfind(|r| r["messages"].as_array().unwrap().last().unwrap()["content"] == "Hi")
            .unwrap();
        // the sandbox's tools: running code, cloning the repositories it reads, and installing
        // the packages it imports
        let names: Vec<Value> = sent["tools"]
            .as_array()
            .into_iter()
            .flatten()
            .map(|t| t["function"]["name"].clone())
            .filter(|name| name == "run" || name == "clone_repo" || name == "install_packages")
            .collect();
        match names.len() {
            0 => false,
            3 => true,
            _ => panic!("one of the sandbox's tools without the other: {names:?}"),
        }
    };
    let ask = |n: u32| {
        turn_request(
            &format!("c{n}"),
            question("q1", None, "Hi"),
            "r1",
            json!({"model": "qwen3:0.6b"}),
        )
    };
    whole_turn(&nektar, ask(1)).await;
    assert!(offered(&nektar));

    fs::remove_file(dir.path().join("podman/image")).unwrap();
    whole_turn(&nektar, ask(2)).await;
    assert!(!offered(&nektar), "no image");

    fs::write(dir.path().join("podman/image"), "").unwrap();
    let off = json!({"advancedTools": false});
    call(&nektar, "PUT", "/store/settings", Some(off), &PAGE).await;
    whole_turn(&nektar, ask(3)).await;
    assert!(!offered(&nektar), "the setting off");
}

#[tokio::test]
async fn a_reply_stopped_while_code_runs_stops_its_container() {
    let dir = tempfile::tempdir().unwrap();
    let nektar = sandboxed(dir.path()).await;
    fs::write(dir.path().join("podman/hang"), "").unwrap();
    nektar
        .flm
        .call_tool("run", json!({"language": "bash", "code": "sleep 100"}));
    let start = turn_request(
        "chat",
        question("q1", None, "Wait"),
        "r1",
        json!({"model": "qwen3:0.6b"}),
    );
    let started = call(&nektar, "POST", "/turns", Some(start), &PAGE).await;
    let turn = started.json()["turn"].as_str().unwrap().to_owned();
    podman_called(dir.path(), "exec --interactive").await;

    let stopped = call(&nektar, "POST", &format!("/turns/{turn}/stop"), None, &PAGE).await;
    assert_eq!(stopped.status, 204);
    let reply = finished_reply(&nektar, "chat", "r1").await;
    assert_eq!(reply["finish"], "aborted");
    // saved as stopped, not as going on
    assert_eq!(reply["steps"][0]["state"], "stopped");
    podman_called(dir.path(), "rm --force --time 0 nektar-sandbox-").await;
}

#[tokio::test]
async fn a_server_that_stops_removes_its_answers_containers() {
    let dir = tempfile::tempdir().unwrap();
    let nektar = sandboxed(dir.path()).await;
    nektar
        .flm
        .call_tool("run", json!({"language": "bash", "code": "sleep 100"}));
    let start = turn_request(
        "chat",
        question("q1", None, "Wait"),
        "r1",
        json!({"model": "qwen3:0.6b"}),
    );
    let started = call(&nektar, "POST", "/turns", Some(start), &PAGE).await;
    assert_eq!(started.status, 200, "{}", started.text());
    podman_called(dir.path(), "exec --interactive").await;
    let containers = dir.path().join("podman/containers");
    assert_eq!(fs::read_dir(&containers).unwrap().count(), 1);

    nektar.server.shutdown().await;
    // gone as the server stopped, not after
    assert_eq!(fs::read_dir(&containers).unwrap().count(), 0);
    let log = fs::read_to_string(dir.path().join("podman/log")).unwrap();
    assert!(
        log.lines()
            .any(|l| l.starts_with("ps --all --quiet --filter label=")),
        "{log}"
    );
}
