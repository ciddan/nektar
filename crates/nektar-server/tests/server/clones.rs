//! Repositories the server clones for a conversation's code.

use super::*;

#[tokio::test]
async fn a_file_s_address_is_cloned_at_its_commit_or_its_branch_even_with_a_slash() {
    let dir = tempfile::tempdir().unwrap();
    let host = GitHost::start(dir.path());
    let first = host.commit("tools", &[("README.md", b"Tools, first.")]);
    host.commit("tools", &[("README.md", b"Tools, second.")]);
    host.branch("tools", "release/1.0", &[("docs/x.md", b"Released.")]);
    // the user's own host, its pages written as GitLab writes them
    let own = format!("127.0.0.1:{}", host.port);
    let nektar = cloning(dir.path(), &host, 200, &[&own]).await;
    let page = |rest: &str| format!("https://127.0.0.1:{}/tools/-/blob/{rest}", host.port);
    nektar.flm.call_tool(
        "clone_repo",
        json!({"url": page(&format!("{first}/README.md"))}),
    );
    nektar
        .flm
        .call_tool("clone_repo", json!({"url": page("release/1.0/docs/x.md")}));
    nektar
        .flm
        .call_tool("clone_repo", json!({"url": page("nope/README.md")}));
    let start = turn_request(
        "chat",
        question("q1", None, "Read them."),
        "r1",
        json!({"model": "qwen3:0.6b"}),
    );
    let started = call(&nektar, "POST", "/turns", Some(start), &PAGE).await;
    assert_eq!(started.status, 200, "{}", started.text());
    let reply = finished_reply(&nektar, "chat", "r1").await;
    let steps = reply["steps"].as_array().unwrap();
    let told = tool_answers(&nektar);
    let repo = format!("127.0.0.1:{}/tools", host.port);

    // a permalink: the commit it names, fetched on its own
    assert_eq!(
        (&steps[0]["state"], &steps[0]["ref"], &steps[0]["commit"]),
        (&json!("ok"), &json!(first), &json!(first)),
        "{}",
        steps[0]
    );
    assert!(
        told[0].contains("The file the address named is /work/in/repos/tools/README.md."),
        "{}",
        told[0]
    );
    // a branch with a slash in its name, told from the path by the repository's branches
    assert_eq!(steps[1]["ref"], "release/1.0", "{}", steps[1]);
    assert!(
        told[1].starts_with(&format!("Cloned {repo} (release/1.0) at commit")),
        "{}",
        told[1]
    );
    assert!(
        told[1].contains("The file the address named is /work/in/repos/tools/docs/x.md."),
        "{}",
        told[1]
    );
    // a name that is no branch: the default branch, and the model told so
    assert_eq!(steps[2]["state"], "ok", "{}", steps[2]);
    assert_eq!(steps[2]["ref"], Value::Null);
    assert!(
        told[2].contains(
            "nope in the address isn't a branch or tag of the repository, nor a whole commit \
             hash: its default branch was cloned."
        ),
        "{}",
        told[2]
    );
    assert!(
        told[2].ends_with("0 of 3 clones left in this answer."),
        "{}",
        told[2]
    );
}

