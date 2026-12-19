//! Nektar's logs, traces and metrics.
//!
//! Logs are `tracing` events. A `fmt` layer writes them to stderr, as `nektar: ...` lines, always:
//! the terminal, the desktop app's log and the tests see them as before.
//!
//! When the config file's `[telemetry]` turns it on (see `serve_settings.rs`), the events, the
//! spans and the metrics also go out over OTLP (HTTP, protobuf) to the stores on the LAN: Tempo
//! for traces, VictoriaMetrics for metrics, VictoriaLogs for logs. Each goes from a background
//! thread, in bounded batches: when a queue is full or the stores can't be reached, the data is
//! dropped, never waited on, and a count of what was dropped is written to stderr at most once a
//! minute (`export.rs`). When telemetry is off, none of that is installed.
//!
//! What goes out never carries content: no prompts, replies, tool arguments or results, titles,
//! a chat's file names or page text. Chats, turns and runs go by their ids, a page fetched by its
//! host. A log line that would name content is written with the [`LOCAL`] target, which keeps it
//! to stderr. docs/observability.md lists the spans, metrics and their attributes.
//!
//! The settings are read once, at start: the page shows them (`GET /telemetry`), and a change
//! takes a restart.

mod export;
pub mod http;
pub mod metrics;
pub mod queued;

use std::path::{Path, PathBuf};
use std::sync::OnceLock;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use opentelemetry::KeyValue;
use opentelemetry::trace::TracerProvider as _;
use opentelemetry_appender_tracing::layer::OpenTelemetryTracingBridge;
use opentelemetry_sdk::Resource;
use opentelemetry_sdk::logs::{LogExporter, SdkLoggerProvider};
use opentelemetry_sdk::metrics::SdkMeterProvider;
use opentelemetry_sdk::metrics::exporter::PushMetricExporter;
use opentelemetry_sdk::propagation::TraceContextPropagator;
use opentelemetry_sdk::trace::{Sampler, SdkTracerProvider, SpanExporter};
use serde::Serialize;
use tracing::{Level, Metadata};
use tracing_subscriber::Layer;
use tracing_subscriber::filter::filter_fn;
use tracing_subscriber::layer::SubscriberExt;
use tracing_subscriber::util::SubscriberInitExt;

use crate::serve_settings;
pub use crate::serve_settings::TelemetrySettings;

/// The target of a log line that stays on stderr: one that names content (a file's name, a
/// page's address) or that is about telemetry itself.
pub const LOCAL: &str = "nektar::local";

/// The service's name in the stores.
pub const SERVICE: &str = "nektar-server";

/// Whether telemetry goes out: the OpenTelemetry layers are installed.
static ON: AtomicBool = AtomicBool::new(false);

/// The settings applied at start, for the page.
static APPLIED: OnceLock<Applied> = OnceLock::new();

/// Whether telemetry goes out, as set at start.
pub fn is_on() -> bool {
    ON.load(Ordering::Relaxed)
}

/// The settings applied at start: the defaults, before then or when the file's couldn't be used.
fn applied_settings() -> TelemetrySettings {
    APPLIED
        .get()
        .filter(|applied| applied.error.is_none())
        .map(|applied| applied.settings.clone())
        .unwrap_or_default()
}

/// Marks `span` as failed, with why: no content, only what kind of failure.
pub fn fail(span: &tracing::Span, why: &'static str) {
    use tracing_opentelemetry::OpenTelemetrySpanExt;
    span.set_status(opentelemetry::trace::Status::error(why));
}

#[derive(Clone, Debug)]
struct Applied {
    settings: TelemetrySettings,
    /// why the config file's settings couldn't be used, when they couldn't
    error: Option<String>,
    /// the file they were read from
    file: Option<PathBuf>,
}

/// Telemetry as the server started with it, for Settings: shown, not changed there.
#[derive(Clone, Debug, PartialEq, Serialize, ts_rs::TS)]
#[ts(rename = "TelemetryStatus")]
pub struct Status {
    /// the settings applied at start
    pub settings: TelemetrySettings,
    /// where each signal goes, as the settings have it
    pub traces: Option<String>,
    pub metrics: Option<String>,
    pub logs: Option<String>,
    /// whether telemetry goes out now
    pub sending: bool,
    /// why the config file's settings couldn't be used; then nothing goes out
    pub error: Option<String>,
    /// the config file, where they are changed
    pub file: Option<String>,
    /// the file says otherwise now: a restart applies it
    pub changed: bool,
}

/// Telemetry as it is now.
pub fn status() -> Status {
    let applied = APPLIED.get().cloned().unwrap_or(Applied {
        settings: TelemetrySettings::default(),
        error: None,
        file: None,
    });
    let changed = applied
        .file
        .as_deref()
        .is_some_and(|file| match serve_settings::read_telemetry(file) {
            Ok(now) => now != applied.settings,
            Err(why) => applied.error.as_ref() != Some(&why),
        });
    Status {
        traces: applied.settings.traces(),
        metrics: applied.settings.metrics(),
        logs: applied.settings.logs(),
        settings: applied.settings,
        sending: is_on(),
        error: applied.error,
        file: applied.file.map(|file| file.display().to_string()),
        changed,
    }
}

