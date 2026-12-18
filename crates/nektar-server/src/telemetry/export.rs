//! How telemetry leaves: OTLP over HTTP, from bounded queues, dropped rather than waited on.
//!
//! The SDK's batch processors and metric reader each export from a thread of their own. Their
//! requests go through [`Client`], which runs them on the server's Tokio runtime with the
//! `reqwest` client the server already has, one try each, cut short by the export timeout.
//!
//! What is dropped is counted here: spans and log records that found their queue full, and any
//! batch whose export failed. [`report_drops`] writes the counts to stderr at most once a
//! minute, while there are any.

use std::fmt;
use std::future::Future;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::time::Duration;

use opentelemetry::Context;
use opentelemetry::InstrumentationScope;
use opentelemetry_http::{Bytes, HttpClient, HttpError, Request, Response};
use opentelemetry_otlp::{WithExportConfig, WithHttpConfig};
use opentelemetry_sdk::Resource;
use opentelemetry_sdk::error::OTelSdkResult;
use opentelemetry_sdk::logs::{
    BatchConfigBuilder as LogBatchConfig, BatchLogProcessor, LogBatch, LogExporter, LogProcessor,
    SdkLogRecord,
};
use opentelemetry_sdk::metrics::data::ResourceMetrics;
use opentelemetry_sdk::metrics::exporter::PushMetricExporter;
use opentelemetry_sdk::metrics::{PeriodicReader, Temporality};
use opentelemetry_sdk::trace::{
    BatchConfigBuilder, BatchSpanProcessor, Span, SpanData, SpanExporter, SpanProcessor,
};

use super::{Exporters, LOCAL, export_timeout};
use crate::serve_settings::TelemetrySettings;

/// What was dropped since it was last reported.
static DROPPED_SPANS: AtomicU64 = AtomicU64::new(0);
static DROPPED_LOGS: AtomicU64 = AtomicU64::new(0);
static FAILED_METRIC_EXPORTS: AtomicU64 = AtomicU64::new(0);

/// How often what was dropped is reported, at most.
const REPORT_EVERY: Duration = Duration::from_mins(1);

/// The stores' OTLP exporters, as the settings say.
pub(super) fn otlp(
    settings: &TelemetrySettings,
) -> Result<
    Exporters<
        opentelemetry_otlp::SpanExporter,
        opentelemetry_otlp::MetricExporter,
        opentelemetry_otlp::LogExporter,
    >,
    String,
> {
    let timeout = export_timeout(settings);
    let client = Client::new(timeout)?;
    let failed = |signal: &str, e: opentelemetry_otlp::ExporterBuildError| {
        format!("the {signal} exporter: {e}")
    };
    let (traces, metrics, logs) = (settings.traces(), settings.metrics(), settings.logs());
    let (Some(traces), Some(metrics), Some(logs)) = (traces, metrics, logs) else {
        return Err("the stores' address is missing".to_owned());
    };
    let spans = opentelemetry_otlp::SpanExporter::builder()
        .with_http()
        .with_endpoint(traces)
        .with_timeout(timeout)
        .with_http_client(client.clone())
        .with_retry_policy(opentelemetry_otlp::RetryPolicy::disabled())
        .build()
        .map_err(|e| failed("traces", e))?;
    let metrics = opentelemetry_otlp::MetricExporter::builder()
        .with_http()
        .with_endpoint(metrics)
        .with_timeout(timeout)
        .with_http_client(client.clone())
        .with_retry_policy(opentelemetry_otlp::RetryPolicy::disabled())
        .with_temporality(Temporality::Cumulative)
        .build()
        .map_err(|e| failed("metrics", e))?;
    let logs = opentelemetry_otlp::LogExporter::builder()
        .with_http()
        .with_endpoint(logs)
        .with_timeout(timeout)
        .with_http_client(client)
        .with_retry_policy(opentelemetry_otlp::RetryPolicy::disabled())
        .build()
        .map_err(|e| failed("logs", e))?;
    Ok(Exporters {
        spans,
        metrics,
        logs,
    })
}

/// The exporters' HTTP client: the server's `reqwest`, its requests run on the server's runtime
/// though the SDK's threads ask for them.
#[derive(Clone)]
struct Client {
    client: reqwest::Client,
    runtime: tokio::runtime::Handle,
}

impl fmt::Debug for Client {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("telemetry::Client")
    }
}

impl Client {
    fn new(timeout: Duration) -> Result<Self, String> {
        let runtime = tokio::runtime::Handle::try_current()
            .map_err(|_| "telemetry must start inside the server's runtime".to_owned())?;
        let client = reqwest::Client::builder()
            .timeout(timeout)
            .connect_timeout(timeout)
            .build()
            .map_err(|e| e.to_string())?;
        Ok(Self { client, runtime })
    }
}

