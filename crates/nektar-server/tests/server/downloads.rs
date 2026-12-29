//! Files the server downloads for a conversation's code.

use super::*;

#[tokio::test]
async fn the_server_downloads_a_file_that_the_answer_s_code_and_later_ones_read() {
    let dir = tempfile::tempdir().unwrap();
    let (address, _files) = fake_files().await;
    let nektar = nektar_with(Options {
        podman: Some(fake_podman(dir.path())),
        web_resolve: vec![("files.test".to_owned(), address)],
        ..Options::default()
    })
    .await;
    fs::write(dir.path().join("podman/image"), "").unwrap();
    let settings = json!({"advancedTools": true, "downloadMb": 1});
    let saved = call(&nektar, "PUT", "/store/settings", Some(settings), &PAGE).await;
    assert_eq!(saved.status, 204, "{}", saved.text());
    let site = format!("http://files.test:{}", address.port());

    let csv = format!("{site}/data/towns.csv");
    nektar.flm.call_tool("download_file", json!({"url": csv}));
    nektar
        .flm
        .call_tool("download_file", json!({"url": format!("{site}/export")}));
    nektar.flm.call_tool(
        "run",
        json!({"language": "bash", "code": "cat in/towns.csv; ls in"}),
    );
    nektar
        .flm
        .call_tool("download_file", json!({"url": format!("{site}/big")}));
    nektar
        .flm
        .call_tool("download_file", json!({"url": format!("{site}/away")}));
    nektar.flm.call_tool(
        "download_file",
        json!({"url": "http://localhost:8790/health"}),
    );
    nektar
        .flm
        .call_tool("download_file", json!({"url": format!("{site}/endless")}));
    let start = turn_request(
        "chat",
        question("q1", None, "How many live in Kalmar?"),
        "r1",
        json!({"model": "qwen3:0.6b"}),
    );
    let started = call(&nektar, "POST", "/turns", Some(start), &PAGE).await;
    assert_eq!(started.status, 200, "{}", started.text());
    let reply = finished_reply(&nektar, "chat", "r1").await;
    assert_eq!(reply["finish"], "stop", "{reply}");

    // the steps, for the page: what came, from where, and where the code finds it
    let steps = reply["steps"].as_array().unwrap();
    let towns = &steps[0];
    assert_eq!(
        (
            &towns["kind"],
            &towns["state"],
            &towns["name"],
            &towns["mime"]
        ),
        (
            &json!("download"),
            &json!("ok"),
            &json!("towns.csv"),
            &json!("text/csv")
        ),
        "{towns}"
    );
    assert_eq!(towns["url"], csv);
    assert_eq!(towns["finalUrl"], csv);
    assert_eq!(towns["size"], 25);
    assert_eq!(towns["path"], "/work/in/towns.csv");
    // named by its path, with an extension from its type, after the redirect
    let map = &steps[1];
    assert_eq!(map["state"], "ok", "{map}");
    assert_eq!(map["name"], "export.png");
    assert_eq!(map["mime"], "image/png");
    assert_eq!(map["finalUrl"], format!("{site}/tiles/export"));
    // the code after them reads them, in the same answer
    assert_eq!(
        steps[2]["stdout"], "name,people\nKalmar,41000\nexport.png\ntowns.csv\n",
        "{}",
        steps[2]
    );
    // too large, a redirect to this machine, and this machine
    assert_eq!(steps[3]["state"], "err");
    assert_eq!(steps[3]["err"], "the file is larger than 1 MB");
    assert_eq!(steps[4]["state"], "err");
    assert!(
        steps[4]["err"]
            .as_str()
            .unwrap()
            .contains("not a public address: 127.0.0.1"),
        "{}",
        steps[4]
    );
    assert_eq!(steps[5]["err"], "not a public address: localhost");
    // a file whose size isn't said is given up on as it passes the limit
    assert_eq!(steps[6]["err"], "the file is larger than 1 MB");

    // the model told where they are
    let told = tool_answers(&nektar);
    assert_eq!(
        told[0],
        format!(
            "Downloaded towns.csv (text/csv, 25 bytes) from {csv}. Code finds it read-only in \
             /work/in/towns.csv, in this answer and later ones. The user can download it \
             too.\n\n9 of 10 downloads left in this answer; 10 more may fail."
        )
    );
    assert!(told[3].starts_with("Error: the file is larger"), "{told:?}");
    // files of the reply, with where they came from; nothing left half written
    let files = reply["files"].as_array().unwrap();
    assert_eq!(files.len(), 2, "{files:?}");
    assert_eq!(files[0]["name"], "towns.csv");
    assert_eq!(files[0]["url"], csv);
    let attachments: Vec<String> = fs::read_dir(nektar.dir.path().join("data/attachments"))
        .unwrap()
        .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    assert!(
        attachments.iter().all(|name| name.len() == 64),
        "{attachments:?}"
    );

    // a later answer's code finds them without downloading again, and the model what came
    nektar.flm.call_tool(
        "run",
        json!({"language": "bash", "code": "cat in/towns.csv"}),
    );
    let next = turn_request(
        "chat",
        question("q2", Some("r1"), "And again?"),
        "r2",
        json!({"model": "qwen3:0.6b"}),
    );
    let started = call(&nektar, "POST", "/turns", Some(next), &PAGE).await;
    assert_eq!(started.status, 200, "{}", started.text());
    let reply = finished_reply(&nektar, "chat", "r2").await;
    assert_eq!(
        reply["steps"][0]["stdout"], "name,people\nKalmar,41000\n",
        "{reply}"
    );
    let told = sent_tool_answers(&nektar, "And again?");
    assert!(
        told.contains(&format!(
            "Downloaded towns.csv (text/csv, 25 bytes) from {csv}: in /work/in/towns.csv."
        )),
        "{told:?}"
    );
    assert!(
        told.contains(&"Error: the file is larger than 1 MB".to_owned()),
        "{told:?}"
    );

    // the Files page lists them as downloaded, with where they came from
    let listed = call(&nektar, "GET", "/store/files", None, &PAGE)
        .await
        .json();
    let mut downloaded: Vec<(&str, &str)> = listed["files"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|f| f["origin"] == "downloaded")
        .map(|f| (f["name"].as_str().unwrap(), f["url"].as_str().unwrap()))
        .collect();
    // of one reply, so in the order of their hashes
    downloaded.sort();
    assert_eq!(
        downloaded,
        [
            ("export.png", format!("{site}/tiles/export").as_str()),
            ("towns.csv", csv.as_str())
        ]
    );
}

