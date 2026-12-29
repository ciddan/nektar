//! Pages opened in one round: fetched side by side, so many of a host at a time.

use std::cell::RefCell;

use super::*;

/// A server whose model may open the slow pages of `gated.test`, and those of `other.test`.
async fn two_slow_hosts() -> (Nektar, SlowPages, SlowPages) {
    let (gated, other) = (SlowPages::start().await, SlowPages::start().await);
    let hosts = [("gated.test", &gated), ("other.test", &other)];
    let nektar = nektar_with(Options {
        web_resolve: hosts
            .map(|(name, pages)| (name.to_owned(), pages.served.addr))
            .to_vec(),
        ..Options::default()
    })
    .await;
    (nektar, gated, other)
}

fn open_other(name: &str) -> (&'static str, Value) {
    ("open", json!({"url": format!("http://other.test/{name}")}))
}

/// The state of each page a reply opened.
fn states_of(reply: &Value) -> Vec<String> {
    let opened = steps_of(reply, "open").into_iter();
    opened
        .map(|s| s["state"].as_str().unwrap().to_owned())
        .collect()
}

/// Waits until the pages the turn's reply opened are in these states.
async fn once_opened(nektar: &Nektar, turn: &str, states: &[&str]) {
    let what = format!("the pages are {states:?}");
    let told = RefCell::new(StepsTold::default());
    let is = |event: &Value| {
        let mut told = told.borrow_mut();
        told.take(event) && states_of(&told.reply()) == states
    };
    once_told(nektar, turn, &what, is).await;
}

#[tokio::test]
async fn pages_opened_together_are_fetched_side_by_side_and_told_in_the_order_of_the_calls() {
    let (nektar, gated, other) = two_slow_hosts().await;
    nektar.flm.call_tools(&[
        open_page("a"),
        // there is no such page, which is known at once
        open_page("missing/page"),
        open_page("b"),
        open_other("c"),
    ]);
    let turn = start_steerable(&nektar, "q1", None, "r1").await;
    // all under way at once, the last of them done first
    let let_go = async {
        gated.asked_for(2).await;
        other.asked_for(1).await;
        other.let_go.add_permits(1);
        once_opened(&nektar, &turn, &["run", "err", "run", "ok"]).await;
        gated.let_go.add_permits(2);
    };
    let (events, ()) = tokio::join!(followed(&nektar, &turn), let_go);
    // each step was done as its page came
    let mut told = StepsTold::default();
    let mut seen = Vec::new();
    for event in &events {
        if told.take(event) {
            seen.push(states_of(&told.reply()));
        }
    }
    let last_first = ["run", "err", "run", "ok"];
    assert!(seen.iter().any(|s| *s == last_first), "{seen:?}");

    let reply = saved_message(&nektar, "chat", "r1").await;
    assert_eq!(states_of(&reply), ["ok", "err", "ok", "ok"]);
    // a step's change tells of that step alone, and together they are the reply's
    assert_eq!(told.reply()["steps"], reply["steps"]);
    let whole = |e: &&Value| {
        e["fields"]["steps"]
            .as_array()
            .is_some_and(|s| !s.is_empty())
    };
    assert_eq!(events.iter().find(whole), None);
    let urls: Vec<&str> = reply["sources"]
        .as_array()
        .unwrap()
        .iter()
        .map(|s| s["url"].as_str().unwrap())
        .collect();
    let read = ["gated.test/a", "gated.test/b", "other.test/c"].map(|at| format!("http://{at}"));
    assert_eq!(urls, read);
    let answers = tool_answers(&nektar);
    let begins = ["[1] Page a", "Error: ", "[2] Page b", "[3] Page c"];
    assert_eq!(answers.len(), 4);
    for (answer, begin) in answers.iter().zip(begins) {
        assert!(answer.starts_with(begin), "{answer}");
        // together they are one round of the answer's
        assert!(answer.contains("9 of 10 rounds"), "{answer}");
    }
}

#[tokio::test]
async fn no_more_than_two_pages_of_a_host_and_four_in_all_are_fetched_at_once() {
    let (nektar, gated, other) = two_slow_hosts().await;
    let mut calls: Vec<_> = ["a", "b", "c"].map(open_page).to_vec();
    calls.extend(["d", "e"].map(open_other));
    nektar.flm.call_tools(&calls);
    let turn = start_steerable(&nektar, "q1", None, "r1").await;
    gated.asked_for(2).await;
    other.asked_for(1).await;
    // c waits for a or b, and e for the first four
    let more = async || (gated.asked(), other.asked()) != (2, 1);
    never_within(
        "another page is asked for",
        Duration::from_millis(100),
        more,
    )
    .await;
    gated.let_go.add_permits(3);
    other.let_go.add_permits(2);
    followed(&nektar, &turn).await;
    assert_eq!((gated.asked(), other.asked()), (3, 2));
}

#[tokio::test]
async fn pages_that_had_come_are_kept_when_the_user_stops_or_steers_the_reply_at_once() {
    for sent_now in [false, true] {
        let (nektar, gated, other) = two_slow_hosts().await;
        nektar.flm.call_tools(&[open_page("a"), open_other("b")]);
        let turn = start_steerable(&nektar, "q1", None, "r1").await;
        gated.asked_for(1).await;
        other.asked_for(1).await;
        other.let_go.add_permits(1);
        once_opened(&nektar, &turn, &["run", "ok"]).await;
        if sent_now {
            steer_with(&nektar, "n1", "r1", json!({})).await;
            let sent = call(&nektar, "POST", "/queue/n1/send", None, &PAGE).await;
            assert_eq!(sent.status, 204, "{}", sent.text());
        } else {
            let path = format!("/turns/{turn}/stop");
            assert_eq!(call(&nektar, "POST", &path, None, &PAGE).await.status, 204);
        }
        followed(&nektar, &turn).await;
        let reply = saved_message(&nektar, "chat", "r1").await;
        assert_eq!(states_of(&reply), ["stopped", "ok"]);
        assert_eq!(reply["sources"][0]["url"], "http://other.test/b");
        if sent_now {
            let answers = tool_answers(&nektar);
            assert!(answers[0].starts_with("Interrupted: "), "{}", answers[0]);
            assert!(answers[1].starts_with("[1] Page b"), "{}", answers[1]);
        }
    }
}