#[async_trait::async_trait]
impl HttpClient for Client {
    async fn send_bytes(&self, request: Request<Bytes>) -> Result<Response<Bytes>, HttpError> {
        let client = self.client.clone();
        let sent = self.runtime.spawn(async move {
            let request = reqwest::Request::try_from(request)?;
            let response = client.execute(request).await?;
            let status = response.status();
            let body = response.bytes().await?;
            Ok::<_, HttpError>(Response::builder().status(status).body(body)?)
        });
        sent.await?
    }
}

/// The span processor: a batch of `settings.span_queue` spans at most, waiting to go.
pub(super) fn span_processor<E: SpanExporter + 'static>(
    exporter: E,
    settings: &TelemetrySettings,
) -> Queued<BatchSpanProcessor> {
    let queue = usize_of(settings.span_queue);
    let waiting = Arc::new(AtomicUsize::new(0));
    let config = BatchConfigBuilder::default()
        .with_max_queue_size(queue)
        .with_max_export_batch_size(queue.min(512))
        .build();
    let exporter = Counted {
        inner: exporter,
        waiting: waiting.clone(),
    };
    Queued {
        inner: BatchSpanProcessor::new(exporter, config),
        waiting,
        queue,
    }
}

/// The log processor: a batch of `settings.log_queue` records at most, waiting to go.
pub(super) fn log_processor<E: LogExporter + 'static>(
    exporter: E,
    settings: &TelemetrySettings,
) -> Queued<BatchLogProcessor> {
    let queue = usize_of(settings.log_queue);
    let waiting = Arc::new(AtomicUsize::new(0));
    let config = LogBatchConfig::default()
        .with_max_queue_size(queue)
        .with_max_export_batch_size(queue.min(512))
        .build();
    let exporter = Counted {
        inner: exporter,
        waiting: waiting.clone(),
    };
    Queued {
        inner: BatchLogProcessor::builder(exporter)
            .with_batch_config(config)
            .build(),
        waiting,
        queue,
    }
}

/// The metric reader: every `settings.metric_interval_s` seconds.
pub(super) fn metric_reader<E: PushMetricExporter>(
    exporter: E,
    settings: &TelemetrySettings,
) -> PeriodicReader<CountedMetrics<E>> {
    PeriodicReader::builder(CountedMetrics(exporter))
        .with_interval(Duration::from_secs(u64::from(settings.metric_interval_s)))
        .build()
}

fn usize_of(n: u32) -> usize {
    usize::try_from(n).unwrap_or(usize::MAX)
}

/// A batch processor whose queue is counted: an item that finds it full is dropped and counted,
/// before the processor would drop it unseen.
#[derive(Debug)]
pub(super) struct Queued<P> {
    inner: P,
    /// items handed on and not yet taken by the exporter
    waiting: Arc<AtomicUsize>,
    queue: usize,
}

impl<P> Queued<P> {
    /// Takes one more item, unless the queue is full: then it's counted in `dropped`.
    fn admit(&self, dropped: &AtomicU64) -> bool {
        let taken = self
            .waiting
            .try_update(Ordering::AcqRel, Ordering::Acquire, |waiting| {
                (waiting < self.queue).then_some(waiting + 1)
            });
        if taken.is_err() {
            dropped.fetch_add(1, Ordering::Relaxed);
        }
        taken.is_ok()
    }
}

impl SpanProcessor for Queued<BatchSpanProcessor> {
    fn on_start(&self, span: &mut Span, cx: &Context) {
        self.inner.on_start(span, cx);
    }

    fn on_end(&self, span: SpanData) {
        if self.admit(&DROPPED_SPANS) {
            self.inner.on_end(span);
        }
    }

    fn force_flush(&self) -> OTelSdkResult {
        self.inner.force_flush()
    }

    fn shutdown_with_timeout(&self, timeout: Duration) -> OTelSdkResult {
        self.inner.shutdown_with_timeout(timeout)
    }

    fn set_resource(&mut self, resource: &Resource) {
        self.inner.set_resource(resource);
    }
}

impl LogProcessor for Queued<BatchLogProcessor> {
    fn emit(&self, record: &mut SdkLogRecord, scope: &InstrumentationScope) {
        if self.admit(&DROPPED_LOGS) {
            self.inner.emit(record, scope);
        }
    }

    fn force_flush(&self) -> OTelSdkResult {
        self.inner.force_flush()
    }

    fn shutdown_with_timeout(&self, timeout: Duration) -> OTelSdkResult {
        self.inner.shutdown_with_timeout(timeout)
    }

    fn set_resource(&mut self, resource: &Resource) {
        self.inner.set_resource(resource);
    }
}

/// An exporter that frees its queue's places as it takes a batch, and counts a batch it
/// couldn't send as dropped.
#[derive(Debug)]
struct Counted<E> {
    inner: E,
    waiting: Arc<AtomicUsize>,
}

