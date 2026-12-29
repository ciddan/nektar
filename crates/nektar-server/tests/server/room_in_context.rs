//! Room between rounds: how full the context is, and what is cleared, shortened or summarized so
//! that the answer still fits.

use super::*;

#[tokio::test]
async fn the_page_is_told_how_full_a_conversation_leaves_the_context() {
    let nektar = nektar().await;
    let asked = "/turns/context?conversation=chat&model=qwen3:0.6b";
    let told = async |path: &str| call(&nektar, "GET", path, None, &PAGE).await.json();
    // the page's alone
    assert_eq!(call(&nektar, "GET", asked, None, &[]).await.status, 403);

    // a conversation not saved yet: nothing but its system prompt, when it has one
    let empty = told(asked).await;
    let size = empty["size"].as_u64().unwrap();
    assert!(size > 0, "{empty}");
    assert_eq!(
        empty,
        json!({"used": 0, "size": size, "can_compact": false})
    );
    let prompt = json!({"name": "Short", "text": "Be brief.", "updated": 5});
    call(&nektar, "PUT", "/store/prompts/p", Some(prompt), &PAGE).await;
    // "Be brief." is 9 characters
    assert_eq!(told(&format!("{asked}&prompt=p")).await["used"], 3);
    assert_eq!(told(&format!("{asked}&prompt=gone")).await["used"], 0);
    // a model nothing lists has no context to fill
    let unknown = told("/turns/context?conversation=chat&model=nobody").await;
    assert_eq!(
        unknown,
        json!({"used": 0, "size": null, "can_compact": false})
    );

    // one exchange: counted, with nothing before its question to summarize
    let settings = json!({"model": "qwen3:0.6b"});
    whole_turn(
        &nektar,
        turn_request("chat", question("q1", None, "Hi"), "r1", settings.clone()),
    )
    .await;
    let one = told(asked).await;
    let used = one["used"].as_u64().unwrap();
    assert!(used > 0, "{one}");
    assert_eq!(one["can_compact"], false);

    // a second: the fake model counts the same for it, and the first could be summarized
    let second = question("q2", Some("r1"), "And then?");
    whole_turn(&nektar, turn_request("chat", second, "r2", settings)).await;
    let two = told(asked).await;
    assert!(two["used"].as_u64().unwrap() >= used, "{two}");
    assert_eq!(two["can_compact"], true);
}

#[tokio::test]
async fn a_long_tool_turn_clears_its_older_results_and_keeps_the_latest_two_rounds() {
    let nektar = nektar().await;
    without_memories(&nektar).await;
    let size = qwen_context(&nektar).await;
    // about 0.48 of the context as the runner counts, three characters to a token as Nektar
    // guesses: under the 0.7 a turn compacts the conversation at first
    let chars = usize::try_from(size).unwrap() * 2 * 48 / 100;
    let start = stored_conversation(&nektar, chars, None).await;
    reading_notes(&nektar, 5).await;
    let events = whole_turn(&nektar, start).await;
    let reply = ended_reply(&events);
    assert_eq!(reply["finish"], "stop", "{reply}");
    every_round_fit(&nektar, size);

    // the fifth read left no room: the oldest results were cleared, in one go, down to a quarter
    // of the context free
    let compacted = steps_of(&reply, "compact");
    assert_eq!(compacted.len(), 1, "{compacted:?}");
    assert_eq!(compacted[0]["how"], "cleared");
    assert_eq!(compacted[0]["state"], "ok");
    let cleared = compacted[0]["results"].as_u64().unwrap();
    assert!(cleared >= 2, "{cleared}");
    let answers = tool_answers(&nektar);
    assert_eq!(answers.len(), 6);
    let note = "was cleared to make room in the context. Call the tool again if you need it.)";
    let cleared = usize::try_from(cleared).unwrap();
    // the skill's instructions stay: they hold for the rest of the turn
    for (i, answer) in answers.iter().enumerate() {
        let old = (1..=cleared).contains(&i);
        assert_eq!(answer.ends_with(note), old, "{i}: {answer}");
    }
    assert!(
        answers[1].starts_with(
            "(This result of read_skill_file {\"skill\":\"Notes\",\"file\":\"notes.txt\"} was cleared"
        ),
        "{}",
        answers[1]
    );
    // the latest two rounds whole, the last of which says it is, and the calls all there
    assert!(answers[5].ends_with(&format!("{}\n\n{LAST_CALL}", "n".repeat(12_000))));
    let told = answers[4].split_once(&"n".repeat(12_000)).unwrap().1;
    assert!(
        told.is_empty() || told.starts_with("\n\n(Context: about "),
        "{told}"
    );
    let sent = last_with_tools(&nektar);
    let calls = sent["messages"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|m| m.get("tool_calls").is_some())
        .count();
    assert_eq!(calls, 6);
    // the steps keep every read; nothing was summarized
    let reads = steps_of(&reply, "read");
    assert_eq!(reads.len(), 5);
    assert!(
        reads
            .iter()
            .all(|r| r["state"] == "ok" && r["chars"] == 12_000)
    );
    assert!(events.iter().all(|e| e["type"] != "summary"));
    let saved = finished_reply(&nektar, "long", "a2").await;
    assert_eq!(saved["steps"], reply["steps"]);
}