#[tokio::test]
async fn the_server_clones_a_repository_that_the_conversation_s_later_code_reads() {
    let dir = tempfile::tempdir().unwrap();
    let host = GitHost::start(dir.path());
    let first = host.commit(
        "tools",
        &[
            ("README.md", b"Tools, first."),
            ("src/main.py", b"print(1)"),
        ],
    );
    // the user's own host, named by its address and port
    let own = format!("127.0.0.1:{}", host.port);
    let nektar = cloning(dir.path(), &host, 200, &[&own]).await;
    let url = host.url("tools");
    nektar.flm.call_tool("clone_repo", json!({"url": url}));
    nektar.flm.call_tool(
        "run",
        json!({"language": "bash", "code": "ls in/repos/tools; cat in/repos/tools/README.md"}),
    );
    let start = turn_request(
        "chat",
        question("q1", None, "What's in my tools?"),
        "r1",
        json!({"model": "qwen3:0.6b"}),
    );
    let started = call(&nektar, "POST", "/turns", Some(start), &PAGE).await;
    assert_eq!(started.status, 200, "{}", started.text());
    let reply = finished_reply(&nektar, "chat", "r1").await;
    assert_eq!(reply["finish"], "stop", "{reply}");

    // the step, for the page: where it is, at what commit, how large
    let step = &reply["steps"][0];
    let repo = format!("127.0.0.1:{}/tools", host.port);
    assert_eq!(
        (&step["kind"], &step["state"], &step["repo"], &step["url"]),
        (&json!("clone"), &json!("ok"), &json!(repo), &json!(url)),
        "{step}"
    );
    assert_eq!(step["commit"], first);
    assert_eq!(step["path"], "/work/in/repos/tools");
    assert!(step["size"].as_u64().unwrap() > 0);
    // the model told where it is and what it has; the code after it finds it
    let told = tool_answers(&nektar);
    assert!(
        told[0].starts_with(&format!(
            "Cloned {repo} at commit {first}: that commit only"
        )),
        "{}",
        told[0]
    );
    assert!(told[0].contains("/work/in/repos/tools"), "{}", told[0]);
    assert!(
        told[0].ends_with("Its top level:\nsrc/\nREADME.md\n\n2 of 3 clones left in this answer."),
        "{}",
        told[0]
    );
    assert_eq!(reply["steps"][1]["stdout"], "README.md\nsrc\nTools, first.");
    // kept with the conversation
    let kept = nektar.dir.path().join("data/repos/chat/tools");
    assert!(kept.join(".git").is_dir());

    // a later answer's code finds it without cloning again, and the model what it cloned
    nektar.flm.call_tool(
        "run",
        json!({"language": "bash", "code": "cat in/repos/tools/src/main.py"}),
    );
    let next = turn_request(
        "chat",
        question("q2", Some("r1"), "And the code?"),
        "r2",
        json!({"model": "qwen3:0.6b"}),
    );
    let started = call(&nektar, "POST", "/turns", Some(next), &PAGE).await;
    assert_eq!(started.status, 200, "{}", started.text());
    let reply = finished_reply(&nektar, "chat", "r2").await;
    assert_eq!(reply["steps"][0]["kind"], "run", "{reply}");
    assert_eq!(reply["steps"][0]["stdout"], "print(1)");
    let sent = nektar
        .flm
        .requests()
        .into_iter()
        .rfind(|r| r["messages"].as_array().unwrap().last().unwrap()["content"] == "And the code?")
        .unwrap();
    let messages = sent["messages"].as_array().unwrap();
    let cloned = messages
        .iter()
        .position(|m| m["tool_calls"][0]["id"] == "call_step_1_0")
        .expect("the first answer's clone, sent again");
    assert_eq!(
        messages[cloned + 1]["content"],
        format!(
            "Cloned {repo} at commit {first}, {}: in /work/in/repos/tools.",
            size_of(step["size"].as_u64().unwrap())
        )
    );

    // the same URL again fetches it afresh
    let second = host.commit("tools", &[("README.md", b"Tools, second.")]);
    nektar.flm.call_tool("clone_repo", json!({"url": url}));
    nektar.flm.call_tool(
        "run",
        json!({"language": "bash", "code": "cat in/repos/tools/README.md; ls in/repos"}),
    );
    let again = turn_request(
        "chat",
        question("q3", Some("r2"), "Fetch it again."),
        "r3",
        json!({"model": "qwen3:0.6b"}),
    );
    let started = call(&nektar, "POST", "/turns", Some(again), &PAGE).await;
    assert_eq!(started.status, 200, "{}", started.text());
    let reply = finished_reply(&nektar, "chat", "r3").await;
    assert_eq!(reply["steps"][0]["commit"], second, "{reply}");
    assert_eq!(reply["steps"][1]["stdout"], "Tools, second.tools\n");

    // a fork has them too, for the replies it copied
    let fork =
        json!({"into": "copy", "title": "Fork", "message": "r3", "leaf": "r3", "mode": "to"});
    let forked = call(
        &nektar,
        "POST",
        "/store/conversations/chat/fork",
        Some(fork),
        &PAGE,
    )
    .await;
    assert_eq!(forked.status, 200, "{}", forked.text());
    // and keeps them when the conversation it came from goes, with its repositories
    let deleted = call(&nektar, "DELETE", "/store/conversations/chat", None, &PAGE).await;
    assert_eq!(deleted.status, 204, "{}", deleted.text());
    assert!(!nektar.dir.path().join("data/repos/chat").exists());
    nektar.flm.call_tool(
        "run",
        json!({"language": "bash", "code": "cat in/repos/tools/README.md"}),
    );
    let in_fork = turn_request(
        "copy",
        question("q4", Some("r3"), "Still there?"),
        "r4",
        json!({"model": "qwen3:0.6b"}),
    );
    let started = call(&nektar, "POST", "/turns", Some(in_fork), &PAGE).await;
    assert_eq!(started.status, 200, "{}", started.text());
    let reply = finished_reply(&nektar, "copy", "r4").await;
    assert_eq!(reply["steps"][0]["stdout"], "Tools, second.", "{reply}");
    let told: Vec<String> = sent_tool_answers(&nektar, "Still there?");
    assert!(
        told.iter()
            .any(|t| t.starts_with(&format!("Cloned {repo} at commit {second}"))),
        "{told:?}"
    );
}

