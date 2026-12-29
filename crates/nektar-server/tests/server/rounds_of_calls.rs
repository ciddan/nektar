//! The rounds of tool calls in an answer: how many there are, what the last one is told, and how
//! the next turn reads them.

use super::*;

#[tokio::test]
async fn the_next_turn_reads_a_reply_in_the_rounds_it_was_written_in() {
    let nektar = nektar().await;
    let open = |url: &str| ("open", json!({"url": url}));
    let flm = &nektar.flm;
    flm.say_and_call("First the bees 🐝:", &[open("one"), open("two")]);
    flm.call_tools(&[open("three")]);
    flm.say_and_call("One more.", &[open("four")]);
    let reply = asked_with_web(&nektar, "q1", None, "r1").await;
    assert_eq!(reply["rounds"].as_array().unwrap().len(), 3, "{reply}");
    let mut written = said_and_called(&last_with_tools(&nektar));
    assert_eq!(written.len(), 3);
    assert_eq!(written[0].0, "First the bees 🐝:");
    assert_eq!(written[0].1.len(), 2);

    asked_with_web(&nektar, "q2", Some("r1"), "r2").await;
    // the same again, and then its answer
    written.push(("Hello there!".to_owned(), Vec::new()));
    assert_eq!(said_and_called(&last_with_tools(&nektar)), written);
}

#[tokio::test]
async fn a_call_cut_off_or_written_wrong_isn_t_run_and_the_model_is_told_why() {
    let dir = tempfile::tempdir().unwrap();
    let (nektar, port, _files) = fetching(dir.path()).await;
    let half = "{\"url\": \"http://files.test:";
    nektar.flm.cut_off_call("open", half);
    nektar.flm.call_tool_badly("open", "{url: 1}");
    let gone = format!("http://files.test:{port}/stats/gone");
    nektar.flm.call_tool("open", json!({"url": gone}));
    let reply = asked_with_web(&nektar, "q1", None, "r1").await;
    assert_eq!(reply["finish"], "stop", "{reply}");

    let told = tool_answers(&nektar);
    assert_eq!(told.len(), 3, "{told:?}");
    assert_eq!(
        told[0],
        format!(
            "Not run: your output reached its limit in the middle of this call, after {} \
             characters of its arguments. Nothing was done. Make it shorter, or do it in several \
             calls.",
            half.len()
        )
    );
    assert!(
        told[1].starts_with("Not run: this call's arguments aren't a JSON object (key must be"),
        "{}",
        told[1]
    );
    // neither counted against the answer's rounds of searches and pages
    assert!(
        told[2].ends_with("2 of 3 rounds of searches and pages left in this answer."),
        "{}",
        told[2]
    );

    // the calls go back as ones without arguments: a chat template may read them as JSON
    let sent = last_with_tools(&nektar);
    let args: Vec<&Value> = sent["messages"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|m| m.pointer("/tool_calls/0/function/arguments"))
        .collect();
    assert_eq!(args[..2], ["{}", "{}"]);
    assert_eq!(*args[2], json!({"url": gone}).to_string());

    // each shows in the reply, and later answers aren't told of them
    let steps = steps_of(&reply, "unread");
    assert_eq!(
        steps[0],
        json!({"kind": "unread", "tool": "open", "chars": half.len(), "cut_off": true,
               "state": "err"})
    );
    assert_eq!(steps[1]["cut_off"], false);
    assert!(steps[1]["err"].is_string(), "{}", steps[1]);
    assert_eq!(steps_of(&reply, "open").len(), 1);
    asked_with_web(&nektar, "q2", Some("r1"), "r2").await;
    let sent = last_with_tools(&nektar).to_string();
    assert!(!sent.contains("Not run"), "{sent}");
}

