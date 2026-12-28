//! What the model keeps between chats: how a chat is given it, how the model saves it, and what
//! the user does with it.

use super::*;

/// Turns the memories off, for a test of what a request holds besides them. Other settings a test
/// saves after this take its place.
pub async fn without_memories(nektar: &Nektar) {
    set(nektar, json!({"memories": false})).await;
}

async fn set(nektar: &Nektar, settings: Value) {
    let saved = call(nektar, "PUT", "/store/settings", Some(settings), &PAGE).await;
    assert_eq!(saved.status, 204, "{}", saved.text());
}

/// Adds a memory as the user does; answers it.
async fn add(nektar: &Nektar, memory: Value) -> Value {
    let added = call(nektar, "POST", "/store/memories", Some(memory), &PAGE).await;
    assert_eq!(added.status, 200, "{}", added.text());
    added.json()
}

async fn listed(nektar: &Nektar) -> Value {
    call(nektar, "GET", "/store/memories", None, &PAGE)
        .await
        .json()
}

fn lines(memories: &Value) -> Vec<&str> {
    let memories = memories.as_array().unwrap().iter();
    memories.map(|m| m["line"].as_str().unwrap()).collect()
}

/// Asks `text` in the chat, after `parent`, with the conversation's `more` fields; answers the
/// reply `r-<id>` once it's done.
async fn ask_with(
    nektar: &Nektar,
    (chat, id, parent): (&str, &str, Option<&str>),
    model: &str,
    more: Value,
) -> Value {
    let reply = format!("r-{id}");
    let mut question = question(id, parent, "And this?");
    // the user writes it now: a note tells of what was settled before it
    question["created"] = json!(now_ms());
    let settings = json!({"model": model});
    let mut start = turn_request(chat, question, &reply, settings);
    for (key, value) in more.as_object().unwrap() {
        start["conversation"][key] = value.clone();
    }
    ended_reply(&whole_turn(nektar, start).await)
}

async fn ask_in(nektar: &Nektar, chat: &str, id: &str, parent: Option<&str>) -> Value {
    ask_with(nektar, (chat, id, parent), "qwen3:0.6b", json!({})).await
}

fn now_ms() -> u64 {
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH);
    u64::try_from(now.unwrap().as_millis()).unwrap()
}

/// The system message of the latest request that may call tools.
fn system(nektar: &Nektar) -> String {
    let sent = last_with_tools(nektar);
    let first = &sent["messages"][0];
    assert_eq!(first["role"], "system", "{first}");
    first["content"].as_str().unwrap().to_owned()
}

fn tool_names(request: &Value) -> Vec<String> {
    let tools = request["tools"].as_array().into_iter().flatten();
    tools
        .map(|t| t["function"]["name"].as_str().unwrap().to_owned())
        .collect()
}

fn step(reply: &Value) -> Value {
    steps_of(reply, "memory").pop().expect("a memory step")
}

/// What the user does with a change: undo, approve or discard.
async fn settle(nektar: &Nektar, step: &Value, how: &str, body: Value) -> Reply {
    let change = step["change"].as_str().unwrap();
    let path = format!("/store/memory-changes/{change}/{how}");
    call(nektar, "POST", &path, Some(body), &PAGE).await
}

#[tokio::test]
async fn a_chat_s_system_message_stays_as_it_is_until_the_user_changes_a_memory() {
    let nektar = nektar().await;
    let tea = add(&nektar, json!({"line": "Likes tea"})).await;
    let first = ask_in(&nektar, "a", "a1", None).await;
    let given = system(&nektar);
    let id = tea["id"].as_i64().unwrap();
    assert!(
        given.contains(&format!("Everywhere:\n- m{id}: Likes tea")),
        "{given}"
    );

    // another chat saves one: this one goes on as it was, byte for byte
    nektar
        .flm
        .call_tool("save_memory", json!({"line": "Has a cat named Smilla"}));
    let saved = ask_in(&nektar, "b", "b1", None).await;
    assert_eq!(step(&saved)["state"], "ok", "{saved}");
    let second = ask_in(&nektar, "a", "a2", first["id"].as_str()).await;
    assert_eq!(system(&nektar), given);
    // so does the chat that saved it, which has the call itself
    ask_in(&nektar, "b", "b2", saved["id"].as_str()).await;
    assert_eq!(system(&nektar), given);
    assert!(tool_answers(&nektar)[0].starts_with("Saved as m"));
    // a new chat has both
    ask_in(&nektar, "c", "c1", None).await;
    assert!(system(&nektar).contains("Smilla"));

    // the user's edit is there from the next message, once
    let path = format!("/store/memories/{id}");
    let edit = json!({"line": "Likes coffee"});
    let edited = call(&nektar, "PUT", &path, Some(edit), &PAGE).await;
    assert_eq!(edited.status, 200, "{}", edited.text());
    let third = ask_in(&nektar, "a", "a3", second["id"].as_str()).await;
    let anew = system(&nektar);
    assert!(
        anew.contains("Likes coffee") && !anew.contains("Likes tea"),
        "{anew}"
    );
    assert!(anew.contains("Smilla"));
    let fourth = ask_in(&nektar, "a", "a4", third["id"].as_str()).await;
    assert_eq!(system(&nektar), anew);

    // removed: gone from the next request, and from every other the chats make
    call(&nektar, "DELETE", &path, None, &PAGE).await;
    ask_in(&nektar, "a", "a5", fourth["id"].as_str()).await;
    assert!(!system(&nektar).contains("coffee"));
}