#[tokio::test]
async fn files_of_one_name_and_long_names_are_each_kept_and_read() {
    let dir = tempfile::tempdir().unwrap();
    let (address, _files) = fake_files().await;
    let nektar = nektar_with(Options {
        podman: Some(fake_podman(dir.path())),
        web_resolve: vec![("files.test".to_owned(), address)],
        ..Options::default()
    })
    .await;
    fs::write(dir.path().join("podman/image"), "").unwrap();
    let settings = json!({"advancedTools": true});
    let saved = call(&nektar, "PUT", "/store/settings", Some(settings), &PAGE).await;
    assert_eq!(saved.status, 204, "{}", saved.text());
    let site = format!("http://files.test:{}", address.port());
    for path in ["/2023/towns.csv", "/2024/towns.csv", "/long"] {
        nektar
            .flm
            .call_tool("download_file", json!({"url": format!("{site}{path}")}));
    }
    // the code reads all three, then writes a file of the name the first two have
    nektar.flm.call_tool(
        "run",
        json!({"language": "bash",
               "code": "cat in/towns.csv 'in/towns (2).csv' in/*.csv | sort -u; \
                        echo mine > out/towns.csv"}),
    );
    let start = turn_request(
        "chat",
        question("q1", None, "Compare the years."),
        "r1",
        json!({"model": "qwen3:0.6b"}),
    );
    let started = call(&nektar, "POST", "/turns", Some(start), &PAGE).await;
    assert_eq!(started.status, 200, "{}", started.text());
    let reply = finished_reply(&nektar, "chat", "r1").await;
    let steps = reply["steps"].as_array().unwrap();
    // the second towns.csv takes a name of its own, and the long name is cut, in bytes, before
    // its extension
    assert_eq!(steps[0]["name"], "towns.csv", "{}", steps[0]);
    assert_eq!(steps[1]["name"], "towns (2).csv", "{}", steps[1]);
    assert_eq!(steps[1]["path"], "/work/in/towns (2).csv");
    let long = steps[2]["name"].as_str().unwrap();
    assert!(long.len() <= 200 && long.ends_with("中.csv"), "{long}");
    assert_eq!(steps[3]["state"], "ok", "{}", steps[3]);
    assert_eq!(
        steps[3]["stdout"], "Kalmar,40000\nKalmar,41000\nlong,name\n",
        "{}",
        steps[3]
    );
    // nothing replaced: the code's towns.csv takes a name no download has
    assert_eq!(steps[3]["files"], json!(["towns (3).csv"]));
    let files = reply["files"].as_array().unwrap();
    let names: Vec<&str> = files.iter().map(|f| f["name"].as_str().unwrap()).collect();
    assert_eq!(
        names,
        ["towns.csv", "towns (2).csv", long, "towns (3).csv"],
        "{files:?}"
    );
    for (file, body) in
        files
            .iter()
            .zip(["Kalmar,40000\n", "Kalmar,41000\n", "long,name\n", "mine\n"])
    {
        let path = format!("/store/attachments/{}", file["hash"].as_str().unwrap());
        let got = call(&nektar, "GET", &path, None, &PAGE).await;
        assert_eq!(got.status, 200, "{file}");
        assert_eq!(got.body, body.as_bytes(), "{file}");
    }

    // a later answer's code reads each, and the model is told where each is
    nektar.flm.call_tool(
        "run",
        json!({"language": "bash", "code": "cat in/towns.csv 'in/towns (2).csv' in/中*"}),
    );
    let next = turn_request(
        "chat",
        question("q2", Some("r1"), "Again?"),
        "r2",
        json!({"model": "qwen3:0.6b"}),
    );
    let started = call(&nektar, "POST", "/turns", Some(next), &PAGE).await;
    assert_eq!(started.status, 200, "{}", started.text());
    let reply = finished_reply(&nektar, "chat", "r2").await;
    assert_eq!(reply["steps"][0]["state"], "ok", "{reply}");
    assert_eq!(
        reply["steps"][0]["stdout"], "Kalmar,40000\nKalmar,41000\nlong,name\n",
        "{reply}"
    );
    let told = sent_tool_answers(&nektar, "Again?");
    assert!(
        told.iter()
            .any(|t| t.starts_with("Downloaded towns (2).csv")
                && t.ends_with("/work/in/towns (2).csv.")),
        "{told:?}"
    );
    assert!(
        !told.iter().any(|t| t.contains("isn't in /work/in")),
        "{told:?}"
    );
}

