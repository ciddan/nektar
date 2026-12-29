//! nektar's server in front of a stand-in `flm serve` (the fake-flm crate).
//!
//! The tests of each subject are in a file of their own under `server/`, as is what several of
//! them share, which all reach by `use super::*`. Only tests of the telemetry stand here: each
//! runs itself again in a process of its own, and asks for itself there by its name alone, which
//! is its path only at the root.
#![allow(
    clippy::too_many_lines,
    reason = "a test tells one story from its start to its end"
)]

use std::fs;
use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::path::{Path, PathBuf};
use std::sync::OnceLock;
use std::time::Duration;

use fake_flm::{
    Create, FakeFlm, FakeHf, FakeLlama, FakeOpenAi, FakeRunPod, FakeToolkit, Fault, HF_COMMIT,
    OPENAI_KEY, RUNPOD_KEY, RUNPOD_TEMPLATE, Served, prompt_count, serve,
};
use nektar_server::{Config, FlmPaths, Running};
use serde_json::{Value, json};
use tempfile::TempDir;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;

#[path = "server/apps.rs"]
mod apps;
#[path = "server/background_pictures.rs"]
mod background_pictures;
#[path = "server/bin.rs"]
mod bin;
#[path = "server/bin_leftovers.rs"]
mod bin_leftovers;
#[path = "server/chat_proxy.rs"]
mod chat_proxy;
#[path = "server/chat_trainings.rs"]
mod chat_trainings;
#[path = "server/checkpoint_notes.rs"]
mod checkpoint_notes;
#[path = "server/circles.rs"]
mod circles;
#[path = "server/clones.rs"]
mod clones;
#[path = "server/documents.rs"]
mod documents;
#[path = "server/download_snapshots.rs"]
mod download_snapshots;
#[path = "server/downloads.rs"]
mod downloads;
#[path = "server/fake_comfy.rs"]
mod fake_comfy;
#[path = "server/fake_hosts.rs"]
mod fake_hosts;
#[path = "server/fake_web.rs"]
mod fake_web;
#[path = "server/flm_serve.rs"]
mod flm_serve;
#[path = "server/forked_folders.rs"]
mod forked_folders;
#[path = "server/going_on.rs"]
mod going_on;
#[path = "server/gpu_sharing.rs"]
mod gpu_sharing;
#[path = "server/guards.rs"]
mod guards;
#[path = "server/harness.rs"]
mod harness;
#[path = "server/health_and_models.rs"]
mod health_and_models;
#[path = "server/http.rs"]
mod http;
#[path = "server/installs.rs"]
mod installs;
#[path = "server/llama_cpp.rs"]
mod llama_cpp;
#[path = "server/llama_downloads.rs"]
mod llama_downloads;
#[path = "server/llama_models.rs"]
mod llama_models;
#[path = "server/llama_server.rs"]
mod llama_server;
#[path = "server/long_chats.rs"]
mod long_chats;
#[path = "server/looking_at_pictures.rs"]
mod looking_at_pictures;
#[path = "server/manifest_in_folder.rs"]
mod manifest_in_folder;
#[path = "server/map_tool.rs"]
mod map_tool;
#[path = "server/memories.rs"]
mod memories;
#[path = "server/model_helpers.rs"]
mod model_helpers;
#[path = "server/model_library.rs"]
mod model_library;
#[path = "server/odd_arguments.rs"]
mod odd_arguments;
#[path = "server/one_download.rs"]
mod one_download;
#[path = "server/packages_later.rs"]
mod packages_later;
#[path = "server/page_storage.rs"]
mod page_storage;
#[path = "server/pages_side_by_side.rs"]
mod pages_side_by_side;
#[path = "server/pictures_handed_on.rs"]
mod pictures_handed_on;
#[path = "../src/commands/testing.rs"]
mod programs;
#[path = "server/projects.rs"]
mod projects;
#[path = "server/prompts_and_titles.rs"]
mod prompts_and_titles;
#[path = "server/queue.rs"]
mod queue;
#[path = "server/queue_kept.rs"]
mod queue_kept;
#[path = "server/remote_api.rs"]
mod remote_api;
#[path = "server/rentals.rs"]
mod rentals;
#[path = "server/responses_api.rs"]
mod responses_api;
#[path = "server/retries.rs"]
mod retries;
#[path = "server/room_in_context.rs"]
mod room_in_context;
#[path = "server/round_limits.rs"]
mod round_limits;
#[path = "server/rounds_of_calls.rs"]
mod rounds_of_calls;
#[path = "server/runner_cards.rs"]
mod runner_cards;
#[path = "server/runpod_config.rs"]
mod runpod_config;
#[path = "server/runpod_helpers.rs"]
mod runpod_helpers;
#[path = "server/runpod_limits.rs"]
mod runpod_limits;
#[path = "server/sampling.rs"]
mod sampling;
#[path = "server/sandbox.rs"]
mod sandbox;
#[path = "server/sandbox_helpers.rs"]
mod sandbox_helpers;
#[path = "server/save_lora.rs"]
mod save_lora;
#[path = "server/searx_status.rs"]
mod searx_status;
#[path = "server/service_errors.rs"]
mod service_errors;
#[path = "server/settings_merge.rs"]
mod settings_merge;
#[path = "server/skills.rs"]
mod skills;
#[path = "server/speech.rs"]
mod speech;
#[path = "server/spent_tools.rs"]
mod spent_tools;
#[path = "server/stand_ins.rs"]
mod stand_ins;
#[path = "server/starts.rs"]
mod starts;
#[path = "server/steered_outside.rs"]
mod steered_outside;
#[path = "server/steering.rs"]
mod steering;
#[path = "server/steering_helpers.rs"]
mod steering_helpers;
#[path = "server/store_helpers.rs"]
mod store_helpers;
#[path = "server/stored_files.rs"]
mod stored_files;
#[path = "server/telemetry.rs"]
mod telemetry;
#[path = "server/thinking_levels.rs"]
mod thinking_levels;
#[path = "server/tool_limits.rs"]
mod tool_limits;
#[path = "server/tool_rounds.rs"]
mod tool_rounds;
#[path = "server/tools_offered.rs"]
mod tools_offered;
#[path = "server/trained_files.rs"]
mod trained_files;
#[path = "server/training_outlook.rs"]
mod training_outlook;
#[path = "server/training_samples.rs"]
mod training_samples;
#[path = "server/trainings.rs"]
mod trainings;
#[path = "server/turn_helpers.rs"]
mod turn_helpers;
#[path = "server/turn_start.rs"]
mod turn_start;
#[path = "server/turns.rs"]
mod turns;
#[path = "server/unknown_statuses.rs"]
mod unknown_statuses;
#[path = "server/waiting.rs"]
mod waiting;
#[path = "server/web_pages.rs"]
mod web_pages;
#[path = "server/web_search.rs"]
mod web_search;
#[path = "server/whole_requests.rs"]
mod whole_requests;
#[path = "server/workflow_loras.rs"]
mod workflow_loras;
#[path = "server/workflows.rs"]
mod workflows;