#[tokio::test]
async fn the_meter_falls_once_a_long_tool_turn_is_done() {
    let nektar = nektar().await;
    let size = qwen_context(&nektar).await;
    let chars = usize::try_from(size).unwrap() * 2 * 20 / 100;
    let start = stored_conversation(&nektar, chars, None).await;
    reading_notes(&nektar, 4).await;
    let reply = ended_reply(&whole_turn(&nektar, start).await);
    let requests = nektar.flm.requests();
    let (first, last) = (prompt_count(&requests[0]), prompt_count(&requests[5]));
    assert!(last > first + 11_000, "{first} then {last}");
    // the reply's own stats say how full it got, and what it began with
    assert_eq!(reply["stats"]["first"], first);
    assert_eq!(reply["stats"]["prompt"], last);
    // and the last round's own words apart from what the rounds before it wrote
    let (own, out) = (&reply["stats"]["last"], &reply["stats"]["out"]);
    assert!(
        own.as_u64().unwrap() > 0 && own.as_u64() < out.as_u64(),
        "{own} of {out}"
    );

    // what it read isn't sent again, so the meter doesn't count it
    let told = "/turns/context?conversation=long&model=qwen3:0.6b";
    let told = call(&nektar, "GET", told, None, &PAGE).await.json();
    let used = told["used"].as_u64().unwrap();
    assert!((first..first + 1_000).contains(&used), "{first}, {told}");
}

#[tokio::test]
async fn while_a_reply_is_written_the_meter_shows_all_that_its_turn_has_in_the_context() {
    let nektar = nektar().await;
    reading_notes(&nektar, 4).await;
    nektar.flm.set_delay(Duration::from_millis(5));
    let held = nektar.flm.hold_answer(1);
    let settings = json!({"model": "qwen3:0.6b"});
    let start = turn_request(
        "chat",
        question("q1", None, "Read them, slowly."),
        "r1",
        settings,
    );
    let started = call(&nektar, "POST", "/turns", Some(start), &PAGE).await;
    assert_eq!(started.status, 200, "{}", started.text());

    let used = async |model: &str| {
        let path = format!("/turns/context?conversation=chat&model={model}");
        let told = call(&nektar, "GET", &path, None, &PAGE).await.json();
        told["used"].as_u64().unwrap()
    };
    // four results of 3,000 tokens each
    eventually("the meter shows the work", async || {
        let used = used("qwen3:0.6b").await;
        found_if(used >= 12_000, used)
    })
    .await;
    // of another model's context the turn says nothing
    assert!(used("nobody").await < 6_000);
    drop(held);
    // and once it has ended, what a later turn would be sent
    finished_reply(&nektar, "chat", "r1").await;
    assert!(used("qwen3:0.6b").await < 6_000);
}