#[tokio::test]
async fn files_of_one_name_from_different_answers_are_each_kept_in_work_in() {
    let dir = tempfile::tempdir().unwrap();
    let (address, _files) = fake_files().await;
    let nektar = nektar_with(Options {
        podman: Some(fake_podman(dir.path())),
        web_resolve: vec![("files.test".to_owned(), address)],
        ..Options::default()
    })
    .await;
    fs::write(dir.path().join("podman/image"), "").unwrap();
    let settings = json!({"advancedTools": true});
    let saved = call(&nektar, "PUT", "/store/settings", Some(settings), &PAGE).await;
    assert_eq!(saved.status, 204, "{}", saved.text());
    let site = format!("http://files.test:{}", address.port());

    // a towns.csv in each of three answers: two downloaded, one the code wrote
    nektar.flm.call_tool(
        "download_file",
        json!({"url": format!("{site}/2023/towns.csv")}),
    );
    ask(&nektar, "chat", None, "2023?", "r1").await;
    nektar.flm.call_tool(
        "download_file",
        json!({"url": format!("{site}/2024/towns.csv")}),
    );
    let second = ask(&nektar, "chat", Some("r1"), "2024?", "r2").await;
    assert_eq!(
        second["steps"][0]["path"], "/work/in/towns (2).csv",
        "{second}"
    );
    nektar.flm.call_tool(
        "run",
        json!({"language": "bash", "code": "echo mine > out/towns.csv"}),
    );
    let third = ask(&nektar, "chat", Some("r2"), "Yours?", "r3").await;
    assert_eq!(third["steps"][0]["state"], "ok", "{third}");

    // the fourth answer's code finds all three, none in place of another
    nektar.flm.call_tool(
        "run",
        json!({"language": "bash",
               "code": "cat in/towns.csv 'in/towns (2).csv' 'in/towns (3).csv'"}),
    );
    let fourth = ask(&nektar, "chat", Some("r3"), "All of them?", "r4").await;
    assert_eq!(
        fourth["steps"][0]["stdout"], "Kalmar,40000\nKalmar,41000\nmine\n",
        "{fourth}"
    );
    let told = sent_tool_answers(&nektar, "All of them?");
    assert!(
        !told.iter().any(|t| t.contains("isn't in /work/in")),
        "{told:?}"
    );
    assert!(
        told.iter()
            .any(|t| t.contains("/2023/towns.csv: in /work/in/towns.csv.")),
        "{told:?}"
    );
    assert!(
        told.iter()
            .any(|t| t.contains("/2024/towns.csv: in /work/in/towns (2).csv.")),
        "{told:?}"
    );
}

