//! Searching the web, through SearXNG or DuckDuckGo: for pages and pictures, by the engines and
//! the pages the model asks for.

use super::*;

#[tokio::test]
async fn an_image_search_keeps_the_thumbnails_with_the_chat_and_the_model_may_look_at_them() {
    use sha2::Digest as _;
    let (nektar, _task, searches) = searching_pictures().await;
    let castle = hex::encode(sha2::Sha256::digest(png_picture()));
    let id = &castle[..8];
    let flm = &nektar.flm;
    flm.call_tool("search", json!({"query": "Kalmar slott", "kind": "images"}));
    flm.call_tool("view_image", json!({"picture": id}));
    flm.call_tool("view_image", json!({"picture": "ffffffff"}));
    // a model that sees pictures, without the sandbox
    let settings = json!({"model": "qwen3.6-hauhau:35b-a3b", "web": true});
    let start = turn_request(
        "chat",
        question("q1", None, "Show me Kalmar slott"),
        "r1",
        settings,
    );
    let started = call(&nektar, "POST", "/turns", Some(start), &PAGE).await;
    assert_eq!(started.status, 200, "{}", started.text());
    let reply = finished_reply(&nektar, "chat", "r1").await;

    // SearXNG asked for pictures, with safe search and the engines named
    let asked = searches.lock().unwrap().clone();
    let images = asked
        .iter()
        .find(|q| q.contains("engines=bing+images"))
        .unwrap();
    assert!(images.contains("safesearch=1"), "{images}");
    // with the category, SearXNG would ask every image engine it has on besides those named
    assert!(!images.contains("categories="), "{images}");

    // one picture kept: the others' thumbnails were too large, or no picture
    let steps = reply["steps"].as_array().unwrap();
    let search = &steps[0];
    assert_eq!(
        (&search["kind"], &search["state"]),
        (&json!("imagesearch"), &json!("ok")),
        "{search}"
    );
    assert_eq!(
        search["pictures"],
        json!([{"id": id, "title": "Kalmar slott", "page": "https://example.com/kalmar",
                "image": "https://example.com/kalmar.jpg", "size": [1600, 1067],
                "engine": "bing images", "thumb": castle}])
    );
    let kept = call(
        &nektar,
        "GET",
        &format!("/store/attachments/{castle}"),
        None,
        &PAGE,
    )
    .await;
    assert_eq!(kept.status, 200);

    // the model looked at it by its id; an id no search gave is refused
    assert_eq!(steps[1]["kind"], "view");
    assert_eq!(steps[1]["state"], "ok", "{}", steps[1]);
    assert_eq!(steps[1]["picture"], id);
    assert_eq!(steps[1]["title"], "Kalmar slott");
    assert_eq!(steps[1]["hash"], castle);
    assert_eq!(steps[2]["state"], "err");

    let told = tool_answers(&nektar);
    assert!(
        told[0].starts_with(&format!(
            "Image search \"Kalmar slott\": 1 picture, shown to the user as a grid in your reply. \
             You have their titles, not the pictures.\n{id}: Kalmar slott (1600×1067), on \
             https://example.com/kalmar; picture https://example.com/kalmar.jpg\nTo look at some \
             of them yourself, call view_image with an id"
        )),
        "{}",
        told[0]
    );
    assert!(
        told[1].starts_with(&format!(
            "picture {id} (\"Kalmar slott\") (64×48), shown to you"
        )),
        "{}",
        told[1]
    );
    assert!(
        told[2].starts_with(
            "Error: No picture an image search found in this chat has the id ffffffff"
        ),
        "{}",
        told[2]
    );
    // the tools: search with its kind, and view_image for the pictures found alone
    let tools = last_with_tools(&nektar)["tools"].clone();
    let tool = |name: &str| {
        tools
            .as_array()
            .unwrap()
            .iter()
            .find(|t| t["function"]["name"] == name)
            .cloned()
            .unwrap()
    };
    assert_eq!(
        tool("search")["function"]["parameters"]["properties"]["kind"]["enum"],
        json!(["web", "images"])
    );
    assert_eq!(
        tool("view_image")["function"]["parameters"]["required"],
        json!(["picture"])
    );
    // the picture it looked at went to it after the round
    let sent = last_with_tools(&nektar).to_string();
    assert!(
        sent.contains("data:image/png;base64,"),
        "the picture wasn't sent"
    );

    // a later answer may look at it again, by the same id
    flm.call_tool("view_image", json!({"picture": id}));
    let settings = json!({"model": "qwen3.6-hauhau:35b-a3b", "web": true});
    let start = turn_request(
        "chat",
        question("q2", Some("r1"), "Look again"),
        "r2",
        settings,
    );
    let started = call(&nektar, "POST", "/turns", Some(start), &PAGE).await;
    assert_eq!(started.status, 200, "{}", started.text());
    let again = finished_reply(&nektar, "chat", "r2").await;
    assert_eq!(again["steps"][0]["state"], "ok", "{again}");
    let told = tool_answers(&nektar);
    assert!(
        told.iter()
            .any(|t| t.contains("1 picture, shown to the user as a grid then")),
        "{told:?}"
    );

    // the thumbnail goes with the chat
    let deleted = call(&nektar, "DELETE", "/store/conversations/chat", None, &PAGE).await;
    assert_eq!(deleted.status, 204, "{}", deleted.text());
    let gone = call(
        &nektar,
        "GET",
        &format!("/store/attachments/{castle}"),
        None,
        &PAGE,
    )
    .await;
    assert_eq!(gone.status, 404);
}

