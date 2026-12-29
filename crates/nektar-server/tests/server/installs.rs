//! Packages the server installs for a conversation's code.

use super::*;

/// The folders a podman run in the `log` line `run` mounts: each its source and where.
fn mounts_of(run: &str) -> Vec<(&str, &str)> {
    let words: Vec<&str> = run.split(' ').collect();
    words
        .windows(2)
        .filter(|pair| pair[0] == "-v")
        .filter_map(|pair| {
            let mut parts = pair[1].split(':');
            Some((parts.next()?, parts.next()?))
        })
        .collect()
}

#[tokio::test]
async fn python_packages_installed_for_a_script_are_on_its_path_in_later_runs_and_answers() {
    need("uv");
    let dir = tempfile::tempdir().unwrap();
    let registry = Registry::start();
    let nektar = installing(dir.path(), &registry, 2048).await;
    nektar.flm.call_tool(
        "install_packages",
        json!({"packages": ["nektar-hello==1.0", "git+https://github.com/me/x"], "language": "python"}),
    );
    nektar.flm.call_tool(
        "run",
        json!({"language": "python", "code": "import nektar_hello\nprint(nektar_hello.hello('you'))"}),
    );
    let reply = ask(&nektar, "chat", None, "Greet me.", "r1").await;
    assert_eq!(reply["finish"], "stop", "{reply}");

    // the step, for the page: what was installed and left out, how many, how large, where
    let step = &reply["steps"][0];
    assert_eq!(
        (
            &step["kind"],
            &step["state"],
            &step["language"],
            &step["installer"]
        ),
        (
            &json!("install"),
            &json!("ok"),
            &json!("python"),
            &json!("uv")
        ),
        "{step}"
    );
    assert_eq!(step["installed"], json!([["nektar-hello", "1.0"]]));
    assert_eq!(
        step["dropped"],
        json!([["git+https://github.com/me/x", "a git repository"]])
    );
    assert_eq!(step["count"], 1);
    assert!(step["size"].as_u64().unwrap() > 0);
    assert_eq!(step["path"], "/work/python-packages");
    // the model told the same; the code after it finds them
    let told = tool_answers(&nektar);
    assert!(
        told[0].starts_with("Installed 1 package with uv, "),
        "{}",
        told[0]
    );
    assert!(
        told[0].contains("- nektar-hello 1.0 (nektar-hello==1.0)"),
        "{}",
        told[0]
    );
    assert!(
        told[0].contains("- git+https://github.com/me/x: a git repository"),
        "{}",
        told[0]
    );
    assert_eq!(reply["steps"][1]["stdout"], "Hello, you!\n", "{reply}");
    // given read-only, and the install nothing of the chat's
    let set = nektar.dir.path().join("data/packages/chat/python");
    assert!(set.join("nektar_hello.py").is_file());
    let log = fs::read_to_string(dir.path().join("podman/log")).unwrap();
    let fetch = log
        .lines()
        .find(|l| l.contains("localhost/nektar-fetch:4 uv"))
        .unwrap();
    let data = nektar.dir.path().join("data");
    let staging = data.join("packages/chat/.installing-python");
    let (project, out, cache) = (
        staging.join("project"),
        staging.join("out"),
        data.join("package-cache"),
    );
    assert_eq!(
        mounts_of(fetch),
        [
            (project.to_str().unwrap(), "/fetch/project"),
            (out.to_str().unwrap(), "/fetch/out"),
            (cache.to_str().unwrap(), "/fetch/cache"),
            (registry.ca().to_str().unwrap(), "/fetch/ca.pem"),
        ]
    );
    // no network: the proxy, handed over as its file descriptor 3, is its way out
    assert!(fetch.contains("--network=none --preserve-fds=1"), "{fetch}");
    let run = log
        .lines()
        .rfind(|l| l.contains("localhost/nektar-sandbox:4"))
        .unwrap();
    // the conversation's whole folder, so a set installed while the answer's container runs
    // shows in it
    let folder = data.join("packages/chat");
    assert!(
        run.contains(&format!("-v {}:/work/.packages:ro,z", folder.display())),
        "{run}"
    );
    assert!(
        !nektar
            .dir
            .path()
            .join("data/packages/chat/.installing-python")
            .exists()
    );

    // a later answer's code finds them without installing again, and the model what it did
    nektar.flm.call_tool(
        "run",
        json!({"language": "python", "code": "import nektar_hello\nprint(nektar_hello.hello('again'))"}),
    );
    let reply = ask(&nektar, "chat", Some("r1"), "Once more.", "r2").await;
    assert_eq!(reply["steps"][0]["stdout"], "Hello, again!\n", "{reply}");
    let told = sent_tool_answers(&nektar, "Once more.");
    assert!(
        told.iter().any(
            |t| t.starts_with("Installed 1 package with uv (nektar-hello 1.0), ")
                && t.ends_with(": in /work/python-packages.")
        ),
        "{told:?}"
    );

    // a fork has them too, and keeps them when the conversation it came from goes
    let fork =
        json!({"into": "copy", "title": "Fork", "message": "r2", "leaf": "r2", "mode": "to"});
    let forked = call(
        &nektar,
        "POST",
        "/store/conversations/chat/fork",
        Some(fork),
        &PAGE,
    )
    .await;
    assert_eq!(forked.status, 200, "{}", forked.text());
    let deleted = call(&nektar, "DELETE", "/store/conversations/chat", None, &PAGE).await;
    assert_eq!(deleted.status, 204, "{}", deleted.text());
    assert!(!nektar.dir.path().join("data/packages/chat").exists());
    assert!(
        nektar
            .dir
            .path()
            .join("data/packages/copy/python/nektar_hello.py")
            .is_file()
    );
}