#[tokio::test]
async fn in_its_last_round_an_answer_is_asked_for_and_told_to_call_nothing() {
    let nektar = nektar().await;
    for _ in 0..60 {
        nektar.flm.call_tool("open", json!({"url": "nowhere"}));
    }
    let reply = asked_with_web(&nektar, "q1", None, "r1").await;
    assert_eq!(reply["finish"], "stop", "{reply}");
    assert_eq!(reply["content"], "Hello there!");

    let requests = round_requests(&nektar);
    let (last, before) = requests.split_last().unwrap();
    assert!(before.len() > 3, "{}", before.len());
    for request in before {
        assert_eq!(request["tool_choice"], "auto");
        assert!(!request.to_string().contains(LAST_CALL));
    }
    // the tools stay in the request, which the runner's cached prompt has
    assert_eq!(last["tool_choice"], "none");
    assert_eq!(last["tools"], before[0]["tools"]);
    let told = tool_answers(&nektar);
    assert!(told.last().unwrap().ends_with(LAST_CALL), "{told:?}");
    assert_eq!(told.iter().filter(|t| t.contains(LAST_CALL)).count(), 1);
}

#[tokio::test]
async fn an_answer_searches_for_as_many_rounds_as_settings_gives_it() {
    let nektar = nektar().await;
    // how many of a turn's calls to open were taken, with `rounds` in Settings
    let taken = async |rounds: Value, reply: &str| {
        let settings = json!({"webRounds": rounds});
        call(&nektar, "PUT", "/store/settings", Some(settings), &PAGE).await;
        for _ in 0..13 {
            nektar.flm.call_tool("open", json!({"url": "nowhere"}));
        }
        let question = format!("q-{reply}");
        let ended = asked_with_web(&nektar, &question, None, reply).await;
        assert_eq!(ended["finish"], "stop", "{ended}");
        let told = tool_answers(&nektar);
        assert!(
            told.last().unwrap().contains("Search limit reached"),
            "{told:?}"
        );
        (steps_of(&ended, "open").len(), told[0].clone())
    };
    let (opened, told) = taken(Value::Null, "r1").await;
    assert_eq!(opened, 10);
    assert!(
        told.ends_with("9 of 10 rounds of searches and pages left in this answer."),
        "{told}"
    );
    let (opened, told) = taken(json!(12), "r2").await;
    assert_eq!(opened, 12);
    assert!(told.contains("11 of 12 rounds"), "{told}");
}

#[tokio::test]
async fn a_model_that_goes_on_calling_in_its_last_round_ends_at_the_limit() {
    let nektar = nektar().await;
    nektar.flm.call_regardless();
    for _ in 0..60 {
        nektar.flm.call_tool("open", json!({"url": "nowhere"}));
    }
    let reply = asked_with_web(&nektar, "q1", None, "r1").await;
    assert_eq!(reply["finish"], "limit", "{reply}");
    assert!(reply.get("error").is_none(), "{reply}");
    let requests = round_requests(&nektar);
    assert_eq!(requests.last().unwrap()["tool_choice"], "none");
}

#[tokio::test]
async fn after_three_rounds_of_calls_it_can_t_read_the_model_is_asked_to_answer() {
    let nektar = nektar().await;
    for _ in 0..5 {
        nektar.flm.cut_off_call("open", "{\"url\": \"http");
    }
    let reply = asked_with_web(&nektar, "q1", None, "r1").await;
    assert_eq!(reply["finish"], "stop", "{reply}");
    assert_eq!(steps_of(&reply, "unread").len(), 3);
    let requests = round_requests(&nektar);
    assert_eq!(requests.len(), 4);
    assert_eq!(requests[2]["tool_choice"], "auto");
    assert_eq!(requests[3]["tool_choice"], "none");
}

#[tokio::test]
async fn after_three_rounds_of_calls_past_their_limit_the_model_is_asked_to_answer() {
    let nektar = nektar().await;
    let settings = json!({"webRounds": 2});
    call(&nektar, "PUT", "/store/settings", Some(settings), &PAGE).await;
    for _ in 0..20 {
        nektar.flm.call_tool("open", json!({"url": "nowhere"}));
    }
    let reply = asked_with_web(&nektar, "q1", None, "r1").await;
    assert_eq!(reply["finish"], "stop", "{reply}");
    let requests = round_requests(&nektar);
    assert_eq!(requests.len(), 6);
    assert_eq!(requests[4]["tool_choice"], "auto");
    assert_eq!(requests[5]["tool_choice"], "none");
    let told = tool_answers(&nektar);
    assert!(told.last().unwrap().ends_with(LAST_CALL), "{told:?}");
}