#[tokio::test]
async fn search_has_no_kind_without_searxng_and_a_model_that_can_t_see_isn_t_offered_view_image() {
    let (searxng, _task, _searches) = searching_pictures().await;
    // turned off: an image search says so
    let saved = call(
        &searxng,
        "POST",
        "/web/providers",
        Some(json!({"off": ["searxng/bing images"], "on": []})),
        &PAGE,
    )
    .await;
    assert_eq!(saved.status, 200, "{}", saved.text());
    let listed = saved.json()["searxng"]["imageEngines"].clone();
    assert_eq!(
        listed,
        json!([{"name": "bing images", "group": "Image search", "on": false, "default": true, "named": false}])
    );
    searxng
        .flm
        .call_tool("search", json!({"query": "Kalmar", "kind": "images"}));
    let reply = asked_with_web(&searxng, "q1", None, "r1").await;
    assert_eq!(reply["steps"][0]["state"], "err");
    assert_eq!(
        reply["steps"][0]["err"],
        "no image search engine is turned on in Settings"
    );
    // the model in asked_with_web can't see pictures
    let tools = last_with_tools(&searxng)["tools"].to_string();
    assert!(tools.contains("\"images\""), "{tools}");
    assert!(!tools.contains("view_image"), "{tools}");

    // without SearXNG: DuckDuckGo searches pages alone
    let plain = nektar().await;
    plain
        .flm
        .call_tool("search", json!({"query": "Kalmar", "kind": "images"}));
    let reply = asked_with_web(&plain, "q1", None, "r1").await;
    assert_eq!(reply["steps"][0]["kind"], "imagesearch");
    assert!(
        reply["steps"][0]["err"]
            .as_str()
            .unwrap()
            .starts_with("searching for pictures needs SearXNG")
    );
    let tools = last_with_tools(&plain)["tools"].to_string();
    assert!(!tools.contains("\"kind\""), "{tools}");
}

#[tokio::test]
async fn the_model_may_name_one_of_the_search_engines_turned_on() {
    let (nektar, _task, searches) = searching_pictures().await;
    let flm = &nektar.flm;
    flm.call_tool("search", json!({"query": "one", "engine": "Brave"}));
    // an engine for pictures finds them, though the call doesn't say so
    flm.call_tool("search", json!({"query": "two", "engine": "bing images"}));
    // yahoo is off
    flm.call_tool("search", json!({"query": "three", "engine": "yahoo"}));
    let reply = asked_with_web(&nektar, "q1", None, "r1").await;
    let steps = reply["steps"].as_array().unwrap();
    assert_eq!(steps[0]["kind"], "search");
    assert_eq!(steps[0]["engine"], "Brave");
    assert_eq!(steps[0]["state"], "ok", "{}", steps[0]);
    assert_eq!(steps[1]["kind"], "imagesearch");
    assert_eq!(steps[1]["engine"], "bing images");
    assert_eq!(steps[1]["state"], "ok", "{}", steps[1]);
    assert_eq!(steps[2]["state"], "err");
    assert_eq!(
        steps[2]["err"],
        "no search engine named \"yahoo\" is turned on: those for pages are bing, brave"
    );
    let asked = searches.lock().unwrap().clone();
    assert_eq!(asked.len(), 2, "{asked:?}");
    assert!(asked[0].ends_with("engines=brave"), "{asked:?}");
    assert!(asked[1].ends_with("engines=bing+images"), "{asked:?}");
    let engine = |nektar: &Nektar| {
        let tools = last_with_tools(nektar)["tools"].clone();
        let search = tools.as_array().unwrap().iter();
        let mut search = search.filter(|t| t["function"]["name"] == "search");
        search.next().unwrap()["function"]["parameters"]["properties"]["engine"].clone()
    };
    assert_eq!(
        engine(&nektar)["enum"],
        json!(["bing", "brave", "bing images"])
    );

    // Settings' switches are those offered, and one that doesn't answer says why
    let choices = json!({"off": ["searxng/bing", "searxng/bing images"], "on": ["searxng/yahoo"]});
    let saved = call(&nektar, "POST", "/web/providers", Some(choices), &PAGE).await;
    assert_eq!(saved.status, 200, "{}", saved.text());
    flm.call_tool("search", json!({"query": "four", "engine": "yahoo"}));
    let reply = asked_with_web(&nektar, "q2", Some("r1"), "r2").await;
    assert_eq!(
        reply["steps"][0]["err"],
        "yahoo didn't answer: too many requests"
    );
    assert_eq!(engine(&nektar)["enum"], json!(["brave", "yahoo"]));

    // without SearXNG there are none to name
    let plain = self::nektar().await;
    plain
        .flm
        .call_tool("search", json!({"query": "five", "engine": "brave"}));
    let reply = asked_with_web(&plain, "q1", None, "r1").await;
    assert_eq!(
        reply["steps"][0]["err"],
        "choosing a search engine needs SearXNG, and it doesn't answer"
    );
    assert!(engine(&plain).is_null());
}