#[tokio::test]
async fn older_results_are_cleared_before_the_context_is_nearly_full() {
    let nektar = nektar().await;
    let size = qwen_context(&nektar).await;
    // the fourth read fills more than seven eighths of the context, and leaves the answer its room
    let chars = usize::try_from(size).unwrap() * 2 * 52 / 100;
    let largest = |nektar: &Nektar| {
        let requests = nektar.flm.requests();
        requests.iter().map(prompt_count).max().unwrap()
    };
    let start = stored_conversation(&nektar, chars, None).await;
    reading_notes(&nektar, 4).await;
    let reply = ended_reply(&whole_turn(&nektar, start).await);
    assert_eq!(reply["finish"], "stop", "{reply}");
    assert_eq!(steps_of(&reply, "compact").len(), 1, "{reply}");
    let most = largest(&nektar);
    assert!(most <= size * 7 / 8, "{most} of {size}");

    // with Auto-compaction off the turn goes on while the answer has its room
    let nektar = self::nektar().await;
    let off = json!({"autoCompact": false});
    call(&nektar, "PUT", "/store/settings", Some(off), &PAGE).await;
    let start = stored_conversation(&nektar, chars, None).await;
    reading_notes(&nektar, 4).await;
    let reply = ended_reply(&whole_turn(&nektar, start).await);
    assert_eq!(reply["finish"], "stop", "{reply}");
    assert!(steps_of(&reply, "compact").is_empty(), "{reply}");
    let most = largest(&nektar);
    assert!(most > size * 7 / 8, "{most} of {size}");
    every_round_fit(&nektar, size);
}

#[tokio::test]
async fn when_clearing_isn_t_enough_the_earlier_messages_are_summarized_between_rounds() {
    let nektar = nektar().await;
    let size = qwen_context(&nektar).await;
    // 0.78 of the context, as the runner counts
    let chars = usize::try_from(size).unwrap() * 2 * 78 / 100;
    let start = stored_conversation(&nektar, chars, Some(undercounted())).await;
    reading_notes(&nektar, 2).await;
    let events = whole_turn(&nektar, start).await;
    let reply = ended_reply(&events);
    assert_eq!(reply["finish"], "stop", "{reply}");
    every_round_fit(&nektar, size);

    // only the skill's loading was old, and its instructions still hold
    let compacted = steps_of(&reply, "compact");
    let how: Vec<&Value> = compacted.iter().map(|c| &c["how"]).collect();
    assert_eq!(how, ["summarized"], "{compacted:?}");
    assert_eq!(compacted[0]["state"], "ok");
    let summary = json!({"type": "summary", "message": "q2", "summary": "Hello there!"});
    assert!(events.contains(&summary), "{events:?}");
    assert!(events.contains(&json!({"type": "phase", "phase": "summarizing"})));

    // the summary was asked for between the second read and the answer
    let requests = nektar.flm.requests();
    let asked = requests
        .iter()
        .position(|r| r.to_string().contains("Summarize the conversation"))
        .expect("a summary asked for");
    assert_eq!(asked, 3);
    // then the answer: the summary in place of the first exchange, and the turn's own rounds
    // as they were
    let last = &requests[4];
    let text = last.to_string();
    assert!(!text.contains(&"a".repeat(100)));
    assert!(text.contains("Hello there!"));
    let answers = tool_answers(&nektar);
    assert_eq!(answers.len(), 3);
    assert!(answers[2].ends_with(&"n".repeat(12_000)));
    assert_eq!(reply["stats"]["from"], 2);
    let saved = saved_message(&nektar, "long", "q2").await;
    assert_eq!(saved["summary"], "Hello there!");
}

#[tokio::test]
async fn with_auto_compaction_off_a_turn_that_fills_the_context_stops_before_the_round() {
    let nektar = nektar().await;
    let off = json!({"autoCompact": false});
    call(&nektar, "PUT", "/store/settings", Some(off), &PAGE).await;
    let size = qwen_context(&nektar).await;
    let chars = usize::try_from(size).unwrap() * 2 * 78 / 100;
    let start = stored_conversation(&nektar, chars, Some(undercounted())).await;
    reading_notes(&nektar, 4).await;
    let events = whole_turn(&nektar, start).await;
    let reply = ended_reply(&events);

    // the second read left no room for the answer: the turn ended there, with what it had done
    assert_eq!(reply["finish"], "full", "{reply}");
    assert!(reply.get("error").is_none(), "{reply}");
    every_round_fit(&nektar, size);
    assert_eq!(steps_of(&reply, "read").len(), 2);
    assert!(steps_of(&reply, "compact").is_empty());
    assert_eq!(nektar.flm.requests().len(), 3);
    assert!(events.iter().all(|e| e["type"] != "summary"));
    let saved = finished_reply(&nektar, "long", "a2").await;
    assert_eq!(saved["finish"], "full");
}