/// A size as the model is told it (`size_text` in turns/request.rs).
fn size_of(bytes: u64) -> String {
    match bytes {
        0..1000 => format!("{bytes} bytes"),
        1000..1_000_000 => format!("{} kB", (bytes as f64 / 1000.0).round()),
        _ => format!("{:.1} MB", bytes as f64 / 1e6),
    }
}

#[tokio::test]
async fn only_public_https_repositories_on_the_allowed_hosts_and_within_the_limit_are_cloned() {
    let dir = tempfile::tempdir().unwrap();
    let host = GitHost::start(dir.path());
    // random bytes, which don't compress: 2 MB, over the 1 MB allowed
    let mut noise = vec![0u8; 2 << 20];
    let mut x: u64 = 0x9E37_79B9_7F4A_7C15;
    for byte in &mut noise {
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        *byte = x.to_le_bytes()[0];
    }
    host.commit("big", &[("noise.bin", &noise)]);
    host.commit("small", &[("README.md", b"Small.")]);
    // the user's own host by its name, not by its address
    let nektar = cloning(dir.path(), &host, 1, &["localhost"]).await;

    // a host that isn't allowed, this machine's address unless the user names it, plain http
    // and a branch that isn't a name are refused before anything is asked of the network, and
    // don't count against the answer's three clones; the others are git's to answer
    let http = host.named_url("small").replace("https://", "http://");
    let calls = [
        json!({"url": "https://example.com/me/tools"}),
        json!({"url": host.url("small")}),
        json!({"url": http}),
        json!({"url": host.named_url("small"), "ref": "--upload-pack=touch"}),
        json!({"url": host.named_url("big")}),
        json!({"url": host.named_url("missing")}),
        json!({"url": host.named_url("small"), "ref": "nope"}),
        json!({"url": host.named_url("small")}),
    ];
    for args in &calls {
        nektar.flm.call_tool("clone_repo", args.clone());
    }
    let start = turn_request(
        "chat",
        question("q1", None, "Clone these."),
        "r1",
        json!({"model": "qwen3:0.6b"}),
    );
    let started = call(&nektar, "POST", "/turns", Some(start), &PAGE).await;
    assert_eq!(started.status, 200, "{}", started.text());
    let reply = finished_reply(&nektar, "chat", "r1").await;
    let steps = reply["steps"].as_array().unwrap();
    let told = tool_answers(&nektar);
    // Settings' size is the one the tool tells the model
    let tools = last_with_tools(&nektar)["tools"].to_string();
    assert!(tools.contains("at most 1 MB."), "{tools}");
    assert_eq!(steps.len(), 7, "{steps:?}");
    assert!(steps.iter().all(|s| s["state"] == "err"), "{steps:?}");
    let why: Vec<&str> = steps.iter().map(|s| s["err"].as_str().unwrap()).collect();
    assert_eq!(
        why[0],
        "example.com isn't a host repositories can be cloned from: only github.com, gitlab.com \
         and localhost. The user can add their own git hosts in Settings, under Running code."
    );
    assert_eq!(steps[0]["repo"], "https://example.com/me/tools");
    assert!(why[1].starts_with("127.0.0.1 isn't a host"), "{}", why[1]);
    assert!(
        why[2].starts_with("Only https URLs can be cloned"),
        "{}",
        why[2]
    );
    assert_eq!(why[3], "--upload-pack=touch isn't a branch or tag name.");
    assert_eq!(
        why[4],
        "The repository is larger than 1 MB, the most that can be cloned."
    );
    // the answers alone name what can do instead
    assert!(
        told[4].starts_with(&format!(
            "Error: {} download_file fetches single files by their own addresses",
            why[4]
        )),
        "{}",
        told[4]
    );
    assert!(why[5].contains("not found"), "{}", why[5]);
    assert!(
        why[6].contains("Remote branch nope not found"),
        "{}",
        why[6]
    );
    assert_eq!(
        told[0],
        format!(
            "Error: {} download_file fetches its files, or an archive of the repository, from \
             any public address.\n\n3 of 3 clones left in this answer.",
            why[0]
        )
    );
    // the fourth that reaches the network is one too many
    assert_eq!(
        told[7],
        "Clone limit reached for this answer: go on with the repositories you have."
    );
    // nothing is left of them
    let kept: Vec<_> = fs::read_dir(nektar.dir.path().join("data/repos/chat"))
        .unwrap()
        .flatten()
        .collect();
    assert!(kept.is_empty(), "{kept:?}");
}