#[tokio::test]
async fn an_engine_asked_only_when_named_is_left_out_of_the_other_searches() {
    let (nektar, _task, searches) = searching_pictures().await;
    let choose = async |choices: Value| {
        let saved = call(&nektar, "POST", "/web/providers", Some(choices), &PAGE).await;
        assert_eq!(saved.status, 200, "{}", saved.text());
        saved.json()
    };
    let named = json!(["searxng/yahoo", "searxng/bing", "searxng/bing images"]);
    let saved = choose(json!({"off": [], "on": ["searxng/yahoo"], "named": named})).await;
    assert_eq!(saved["named"], named);
    assert_eq!(
        saved["searxng"]["engines"][0],
        json!({"name": "bing", "on": true, "default": true, "named": true})
    );
    assert_eq!(saved["searxng"]["imageEngines"][0]["named"], true);

    let flm = &nektar.flm;
    flm.call_tool("search", json!({"query": "one"}));
    flm.call_tool("search", json!({"query": "two", "engine": "bing"}));
    flm.call_tool("search", json!({"query": "three", "kind": "images"}));
    let reply = asked_with_web(&nektar, "q1", None, "r1").await;
    let steps = reply["steps"].as_array().unwrap();
    assert_eq!(steps[0]["state"], "ok", "{}", steps[0]);
    assert_eq!(steps[1]["state"], "ok", "{}", steps[1]);
    assert_eq!(
        steps[2]["err"],
        "every image search engine on is asked only when named: bing images"
    );
    let asked = searches.lock().unwrap().clone();
    assert_eq!(asked.len(), 2, "{asked:?}");
    assert!(asked[0].ends_with("engines=brave"), "{asked:?}");
    assert!(asked[1].ends_with("engines=bing"), "{asked:?}");
    // the model is told which they are
    let tools = last_with_tools(&nektar)["tools"].to_string();
    assert!(
        tools.contains("and only then: bing, yahoo, bing images."),
        "{tools}"
    );

    // named, but turned off: off
    choose(json!({"off": ["searxng/bing"], "on": [], "named": ["searxng/bing"]})).await;
    flm.call_tool("search", json!({"query": "four", "engine": "bing"}));
    let reply = asked_with_web(&nektar, "q2", Some("r1"), "r2").await;
    assert_eq!(
        reply["steps"][0]["err"],
        "no search engine named \"bing\" is turned on: those for pages are brave"
    );

    // DuckDuckGo asked directly has no name to ask it by
    let wrong = json!({"off": [], "named": ["duckduckgo"]});
    let refused = call(&nektar, "POST", "/web/providers", Some(wrong), &PAGE).await;
    assert_eq!(refused.status, 400);
}

#[tokio::test]
async fn an_image_search_finds_as_many_as_the_model_asks_for() {
    let (nektar, _task, searches) = searching_pictures().await;
    let settings = json!({"imageResults": 4});
    let saved = call(&nektar, "PUT", "/store/settings", Some(settings), &PAGE).await;
    assert_eq!(saved.status, 204, "{}", saved.text());
    let flm = &nektar.flm;
    let gallery = |more: Value| {
        let mut args = json!({"query": "gallery", "kind": "images"});
        args.as_object_mut()
            .unwrap()
            .extend(more.as_object().unwrap().clone());
        args
    };
    flm.call_tool("search", gallery(json!({"count": 2})));
    flm.call_tool("search", gallery(json!({"count": "2", "page": 2})));
    flm.call_tool("search", gallery(json!({"count": 30})));
    let reply = asked_with_web(&nektar, "q1", None, "r1").await;
    let steps = reply["steps"].as_array().unwrap();
    let titles = |step: &Value| -> Vec<String> {
        let pictures = step["pictures"].as_array().unwrap().iter();
        pictures
            .map(|p| p["title"].as_str().unwrap().to_owned())
            .collect()
    };
    // the next ones stand in for those with no thumbnail, and the second page goes on after them
    assert_eq!(titles(&steps[0]), ["Picture 2", "Picture 3"]);
    assert_eq!(titles(&steps[1]), ["Picture 5", "Picture 6"]);
    assert_eq!(
        (&steps[0]["count"], &steps[1]["count"]),
        (&json!(2), &json!(2))
    );
    // no more than Settings has
    assert_eq!(steps[2]["count"], 4);
    assert_eq!(
        titles(&steps[2]),
        ["Picture 2", "Picture 3", "Picture 5", "Picture 6"]
    );
    let told = tool_answers(&nektar);
    assert!(
        told[0].contains("2 pictures, shown to the user"),
        "{}",
        told[0]
    );
    // SearXNG's one page had them all
    assert_eq!(searches.lock().unwrap().len(), 2);
    let tools = last_with_tools(&nektar)["tools"].to_string();
    assert!(
        tools.contains("how many pictures to find and show, 1 to 4"),
        "{tools}"
    );

    // one that doesn't say asks for as many as Settings has, less those with no thumbnail
    flm.call_tool("search", gallery(json!({"query": "gallery again"})));
    let reply = asked_with_web(&nektar, "q2", Some("r1"), "r2").await;
    assert_eq!(reply["steps"][0].get("count"), None);
    assert_eq!(titles(&reply["steps"][0]), ["Picture 2", "Picture 3"]);
}