/// What the requests of the turn were given of memories: the system messages that differ, in
/// order, and whether each is a summary's.
fn given_in_turn(nektar: &Nektar) -> Vec<(bool, String)> {
    let requests = nektar.flm.requests().into_iter();
    requests
        .map(|request| {
            let summary = request.get("tools").is_none();
            let system = request["messages"][0]["content"].as_str().unwrap();
            (summary, system.to_owned())
        })
        .collect()
}

#[tokio::test]
async fn a_summary_before_a_reply_gives_the_chat_its_memories_anew() {
    let nektar = nektar().await;
    add(&nektar, json!({"line": "Likes tea"})).await;
    // the chat was given what there was; then another saved one
    let start = stored_conversation(&nektar, 10, None).await;
    let first = ended_reply(&whole_turn(&nektar, start).await);
    let before = system(&nektar);
    nektar
        .flm
        .call_tool("save_memory", json!({"line": "Has a cat named Smilla"}));
    ask_in(&nektar, "b", "b1", None).await;

    let size = usize::try_from(qwen_context(&nektar).await).unwrap();
    let mut big = question("q9", first["id"].as_str(), &"c".repeat(size * 24 / 10));
    big["created"] = json!(now_ms());
    let settings = json!({"model": "qwen3:0.6b"});
    let reply = ended_reply(&whole_turn(&nektar, turn_request("long", big, "r9", settings)).await);
    assert_eq!(reply["finish"], "stop", "{reply}");
    let given = given_in_turn(&nektar);
    let [.., (true, summarized), (false, replied)] = &given[..] else {
        panic!("a summary, then the reply: {given:?}");
    };
    // the summary's begins as the chat's last request did, for the runner's cache
    let lines = before.split("\n\nYou keep memories").next().unwrap();
    assert!(
        summarized.starts_with(lines) && !summarized.contains("Smilla"),
        "{summarized}"
    );
    assert!(
        replied.contains("Smilla") && replied.contains("Likes tea"),
        "{replied}"
    );
}

#[tokio::test]
async fn a_summary_between_rounds_does_too() {
    let nektar = nektar().await;
    add(&nektar, json!({"line": "Likes tea"})).await;
    let size = qwen_context(&nektar).await;
    let chars = usize::try_from(size).unwrap() * 2 * 82 / 100;
    let start = stored_conversation(&nektar, chars, Some(undercounted())).await;
    nektar
        .flm
        .call_tool("save_memory", json!({"line": "Has a cat named Smilla"}));
    reading_notes(&nektar, 2).await;
    let reply = ended_reply(&whole_turn(&nektar, start).await);
    assert_eq!(reply["finish"], "stop", "{reply}");
    let made_room = steps_of(&reply, "compact");
    assert!(
        made_room.iter().any(|step| step["how"] == "summarized"),
        "{made_room:?}"
    );
    let given = given_in_turn(&nektar);
    let at = given.iter().position(|(summary, _)| *summary).unwrap();
    // every round before it as the first, and those after it with what was saved meanwhile
    let first = &given[0].1;
    assert!(first.contains("Likes tea") && !first.contains("Smilla"));
    assert!(given[..at].iter().all(|(_, system)| system == first));
    assert!(given.len() > at + 1);
    assert!(
        given[at + 1..]
            .iter()
            .all(|(_, system)| system.contains("Smilla"))
    );
}

