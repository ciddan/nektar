//! How turns are started: one that couldn't be leaves Nektar free for the next, whoever asked for
//! it, and each takes what was asked with it and what Settings say.

use super::*;

/// What `start` is refused with, as no turn runs after it.
async fn refused(nektar: &Nektar, start: Value) -> (u16, String) {
    let refused = call(nektar, "POST", "/turns", Some(start), &PAGE).await;
    let running = call(nektar, "GET", "/turns", None, &PAGE).await.json();
    assert_eq!(running, json!([]), "after {}", refused.text());
    let why = refused.json()["error"].as_str().unwrap_or_default().into();
    (refused.status, why)
}

#[tokio::test]
async fn a_turn_that_couldn_t_start_leaves_nektar_free() {
    let nektar = nektar().await;
    let settings = json!({"model": "qwen3:0.6b"});
    asked_hello(&nektar).await;
    all_quiet(&nektar).await;
    let sent = nektar.flm.requests().len();

    // summaries: of a chat that isn't there, of what comes before a message that isn't, and of
    // too little
    let (status, _) = refused(&nektar, summary_request("gone", "compact", None)).await;
    assert_eq!(status, 404);
    for (kind, message, why) in [
        ("summary", Some("gone"), "No message comes before that one."),
        ("summary", Some("q1"), "No message comes before that one."),
        ("summary", None, "No message comes before that one."),
        ("compact", None, "There is nothing to summarize."),
    ] {
        let refused = refused(&nektar, summary_request("chat", kind, message)).await;
        assert_eq!(refused, (400, why.to_owned()), "{kind} {message:?}");
    }
    // a reply again to a question that isn't there, and one that isn't there going on
    let mut again = turn_request("chat", Value::Null, "r2", settings.clone());
    again["kind"] = json!("again");
    again["asked"] = json!("gone");
    let (status, why) = refused(&nektar, again).await;
    assert!((400..500).contains(&status), "{status}: {why}");
    let mut on = turn_request("chat", Value::Null, "gone", settings.clone());
    on["kind"] = json!("continue");
    let (status, why) = refused(&nektar, on).await;
    assert!((400..500).contains(&status), "{status}: {why}");
    assert_eq!(
        nektar.flm.requests().len(),
        sent,
        "the model is asked nothing"
    );

    let next = question("q2", Some("r1"), "Hello again");
    let events = whole_turn(&nektar, turn_request("chat", next, "r2", settings)).await;
    assert_eq!(ended_reply(&events)["finish"], "stop");
}

#[tokio::test]
async fn a_queued_message_is_written_with_the_skill_chosen_for_it() {
    let nektar = nektar().await;
    let haiku = json!({"name": "Haiku", "description": "Poems", "text": "Write in 5-7-5.",
                       "updated": 1});
    save_skill(&nektar, "haiku", haiku).await;
    let queued = json!({
        "conversation": {"id": "c", "title": "Queue", "created": 1, "updated": 1, "promptId": null},
        "message": {"id": "n1", "after": null, "content": "Queued", "skill": "haiku",
                    "settings": {"model": "qwen3:0.6b"}},
    });
    let queued = call(&nektar, "POST", "/queue", Some(queued), &PAGE).await;
    assert_eq!(queued.status, 200, "{}", queued.text());
    // it is sent as soon as nothing runs, which is when its reply is there
    let mut leaf = None;
    for _ in 0..200 {
        let chat = call(&nektar, "GET", "/store/conversations/c", None, &PAGE).await;
        leaf = chat.json()["leaf"].as_str().map(str::to_owned);
        if leaf.is_some() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    let reply = finished_reply(&nektar, "c", &leaf.expect("a reply")).await;
    assert_eq!(
        reply["skills"],
        json!([{"name": "Haiku", "text": "Write in 5-7-5.", "chosen": true}])
    );
}

#[tokio::test]
async fn an_answer_searches_for_pictures_as_settings_say() {
    let (nektar, _task, searches) = searching_pictures().await;
    let settings = json!({"imageSafeSearch": "off", "imageResults": 2});
    let saved = call(&nektar, "PUT", "/store/settings", Some(settings), &PAGE).await;
    assert_eq!(saved.status, 204, "{}", saved.text());
    let search = json!({"query": "Kalmar slott", "kind": "images"});
    nektar.flm.call_tool("search", search);
    let asked = question("q1", None, "Show me Kalmar slott");
    let model = json!({"model": "qwen3:0.6b", "web": true});
    whole_turn(&nektar, turn_request("chat", asked, "r1", model)).await;

    let asked = searches.lock().unwrap().clone();
    let images = asked.iter().find(|q| q.contains("engines=bing+images"));
    assert!(images.unwrap().contains("safesearch=0"), "{images:?}");
}

#[tokio::test]
async fn a_queued_message_whose_settings_no_turn_can_have_is_never_put_in_the_chat() {
    let nektar = nektar().await;
    nektar.flm.set_delay(Duration::from_millis(5));
    let turn = start_turn(&nektar, "c", "q1", "r1").await;
    let queued = enqueue(&nektar, "c", "n1", Some("r1")).await;
    assert_eq!(queued.status, 200, "{}", queued.text());
    let database = rusqlite::Connection::open(nektar.dir.path().join("data/nektar.db")).unwrap();
    let no_model = "UPDATE queued SET body = json_set(body, '$.settings.model', ' ')";
    assert_eq!(database.execute(no_model, []).unwrap(), 1);
    let events = followed(&nektar, &turn).await;
    assert!(next_of(&events).is_none(), "{events:?}");
    all_quiet(&nektar).await;
    assert_eq!(all_messages(&nektar, "c").await.len(), 2);
}

/// The length of the queues, as last told to telemetry.
fn last_queue_length(exported: &Exported) -> Option<u64> {
    use opentelemetry_sdk::metrics::data::{AggregatedMetrics, MetricData};
    exported.telemetry.flush();
    let finished = exported.metrics.get_finished_metrics().unwrap();
    let lengths = finished
        .iter()
        .flat_map(|resource| resource.scope_metrics())
        .flat_map(|scope| scope.metrics())
        .filter(|metric| metric.name() == "nektar.turn.queue.length");
    match lengths.last()?.data() {
        AggregatedMetrics::U64(MetricData::Gauge(length)) => {
            length.data_points().last().map(|point| point.value())
        }
        other => panic!("not a gauge: {other:?}"),
    }
}

#[tokio::test]
async fn telemetry_is_told_that_one_fewer_waits_when_a_queued_message_is_sent() {
    let name = "starts::telemetry_is_told_that_one_fewer_waits_when_a_queued_message_is_sent";
    let Some(exported) = telemetry_for(name) else {
        return;
    };
    let nektar = nektar().await;
    nektar.flm.set_delay(Duration::from_millis(5));
    let turn = start_turn(&nektar, "c", "q1", "r1").await;
    let queued = enqueue(&nektar, "c", "n1", Some("r1")).await;
    assert_eq!(queued.status, 200, "{}", queued.text());
    assert_eq!(last_queue_length(&exported), Some(1));
    followed(&nektar, &turn).await;
    all_quiet(&nektar).await;
    assert_eq!(last_queue_length(&exported), Some(0));
}