#[tokio::test]
async fn the_model_may_ask_for_more_pages_of_a_search() {
    let (nektar, _task, searches) = searching_pictures().await;
    let flm = &nektar.flm;
    flm.call_tool("search", json!({"query": "many"}));
    flm.call_tool("search", json!({"query": "many", "page": 2}));
    // a number written as text is one all the same
    flm.call_tool("search", json!({"query": "many", "page": "3"}));
    let reply = asked_with_web(&nektar, "q1", None, "r1").await;
    let steps = reply["steps"].as_array().unwrap();
    // the first page is kept as a search always was
    assert_eq!(steps[0].get("page"), None);
    assert_eq!(steps[1]["page"], 2);
    assert_eq!(steps[2]["page"], 3);
    // each result once: those left over from SearXNG's first page before its second's
    assert_eq!(steps[0]["results"], json!([1, 2, 3, 4, 5, 6]));
    assert_eq!(steps[1]["results"], json!([7, 8, 9, 10, 11, 12]));
    assert_eq!(steps[2]["results"], json!([13, 14]));
    let sources = reply["sources"].as_array().unwrap();
    let named: Vec<_> = sources
        .iter()
        .map(|s| s["title"].as_str().unwrap())
        .collect();
    let wanted: Vec<String> = (1..=14).map(|n| format!("Result {n}")).collect();
    assert_eq!(named, wanted);
    let told = tool_answers(&nektar);
    assert!(told[0].starts_with("Direct answer: 42\n\nResults for \"many\":\n\n[1] Result 1"));
    assert!(told[1].starts_with("Results for \"many\", page 2:\n\n[7] Result 7"));
    let asked = searches.lock().unwrap().clone();
    assert_eq!(asked.len(), 3, "{asked:?}");
    assert!(!asked[0].contains("pageno="), "{asked:?}");
    assert!(asked[1].ends_with("pageno=2"), "{asked:?}");
    assert!(asked[2].ends_with("pageno=3"), "{asked:?}");

    // past the last page, or the most there are; and pictures have pages too
    flm.call_tool("search", json!({"query": "many", "page": 4}));
    flm.call_tool("search", json!({"query": "many", "page": 11}));
    flm.call_tool(
        "search",
        json!({"query": "Kalmar", "kind": "images", "page": 2}),
    );
    let reply = asked_with_web(&nektar, "q2", Some("r1"), "r2").await;
    let steps = reply["steps"].as_array().unwrap();
    assert_eq!(
        (&steps[0]["state"], &steps[0]["results"]),
        (&json!("ok"), &json!([]))
    );
    assert_eq!(steps[1]["err"], "a search has pages 1 to 10, not 11");
    assert_eq!(
        (&steps[2]["kind"], &steps[2]["page"]),
        (&json!("imagesearch"), &json!(2))
    );
    assert_eq!(
        (&steps[2]["state"], &steps[2]["pictures"]),
        (&json!("ok"), &json!([]))
    );
    let told = tool_answers(&nektar).join("\n");
    assert!(
        told.contains("No more results for \"many\": page 4 is past the last."),
        "{told}"
    );
    assert!(
        told.contains("Image search \"Kalmar\", page 2: no more pictures"),
        "{told}"
    );

    // DuckDuckGo's page is read once: what it had and wasn't shown is all the more there is
    let (duckduckgo, asked, _task) = fake_duckduckgo(false).await;
    let plain = nektar_with(Options {
        duckduckgo,
        ..Options::default()
    })
    .await;
    plain.flm.call_tool("search", json!({"query": "a"}));
    plain
        .flm
        .call_tool("search", json!({"query": "a", "page": 2}));
    let reply = asked_with_web(&plain, "q1", None, "r1").await;
    assert_eq!(reply["steps"][0]["results"], json!([1]));
    assert_eq!(reply["steps"][1]["state"], "ok");
    assert_eq!(reply["steps"][1]["results"], json!([]));
    assert_eq!(asked.load(std::sync::atomic::Ordering::SeqCst), 1);
}