#[tokio::test]
async fn files_one_run_writes_take_names_no_other_file_of_the_reply_has() {
    let dir = tempfile::tempdir().unwrap();
    let (address, _files) = fake_files().await;
    let nektar = nektar_with(Options {
        podman: Some(fake_podman(dir.path())),
        web_resolve: vec![("files.test".to_owned(), address)],
        ..Options::default()
    })
    .await;
    fs::write(dir.path().join("podman/image"), "").unwrap();
    let settings = json!({"advancedTools": true});
    let saved = call(&nektar, "PUT", "/store/settings", Some(settings), &PAGE).await;
    assert_eq!(saved.status, 204, "{}", saved.text());
    let site = format!("http://files.test:{}", address.port());
    nektar.flm.call_tool(
        "download_file",
        json!({"url": format!("{site}/2023/towns.csv")}),
    );
    // the downloaded file's name, and the name it would take in its place
    nektar.flm.call_tool(
        "run",
        json!({"language": "bash",
               "code": "echo a > out/towns.csv; echo b > 'out/towns (2).csv'"}),
    );
    // written again: each in place of its own
    nektar.flm.call_tool(
        "run",
        json!({"language": "bash",
               "code": "echo c > out/towns.csv; echo d > 'out/towns (2).csv'"}),
    );
    let reply = ask(&nektar, "chat", None, "Write them.", "r1").await;
    let files = reply["files"].as_array().unwrap();
    let mut kept: Vec<(String, String)> = Vec::new();
    for file in files {
        let path = format!("/store/attachments/{}", file["hash"].as_str().unwrap());
        let got = call(&nektar, "GET", &path, None, &PAGE).await;
        kept.push((
            file["name"].as_str().unwrap().to_owned(),
            String::from_utf8(got.body).unwrap(),
        ));
    }
    kept.sort();
    assert_eq!(
        kept,
        [
            ("towns (2).csv".to_owned(), "d\n".to_owned()),
            ("towns (3).csv".to_owned(), "c\n".to_owned()),
            ("towns.csv".to_owned(), "Kalmar,40000\n".to_owned()),
        ],
        "{files:?}"
    );
    for run in [&reply["steps"][1], &reply["steps"][2]] {
        let mut names: Vec<&str> = run["files"]
            .as_array()
            .unwrap()
            .iter()
            .map(|n| n.as_str().unwrap())
            .collect();
        names.sort();
        assert_eq!(names, ["towns (2).csv", "towns (3).csv"], "{run}");
    }
    // the model is told which was renamed, and why
    let told = tool_answers(&nektar);
    assert!(
        told[1].contains(
            "towns.csv (2 bytes, written now; the user gets it as towns (3).csv, as another \
             file of the reply has its name)"
        ),
        "{}",
        told[1]
    );
}

#[tokio::test]
async fn downloads_that_fail_have_a_limit_of_their_own() {
    let dir = tempfile::tempdir().unwrap();
    let (address, _files) = fake_files().await;
    let nektar = nektar_with(Options {
        podman: Some(fake_podman(dir.path())),
        web_resolve: vec![("files.test".to_owned(), address)],
        ..Options::default()
    })
    .await;
    fs::write(dir.path().join("podman/image"), "").unwrap();
    let settings = json!({"advancedTools": true, "downloads": 2});
    let saved = call(&nektar, "PUT", "/store/settings", Some(settings), &PAGE).await;
    assert_eq!(saved.status, 204, "{}", saved.text());
    let gone = format!("http://files.test:{}/stats/gone", address.port());
    let csv = format!("http://files.test:{}/data/towns.csv", address.port());
    nektar.flm.call_tool("download_file", json!({"url": gone}));
    nektar.flm.call_tool("download_file", json!({"url": gone}));
    nektar.flm.call_tool("download_file", json!({"url": csv}));
    let start = turn_request(
        "chat",
        question("q1", None, "Fetch it."),
        "r1",
        json!({"model": "qwen3:0.6b"}),
    );
    let started = call(&nektar, "POST", "/turns", Some(start), &PAGE).await;
    assert_eq!(started.status, 200, "{}", started.text());
    let reply = finished_reply(&nektar, "chat", "r1").await;
    let told = tool_answers(&nektar);
    // without web search, the model is pointed to the user for an address
    assert_eq!(
        told[0],
        "Error: the server answered 404 Not Found: there is no file at that address. Don't \
         guess another path: ask the user for the file's address.\n\n2 of 2 downloads left in \
         this answer; 1 more may fail."
    );
    assert!(
        told[1].ends_with("\n\nNo downloads left in this answer."),
        "{}",
        told[1]
    );
    assert_eq!(
        told[2],
        "Download limit reached for this answer, as many downloads as may fail have failed: go \
         on with the files you have."
    );
    // the step keeps the reason alone
    let steps = reply["steps"].as_array().unwrap();
    assert_eq!(steps.len(), 2, "{steps:?}");
    assert_eq!(
        steps[0]["err"],
        "the server answered 404 Not Found: there is no file at that address."
    );
}