/// What keeps telemetry going: dropped, or [`Telemetry::shutdown`], it sends what is left.
#[must_use = "telemetry stops when this is dropped"]
pub struct Telemetry {
    providers: Option<Providers>,
}

struct Providers {
    tracer: SdkTracerProvider,
    meter: SdkMeterProvider,
    logger: SdkLoggerProvider,
}

impl Telemetry {
    /// Sends what is waiting, for as long as an export may take, and stops.
    pub async fn shutdown(mut self) {
        if let Some(providers) = self.providers.take() {
            // the exporters run their requests on this runtime: wait for them off it
            let _ = tokio::task::spawn_blocking(move || providers.shut_down()).await;
        }
    }
}

impl Telemetry {
    /// Exports what is waiting now, and waits for it: for the tests.
    #[doc(hidden)]
    pub fn flush(&self) {
        if let Some(providers) = &self.providers {
            let _ = providers.tracer.force_flush();
            let _ = providers.logger.force_flush();
            let _ = providers.meter.force_flush();
        }
    }
}

impl Providers {
    fn shut_down(self) {
        ON.store(false, Ordering::Relaxed);
        let _ = self.tracer.shutdown();
        let _ = self.logger.shutdown();
        let _ = self.meter.shutdown();
    }
}

impl Drop for Telemetry {
    fn drop(&mut self) {
        if let Some(providers) = self.providers.take() {
            ON.store(false, Ordering::Relaxed);
            // without waiting: the runtime may be going
            std::thread::spawn(move || providers.shut_down());
        }
    }
}

/// Sets up logging, and telemetry if the config file at `config_file` turns it on. Called once,
/// at start, inside the Tokio runtime the server runs on.
pub fn init(config_file: Option<&Path>) -> Telemetry {
    let read = config_file.map_or_else(
        || Ok(TelemetrySettings::default()),
        serve_settings::read_telemetry,
    );
    let (settings, mut error) = match read {
        Ok(settings) => (settings, None),
        Err(why) => (TelemetrySettings::default(), Some(why)),
    };
    let exporters = match settings.enabled.then(|| export::otlp(&settings)) {
        Some(Ok(exporters)) => Some(exporters),
        Some(Err(why)) => {
            error = Some(why);
            None
        }
        None => None,
    };
    let telemetry = install(&settings, exporters);
    if let Some(why) = &error {
        tracing::warn!("no telemetry: {why}");
    } else if settings.enabled {
        let to = settings.address.as_deref().unwrap_or("the stores' URLs");
        tracing::info!(target: LOCAL, "sending telemetry to {to}");
    }
    remember(settings, error, config_file);
    telemetry
}

fn remember(settings: TelemetrySettings, error: Option<String>, file: Option<&Path>) {
    let _ = APPLIED.set(Applied {
        settings,
        error,
        file: file.map(Path::to_path_buf),
    });
}

/// Where each signal goes: the stores' OTLP exporters, or the tests' own.
#[doc(hidden)]
pub struct Exporters<S, M, L> {
    pub spans: S,
    pub metrics: M,
    pub logs: L,
}

/// Sets up logging with telemetry going to the tests' exporters, as the settings say: for a
/// test, which has the process to itself.
#[doc(hidden)]
pub fn install_for_tests<S, M, L>(
    settings: &TelemetrySettings,
    exporters: Exporters<S, M, L>,
) -> Telemetry
where
    S: SpanExporter + 'static,
    M: PushMetricExporter,
    L: LogExporter + 'static,
{
    install(settings, Some(exporters))
}