#[tokio::test]
async fn an_empty_repository_is_cloned_with_no_commit() {
    let dir = tempfile::tempdir().unwrap();
    let host = GitHost::start(dir.path());
    host.empty("void");
    let nektar = cloning(dir.path(), &host, 200, &["localhost"]).await;
    nektar
        .flm
        .call_tool("clone_repo", json!({"url": host.named_url("void")}));
    let start = turn_request(
        "chat",
        question("q1", None, "Clone it."),
        "r1",
        json!({"model": "qwen3:0.6b"}),
    );
    let started = call(&nektar, "POST", "/turns", Some(start), &PAGE).await;
    assert_eq!(started.status, 200, "{}", started.text());
    let reply = finished_reply(&nektar, "chat", "r1").await;
    let step = &reply["steps"][0];
    assert_eq!(step["state"], "ok", "{step}");
    assert_eq!(step["commit"], Value::Null, "{step}");
    let repo = format!("localhost:{}/void", host.port);
    assert_eq!(
        tool_answers(&nektar)[0],
        format!(
            "Cloned {repo}, but it is empty: it has no commits, and no files. Code finds it in \
             /work/in/repos/void.\n\n2 of 3 clones left in this answer."
        )
    );
}

#[tokio::test]
async fn an_imported_conversation_s_clones_are_to_be_made_again() {
    let dir = tempfile::tempdir().unwrap();
    let nektar = sandboxed(dir.path()).await;
    // as an export has it: the step, and no repository
    let saved = call(
        &nektar,
        "PUT",
        "/store/conversations/imported",
        Some(json!({"title": "Imported", "created": 1, "updated": 1, "promptId": null, "leaf": "m1"})),
        &PAGE,
    )
    .await;
    assert_eq!(saved.status, 204, "{}", saved.text());
    let step = json!({"kind": "clone", "url": "https://github.com/me/tools", "repo": "me/tools",
                      "state": "ok", "path": "/work/in/repos/tools", "commit": "abc1234",
                      "size": 4000});
    for (id, message) in [
        (
            "m0",
            json!({"role": "user", "content": "Read my tools.", "parent": null, "created": 1}),
        ),
        (
            "m1",
            json!({"role": "assistant", "content": "Read.", "parent": "m0", "created": 2,
                      "steps": [step]}),
        ),
    ] {
        let path = format!("/store/conversations/imported/messages/{id}");
        let saved = call(&nektar, "PUT", &path, Some(message), &PAGE).await;
        assert_eq!(saved.status, 204, "{}", saved.text());
    }
    let next = turn_request(
        "imported",
        question("q2", Some("m1"), "And now?"),
        "r2",
        json!({"model": "qwen3:0.6b"}),
    );
    let started = call(&nektar, "POST", "/turns", Some(next), &PAGE).await;
    assert_eq!(started.status, 200, "{}", started.text());
    finished_reply(&nektar, "imported", "r2").await;
    assert_eq!(
        sent_tool_answers(&nektar, "And now?"),
        [
            "Cloned me/tools then, but /work/in/repos/tools isn't there now: clone it again to use \
          it."
        ]
    );
}

#[tokio::test]
async fn a_clone_the_user_stops_is_saved_stopped_and_leaves_nothing() {
    let dir = tempfile::tempdir().unwrap();
    let host = GitHost::start(dir.path());
    host.commit("tools", &[("README.md", b"Tools.")]);
    host.stall();
    let nektar = cloning(dir.path(), &host, 200, &["localhost"]).await;
    nektar
        .flm
        .call_tool("clone_repo", json!({"url": host.named_url("tools")}));
    let start = turn_request(
        "chat",
        question("q1", None, "Clone it."),
        "r1",
        json!({"model": "qwen3:0.6b"}),
    );
    let started = call(&nektar, "POST", "/turns", Some(start), &PAGE).await;
    let turn = started.json()["turn"].as_str().unwrap().to_owned();
    let staging = nektar.dir.path().join("data/repos/chat/.cloning-tools");
    eventually("git began", async || staging.exists()).await;

    let stopped = call(&nektar, "POST", &format!("/turns/{turn}/stop"), None, &PAGE).await;
    assert_eq!(stopped.status, 204);
    let reply = finished_reply(&nektar, "chat", "r1").await;
    assert_eq!(reply["finish"], "aborted");
    assert_eq!(reply["steps"][0]["state"], "stopped", "{reply}");
    eventually("the clone's folder is gone", async || !staging.exists()).await;
}