#[tokio::test]
async fn web_search_uses_searxng_when_it_answers() {
    let (searx, _task, _searches) = fake_searx().await;
    let nektar = nektar_with(Options {
        searx: Some(searx),
        ..Options::default()
    })
    .await;

    let status = call(&nektar, "GET", "/web/status", None, &PAGE).await;
    assert_eq!(status.status, 200);
    assert_eq!(status.json(), json!({"search": true, "engine": "searxng"}));

    let found = call(&nektar, "GET", "/web/search?q=the+answer&n=5", None, &PAGE).await;
    assert_eq!(found.status, 200);
    let found = found.json();
    assert_eq!(found["q"], "the answer");
    assert_eq!(found["answers"], json!(["42", "forty-two"]));
    let urls: Vec<&str> = found["results"]
        .as_array()
        .unwrap()
        .iter()
        .map(|r| r["url"].as_str().unwrap())
        .collect();
    assert_eq!(urls, ["https://example.com/a", "https://example.org/b"]);
    assert_eq!(found["results"][0]["date"], "2026-11-30");
    assert_eq!(found["results"][1]["date"], Value::Null);
}

#[tokio::test]
async fn settings_list_the_search_engines_and_turn_them_off_one_by_one() {
    let (searx, _task, searches) = fake_searx().await;
    let nektar = nektar_with(Options {
        searx: Some(searx.clone()),
        ..Options::default()
    })
    .await;
    let providers = call(&nektar, "GET", "/web/providers", None, &PAGE)
        .await
        .json();
    assert_eq!(
        providers["searxng"],
        json!({"address": searx, "answers": true, "engines": [
            {"name": "bing", "on": true, "default": true, "named": false},
            {"name": "brave", "on": true, "default": true, "named": false},
            {"name": "yahoo", "on": false, "default": false, "named": false},
        ], "imageEngines": [
            {"name": "bing images", "group": "Image search", "on": true, "default": true, "named": false},
        ]})
    );
    assert_eq!(providers["duckduckgo"], json!({"on": true, "paused": null}));
    assert_eq!(providers["using"], "searxng");
    assert_eq!(providers["last"], Value::Null);

    // all engines on: SearXNG chooses
    call(&nektar, "GET", "/web/search?q=one", None, &PAGE).await;
    assert!(!searches.lock().unwrap()[0].contains("engines="));
    let last = call(&nektar, "GET", "/web/providers", None, &PAGE)
        .await
        .json()["last"]
        .clone();
    assert_eq!(last["provider"], "searxng");
    assert_eq!(last["engines"], json!({"bing": 3, "brave": 1}));
    assert_eq!(
        last["unresponsive"],
        json!([{"name": "duckduckgo", "reason": "CAPTCHA"}])
    );

    let off = json!({"off": ["searxng/bing"]});
    let saved = call(&nektar, "POST", "/web/providers", Some(off), &PAGE).await;
    assert_eq!(saved.status, 200);
    assert_eq!(
        saved.json()["searxng"]["engines"][0],
        json!({"name": "bing", "on": false, "default": true, "named": false})
    );
    assert_eq!(saved.json()["off"], json!(["searxng/bing"]));
    call(&nektar, "GET", "/web/search?q=two", None, &PAGE).await;
    assert!(searches.lock().unwrap()[1].ends_with("engines=brave"));

    // an engine SearXNG has off itself, turned on: asked by name
    let choices = json!({"off": ["searxng/bing"], "on": ["searxng/yahoo"]});
    let saved = call(&nektar, "POST", "/web/providers", Some(choices), &PAGE).await;
    assert_eq!(
        saved.json()["searxng"]["engines"][2],
        json!({"name": "yahoo", "on": true, "default": false, "named": false})
    );
    assert_eq!(saved.json()["on"], json!(["searxng/yahoo"]));
    call(&nektar, "GET", "/web/search?q=three", None, &PAGE).await;
    assert!(searches.lock().unwrap()[2].ends_with("engines=brave%2Cyahoo"));

    // every engine off, and DuckDuckGo: nothing to search with
    let off = json!({"off": ["searxng/bing", "searxng/brave", "duckduckgo"]});
    call(&nektar, "POST", "/web/providers", Some(off), &PAGE).await;
    assert_eq!(
        call(&nektar, "GET", "/web/status", None, &PAGE)
            .await
            .json(),
        json!({"search": false, "engine": null})
    );
    let refused = call(&nektar, "GET", "/web/search?q=four", None, &PAGE).await;
    assert_eq!(refused.status, 502);
    assert!(
        refused.json()["error"]
            .as_str()
            .unwrap()
            .contains("Settings")
    );
    assert_eq!(searches.lock().unwrap().len(), 3);
}