/// Sets the process's subscriber: the stderr layer, and with `exporters`, the OpenTelemetry
/// ones.
fn install<S, M, L>(
    settings: &TelemetrySettings,
    exporters: Option<Exporters<S, M, L>>,
) -> Telemetry
where
    S: SpanExporter + 'static,
    M: PushMetricExporter,
    L: LogExporter + 'static,
{
    let stderr = tracing_subscriber::fmt::layer()
        .with_writer(std::io::stderr)
        .with_ansi(false)
        .event_format(Plain)
        .with_filter(filter_fn(|meta| meta.is_event() && is_shown(meta)));
    let Some(exporters) = exporters else {
        let _ = tracing_subscriber::registry().with(stderr).try_init();
        return Telemetry { providers: None };
    };

    let resource = Resource::builder()
        .with_service_name(SERVICE)
        .with_attributes([
            KeyValue::new("service.version", env!("CARGO_PKG_VERSION")),
            KeyValue::new("host.name", host_name()),
        ])
        .build();
    let tracer = SdkTracerProvider::builder()
        .with_span_processor(export::span_processor(exporters.spans, settings))
        .with_sampler(Sampler::ParentBased(Box::new(Sampler::TraceIdRatioBased(
            f64::from(settings.sampling_percent) / 100.0,
        ))))
        .with_resource(resource.clone())
        .build();
    let logger = SdkLoggerProvider::builder()
        .with_log_processor(export::log_processor(exporters.logs, settings))
        .with_resource(resource.clone())
        .build();
    let meter = SdkMeterProvider::builder()
        .with_reader(export::metric_reader(exporters.metrics, settings))
        .with_resource(resource)
        .build();

    // spans of nektar's own, with their events left to the logs
    let traces = tracing_opentelemetry::layer()
        .with_tracer(tracer.tracer(SERVICE))
        .with_tracked_inactivity(false)
        .with_threads(false)
        .with_location(false)
        .with_filter(filter_fn(|meta| meta.is_span() && is_ours(meta)));
    let logs = OpenTelemetryTracingBridge::new(&logger)
        .with_filter(filter_fn(|meta| meta.is_event() && is_sent(meta)));
    let installed = tracing_subscriber::registry()
        .with(stderr)
        .with(traces)
        .with(logs)
        .try_init()
        .is_ok();
    if !installed {
        // a subscriber was set before: these would see nothing
        let providers = Providers {
            tracer,
            meter,
            logger,
        };
        std::thread::spawn(move || providers.shut_down());
        return Telemetry { providers: None };
    }
    opentelemetry::global::set_text_map_propagator(TraceContextPropagator::new());
    opentelemetry::global::set_tracer_provider(tracer.clone());
    opentelemetry::global::set_meter_provider(meter.clone());
    ON.store(true, Ordering::Relaxed);
    export::report_drops();
    Telemetry {
        providers: Some(Providers {
            tracer,
            meter,
            logger,
        }),
    }
}

/// A span or event of Nektar's own: the server's, the desktop app's, or a [`LOCAL`] line.
fn is_ours(meta: &Metadata) -> bool {
    meta.target().starts_with("nektar")
}

/// An event written to stderr: Nektar's own, from info up.
fn is_shown(meta: &Metadata) -> bool {
    is_ours(meta) && *meta.level() <= Level::INFO
}

/// An event sent to the logs store: one shown, but not a [`LOCAL`] one.
fn is_sent(meta: &Metadata) -> bool {
    is_shown(meta) && meta.target() != LOCAL
}

/// This machine's name, for the stores to tell machines apart.
fn host_name() -> String {
    std::fs::read_to_string("/proc/sys/kernel/hostname")
        .map(|name| name.trim().to_owned())
        .ok()
        .or_else(|| std::env::var("HOSTNAME").ok())
        .filter(|name| !name.is_empty())
        .unwrap_or_else(|| "unknown".to_owned())
}

/// A log line as nektar always wrote them: `nektar: ` and the message, then any other fields.
struct Plain;

impl<S, N> tracing_subscriber::fmt::FormatEvent<S, N> for Plain
where
    S: tracing::Subscriber + for<'a> tracing_subscriber::registry::LookupSpan<'a>,
    N: for<'a> tracing_subscriber::fmt::FormatFields<'a> + 'static,
{
    fn format_event(
        &self,
        ctx: &tracing_subscriber::fmt::FmtContext<'_, S, N>,
        mut writer: tracing_subscriber::fmt::format::Writer<'_>,
        event: &tracing::Event<'_>,
    ) -> std::fmt::Result {
        write!(writer, "nektar: ")?;
        tracing_subscriber::fmt::FormatFields::format_fields(ctx, writer.by_ref(), event)?;
        writeln!(writer)
    }
}

/// How long one export may take.
fn export_timeout(settings: &TelemetrySettings) -> Duration {
    Duration::from_secs(u64::from(settings.export_timeout_s))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_nektar_s_own_lines_are_shown_and_local_ones_stay_here() {
        use tracing::callsite::Identifier;
        use tracing::field::FieldSet;
        use tracing::metadata::Kind;

        struct Site;
        impl tracing::callsite::Callsite for Site {
            fn set_interest(&self, _: tracing::subscriber::Interest) {}
            fn metadata(&self) -> &Metadata<'_> {
                unreachable!()
            }
        }
        static SITE: Site = Site;
        let meta = |target: &'static str, level| {
            Metadata::new(
                "event",
                target,
                level,
                None,
                None,
                None,
                FieldSet::new(&[], Identifier(&SITE)),
                Kind::EVENT,
            )
        };
        let ours = meta("nektar_server::runner", Level::INFO);
        assert!(is_shown(&ours) && is_sent(&ours));
        let debug = meta("nektar_server::runner", Level::DEBUG);
        assert!(!is_shown(&debug) && !is_sent(&debug));
        let local = meta(LOCAL, Level::WARN);
        assert!(is_shown(&local) && !is_sent(&local));
        let app = meta("nektar", Level::ERROR);
        assert!(is_shown(&app) && is_sent(&app));
        let theirs = meta("hyper::proto", Level::WARN);
        assert!(!is_shown(&theirs) && !is_sent(&theirs));
    }
}