#[tokio::test]
async fn a_project_s_node_packages_install_from_its_manifest_with_nothing_but_the_registry_s() {
    need("npm");
    need("node");
    let dir = tempfile::tempdir().unwrap();
    let registry = Registry::start();
    let nektar = installing(dir.path(), &registry, 2048).await;
    // a manifest the code wrote, with a git dependency and a package's install script
    let pwned = dir.path().join("pwned");
    let manifest = json!({
        "name": "app", "packageManager": "npm@11.0.0",
        "scripts": {"postinstall": format!("touch {}", pwned.display())},
        "dependencies": {"@nektar/greet": "^2.0.0", "nektar-postinstall": "1.0.0",
                         "evil": "github:me/evil"},
    });
    let write = format!("mkdir -p out/app && cat > out/app/package.json <<'EOF'\n{manifest}\nEOF");
    nektar
        .flm
        .call_tool("run", json!({"language": "bash", "code": write}));
    nektar.flm.call_tool(
        "install_packages",
        json!({"manifest": "/work/out/app/package.json"}),
    );
    nektar.flm.call_tool(
        "run",
        json!({"language": "node", "code": "import greet from '@nektar/greet'\nimport pad from 'nektar-left-pad'\nconsole.log(pad('x', 3, '.'))"}),
    );
    nektar.flm.call_tool(
        "run",
        json!({"language": "bash", "code": "ls node_modules/nektar-postinstall"}),
    );
    let reply = ask(&nektar, "chat", None, "Set up my app.", "r1").await;
    let step = &reply["steps"][1];
    assert_eq!(
        (
            &step["state"],
            &step["language"],
            &step["installer"],
            &step["for"]
        ),
        (&json!("ok"), &json!("node"), &json!("npm"), &json!("app")),
        "{step}"
    );
    assert_eq!(
        step["dropped"],
        json!([["evil: github:me/evil", "a git repository"]])
    );
    assert_eq!(
        step["installed"],
        json!([["@nektar/greet", "2.0.0"], ["nektar-postinstall", "1.0.0"]])
    );
    // the dependency's too
    assert_eq!(step["count"], 3);
    assert_eq!(reply["steps"][2]["stdout"], "..x\n", "{reply}");
    // no package's install script ran, nor the project's
    assert_eq!(
        reply["steps"][3]["stdout"], "index.js\npackage.json\n",
        "{reply}"
    );
    assert!(!pwned.exists());
}