#[tokio::test]
async fn with_auto_compaction_off_a_conversation_too_full_to_answer_isn_t_sent() {
    let nektar = nektar().await;
    let off = json!({"autoCompact": false});
    call(&nektar, "PUT", "/store/settings", Some(off), &PAGE).await;
    let size = usize::try_from(qwen_context(&nektar).await).unwrap();
    // 0.96 of the context, as Nektar guesses
    let start = stored_conversation(&nektar, size * 144 / 100, None).await;
    let events = whole_turn(&nektar, start).await;
    let reply = ended_reply(&events);
    assert_eq!(reply["finish"], "full", "{reply}");
    assert_eq!(reply["content"], "");
    assert!(nektar.flm.requests().is_empty());
}

#[tokio::test]
async fn with_auto_compaction_off_a_too_full_context_is_sent_whole() {
    let nektar = nektar().await;
    let off = json!({"autoCompact": false, "memories": false});
    let saved = call(&nektar, "PUT", "/store/settings", Some(off), &PAGE).await;
    assert_eq!(saved.status, 204, "{}", saved.text());
    let start = long_conversation(&nektar).await;
    let events = whole_turn(&nektar, start).await;
    assert!(events.iter().all(|e| e["type"] != "summary"));
    assert!(!events.contains(&json!({"type": "phase", "phase": "summarizing"})));
    let end = events.iter().find(|e| e["type"] == "end").unwrap();
    assert_eq!(end["reply"]["stats"]["from"], 0);
    // the one request, with all three messages
    let requests = nektar.flm.requests();
    assert!(
        requests
            .iter()
            .all(|r| !r.to_string().contains("Summarize the conversation"))
    );
    assert_eq!(
        nektar.flm.last().unwrap()["messages"]
            .as_array()
            .unwrap()
            .len(),
        3
    );
}

#[tokio::test]
async fn a_turn_summarizes_the_older_messages_first_when_the_context_is_too_full() {
    let nektar = nektar().await;
    without_memories(&nektar).await;
    let start = long_conversation(&nektar).await;
    let events = whole_turn(&nektar, start).await;
    let summary = json!({"type": "summary", "message": "q2", "summary": "Hello there!"});
    let at = events
        .iter()
        .position(|e| *e == summary)
        .expect("a summary first");
    assert!(events[..at].contains(&json!({"type": "phase", "phase": "summarizing"})));
    let end = events.iter().find(|e| e["type"] == "end").unwrap();
    assert_eq!(end["reply"]["finish"], "stop");
    assert_eq!(end["reply"]["stats"]["from"], 2);
    // not the first exchange: not named
    assert!(events.iter().all(|e| e["type"] != "title"));

    // the summary request, then the reply's, which is sent the summary in place of the two
    let requests = nektar.flm.requests();
    let summarized = &requests[requests.len() - 2];
    assert!(
        summarized
            .to_string()
            .contains("Summarize the conversation")
    );
    let replied = &requests[requests.len() - 1];
    let messages = replied["messages"].as_array().unwrap();
    let system = messages[0]["content"].as_str().unwrap();
    assert!(system.starts_with("The earlier part of this conversation is no longer shown"));
    assert!(system.ends_with("Hello there!"));
    assert_eq!(messages[1], json!({"role": "user", "content": "And now?"}));
    assert_eq!(messages.len(), 2);
    assert_eq!(
        saved_message(&nektar, "long", "q2").await["summary"],
        "Hello there!"
    );
}

#[tokio::test]
async fn a_turn_records_what_its_prompt_was_made_of_for_the_monitor() {
    let nektar = nektar().await;
    let settings = json!({"model": "qwen3:0.6b", "web": true});
    whole_turn(
        &nektar,
        turn_request("chat", question("q1", None, "Hi"), "r1", settings),
    )
    .await;
    // nektar's own field went no further
    assert!(
        !nektar
            .flm
            .last()
            .unwrap()
            .to_string()
            .contains("nektar_system")
    );
    let turns = call(&nektar, "GET", "/profile", None, &[]).await.json()["turns"].clone();
    let parts = &turns.as_array().unwrap().last().unwrap()["parts"];
    // the web tools and their instructions; the question; no system prompt was chosen
    assert!(parts["tools"].as_u64().unwrap() > 100, "{parts}");
    assert_eq!(parts["messages"], 1);
    assert_eq!(parts["system"], 0);
    assert_eq!(parts["files"], 0);
}