#[tokio::test]
async fn the_same_search_again_soon_gets_the_results_found_before() {
    let (searx, _task, searches) = fake_searx().await;
    let nektar = nektar_with(Options {
        searx: Some(searx),
        ..Options::default()
    })
    .await;
    let search = |path: &'static str| call(&nektar, "GET", path, None, &PAGE);
    let first = search("/web/search?q=the+answer&n=5").await.json();
    assert_eq!(first["results"].as_array().unwrap().len(), 2);
    // the same words, whatever their case and spacing
    let again = search("/web/search?q=The++ANSWER+&n=5").await.json();
    assert_eq!(again["results"], first["results"]);
    assert_eq!(searches.lock().unwrap().len(), 1);

    // another query, or another number of results, is searched for
    search("/web/search?q=another&n=5").await;
    search("/web/search?q=the+answer&n=3").await;
    assert_eq!(searches.lock().unwrap().len(), 3);

    // a change of engines in Settings: found again with them
    let off = json!({"off": ["searxng/bing"]});
    call(&nektar, "POST", "/web/providers", Some(off), &PAGE).await;
    search("/web/search?q=the+answer&n=5").await;
    assert_eq!(searches.lock().unwrap().len(), 4);
}

#[tokio::test]
async fn turning_search_providers_off_is_for_the_page_only_and_checked() {
    let nektar = nektar().await;
    let off = json!({"off": ["duckduckgo"]});
    let page_change = [PAGE[0], ("Content-Type", "application/json")];
    assert_eq!(
        call(&nektar, "POST", "/web/providers", Some(off.clone()), &[])
            .await
            .status,
        403
    );
    let wrong = [
        json!({"off": ["google"]}),
        json!({"off": "duckduckgo"}),
        json!({}),
        json!({"off": [], "on": ["duckduckgo"]}),
    ];
    for wrong in wrong {
        let answer = call(&nektar, "POST", "/web/providers", Some(wrong), &page_change).await;
        assert_eq!(answer.status, 400);
    }
    let saved = call(&nektar, "POST", "/web/providers", Some(off), &page_change).await;
    assert_eq!(saved.json()["duckduckgo"]["on"], false);
    assert_eq!(saved.json()["searxng"], Value::Null);
    assert_eq!(saved.json()["using"], Value::Null);
}

/// A stand-in DuckDuckGo at `{url}/html/` and `{url}/lite/`: results, or only its bot check.
/// It counts the searches it is sent.
async fn fake_duckduckgo(
    bot_check: bool,
) -> (
    Vec<String>,
    std::sync::Arc<std::sync::atomic::AtomicUsize>,
    Served,
) {
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};

    use axum::http::StatusCode;
    use axum::response::Html;
    use axum::routing::post;
    let searches = Arc::new(AtomicUsize::new(0));
    let counted = searches.clone();
    let answer = move || {
        let counted = counted.clone();
        async move {
            counted.fetch_add(1, Ordering::SeqCst);
            if bot_check {
                let page =
                    r#"<div class="anomaly-modal">Unfortunately, bots use DuckDuckGo too.</div>"#;
                (StatusCode::ACCEPTED, Html(page))
            } else {
                let page = r##"<div class="result">
                    <a class="result__a" href="//duckduckgo.com/l/?uddg=https%3A%2F%2Fexample.com%2Fa">A result</a>
                    <a class="result__snippet" href="#">About a</a></div>"##;
                (StatusCode::OK, Html(page))
            }
        }
    };
    let app = axum::Router::new()
        .route("/html/", post(answer.clone()))
        .route("/lite/", post(answer));
    let served = serve(0, app).await.unwrap();
    let pages = ["html", "lite"].map(|page| format!("{}/{page}/", served.url()));
    (pages.to_vec(), searches, served)
}

#[tokio::test]
async fn web_search_reads_duckduckgo_without_searxng() {
    let (pages, searches, _task) = fake_duckduckgo(false).await;
    let nektar = nektar_with(Options {
        duckduckgo: pages,
        ..Options::default()
    })
    .await;
    let found = call(&nektar, "GET", "/web/search?q=a&n=5", None, &PAGE).await;
    assert_eq!(found.status, 200, "{}", found.text());
    assert_eq!(found.json()["results"][0]["url"], "https://example.com/a");
    assert_eq!(found.json()["results"][0]["snippet"], "About a");
    assert_eq!(searches.load(std::sync::atomic::Ordering::SeqCst), 1);
}

