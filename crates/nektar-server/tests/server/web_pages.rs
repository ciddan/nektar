//! Pages the model opens: what it reads of them, and what it is told when there is nothing.

use super::*;

#[tokio::test]
async fn open_reads_a_page_with_its_links_text_of_any_type_and_tells_what_a_file_is() {
    let dir = tempfile::tempdir().unwrap();
    let (nektar, port, _files) = fetching(dir.path()).await;
    let at = |path: &str| format!("http://files.test:{port}{path}");
    nektar
        .flm
        .call_tool("open", json!({"url": at("/stats/kalmar")}));
    nektar
        .flm
        .call_tool("open", json!({"url": at("/stats/towns.json")}));
    nektar
        .flm
        .call_tool("open", json!({"url": at("/stats/all.zip")}));
    // an address the page gave, downloaded for the code
    nektar
        .flm
        .call_tool("download_file", json!({"url": at("/data/towns.csv")}));
    let reply = asked_with_web(&nektar, "q1", None, "r1").await;
    let told = tool_answers(&nektar);

    // the page: its text, its links where they were, and the files it links to after it
    assert!(told[0].starts_with(&format!(
        "[1] Kalmar in numbers\n{}\n\n",
        at("/stats/kalmar")
    )));
    assert!(
        told[0].contains(&format!(
            "[table of towns]({}) shows",
            at("/data/towns.csv")
        )),
        "{}",
        told[0]
    );
    assert!(!told[0].contains("Home"), "{}", told[0]);
    assert!(
        told[0].contains(&format!(
            "Files linked from this page:\n[table of towns]({})\n[one archive]({})",
            at("/data/towns.csv"),
            at("/stats/all.zip")
        )),
        "{}",
        told[0]
    );
    assert!(told[0].ends_with("2 of 3 rounds of searches and pages left in this answer."));
    // JSON is text, given as it is
    assert!(
        told[1].contains(r#"{"Kalmar": 41000, "Växjö": 97000}"#),
        "{}",
        told[1]
    );
    // a zip isn't read, only told, with the tool that fetches it
    assert!(
        told[2].starts_with(&format!(
            "{} is a file, not text to read: application/zip, 29 bytes. download_file fetches \
             it for code to read.",
            at("/stats/all.zip")
        )),
        "{}",
        told[2]
    );
    assert!(
        told[3].starts_with("Downloaded towns.csv (text/csv"),
        "{}",
        told[3]
    );
    assert!(told[3].ends_with("9 of 10 downloads left in this answer; 10 more may fail."));

    // the steps: the page with its links kept, the file with its type and size
    let steps = reply["steps"].as_array().unwrap();
    assert_eq!(steps[0]["title"], "Kalmar in numbers");
    let links: Vec<&str> = steps[0]["links"]
        .as_array()
        .unwrap()
        .iter()
        .map(|l| l["url"].as_str().unwrap())
        .collect();
    assert_eq!(
        links,
        [
            at("/data/towns.csv"),
            at("/stats/all.zip"),
            at("/stats/about.html")
        ]
    );
    assert_eq!(
        (&steps[2]["state"], &steps[2]["mime"], &steps[2]["size"]),
        (&json!("ok"), &json!("application/zip"), &json!(29)),
        "{}",
        steps[2]
    );

    // a later answer is given the page's links again, to download from
    nektar
        .flm
        .call_tool("run", json!({"language": "bash", "code": "true"}));
    asked_with_web(&nektar, "q2", Some("r1"), "r2").await;
    let sent = last_with_tools(&nektar);
    let again = sent["messages"]
        .as_array()
        .unwrap()
        .iter()
        .find(|m| m["role"] == "tool" && m["name"] == "open")
        .map(|m| m["content"].as_str().unwrap().to_owned())
        .unwrap();
    assert_eq!(
        again,
        format!(
            "Read \"Kalmar in numbers\", {}, then. Its links, files first:\n[table of \
             towns]({})\n[one archive]({})\n[how it was counted]({})",
            at("/stats/kalmar"),
            at("/data/towns.csv"),
            at("/stats/all.zip"),
            at("/stats/about.html")
        )
    );
}

#[tokio::test]
async fn nothing_at_an_address_says_where_to_find_it_and_failures_count_apart() {
    let dir = tempfile::tempdir().unwrap();
    let (nektar, port, _files) = fetching(dir.path()).await;
    let at = |path: &str| format!("http://files.test:{port}{path}");
    nektar
        .flm
        .call_tool("open", json!({"url": at("/stats/gone")}));
    nektar
        .flm
        .call_tool("download_file", json!({"url": at("/stats/gone")}));
    nektar
        .flm
        .call_tool("download_file", json!({"url": at("/data/towns.csv")}));
    let reply = asked_with_web(&nektar, "q1", None, "r1").await;
    let told = tool_answers(&nektar);
    assert_eq!(
        told[0],
        "Error: the server answered 404 Not Found: there is no page at that address. Find its \
         address with search.\n\n2 of 3 rounds of searches and pages left in this answer."
    );
    assert_eq!(
        told[1],
        "Error: the server answered 404 Not Found: there is no file at that address. Don't \
         guess another path: find the file's address with search, or open the page that links \
         to it and take the address from its links.\n\n10 of 10 downloads left in this answer; \
         9 more may fail."
    );
    assert!(told[2].ends_with("9 of 10 downloads left in this answer; 9 more may fail."));
    let steps = reply["steps"].as_array().unwrap();
    assert_eq!(
        (&steps[0]["state"], &steps[1]["state"], &steps[2]["state"]),
        (&json!("err"), &json!("err"), &json!("ok"))
    );
    // the steps keep the reason alone: the next step was for that answer, with its tools
    assert_eq!(
        steps[0]["err"],
        "the server answered 404 Not Found: there is no page at that address."
    );

    // a later answer without web search is told what happened, and not to search
    nektar
        .flm
        .call_tool("run", json!({"language": "bash", "code": "true"}));
    let start = turn_request(
        "chat",
        question("q2", Some("r1"), "And now?"),
        "r2",
        json!({"model": "qwen3:0.6b"}),
    );
    let started = call(&nektar, "POST", "/turns", Some(start), &PAGE).await;
    assert_eq!(started.status, 200, "{}", started.text());
    finished_reply(&nektar, "chat", "r2").await;
    let sent = last_with_tools(&nektar);
    let again: Vec<&str> = sent["messages"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|m| m["role"] == "tool")
        .filter_map(|m| m["content"].as_str())
        .collect();
    assert!(
        again.contains(
            &"Error: the server answered 404 Not Found: there is no page at that address."
        ),
        "{again:?}"
    );
    assert!(
        !again.iter().any(|told| told.contains("search")),
        "{again:?}"
    );
}

#[tokio::test]
async fn with_no_rounds_of_web_left_a_missing_page_points_nowhere_else() {
    let dir = tempfile::tempdir().unwrap();
    let (nektar, port, _files) = fetching(dir.path()).await;
    let gone = format!("http://files.test:{port}/stats/gone");
    for _ in 0..3 {
        nektar.flm.call_tool("open", json!({"url": gone}));
    }
    nektar.flm.call_tool("download_file", json!({"url": gone}));
    asked_with_web(&nektar, "q1", None, "r1").await;
    let told = tool_answers(&nektar);
    assert!(
        told[1].contains("Find its address with search."),
        "{}",
        told[1]
    );
    assert_eq!(
        told[2],
        "Error: the server answered 404 Not Found: there is no page at that address.\n\n0 of 3 \
         rounds of searches and pages left in this answer."
    );
    assert!(
        told[3].contains("Don't guess another path: ask the user for the file's address."),
        "{}",
        told[3]
    );
}

#[tokio::test]
async fn open_tells_a_pdf_is_a_file_for_code_to_read() {
    let dir = tempfile::tempdir().unwrap();
    let (nektar, port, _files) = fetching(dir.path()).await;
    let url = format!("http://files.test:{port}/stats/report.pdf");
    nektar.flm.call_tool("open", json!({"url": url}));
    let reply = asked_with_web(&nektar, "q1", None, "r1").await;
    let told = tool_answers(&nektar);
    assert_eq!(
        told[0],
        format!(
            "{url} is a file, not text to read: application/pdf, 45 bytes. download_file \
             fetches it for code to read.\n\n2 of 3 rounds of searches and pages left in this \
             answer."
        )
    );
    let step = &reply["steps"][0];
    assert_eq!(
        (&step["state"], &step["mime"], &step["size"]),
        (&json!("ok"), &json!("application/pdf"), &json!(45)),
        "{step}"
    );
}

#[tokio::test]
async fn open_reads_a_text_whole_past_its_first_8_kb_with_its_spaces_kept() {
    let dir = tempfile::tempdir().unwrap();
    let (nektar, port, _files) = fetching(dir.path()).await;
    let url = format!("http://files.test:{port}/stats/long.tsv");
    let table = long_table();
    assert!(table.len() > 8 << 10 && table.len() < 20_000);

    // read whole, every byte in its place
    let asked = format!("/web/page?url={url}&max=20000");
    let read = call(&nektar, "GET", &asked, None, &PAGE).await;
    assert_eq!(read.status, 200, "{}", read.text());
    let read = read.json();
    assert_eq!(read["kind"], "text");
    assert_eq!(read["text"], table.trim_end());
    assert_eq!(read["truncated"], false);

    // the model's share, cut at a line's end, says how long it is and where all of it is
    nektar.flm.call_tool("open", json!({"url": url}));
    asked_with_web(&nektar, "q1", None, "r1").await;
    let told = tool_answers(&nektar);
    assert!(
        told[0].contains("line 1\t\t1\nline 2\t\t2\n"),
        "{}",
        told[0]
    );
    assert!(
        told[0].contains(&format!(
            "\n[text cut: {} characters in all. download_file fetches the whole file for code to \
             read.]",
            table.trim_end().chars().count()
        )),
        "{}",
        told[0]
    );
}

#[tokio::test]
async fn a_page_nested_too_deep_is_refused_at_once_and_the_server_goes_on() {
    let dir = tempfile::tempdir().unwrap();
    let (nektar, port, _files) = fetching(dir.path()).await;
    nektar.flm.call_tool(
        "open",
        json!({"url": format!("http://files.test:{port}/stats/deep")}),
    );
    let started = std::time::Instant::now();
    asked_with_web(&nektar, "q1", None, "r1").await;
    assert!(started.elapsed() < Duration::from_secs(10));
    let told = tool_answers(&nektar);
    assert!(
        told[0].starts_with("Error: its elements nest more than 512 deep, too deep to read"),
        "{}",
        told[0]
    );
    let status = call(&nektar, "GET", "/store/settings", None, &PAGE).await;
    assert_eq!(status.status, 200);
}

#[tokio::test]
async fn a_page_reached_by_a_redirect_has_its_links_resolved_where_it_is() {
    let dir = tempfile::tempdir().unwrap();
    let (nektar, port, _files) = fetching(dir.path()).await;
    let at = |path: &str| format!("http://files.test:{port}{path}");
    nektar
        .flm
        .call_tool("open", json!({"url": at("/a/b/c/kalmar")}));
    let reply = asked_with_web(&nektar, "q1", None, "r1").await;
    let step = &reply["steps"][0];
    assert_eq!(step["links"][0]["url"], at("/data/towns.csv"), "{step}");
    let told = tool_answers(&nektar);
    assert!(
        told[0].starts_with(&format!("[1] Kalmar in numbers\n{}\n", at("/stats/kalmar"))),
        "{}",
        told[0]
    );
}

#[tokio::test]
async fn code_that_reached_for_the_network_is_told_which_tools_fetch() {
    let dir = tempfile::tempdir().unwrap();
    let (nektar, _port, _files) = fetching(dir.path()).await;
    nektar.flm.call_tool(
        "run",
        json!({"language": "bash", "code":
            "echo 'curl: (6) Could not resolve host: example.com' >&2; exit 6"}),
    );
    let reply = ask(&nektar, "chat", None, "Fetch it in code.", "r1").await;
    let told = tool_answers(&nektar);
    assert!(
        told[0].contains("Could not resolve host: example.com"),
        "{}",
        told[0]
    );
    assert!(
        told[0].contains("download_file") && told[0].contains("clone_repo"),
        "{}",
        told[0]
    );
    // the user sees what the code printed, not what the model is told to do
    let step = &reply["steps"][0];
    assert!(!step.to_string().contains("download_file"), "{step}");
}

#[tokio::test]
async fn open_says_it_comes_from_nektar_not_a_browser() {
    let dir = tempfile::tempdir().unwrap();
    let (nektar, port, _files) = fetching(dir.path()).await;
    let url = format!("http://files.test:{port}/picky");
    nektar.flm.call_tool("open", json!({"url": url}));
    asked_with_web(&nektar, "q1", None, "r1").await;
    let told = tool_answers(&nektar);
    assert!(
        told[0].contains(&format!("agent\nNektar/{}", env!("CARGO_PKG_VERSION"))),
        "{}",
        told[0]
    );
}