#[tokio::test]
async fn results_that_don_t_fit_in_the_context_are_shortened_for_the_turn_to_go_on() {
    let nektar = nektar().await;
    let size = qwen_context(&nektar).await;
    reading_notes(&nektar, 0).await;
    let read = json!({"skill": "Notes", "file": "notes.txt"});
    let count = usize::try_from(size / 3000).unwrap() + 2;
    nektar
        .flm
        .call_tools(&vec![("read_skill_file", read); count]);
    let settings = json!({"model": "qwen3:0.6b"});
    let start = turn_request("chat", question("q1", None, "Read them."), "r1", settings);
    let events = whole_turn(&nektar, start).await;
    let reply = ended_reply(&events);
    assert_eq!(reply["finish"], "stop", "{}", reply["steps"]);
    every_round_fit(&nektar, size);
    let compacted = steps_of(&reply, "compact");
    assert_eq!(compacted.len(), 1, "{compacted:?}");
    assert_eq!(compacted[0]["how"], "shortened");
    assert_eq!(compacted[0]["results"], count);
    let answers = tool_answers(&nektar);
    let shortened = answers.iter().filter(|a| a.contains("are left out here"));
    assert_eq!(shortened.count(), count);
}

#[tokio::test]
async fn a_turn_whose_calls_alone_fill_the_context_goes_on_from_a_note_of_its_work() {
    let nektar = nektar().await;
    let size = qwen_context(&nektar).await;
    long_calls(&nektar, 20, 1).await;
    let reply = asked_with_web(&nektar, "q1", None, "r1").await;
    assert_eq!(reply["finish"], "stop", "{}", reply["steps"]);
    every_round_fit(&nektar, size);
    assert_eq!(steps_of(&reply, "open").len(), 20);
    let compacted = steps_of(&reply, "compact");
    let noted: Vec<&Value> = compacted.iter().filter(|s| s["how"] == "noted").collect();
    assert_eq!(noted.len(), 1, "{compacted:?}");
    assert_eq!(noted[0]["note"], "Hello there!");

    // asked for after all the work, with the tools there but not to be called
    let requests = nektar.flm.requests();
    let asks = |r: &Value| {
        r["messages"]
            .to_string()
            .contains("Write a note of your progress")
    };
    let asked = requests.iter().position(asks).unwrap();
    assert_eq!(requests[asked]["tool_choice"], "none");
    let last = &requests[asked]["messages"].as_array().unwrap().last();
    assert_eq!(last.unwrap()["role"], "user");
    // then the question, the note, and the latest round whole
    let sent = requests[asked + 1]["messages"].as_array().unwrap();
    let own = sent
        .iter()
        .position(|m| m["content"] == "Find it.")
        .unwrap();
    let roles: Vec<&str> = sent[own..]
        .iter()
        .map(|m| m["role"].as_str().unwrap())
        .collect();
    assert_eq!(roles, ["user", "assistant", "user", "assistant", "tool"]);
    assert_eq!(sent[own + 1]["content"], "Hello there!");
    let before = requests[asked - 1]["messages"].as_array().unwrap();
    assert_ne!(sent[own + 3], before[before.len() - 2]);
}

#[tokio::test]
async fn a_turn_that_fills_the_context_again_and_again_ends_after_six_notes() {
    let nektar = nektar().await;
    let size = qwen_context(&nektar).await;
    long_calls(&nektar, 80, 3).await;
    let reply = asked_with_web(&nektar, "q1", None, "r1").await;
    assert_eq!(reply["finish"], "full", "{}", reply["steps"]);
    every_round_fit(&nektar, size);
    let compacted = steps_of(&reply, "compact");
    let noted = compacted.iter().filter(|s| s["how"] == "noted").count();
    assert_eq!(noted, 6, "{compacted:?}");
}