#[tokio::test]
async fn a_search_the_user_stops_is_saved_stopped() {
    // a search engine that takes the request and never answers
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let held = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
    let taken = held.clone();
    tokio::spawn(async move {
        while let Ok((socket, _)) = listener.accept().await {
            taken.lock().unwrap().push(socket);
        }
    });
    let nektar = nektar_with(Options {
        duckduckgo: vec![format!("http://127.0.0.1:{port}/html/")],
        ..Options::default()
    })
    .await;
    nektar
        .flm
        .call_tool("search", json!({"query": "hummingbirds"}));
    let settings = json!({"model": "qwen3:0.6b", "web": true});
    let start = turn_request("chat", question("q1", None, "Search."), "r1", settings);
    let started = call(&nektar, "POST", "/turns", Some(start), &PAGE).await;
    assert_eq!(started.status, 200, "{}", started.text());
    let turn = started.json()["turn"].as_str().unwrap().to_owned();
    let asked = async || !held.lock().unwrap().is_empty();
    eventually("the search engine is asked", asked).await;

    let stopped = call(&nektar, "POST", &format!("/turns/{turn}/stop"), None, &PAGE).await;
    assert_eq!(stopped.status, 204);
    let reply = finished_reply(&nektar, "chat", "r1").await;
    assert_eq!(reply["finish"], "aborted");
    let step = &reply["steps"][0];
    assert_eq!(
        (&step["kind"], &step["q"], &step["state"]),
        (&json!("search"), &json!("hummingbirds"), &json!("stopped")),
        "{step}"
    );
    assert_eq!(reply["content"], "");
    all_quiet(&nektar).await;

    // the next question's request has the search, though the reply said nothing
    let settings = json!({"model": "qwen3:0.6b"});
    let asked = question("q2", Some("r1"), "What did you look for?");
    let start = turn_request("chat", asked, "r2", settings.clone());
    let started = call(&nektar, "POST", "/turns", Some(start), &PAGE).await;
    assert_eq!(started.status, 200, "{}", started.text());
    finished_reply(&nektar, "chat", "r2").await;
    all_quiet(&nektar).await;
    let asked_with = |last: &str| {
        let sent = nektar.flm.requests();
        let messages = sent
            .iter()
            .filter_map(|r| r["messages"].as_array())
            .rfind(|m| {
                let text = m.last().and_then(|m| m["content"].as_str());
                text.is_some_and(|text| text.starts_with(last))
            });
        messages.expect("the request was sent").clone()
    };
    let stopped_search = |sent: &[Value]| {
        let at = sent.iter().position(|m| m["role"] == "tool").unwrap();
        let call = &sent[at - 1]["tool_calls"][0]["function"];
        assert_eq!(call["name"], "search");
        assert_eq!(call["arguments"], r#"{"query":"hummingbirds"}"#);
        assert_eq!(sent[at]["content"], "The user stopped it.");
        assert_eq!(sent[at + 1]["role"], "user", "{sent:?}");
    };
    stopped_search(&asked_with("What did you look for?"));

    // and so does a summary's
    let start = turn_request(
        "chat",
        question("q3", Some("r2"), "And now?"),
        "r3",
        settings,
    );
    let started = call(&nektar, "POST", "/turns", Some(start), &PAGE).await;
    assert_eq!(started.status, 200, "{}", started.text());
    finished_reply(&nektar, "chat", "r3").await;
    all_quiet(&nektar).await;
    let compact = summary_request("chat", "compact", None);
    let started = call(&nektar, "POST", "/turns", Some(compact), &PAGE).await;
    assert_eq!(started.status, 200, "{}", started.text());
    all_quiet(&nektar).await;
    stopped_search(&asked_with("Summarize the conversation so far"));
}

#[tokio::test]
async fn after_duckduckgos_bot_check_search_is_off_for_a_while() {
    let (pages, searches, _task) = fake_duckduckgo(true).await;
    let nektar = nektar_with(Options {
        duckduckgo: pages,
        ..Options::default()
    })
    .await;
    // both pages are asked, and both answer with the bot check
    let first = call(&nektar, "GET", "/web/search?q=a", None, &PAGE).await;
    assert_eq!(first.status, 502);
    let error = first.json()["error"].as_str().unwrap().to_owned();
    assert!(error.contains("bot check"), "{error}");
    assert!(error.contains("web search is off for 5 minutes"), "{error}");
    assert_eq!(searches.load(std::sync::atomic::Ordering::SeqCst), 2);

    // the next search doesn't ask again
    let second = call(&nektar, "GET", "/web/search?q=b", None, &PAGE).await;
    assert_eq!(second.status, 502);
    assert!(
        second.json()["error"]
            .as_str()
            .unwrap()
            .contains("web search is off")
    );
    assert_eq!(searches.load(std::sync::atomic::Ordering::SeqCst), 2);
}

#[tokio::test]
async fn web_search_without_searxng_is_duckduckgo() {
    let nektar = nektar().await;
    let status = call(&nektar, "GET", "/web/status", None, &PAGE).await;
    assert_eq!(status.json()["engine"], "duckduckgo");
}

#[tokio::test]
async fn web_search_wants_a_query_and_numbers() {
    let nektar = nektar().await;
    for path in [
        "/web/search?q=++",
        "/web/search?q=x&n=many",
        "/web/page?url=x&max=lots",
    ] {
        let reply = call(&nektar, "GET", path, None, &PAGE).await;
        assert_eq!(reply.status, 400, "{path}");
        assert!(reply.json()["error"].is_string(), "{path}");
    }
    let reply = call(&nektar, "GET", "/web/elsewhere", None, &PAGE).await;
    assert_eq!(reply.status, 404);
}

#[tokio::test]
async fn web_page_refuses_this_machine_and_the_local_network() {
    let nektar = nektar().await;
    let own = format!("http://127.0.0.1:{}/health", nektar.port());
    for address in [
        own.as_str(),
        "http://localhost:8790/",
        "http://192.168.1.1/",
        "http://[::1]/",
        "http://169.254.169.254/latest/meta-data/",
        "file:///etc/passwd",
    ] {
        let path = format!(
            "/web/page?url={}",
            percent_encoding::utf8_percent_encode(address, percent_encoding::NON_ALPHANUMERIC)
        );
        let reply = call(&nektar, "GET", &path, None, &PAGE).await;
        assert_eq!(reply.status, 400, "{address}: {}", reply.text());
    }
}

#[tokio::test]
async fn web_search_is_only_for_the_page() {
    let nektar = nektar().await;
    let port = nektar.port();
    let other_port = format!("127.0.0.1:{}", port + 1);
    let foreign_origin = format!("http://127.0.0.1:{}", port + 1);
    let cases: [&[(&str, &str)]; 4] = [
        &[("Host", "evil.example"), ("X-Nektar-UI", "1")],
        &[("Host", other_port.as_str()), ("X-Nektar-UI", "1")],
        &[("Origin", foreign_origin.as_str()), ("X-Nektar-UI", "1")],
        &[],
    ];
    for headers in cases {
        let reply = call(&nektar, "GET", "/web/status", None, headers).await;
        assert_eq!(reply.status, 403, "{headers:?}");
    }
    let reply = call(
        &nektar,
        "GET",
        "/web/status",
        None,
        &[("Host", &format!("localhost:{port}")), ("X-Nektar-UI", "1")],
    )
    .await;
    assert_eq!(reply.status, 200);
}

#[tokio::test]
async fn a_name_the_config_allows_reaches_the_page_and_the_api_as_a_proxy_forwards_it() {
    let nektar = nektar_with(Options {
        allowed_hosts: vec!["nektar.example.dev".to_owned()],
        ..Options::default()
    })
    .await;
    // as a reverse proxy on this machine forwards the page's requests: over https, port 443
    let proxied = [
        ("Host", "nektar.example.dev"),
        ("Origin", "https://nektar.example.dev"),
        ("X-Nektar-UI", "1"),
    ];
    let reply = call(&nektar, "GET", "/store/settings", None, &proxied).await;
    assert_eq!(reply.status, 200, "{}", reply.text());
    let reply = call(&nektar, "GET", "/web/status", None, &proxied).await;
    assert_eq!(reply.status, 200);
    let reply = call(&nektar, "GET", "/v1/models", None, &proxied).await;
    assert_eq!(reply.status, 200);
    // the page itself (not built in the tests: 503, not refused)
    let page = call(&nektar, "GET", "/", None, &[("Host", "nektar.example.dev")]).await;
    assert_ne!(page.status, 403);

    // another name, another site's page, or the allowed name under another one, still not
    let refused: [&[(&str, &str)]; 4] = [
        &[("Host", "evil.example"), ("X-Nektar-UI", "1")],
        &[
            ("Host", "nektar.example.dev"),
            ("Origin", "https://evil.example"),
            ("X-Nektar-UI", "1"),
        ],
        &[
            ("Host", "nektar.example.dev.evil.example"),
            ("X-Nektar-UI", "1"),
        ],
        &[
            ("Host", "nektar.example.dev"),
            ("Origin", "https://nektar.example.dev:8443"),
            ("X-Nektar-UI", "1"),
        ],
    ];
    for headers in refused {
        let reply = call(&nektar, "GET", "/store/settings", None, headers).await;
        assert_eq!(reply.status, 403, "{headers:?}");
    }
    let reply = call(
        &nektar,
        "GET",
        "/v1/models",
        None,
        &[("Host", "evil.example")],
    )
    .await;
    assert_eq!(reply.status, 403);
    let chat = json!({"model": "qwen3:0.6b", "messages": [{"role": "user", "content": "hi"}]});
    let reply = call(
        &nektar,
        "POST",
        "/v1/chat/completions",
        Some(chat),
        &[
            ("Host", "nektar.example.dev"),
            ("Origin", "https://evil.example"),
        ],
    )
    .await;
    assert_eq!(reply.status, 403);

    // without the setting, the name is refused as any other
    let plain = nektar_with(Options::default()).await;
    let reply = call(&plain, "GET", "/store/settings", None, &proxied).await;
    assert_eq!(reply.status, 403);
}
