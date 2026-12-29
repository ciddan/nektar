//! What the telemetry tests share: spans, metrics and logs kept in memory, in a process of the
//! test's own. The tests that name themselves to that process are in `tests/server.rs`.

// Telemetry is the process's: each of these tests runs in a process of its own, so the others
// run as they always do, with none.

/// Telemetry going to in-memory exporters.
pub(super) struct Exported {
    spans: opentelemetry_sdk::trace::InMemorySpanExporter,
    pub(super) metrics: opentelemetry_sdk::metrics::InMemoryMetricExporter,
    pub(super) logs: opentelemetry_sdk::logs::InMemoryLogExporter,
    pub(super) telemetry: nektar_server::telemetry::Telemetry,
}

impl Exported {
    /// The spans finished so far, once what is waiting is exported.
    pub(super) fn spans(&self) -> Vec<opentelemetry_sdk::trace::SpanData> {
        self.telemetry.flush();
        self.spans.get_finished_spans().unwrap()
    }

    /// The names of the metrics recorded so far, once what is waiting is exported.
    pub(super) fn metric_names(&self) -> Vec<String> {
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
pub(super) const OWN_PROCESS: &str = "NEKTAR_TELEMETRY_TEST";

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
pub(super) const CALLER_TRACE: &str = "4bf92f3577b34da6a3ce929d0e0e4736";
pub(super) const CALLER_SPAN: &str = "00f067aa0ba902b7";

pub(super) fn caller_traceparent() -> String {
    format!("00-{CALLER_TRACE}-{CALLER_SPAN}-01")
}

/// A `traceparent`'s trace and span ids.
pub(super) fn ids_of(traceparent: &str) -> (String, String) {
    let parts: Vec<&str> = traceparent.split('-').collect();
    (parts[1].to_owned(), parts[2].to_owned())
}

/// A span's attribute, as text.
pub(super) fn attribute(span: &opentelemetry_sdk::trace::SpanData, key: &str) -> Option<String> {
    span.attributes
        .iter()
        .find(|kv| kv.key.as_str() == key)
        .map(|kv| kv.value.to_string())
}

/// The span named `name`: the first, if there are several.
pub(super) fn named<'a>(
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
pub(super) fn is_child(
    child: &opentelemetry_sdk::trace::SpanData,
    parent: &opentelemetry_sdk::trace::SpanData,
) -> bool {
    child.parent_span_id == parent.span_context.span_id()
        && child.span_context.trace_id() == parent.span_context.trace_id()
}