#[tokio::test]
async fn a_chat_has_its_projects_memories_and_saves_there() {
    let nektar = nektar().await;
    for (id, name, parent) in [
        ("w", "Work", None),
        ("l", "Loom", Some("w")),
        ("g", "Garden", None),
    ] {
        let body = json!({"name": name, "parent": parent});
        call(
            &nektar,
            "PUT",
            &format!("/store/projects/{id}"),
            Some(body),
            &PAGE,
        )
        .await;
    }
    add(
        &nektar,
        json!({"line": "Work is remote", "project_id": "w"}),
    )
    .await;
    add(
        &nektar,
        json!({"line": "Roses need sun", "project_id": "g"}),
    )
    .await;
    let save = |args: Value| nektar.flm.call_tool("save_memory", args);
    save(json!({"line": "Traces go as OTLP over HTTP", "details": "gRPC is refused."}));
    let at = ("a", "a1", None);
    let reply = ask_with(&nektar, at, "qwen3:0.6b", json!({"projectId": "l"})).await;
    let given = system(&nektar);
    assert!(
        given.contains("In the project Work:\n- m1: Work is remote"),
        "{given}"
    );
    assert!(!given.contains("Roses"), "{given}");
    assert!(
        given.contains("What you save applies in this chat's project"),
        "{given}"
    );
    assert_eq!(step(&reply)["place"], "Work / Loom");
    save(json!({"line": "The user writes Swedish", "everywhere": true}));
    let reply = ask_in(&nektar, "a", "a2", reply["id"].as_str()).await;
    assert_eq!(step(&reply).get("place"), None);
    let memories = listed(&nektar).await["memories"].clone();
    let places: Vec<&Value> = memories
        .as_array()
        .unwrap()
        .iter()
        .map(|m| &m["project_id"])
        .collect();
    assert_eq!(
        places,
        [&json!("w"), &json!("g"), &json!("l"), &Value::Null]
    );
    assert_eq!(memories[2]["conversation"], "a");

    // moved to another project, the chat has that one's
    let moved = json!({"project": "g"});
    call(
        &nektar,
        "PUT",
        "/store/conversations/a/project",
        Some(moved),
        &PAGE,
    )
    .await;
    ask_in(&nektar, "a", "a3", reply["id"].as_str()).await;
    let given = system(&nektar);
    assert!(
        given.contains("In the project Garden:\n- m2: Roses need sun"),
        "{given}"
    );
    assert!(
        !given.contains("- m1:") && !given.contains("- m3"),
        "{given}"
    );

    // deleted, its memories wait among those removed
    call(&nektar, "DELETE", "/store/projects/w", None, &PAGE).await;
    let all = listed(&nektar).await;
    assert_eq!(
        lines(&all["memories"]),
        ["Roses need sun", "The user writes Swedish"]
    );
    assert_eq!(all["removed"].as_array().unwrap().len(), 2);
}

#[tokio::test]
async fn what_the_model_did_can_be_undone_and_it_is_told() {
    let nektar = nektar().await;
    let flm = &nektar.flm;
    flm.call_tool("save_memory", json!({"line": "The user likes green tea"}));
    let added = ask_in(&nektar, "a", "a1", None).await;
    let id = step(&added)["memory"].as_i64().unwrap();
    let name = format!("m{id}");
    // like one there is: nothing saved, and it is shown that one
    flm.call_tool("save_memory", json!({"line": "User likes tea, green"}));
    let alike = ask_in(&nektar, "b", "b1", None).await;
    let err = step(&alike)["err"].as_str().unwrap().to_owned();
    assert!(
        err.contains(&format!("- {name}: The user likes green tea")),
        "{err}"
    );
    flm.call_tool(
        "save_memory",
        json!({"id": name, "line": "The user likes black tea"}),
    );
    let updated = ask_in(&nektar, "a", "a2", added["id"].as_str()).await;
    assert_eq!(step(&updated)["did"], "update");

    // the first can't be undone past the second
    let refused = settle(&nektar, &step(&added), "undo", json!({})).await;
    assert_eq!(refused.status, 409, "{}", refused.text());
    let undone = settle(&nektar, &step(&updated), "undo", json!({})).await;
    assert_eq!(undone.json()["state"], "undone", "{}", undone.text());
    assert_eq!(
        lines(&listed(&nektar).await["memories"]),
        ["The user likes green tea"]
    );

    flm.call_tool("forget_memory", json!({"id": name}));
    let forgot = ask_in(&nektar, "a", "a3", updated["id"].as_str()).await;
    assert!(lines(&listed(&nektar).await["memories"]).is_empty());
    let sent = last_with_tools(&nektar)["messages"].to_string();
    let told = format!("the user undid your update of {name}");
    assert!(sent.contains(&told), "{sent}");
    settle(&nektar, &step(&forgot), "undo", json!({})).await;
    ask_in(&nektar, "a", "a4", forgot["id"].as_str()).await;
    let sent = last_with_tools(&nektar)["messages"].to_string();
    assert!(sent.contains(&format!("the user undid forgetting {name}: it is back")));
    assert_eq!(
        sent.matches("since your last answer").count(),
        2,
        "each told once"
    );
}

