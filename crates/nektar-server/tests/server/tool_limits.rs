//! Settings' limits on what one answer may do with its tools: each is what the answer is held
//! to, what the model is told, and what its rounds make room for.

use super::*;

async fn set(nektar: &Nektar, settings: Value) {
    let saved = call(nektar, "PATCH", "/store/settings", Some(settings), &PAGE).await;
    assert_eq!(saved.status, 204, "{}", saved.text());
}

/// The description of the tool `name`, as the model was last given it.
fn described(nektar: &Nektar, name: &str) -> String {
    let sent = last_with_tools(nektar);
    let tools = sent["tools"].as_array().unwrap();
    let tool = tools.iter().find(|t| t["function"]["name"] == name);
    let tool = tool.unwrap_or_else(|| panic!("{name} isn't offered"));
    tool["function"]["description"].as_str().unwrap().to_owned()
}

#[tokio::test]
async fn an_answer_shows_as_many_maps_and_places_as_settings_allow() {
    let nektar = nektar().await;
    // points, which nothing is asked about
    let point = |n: usize| json!({"lat": 56.0, "lon": n, "label": format!("P{n}")});
    let places: Vec<Value> = (1..=12).map(point).collect();
    let mut last = None;
    // as set, and as it is when nothing is set
    for (settings, reply, maps, shown, says) in [
        (json!({}), "r1", 3, 10, "At most 10 places on a map, 3 maps"),
        (
            json!({"maps": 1, "mapPlaces": 1}),
            "r2",
            1,
            1,
            "At most 1 place on a map, 1 map in",
        ),
        (
            json!({"maps": 5, "mapPlaces": 11}),
            "r3",
            5,
            11,
            "At most 11 places on a map, 5 maps",
        ),
    ] {
        set(&nektar, settings).await;
        // a call that names no place shows none, and leaves as many
        nektar.flm.call_tool("show_map", json!({}));
        for _ in 0..=maps {
            nektar.flm.call_tool("show_map", json!({"places": places}));
        }
        let ended = asked_with_web(&nektar, &format!("q-{reply}"), last, reply).await;
        assert_eq!(ended["finish"], "stop", "{ended}");
        let steps = steps_of(&ended, "map");
        assert_eq!(steps.len(), maps, "{ended}");
        assert_eq!(steps[0]["places"].as_array().unwrap().len(), shown);
        assert!(described(&nektar, "show_map").contains(says), "{says}");
        let told = tool_answers(&nektar);
        let told = &told[told.len() - maps - 1..];
        let left_out = format!("{} more left out: a map shows at most {shown} ", 12 - shown);
        assert!(told[0].contains(&left_out), "{}", told[0]);
        assert!(told[maps].starts_with("Map limit reached"), "{told:?}");
        last = Some(reply);
    }
}

#[tokio::test]
async fn a_search_gives_the_model_as_many_results_as_settings_say() {
    let (nektar, _task, _searches) = searching_pictures().await;
    set(&nektar, json!({"webResults": 8})).await;
    nektar.flm.call_tool("search", json!({"query": "many"}));
    let reply = asked_with_web(&nektar, "q1", None, "r1").await;
    assert_eq!(
        reply["steps"][0]["results"],
        json!([1, 2, 3, 4, 5, 6, 7, 8]),
        "{reply}"
    );
}