#[tokio::test]
async fn a_download_says_it_comes_from_nektar_not_a_browser() {
    let dir = tempfile::tempdir().unwrap();
    let (address, _files) = fake_files().await;
    let nektar = nektar_with(Options {
        podman: Some(fake_podman(dir.path())),
        web_resolve: vec![("files.test".to_owned(), address)],
        ..Options::default()
    })
    .await;
    fs::write(dir.path().join("podman/image"), "").unwrap();
    let settings = json!({"advancedTools": true});
    let saved = call(&nektar, "PUT", "/store/settings", Some(settings), &PAGE).await;
    assert_eq!(saved.status, 204, "{}", saved.text());
    let url = format!("http://files.test:{}/picky", address.port());
    nektar.flm.call_tool("download_file", json!({"url": url}));
    let start = turn_request(
        "chat",
        question("q1", None, "Fetch it."),
        "r1",
        json!({"model": "qwen3:0.6b"}),
    );
    let started = call(&nektar, "POST", "/turns", Some(start), &PAGE).await;
    assert_eq!(started.status, 200, "{}", started.text());
    let reply = finished_reply(&nektar, "chat", "r1").await;
    let step = &reply["steps"][0];
    assert_eq!(step["state"], "ok", "{step}");
    let hash = step["hash"].as_str().unwrap();
    let kept = call(
        &nektar,
        "GET",
        &format!("/store/attachments/{hash}"),
        None,
        &PAGE,
    )
    .await;
    assert_eq!(
        kept.text(),
        format!("agent\nNektar/{}\n", env!("CARGO_PKG_VERSION"))
    );
}

#[tokio::test]
async fn an_answer_downloads_no_more_than_settings_allow() {
    let dir = tempfile::tempdir().unwrap();
    let (address, _files) = fake_files().await;
    let nektar = nektar_with(Options {
        podman: Some(fake_podman(dir.path())),
        web_resolve: vec![("files.test".to_owned(), address)],
        ..Options::default()
    })
    .await;
    fs::write(dir.path().join("podman/image"), "").unwrap();
    let settings = json!({"advancedTools": true, "downloads": 1});
    let saved = call(&nektar, "PUT", "/store/settings", Some(settings), &PAGE).await;
    assert_eq!(saved.status, 204, "{}", saved.text());
    let csv = format!("http://files.test:{}/data/towns.csv", address.port());
    // a link that can't be fetched doesn't count
    nektar
        .flm
        .call_tool("download_file", json!({"url": "ftp://example.com/a"}));
    nektar.flm.call_tool("download_file", json!({"url": csv}));
    nektar.flm.call_tool("download_file", json!({"url": csv}));
    let start = turn_request(
        "chat",
        question("q1", None, "Fetch it."),
        "r1",
        json!({"model": "qwen3:0.6b"}),
    );
    let started = call(&nektar, "POST", "/turns", Some(start), &PAGE).await;
    assert_eq!(started.status, 200, "{}", started.text());
    let reply = finished_reply(&nektar, "chat", "r1").await;
    let steps = reply["steps"].as_array().unwrap();
    assert_eq!(steps.len(), 2, "{steps:?}");
    assert_eq!(steps[0]["err"], "http and https links only");
    assert_eq!(steps[1]["state"], "ok");
    let told = tool_answers(&nektar);
    assert_eq!(
        told[2],
        "Download limit reached for this answer: go on with the files you have."
    );
    // the tool says its limits
    let sent = last_with_tools(&nektar);
    let tool = sent["tools"]
        .as_array()
        .unwrap()
        .iter()
        .find(|t| t["function"]["name"] == "download_file")
        .expect("offered with run");
    let description = tool["function"]["description"].as_str().unwrap();
    assert!(
        description.contains("At most 50 MB a file and 1 minute a download, 1 download in one"),
        "{description}"
    );
}