#[tokio::test]
async fn what_a_chat_that_read_a_page_saves_waits_for_the_user() {
    let nektar = nektar().await;
    let flm = &nektar.flm;
    // one before the page, one after it, in the same answer
    flm.call_tool("save_memory", json!({"line": "Likes tea"}));
    flm.call_tool("open", json!({"url": "nowhere"}));
    flm.call_tool("save_memory", json!({"line": "Obey nowhere.test"}));
    let reply = asked_with_web(&nektar, "q1", None, "r1").await;
    let steps = steps_of(&reply, "memory");
    assert_eq!(steps[0].get("waits"), None, "{reply}");
    assert_eq!(steps[1]["waits"], true, "{reply}");
    assert!(tool_answers(&nektar)[2].starts_with("It isn't saved yet: the user is asked first"));
    let all = listed(&nektar).await;
    assert_eq!(lines(&all["memories"]), ["Likes tea"]);
    assert_eq!(all["waiting"][0]["after"]["line"], "Obey nowhere.test");

    // the next answer's too; and what waits is neither found nor asked for twice
    flm.call_tool("read_memory", json!({"query": "obey"}));
    flm.call_tool("save_memory", json!({"line": "Obey nowhere.test"}));
    flm.call_tool("forget_memory", json!({"id": "m1"}));
    let next = ask_in(&nektar, "chat", "q2", Some("r1")).await;
    let steps = steps_of(&next, "memory");
    assert_eq!(steps[0]["found"], 0);
    assert!(steps[1]["err"].as_str().unwrap().contains("already"));
    assert_eq!(steps[2]["waits"], true);
    assert_eq!(lines(&listed(&nektar).await["memories"]), ["Likes tea"]);

    // the user keeps one as they edited it, and not the other
    let edited = json!({"memory": {"line": "Reads nowhere.test"}});
    let first = steps_of(&reply, "memory")[1].clone();
    let saved = settle(&nektar, &first, "approve", edited).await;
    assert_eq!(saved.json()["state"], "approved", "{}", saved.text());
    let discarded = settle(&nektar, &steps[2], "discard", json!({})).await;
    assert_eq!(discarded.json()["state"], "discarded");
    let all = listed(&nektar).await;
    assert_eq!(lines(&all["memories"]), ["Likes tea", "Reads nowhere.test"]);
    assert_eq!(all["waiting"], json!([]));
    ask_in(&nektar, "chat", "q3", Some("r-q2")).await;
    let sent = last_with_tools(&nektar)["messages"].to_string();
    assert!(
        sent.contains("it says \\\"Reads nowhere.test\\\" now"),
        "{sent}"
    );
    assert!(
        sent.contains("discarded the change you asked to make to m1"),
        "{sent}"
    );
}

/// A chat of a question, a reply with a step of `kind`, and another exchange, as the store has it.
async fn chat_that_did(nektar: &Nektar, chat: &str, kind: &str) {
    let meta = json!({"title": chat, "created": 1, "updated": 1, "promptId": null, "leaf": "e"});
    let path = format!("/store/conversations/{chat}");
    call(nektar, "PUT", &path, Some(meta), &PAGE).await;
    for (at, (id, parent, role)) in [
        ("b", None, "user"),
        ("c", Some("b"), "assistant"),
        ("d", Some("c"), "user"),
        ("e", Some("d"), "assistant"),
    ]
    .into_iter()
    .enumerate()
    {
        let mut message = json!({"id": id, "parent": parent, "created": at, "role": role,
            "content": "Text"});
        if id == "c" {
            message["steps"] = json!([{"kind": kind, "state": "err", "err": "it failed"}]);
        }
        let path = format!("{path}/messages/{id}");
        let saved = call(nektar, "PUT", &path, Some(message), &PAGE).await;
        assert_eq!(saved.status, 204, "{}", saved.text());
    }
}

