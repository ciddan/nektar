//! Telemetry: spans, metrics and logs kept in memory, in a process of the test's own. Each test
//! runs itself again there, and asks for itself by its whole name, `telemetry::` and its own.

use super::*;

// Telemetry is the process's: each of these tests runs in a process of its own, so the others
// run as they always do, with none.

/// Telemetry going to in-memory exporters.
pub(super) struct Exported {
    spans: opentelemetry_sdk::trace::InMemorySpanExporter,
    pub(super) metrics: opentelemetry_sdk::metrics::InMemoryMetricExporter,
    logs: opentelemetry_sdk::logs::InMemoryLogExporter,
    pub(super) telemetry: nektar_server::telemetry::Telemetry,
}

impl Exported {
    /// The spans finished so far, once what is waiting is exported.
    fn spans(&self) -> Vec<opentelemetry_sdk::trace::SpanData> {
        self.telemetry.flush();
        self.spans.get_finished_spans().unwrap()
    }

    /// The names of the metrics recorded so far, once what is waiting is exported.
    fn metric_names(&self) -> Vec<String> {
        self.telemetry.flush();
        let mut names: Vec<String> = self
            .metrics
            .get_finished_metrics()
            .unwrap()
            .iter()
            .flat_map(|resource| resource.scope_metrics())
            .flat_map(|scope| scope.metrics())
            .map(|metric| metric.name().to_owned())
            .collect();
        names.sort();
        names.dedup();
        names
    }
}

/// Set in the process a telemetry test runs in by itself.
const OWN_PROCESS: &str = "NEKTAR_TELEMETRY_TEST";

/// In a process of the test's own, telemetry on, going to in-memory exporters. In the process
/// of all the tests, runs the test `name` in one of its own, and answers none: the test returns.
pub(super) fn telemetry_for(name: &str) -> Option<Exported> {
    if std::env::var_os(OWN_PROCESS).is_none() {
        let ran = std::process::Command::new(std::env::current_exe().unwrap())
            .args(["--exact", name, "--nocapture", "--test-threads=1"])
            .env(OWN_PROCESS, "1")
            .output()
            .unwrap();
        let out = String::from_utf8_lossy(&ran.stdout);
        let err = String::from_utf8_lossy(&ran.stderr);
        assert!(
            ran.status.success() && out.contains("1 passed"),
            "{name}, in its own process:\n{out}\n{err}"
        );
        return None;
    }
    let spans = opentelemetry_sdk::trace::InMemorySpanExporter::default();
    let metrics = opentelemetry_sdk::metrics::InMemoryMetricExporter::default();
    let logs = opentelemetry_sdk::logs::InMemoryLogExporter::default();
    let settings = nektar_server::telemetry::TelemetrySettings {
        enabled: true,
        address: Some("http://127.0.0.1:9".to_owned()),
        ..Default::default()
    };
    let telemetry = nektar_server::telemetry::install_for_tests(
        &settings,
        nektar_server::telemetry::Exporters {
            spans: spans.clone(),
            metrics: metrics.clone(),
            logs: logs.clone(),
        },
    );
    assert!(nektar_server::telemetry::is_on());
    Some(Exported {
        spans,
        metrics,
        logs,
        telemetry,
    })
}

/// The trace a caller of the tests' own starts: its id and its span's.
const CALLER_TRACE: &str = "4bf92f3577b34da6a3ce929d0e0e4736";
const CALLER_SPAN: &str = "00f067aa0ba902b7";

fn caller_traceparent() -> String {
    format!("00-{CALLER_TRACE}-{CALLER_SPAN}-01")
}

/// A `traceparent`'s trace and span ids.
fn ids_of(traceparent: &str) -> (String, String) {
    let parts: Vec<&str> = traceparent.split('-').collect();
    (parts[1].to_owned(), parts[2].to_owned())
}

/// A span's attribute, as text.
fn attribute(span: &opentelemetry_sdk::trace::SpanData, key: &str) -> Option<String> {
    span.attributes
        .iter()
        .find(|kv| kv.key.as_str() == key)
        .map(|kv| kv.value.to_string())
}