use fake_comfy::*;
use fake_hosts::*;
use fake_web::*;
use harness::*;
use http::*;
use long_chats::*;
use memories::without_memories;
use model_helpers::*;
use runpod_helpers::*;
use sandbox_helpers::*;
use steering_helpers::*;
use store_helpers::*;
use telemetry::*;
use turn_helpers::*;
use waiting::{PATIENCE, comes_to_rest, eventually, found_if, in_time, never_within};

// ------------------------------------------------------------------ telemetry

#[tokio::test(flavor = "multi_thread")]
async fn a_request_joins_its_caller_s_trace_and_carries_it_on_to_the_model() {
    let Some(exported) =
        telemetry_for("a_request_joins_its_caller_s_trace_and_carries_it_on_to_the_model")
    else {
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
    let Some(exported) = telemetry_for("a_turn_s_spans_hang_from_the_request_that_started_it")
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
async fn an_app_s_picture_run_is_traced_under_the_request_that_started_it() {
    let Some(exported) =
        telemetry_for("an_app_s_picture_run_is_traced_under_the_request_that_started_it")
    else {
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
        let name = "with_telemetry_off_nothing_is_installed_and_nothing_added";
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
        "a_queued_message_s_turn_is_a_trace_of_its_own_linked_to_the_request_that_queued_it",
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