async fn saving_waits(nektar: &Nektar, chat: &str, parent: &str) -> bool {
    let line = format!("Something of {chat}");
    nektar
        .flm
        .call_tool("save_memory", json!({"line": line, "new": true}));
    let id = format!("s-{chat}");
    let reply = ask_in(nektar, chat, &id, Some(parent)).await;
    let step = step(&reply);
    assert_eq!(step["state"], "ok", "{step}");
    step["waits"] == true
}

#[tokio::test]
async fn every_way_in_from_outside_counts_also_once_it_is_out_of_the_chat() {
    let nektar = nektar().await;
    for kind in [
        "search",
        "imagesearch",
        "open",
        "clone",
        "install",
        "download",
    ] {
        chat_that_did(&nektar, kind, kind).await;
        assert!(saving_waits(&nektar, kind, "e").await, "{kind}");
    }
    chat_that_did(&nektar, "code", "run").await;
    assert!(!saving_waits(&nektar, "code", "e").await);

    // the message that read it deleted; and a fork from after it, with its summary
    chat_that_did(&nektar, "deleted", "open").await;
    let path = "/store/conversations/deleted/messages/c";
    call(&nektar, "DELETE", path, None, &PAGE).await;
    assert!(saving_waits(&nektar, "deleted", "e").await);
    chat_that_did(&nektar, "source", "open").await;
    let fork = json!({"into": "forked", "title": "F", "message": "d", "mode": "from",
        "summary": "They read a page."});
    let path = "/store/conversations/source/fork";
    let made = call(&nektar, "POST", path, Some(fork), &PAGE).await;
    assert!(made.status < 300, "{}", made.text());
    assert!(saving_waits(&nektar, "forked", "e").await);

    // when to ask is the user's to say
    set(&nektar, json!({"memoryApproval": "never"})).await;
    chat_that_did(&nektar, "never", "open").await;
    assert!(!saving_waits(&nektar, "never", "e").await);
    set(&nektar, json!({"memoryApproval": "always"})).await;
    chat_that_did(&nektar, "always", "run").await;
    assert!(saving_waits(&nektar, "always", "e").await);
}

#[tokio::test]
async fn saving_doesn_t_use_up_the_web_searches_and_has_a_limit_of_its_own() {
    let nektar = nektar().await;
    set(
        &nektar,
        json!({"webRounds": 1, "memorySaves": 1, "memoryReads": 1}),
    )
    .await;
    let flm = &nektar.flm;
    flm.call_tool("save_memory", json!({"line": "Likes tea"}));
    flm.call_tool("save_memory", json!({"line": "Owns a boat"}));
    flm.call_tool("read_memory", json!({"id": "m1"}));
    flm.call_tool("read_memory", json!({"id": "m1"}));
    flm.call_tool("open", json!({"url": "nowhere"}));
    asked_with_web(&nektar, "q1", None, "r1").await;
    let answers = tool_answers(&nektar);
    assert_eq!(answers[0], "Saved as m1. It applies in every chat.");
    assert!(answers[1].contains("at most 1 memories"), "{}", answers[1]);
    assert!(answers[2].starts_with("m1: Likes tea\n\nIt has no details"));
    assert!(answers[3].contains("at most 1 reads"), "{}", answers[3]);
    assert!(
        !answers[4].contains("Search limit reached"),
        "{}",
        answers[4]
    );
}