/// The span named `name`: the first, if there are several.
fn named<'a>(
    spans: &'a [opentelemetry_sdk::trace::SpanData],
    name: &str,
) -> &'a opentelemetry_sdk::trace::SpanData {
    spans
        .iter()
        .find(|span| span.name == name)
        .unwrap_or_else(|| {
            let names: Vec<&str> = spans.iter().map(|span| span.name.as_ref()).collect();
            panic!("no span {name}: {names:?}")
        })
}

/// Whether `child`'s parent is `parent`.
fn is_child(
    child: &opentelemetry_sdk::trace::SpanData,
    parent: &opentelemetry_sdk::trace::SpanData,
) -> bool {
    child.parent_span_id == parent.span_context.span_id()
        && child.span_context.trace_id() == parent.span_context.trace_id()
}

#[tokio::test(flavor = "multi_thread")]
async fn a_request_joins_its_caller_s_trace_and_carries_it_on_to_the_model() {
    let Some(exported) = telemetry_for(
        "telemetry::a_request_joins_its_caller_s_trace_and_carries_it_on_to_the_model",
    ) else {
        return;
    };
    let nektar = nektar().await;
    let traceparent = caller_traceparent();
    let reply = call(
        &nektar,
        "POST",
        "/v1/chat/completions",
        Some(json!({"model": "qwen3:0.6b", "messages": [{"role": "user", "content": "Hi"}]})),
        &[("traceparent", traceparent.as_str())],
    )
    .await;
    assert_eq!(reply.status, 200, "{}", reply.text());

    let spans = exported.spans();
    let request = spans
        .iter()
        .find(|span| span.name == "POST /v1/chat/completions")
        .unwrap_or_else(|| panic!("no request span: {spans:#?}"));
    assert_eq!(request.span_context.trace_id().to_string(), CALLER_TRACE);
    assert_eq!(request.parent_span_id.to_string(), CALLER_SPAN);
    assert_eq!(request.span_kind, opentelemetry::trace::SpanKind::Server);
    assert_eq!(
        attribute(request, "http.route").as_deref(),
        Some("/v1/chat/completions")
    );
    assert_eq!(
        attribute(request, "http.response.status_code").as_deref(),
        Some("200")
    );

    // the model's call is the request's, with the tokens it read and wrote; the call to FLM is
    // the model call's, in the same trace, and FLM got its traceparent
    let model_call = named(&spans, "chat qwen3:0.6b");
    assert_eq!(model_call.parent_span_id, request.span_context.span_id());
    assert_eq!(
        attribute(model_call, "gen_ai.request.model").as_deref(),
        Some("qwen3:0.6b")
    );
    assert_eq!(
        attribute(model_call, "nektar.runner").as_deref(),
        Some("flm")
    );
    assert_eq!(
        attribute(model_call, "nektar.outcome").as_deref(),
        Some("done")
    );
    assert!(attribute(model_call, "gen_ai.usage.output_tokens").is_some());
    let sent_to_flm = named(&spans, "POST");
    assert_eq!(
        sent_to_flm.span_kind,
        opentelemetry::trace::SpanKind::Client
    );
    assert_eq!(
        sent_to_flm.span_context.trace_id().to_string(),
        CALLER_TRACE
    );
    assert_eq!(
        sent_to_flm.parent_span_id,
        model_call.span_context.span_id()
    );
    assert_eq!(
        attribute(sent_to_flm, "server.address").as_deref(),
        Some("127.0.0.1")
    );
    let sent = nektar.flm.traceparents().pop().flatten().unwrap();
    let (trace, parent) = ids_of(&sent);
    assert_eq!(trace, CALLER_TRACE);
    assert_eq!(parent, sent_to_flm.span_context.span_id().to_string());

    // a nested router's route is named in full
    let listed = call(&nektar, "GET", "/store/conversations", None, &PAGE).await;
    assert_eq!(listed.status, 200);
    let spans = exported.spans();
    assert!(
        spans
            .iter()
            .any(|span| span.name == "GET /store/conversations"),
        "{:?}",
        spans.iter().map(|span| &span.name).collect::<Vec<_>>()
    );
    let metrics = exported.metric_names();
    for metric in ["http.server.request.duration", "nektar.tokens"] {
        assert!(metrics.contains(&metric.to_owned()), "{metrics:?}");
    }
    drop(exported.logs);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_turn_s_spans_hang_from_the_request_that_started_it() {
    let Some(exported) =
        telemetry_for("telemetry::a_turn_s_spans_hang_from_the_request_that_started_it")
    else {
        return;
    };
    let nektar = nektar().await;
    let traceparent = caller_traceparent();
    let start = turn_request(
        "chat",
        question("q1", None, "Hi"),
        "r1",
        json!({"model": "qwen3:0.6b"}),
    );
    let headers = [PAGE[0], ("traceparent", traceparent.as_str())];
    let started = call(&nektar, "POST", "/turns", Some(start), &headers).await;
    assert_eq!(started.status, 200, "{}", started.text());
    let turn = started.json()["turn"].as_str().unwrap().to_owned();
    followed(&nektar, &turn).await;
    all_quiet(&nektar).await;

    let spans = exported.spans();
    let request = named(&spans, "POST /turns");
    assert_eq!(request.span_context.trace_id().to_string(), CALLER_TRACE);
    // the turn runs on after the request has answered, its span the request's still
    let chat_turn = named(&spans, "chat turn");
    assert!(is_child(chat_turn, request));
    assert_eq!(attribute(chat_turn, "nektar.turn.id"), Some(turn));
    assert_eq!(
        attribute(chat_turn, "nektar.chat.id").as_deref(),
        Some("chat")
    );
    assert_eq!(
        attribute(chat_turn, "nektar.turn.kind").as_deref(),
        Some("send")
    );
    assert_eq!(
        attribute(chat_turn, "nektar.runner").as_deref(),
        Some("flm")
    );
    assert_eq!(
        attribute(chat_turn, "nektar.outcome").as_deref(),
        Some("done")
    );
    assert_eq!(attribute(chat_turn, "nektar.rounds").as_deref(), Some("1"));
    // its round, and in it the model's call; then the call that names the chat
    let round = named(&spans, "round");
    assert!(is_child(round, chat_turn));
    let model_calls: Vec<_> = spans
        .iter()
        .filter(|span| span.name == "chat qwen3:0.6b")
        .collect();
    assert!(model_calls.iter().any(|call| is_child(call, round)));
    assert!(model_calls.iter().any(|call| is_child(call, chat_turn)));
    // nothing the chat says is in a span
    for span in &spans {
        for kv in &span.attributes {
            assert!(!kv.value.to_string().contains("Hi"), "{span:?}");
        }
    }
    let metrics = exported.metric_names();
    for metric in [
        "nektar.turn.duration",
        "nektar.turn.time_to_first_token",
        "nektar.tokens",
    ] {
        assert!(metrics.contains(&metric.to_owned()), "{metrics:?}");
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_model_call_that_broke_off_is_a_failed_one() {
    let Some(exported) = telemetry_for("telemetry::a_model_call_that_broke_off_is_a_failed_one")
    else {
        return;
    };
    let nektar = nektar().await;
    // ended before it was done, as if that were all; the call made again answers
    nektar.flm.go_wrong(&[Fault::Short(0), Fault::Short(3)]);
    let (_, reply) = asked_hello(&nektar).await;
    assert_eq!(reply["finish"], "stop", "{reply}");
    all_quiet(&nektar).await;

    let spans = exported.spans();
    let round = named(&spans, "round");
    let mut calls: Vec<_> = spans
        .iter()
        .filter(|span| span.name == "chat qwen3:0.6b" && is_child(span, round))
        .collect();
    calls.sort_by_key(|span| span.start_time);
    let outcomes: Vec<_> = calls
        .iter()
        .map(|span| attribute(span, "nektar.outcome").unwrap())
        .collect();
    assert_eq!(outcomes, ["failed", "failed", "done"]);
}

#[tokio::test(flavor = "multi_thread")]
async fn an_app_s_picture_run_is_traced_under_the_request_that_started_it() {
    let Some(exported) = telemetry_for(
        "telemetry::an_app_s_picture_run_is_traced_under_the_request_that_started_it",
    ) else {
        return;
    };
    let (nektar, comfy) = nektar_with_workflow_of(small_workflow()).await;
    let auth = bearer(&nektar, "Loom", &["portraits"]).await;
    let traceparent = caller_traceparent();
    let me = [
        ("Authorization", auth.as_str()),
        ("traceparent", traceparent.as_str()),
    ];
    comfy.state.lock().unwrap().progress = true;
    let asked =
        json!({"skill": "portraits", "file": "Portrait.json", "slots": {"prompt": "a dog"}});
    let started = call(&nektar, "POST", "/apps/runs", Some(asked), &me).await;
    assert_eq!(started.status, 200, "{}", started.text());
    let run = started.json()["run"].as_str().unwrap().to_owned();
    let events = call(
        &nektar,
        "GET",
        &format!("/apps/runs/{run}/events"),
        None,
        &me,
    )
    .await;
    assert_eq!(sse_events(&events).last().unwrap()["state"], "done");

    let spans = exported.spans();
    let request = named(&spans, "POST /apps/runs");
    assert_eq!(attribute(request, "nektar.app").as_deref(), Some("Loom"));
    let picture_run = named(&spans, "picture run");
    assert!(is_child(picture_run, request));
    assert_eq!(attribute(picture_run, "nektar.run.id"), Some(run));
    assert_eq!(
        attribute(picture_run, "nektar.app").as_deref(),
        Some("Loom")
    );
    assert_eq!(
        attribute(picture_run, "nektar.workflow").as_deref(),
        Some("portrait.json")
    );
    assert_eq!(
        attribute(picture_run, "nektar.outcome").as_deref(),
        Some("done")
    );
    for stage in ["prepare", "queued", "collect pictures"] {
        assert!(is_child(named(&spans, stage), picture_run), "{stage}");
    }
    // ComfyUI is given the run's trace, for the GPU's hand-over to join it
    let sent = comfy.state.lock().unwrap().prompts[0].clone();
    let given = sent["extra_data"]["nektar_traceparent"].as_str().unwrap();
    assert_eq!(ids_of(given).0, CALLER_TRACE);
    // (the stand-in ComfyUI has it done before it says it runs: no wait in its queue is known)
    let metrics = exported.metric_names();
    assert!(
        metrics.contains(&"nektar.picture_run.duration".to_owned()),
        "{metrics:?}"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn with_telemetry_off_nothing_is_installed_and_nothing_added() {
    if std::env::var_os(OWN_PROCESS).is_none() {
        // run alone, as the others: so this test sees the process as the server's main does
        let name = "telemetry::with_telemetry_off_nothing_is_installed_and_nothing_added";
        let ran = std::process::Command::new(std::env::current_exe().unwrap())
            .args(["--exact", name, "--nocapture", "--test-threads=1"])
            .env(OWN_PROCESS, "1")
            .output()
            .unwrap();
        let out = String::from_utf8_lossy(&ran.stdout);
        assert!(
            ran.status.success() && out.contains("1 passed"),
            "{out}\n{}",
            String::from_utf8_lossy(&ran.stderr)
        );
        return;
    }
    let nektar = nektar().await;
    // as main does: the config file has no [telemetry]
    let telemetry = nektar_server::telemetry::init(Some(&nektar.dir.path().join("config.toml")));
    assert!(!nektar_server::telemetry::is_on());
    // no OpenTelemetry layer: a span has no trace
    use tracing_opentelemetry::OpenTelemetrySpanExt;
    let span = tracing::info_span!("a span");
    assert!(
        !opentelemetry::trace::TraceContextExt::span(&span.context())
            .span_context()
            .is_valid()
    );

    // the caller's traceparent goes on as it came, as before: nektar adds none of its own
    let traceparent = caller_traceparent();
    let reply = call(
        &nektar,
        "POST",
        "/v1/chat/completions",
        Some(json!({"model": "qwen3:0.6b", "messages": [{"role": "user", "content": "Hi"}]})),
        &[("traceparent", traceparent.as_str())],
    )
    .await;
    assert_eq!(reply.status, 200, "{}", reply.text());
    assert_eq!(
        nektar.flm.traceparents().pop().flatten().as_deref(),
        Some(traceparent.as_str())
    );
    call(
        &nektar,
        "POST",
        "/v1/chat/completions",
        Some(json!({"model": "qwen3:0.6b", "messages": [{"role": "user", "content": "Hi"}]})),
        &[],
    )
    .await;
    assert_eq!(nektar.flm.traceparents().pop(), Some(None));

    let shown = call(&nektar, "GET", "/telemetry", None, &PAGE).await.json();
    assert_eq!(shown["sending"], false);
    assert_eq!(shown["settings"]["enabled"], false);
    assert_eq!(shown["settings"]["span_queue"], 2048);
    assert_eq!(shown["changed"], false);
    // a change in the file waits for a restart
    fs::write(
        nektar.dir.path().join("config.toml"),
        "[telemetry]\nenabled = true\naddress = \"http://192.168.50.10\"\n",
    )
    .unwrap();
    let shown = call(&nektar, "GET", "/telemetry", None, &PAGE).await.json();
    assert_eq!(shown["sending"], false);
    assert_eq!(shown["changed"], true);
    telemetry.shutdown().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_queued_message_s_turn_is_a_trace_of_its_own_linked_to_the_request_that_queued_it() {
    let Some(exported) = telemetry_for(
        "telemetry::a_queued_message_s_turn_is_a_trace_of_its_own_linked_to_the_request_that_queued_it",
    ) else {
        return;
    };
    let nektar = nektar().await;
    nektar.flm.set_delay(Duration::ZERO);
    let held = nektar.flm.hold_answer(1);
    let turn = start_turn(&nektar, "chat", "q1", "r1").await;
    let asked = json!({
        "conversation": {"id": "chat", "title": "Queue", "created": 1, "updated": 1, "promptId": null},
        "message": {
            "id": "n1", "after": "r1", "content": "Queued n1", "skill": null,
            "settings": {"model": "qwen3:0.6b"},
        },
    });
    let traceparent = caller_traceparent();
    let headers = [PAGE[0], ("traceparent", traceparent.as_str())];
    let queued = call(&nektar, "POST", "/queue", Some(asked), &headers).await;
    assert_eq!(queued.status, 200, "{}", queued.text());
    drop(held);
    let events = followed(&nektar, &turn).await;
    let next = next_of(&events).expect("the queued message runs next");
    let next = next["turn"].as_str().unwrap().to_owned();
    followed(&nektar, &next).await;
    all_quiet(&nektar).await;

    let spans = exported.spans();
    let queuing = named(&spans, "POST /queue");
    assert_eq!(queuing.span_context.trace_id().to_string(), CALLER_TRACE);
    let sent = spans
        .iter()
        .find(|span| {
            span.name == "chat turn"
                && attribute(span, "nektar.turn.id").as_deref() == Some(next.as_str())
        })
        .expect("the queued message's turn");
    // a trace of its own, as the request that queued it had answered long before
    assert_eq!(
        sent.parent_span_id,
        opentelemetry::trace::SpanId::INVALID,
        "{sent:?}"
    );
    assert_ne!(
        sent.span_context.trace_id(),
        queuing.span_context.trace_id()
    );
    let links: Vec<_> = sent
        .links
        .iter()
        .map(|link| link.span_context.clone())
        .collect();
    assert_eq!(links, vec![queuing.span_context.clone()]);
    assert!(
        exported
            .metric_names()
            .contains(&"nektar.turn.queue.length".to_owned())
    );
}