#[tokio::test]
async fn an_install_the_user_stops_is_saved_stopped_and_leaves_nothing() {
    let dir = tempfile::tempdir().unwrap();
    let registry = Registry::start();
    let nektar = installing(dir.path(), &registry, 2048).await;
    // the fetch image there, and its run never ending
    fs::write(dir.path().join("podman/fetch-image"), "").unwrap();
    fs::write(dir.path().join("podman/hang"), "").unwrap();
    nektar.flm.call_tool(
        "install_packages",
        json!({"packages": ["nektar-hello"], "language": "python"}),
    );
    let start = turn_request(
        "chat",
        question("q1", None, "Install it."),
        "r1",
        json!({"model": "qwen3:0.6b"}),
    );
    let started = call(&nektar, "POST", "/turns", Some(start), &PAGE).await;
    let turn = started.json()["turn"].as_str().unwrap().to_owned();
    podman_called(dir.path(), "run --rm --name nektar-fetch-").await;

    let stopped = call(&nektar, "POST", &format!("/turns/{turn}/stop"), None, &PAGE).await;
    assert_eq!(stopped.status, 204);
    let reply = finished_reply(&nektar, "chat", "r1").await;
    assert_eq!(reply["finish"], "aborted");
    assert_eq!(reply["steps"][0]["state"], "stopped", "{reply}");
    // the container removed, then its folders: no set, nothing half made
    let log = fs::read_to_string(dir.path().join("podman/log")).unwrap();
    let removed = |l: &str| l.starts_with("rm --force --time 0 nektar-fetch-");
    assert!(log.lines().any(removed), "{log}");
    let folder = nektar.dir.path().join("data/packages/chat");
    let left: Vec<_> = fs::read_dir(&folder)
        .map(|entries| entries.flatten().map(|e| e.file_name()).collect())
        .unwrap_or_default();
    assert!(left.is_empty(), "{left:?}");
}