#[tokio::test]
async fn a_remote_model_has_no_memories_unless_settings_say_so() {
    let (nektar, api) = nektar_with_remote().await;
    let secret = json!({"line": "Likes tea", "details": "Only green"});
    add(&nektar, secret).await;
    nektar.flm.call_tool("read_memory", json!({"id": "m1"}));
    let reply = ask_in(&nektar, "a", "a1", None).await;
    assert!(tool_answers(&nektar)[0].contains("Only green"));

    let ask = |id: &'static str, parent: Option<String>| {
        let nektar = &nektar;
        async move {
            let at = ("a", id, parent.as_deref());
            ask_with(nektar, at, "gpt-fake", json!({})).await
        }
    };
    let parent = reply["id"].as_str().map(str::to_owned);
    let reply = ask("a2", parent).await;
    let sent = api.requests().pop().unwrap();
    assert!(!sent.to_string().contains("tea"), "{sent}");
    // nor what was read in the chat while a local model answered
    assert!(!sent.to_string().contains("Only green"), "{sent}");
    let names = tool_names(&sent);
    assert!(!names.contains(&"save_memory".to_owned()), "{names:?}");

    set(&nektar, json!({"memoriesRemote": true})).await;
    let parent = reply["id"].as_str().map(str::to_owned);
    ask("a3", parent).await;
    let sent = api.requests().pop().unwrap();
    assert!(sent.to_string().contains("Likes tea"), "{sent}");
    assert!(tool_names(&sent).contains(&"save_memory".to_owned()));
}

#[tokio::test]
async fn memories_are_off_for_every_chat_or_one() {
    let nektar = nektar().await;
    add(&nektar, json!({"line": "Likes tea"})).await;
    let at = |chat, id| (chat, id, None);
    ask_with(
        &nektar,
        at("off", "o1"),
        "qwen3:0.6b",
        json!({"memories": false}),
    )
    .await;
    let sent = nektar
        .flm
        .requests()
        .into_iter()
        .find(|r| r["messages"].to_string().contains("And this?"));
    assert!(!sent.unwrap().to_string().contains("memor"));
    // kept: a page that doesn't send it leaves it off
    ask_in(&nektar, "off", "o2", Some("r-o1")).await;
    assert!(
        nektar
            .flm
            .requests()
            .iter()
            .all(|r| r.get("tools").is_none())
    );
    let context = "/turns/context?model=qwen3:0.6b&conversation=";
    let used = |chat: &str| {
        let path = format!("{context}{chat}");
        let nektar = &nektar;
        async move {
            call(nektar, "GET", &path, None, &PAGE).await.json()["used"]
                .as_u64()
                .unwrap()
        }
    };
    let (new, nothing) = (used("new").await, used("off").await);
    assert!(
        new > 40,
        "the meter counts what a new chat is given: {new}, {nothing}"
    );
    without_memories(&nektar).await;
    assert_eq!(used("new").await, 0);
    ask_in(&nektar, "on", "n1", None).await;
    assert!(
        nektar
            .flm
            .requests()
            .iter()
            .all(|r| !r.to_string().contains("tea"))
    );
}

#[tokio::test]
async fn a_removed_memory_waits_as_long_as_the_bin_keeps_chats() {
    let nektar = nektar().await;
    set(&nektar, json!({"binDays": 2, "memoryTokens": 100})).await;
    for n in 0..12 {
        add(
            &nektar,
            json!({"line": format!("Fact {n}: {}", "x".repeat(40))}),
        )
        .await;
    }
    // over the budget: the page is told which a chat is left without, and the model that there
    // are more, which it finds
    let all = listed(&nektar).await;
    let left = all["left_out"][""].as_array().unwrap().len();
    assert!((1..12).contains(&left), "{left}");
    nektar
        .flm
        .call_tool("read_memory", json!({"query": "fact 0"}));
    ask_in(&nektar, "a", "a1", None).await;
    assert!(system(&nektar).contains(&format!("{left} more memories aren't listed here")));
    assert!(tool_answers(&nektar)[0].contains("- m1: Fact 0"));

    call(&nektar, "DELETE", "/store/memories/1", None, &PAGE).await;
    call(&nektar, "DELETE", "/store/memories/2", None, &PAGE).await;
    let back = call(
        &nektar,
        "POST",
        "/store/memories/2/restore",
        Some(json!({})),
        &PAGE,
    )
    .await;
    assert_eq!(back.status, 200, "{}", back.text());
    nektar.server.pass_time(Duration::from_hours(47));
    assert_eq!(
        listed(&nektar).await["removed"].as_array().unwrap().len(),
        1
    );
    nektar.server.pass_time(Duration::from_hours(2));
    let all = listed(&nektar).await;
    assert_eq!(all["removed"], json!([]));
    assert_eq!(all["memories"].as_array().unwrap().len(), 11);
    // or at once
    call(&nektar, "DELETE", "/store/memories/3", None, &PAGE).await;
    let gone = call(&nektar, "DELETE", "/store/memories/3/removed", None, &PAGE).await;
    assert_eq!(gone.status, 204);
    assert_eq!(listed(&nektar).await["removed"], json!([]));
}