impl<E> Counted<E> {
    async fn send<F: Future<Output = OTelSdkResult>>(
        &self,
        count: usize,
        dropped: &AtomicU64,
        export: F,
    ) -> OTelSdkResult {
        self.waiting.fetch_sub(count, Ordering::AcqRel);
        let result = export.await;
        if result.is_err() {
            dropped.fetch_add(count as u64, Ordering::Relaxed);
        }
        result
    }
}

impl<E: SpanExporter> SpanExporter for Counted<E> {
    async fn export(&self, batch: Vec<SpanData>) -> OTelSdkResult {
        let count = batch.len();
        self.send(count, &DROPPED_SPANS, self.inner.export(batch))
            .await
    }

    fn shutdown_with_timeout(&self, timeout: Duration) -> OTelSdkResult {
        self.inner.shutdown_with_timeout(timeout)
    }

    fn force_flush(&self) -> OTelSdkResult {
        self.inner.force_flush()
    }

    fn set_resource(&mut self, resource: &Resource) {
        self.inner.set_resource(resource);
    }
}

impl<E: LogExporter> LogExporter for Counted<E> {
    async fn export(&self, batch: LogBatch<'_>) -> OTelSdkResult {
        let count = batch.iter().count();
        self.send(count, &DROPPED_LOGS, self.inner.export(batch))
            .await
    }

    fn shutdown_with_timeout(&self, timeout: Duration) -> OTelSdkResult {
        self.inner.shutdown_with_timeout(timeout)
    }

    fn set_resource(&mut self, resource: &Resource) {
        self.inner.set_resource(resource);
    }
}

/// A metric exporter that counts the exports that failed.
pub(super) struct CountedMetrics<E>(E);

impl<E: PushMetricExporter> PushMetricExporter for CountedMetrics<E> {
    async fn export(&self, metrics: &ResourceMetrics) -> OTelSdkResult {
        let result = self.0.export(metrics).await;
        if result.is_err() {
            FAILED_METRIC_EXPORTS.fetch_add(1, Ordering::Relaxed);
        }
        result
    }

    fn force_flush(&self) -> OTelSdkResult {
        self.0.force_flush()
    }

    fn shutdown_with_timeout(&self, timeout: Duration) -> OTelSdkResult {
        self.0.shutdown_with_timeout(timeout)
    }

    fn temporality(&self) -> Temporality {
        self.0.temporality()
    }
}

/// Writes what was dropped to stderr, at most once a minute, while telemetry goes out.
pub(super) fn report_drops() {
    tokio::spawn(async {
        let mut every =
            tokio::time::interval_at(tokio::time::Instant::now() + REPORT_EVERY, REPORT_EVERY);
        while super::is_on() {
            every.tick().await;
            if let Some(report) = dropped_since() {
                tracing::warn!(target: LOCAL, "telemetry dropped {report} in the last minute");
            }
        }
    });
}

/// What was dropped since this was last asked, in words; none when nothing was.
fn dropped_since() -> Option<String> {
    let spans = DROPPED_SPANS.swap(0, Ordering::Relaxed);
    let logs = DROPPED_LOGS.swap(0, Ordering::Relaxed);
    let metrics = FAILED_METRIC_EXPORTS.swap(0, Ordering::Relaxed);
    let parts: Vec<String> = [
        (spans, "span", "spans"),
        (logs, "log record", "log records"),
        (metrics, "metrics export", "metrics exports"),
    ]
    .into_iter()
    .filter(|(n, ..)| *n > 0)
    .map(|(n, one, many)| format!("{n} {}", if n == 1 { one } else { many }))
    .collect();
    (!parts.is_empty()).then(|| parts.join(", "))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_full_queue_drops_and_counts() {
        let queued = Queued {
            inner: (),
            waiting: Arc::new(AtomicUsize::new(0)),
            queue: 2,
        };
        let dropped = AtomicU64::new(0);
        assert!(queued.admit(&dropped));
        assert!(queued.admit(&dropped));
        assert!(!queued.admit(&dropped));
        assert!(!queued.admit(&dropped));
        assert_eq!(dropped.load(Ordering::Relaxed), 2);
        // the exporter takes one: a place is free again
        queued.waiting.fetch_sub(1, Ordering::AcqRel);
        assert!(queued.admit(&dropped));
    }

    #[test]
    fn what_was_dropped_is_told_once() {
        DROPPED_SPANS.fetch_add(3, Ordering::Relaxed);
        FAILED_METRIC_EXPORTS.fetch_add(1, Ordering::Relaxed);
        let told = dropped_since().unwrap();
        assert!(told.contains("3 spans"), "{told}");
        assert!(told.contains("1 metrics export"), "{told}");
        assert_eq!(dropped_since(), None);
    }
}