#[tokio::test]
async fn an_install_that_can_t_be_made_says_why_and_keeps_the_set_it_had() {
    need("uv");
    let dir = tempfile::tempdir().unwrap();
    let registry = Registry::start();
    let nektar = installing(dir.path(), &registry, 1).await;
    for args in [
        json!({"manifest": "/etc/passwd"}),
        json!({"manifest": "/work/in/../../etc/package.json"}),
        json!({"manifest": "/work/in/nothing/package.json"}),
        json!({"packages": ["left-pad"]}),
        json!({}),
        json!({"packages": ["nektar-hello==1.0"], "language": "python"}),
        json!({"packages": ["nektar-sdist-only"], "language": "python"}),
        json!({"packages": ["nektar-nowhere"], "language": "python"}),
    ] {
        nektar.flm.call_tool("install_packages", args);
    }
    let reply = ask(&nektar, "chat", None, "Install them.", "r1").await;
    let told = tool_answers(&nektar);
    // Settings' size is the one the tool tells the model
    let tools = last_with_tools(&nektar)["tools"].to_string();
    assert!(
        tools.contains("At most 1 MB of packages a language."),
        "{tools}"
    );
    assert_eq!(
        told[..5],
        [
            "Error: /etc/passwd isn't in /work/in, /work/scratch or /work/out: give the \
             manifest's path there, as /work/in/repos/<name>/package.json.",
            "Error: /work/in/../../etc/package.json isn't a path within the turn's files.",
            "Error: There is no /work/in/nothing/package.json.",
            "Error: Say which language the packages are: node, deno or python.",
            "Error: Give a manifest's path, as /work/in/repos/<name>/package.json, or packages \
             with their language.",
        ]
    );
    assert!(
        told[5].starts_with("Installed 1 package with uv"),
        "{}",
        told[5]
    );
    // a package with no wheel: the installer's words, and why
    assert!(
        told[6].starts_with("Error: uv couldn't install the packages (exit code"),
        "{}",
        told[6]
    );
    assert!(
        told[6].contains("A package has no wheel for this Python"),
        "{}",
        told[6]
    );
    assert!(
        told[6].contains("The end of what it printed:"),
        "{}",
        told[6]
    );
    // a package the registry doesn't have: its name to check, without search, which this
    // answer hasn't
    assert!(
        told[7].contains("A package wasn't found on the registry: check its name.\n\n"),
        "{}",
        told[7]
    );
    let failed = &reply["steps"][6];
    assert_eq!(failed["state"], "err", "{failed}");
    assert!(
        failed["output"].as_str().unwrap().contains("--no-build"),
        "{failed}"
    );
    // the set installed before it stays
    assert!(
        nektar
            .dir
            .path()
            .join("data/packages/chat/python/nektar_hello.py")
            .is_file()
    );

    // past its size: stopped, and said so
    need("npm");
    let big = r#"{"packageManager": "npm@11.0.0", "dependencies": {"nektar-big": "1.0.0"}}"#;
    nektar.flm.call_tool(
        "run",
        json!({"language": "bash", "code": format!("echo '{big}' > out/package.json")}),
    );
    nektar.flm.call_tool(
        "install_packages",
        json!({"manifest": "/work/out/package.json"}),
    );
    let reply = ask(&nektar, "chat", Some("r1"), "And the big one.", "r2").await;
    let step = &reply["steps"][1];
    assert_eq!(step["state"], "err", "{step}");
    assert_eq!(
        step["err"],
        "The packages took more than 1 MB, the most a set may take: the install was stopped."
    );
    assert_eq!(step["for"], "package.json");
    assert!(
        !nektar
            .dir
            .path()
            .join("data/packages/chat/node_modules")
            .exists()
    );
}

/// A package whose files the registry says are on another host: the install's proxy refuses
/// it, nothing reaches it, and the step and the model are told which host was blocked.
#[tokio::test]
async fn a_package_whose_files_are_elsewhere_is_blocked_and_the_step_says_where() {
    need("uv");
    let far = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    far.set_nonblocking(true).unwrap();
    let elsewhere = format!("127.0.0.1:{}", far.local_addr().unwrap().port());
    let dir = tempfile::tempdir().unwrap();
    let registry = Registry::with_elsewhere(&elsewhere);
    let nektar = installing(dir.path(), &registry, 2048).await;
    nektar.flm.call_tool(
        "install_packages",
        json!({"packages": ["nektar-elsewhere==1.0"], "language": "python"}),
    );
    let reply = ask(&nektar, "chat", None, "Install it.", "r1").await;
    let told = &tool_answers(&nektar)[0];
    assert!(
        told.starts_with("Error: uv couldn't install the packages (exit code"),
        "{told}"
    );
    // how many, and no host's name: a package chooses those. (The installer's own words,
    // after, name what it failed to fetch, as they always have, cut to their end.)
    let said = told.split("\n\nThe end of what it printed").next().unwrap();
    assert!(
        said.ends_with("from hosts other than the registries were blocked.")
            || said.ends_with("1 download from a host other than the registries was blocked."),
        "{told}"
    );
    assert!(!said.contains(&elsewhere), "{told}");
    let step = &reply["steps"][0];
    assert_eq!(step["state"], "err", "{step}");
    assert!(
        step["output"]
            .as_str()
            .unwrap()
            .starts_with(&format!("blocked: {elsewhere}\n")),
        "{step}"
    );
    assert_eq!(
        far.accept().unwrap_err().kind(),
        std::io::ErrorKind::WouldBlock,
        "the install reached the host"
    );
}