#[tokio::test]
async fn open_gives_the_model_as_much_of_a_text_as_settings_say() {
    let dir = tempfile::tempdir().unwrap();
    let (nektar, port, _files) = fetching(dir.path()).await;
    let url = format!("http://files.test:{port}/stats/long.tsv");
    let mut read = Vec::new();
    for (most, id) in [(1000, "r1"), (3000, "r2"), (100_000, "r3")] {
        set(&nektar, json!({"webTextChars": most})).await;
        nektar.flm.call_tool("open", json!({"url": url}));
        asked_with_web(&nektar, &format!("q-{id}"), None, id).await;
        read.push(tool_answers(&nektar)[0].clone());
        let says = format!("code), cut to {most} characters.");
        assert!(described(&nektar, "open").contains(&says), "{says}");
    }
    let [little, more, all] = &read[..] else {
        unreachable!()
    };
    assert!(
        little.contains("text cut") && little.len() < 1500,
        "{little}"
    );
    assert!(more.contains("text cut"), "{more}");
    assert!((2500..3500).contains(&more.len()), "{}", more.len());
    assert!(!all.contains("text cut"), "{all}");
    assert!(all.contains("line 1200\t\t1200"), "{all}");
}

#[tokio::test]
async fn an_answer_clones_no_more_than_settings_allow() {
    let dir = tempfile::tempdir().unwrap();
    let host = GitHost::start(dir.path());
    host.commit("tools", &[("README.md", b"Tools.")]);
    let own = format!("127.0.0.1:{}", host.port);
    let nektar = cloning(dir.path(), &host, 200, &[&own]).await;
    set(&nektar, json!({"clones": 1})).await;
    let url = host.url("tools");
    nektar.flm.call_tool("clone_repo", json!({"url": url}));
    nektar.flm.call_tool("clone_repo", json!({"url": url}));
    let reply = ask(&nektar, "chat", None, "Read it.", "r1").await;
    assert_eq!(steps_of(&reply, "clone").len(), 1, "{reply}");
    let told = tool_answers(&nektar);
    assert!(
        told[0].ends_with("0 of 1 clones left in this answer."),
        "{}",
        told[0]
    );
    assert!(told[1].starts_with("Clone limit reached"), "{}", told[1]);
}

#[tokio::test]
async fn an_answer_installs_no_more_often_than_settings_allow() {
    need("uv");
    let dir = tempfile::tempdir().unwrap();
    let registry = Registry::start();
    let nektar = installing(dir.path(), &registry, 100).await;
    set(&nektar, json!({"installs": 1})).await;
    let hello = json!({"packages": ["nektar-hello==1.0"], "language": "python"});
    nektar.flm.call_tool("install_packages", hello.clone());
    nektar.flm.call_tool("install_packages", hello);
    ask(&nektar, "chat", None, "Install it.", "r1").await;
    let told = tool_answers(&nektar);
    assert!(
        told[0].ends_with("0 of 1 installs left in this answer."),
        "{}",
        told[0]
    );
    assert!(told[1].starts_with("Install limit reached"), "{}", told[1]);
}

#[tokio::test]
async fn a_chat_has_no_more_pictures_being_made_at_once_than_settings_allow() {
    let (nektar, comfy) = nektar_with_workflow().await;
    comfy.state.lock().unwrap().hold = true;
    set(&nektar, json!({"imagesAtOnce": 1})).await;
    let flm = &nektar.flm;
    flm.call_tool("use_skill", json!({"name": "Portraits"}));
    for _ in 0..2 {
        let made = json!({"skill": "Portraits", "file": "portrait.json"});
        flm.call_tool("generate_image", made);
    }
    let start = turn_request(
        "chat",
        question("q1", None, "Two foxes"),
        "r1",
        json!({"model": "qwen3.6-hauhau:35b-a3b", "web": false}),
    );
    whole_turn(&nektar, start).await;
    let told = tool_answers(&nektar);
    assert!(told[1].starts_with("Queued:"), "{}", told[1]);
    assert!(
        told[2].contains("1 picture is being made already: wait for it, or set wait."),
        "{}",
        told[2]
    );
    let jobs = jobs_in(&nektar, "chat").await;
    assert_eq!(jobs.len(), 1, "{jobs:?}");
    let job = jobs[0]["job"].as_str().unwrap();
    let stopped = call(&nektar, "POST", &format!("/jobs/{job}/stop"), None, &PAGE).await;
    assert_eq!(stopped.status, 204);
}
