//! `[telemetry]`: where telemetry goes, and how much of it waits.

use std::path::Path;

use super::checks::check_address;
use super::table::{self, Section, Settings, settings};

/// The stores' usual ports and OTLP paths: Tempo's traces, VictoriaMetrics' metrics and
/// VictoriaLogs' logs.
const TRACES_AT: (u16, &str) = (4318, "/v1/traces");
const METRICS_AT: (u16, &str) = (8428, "/opentelemetry/v1/metrics");
const LOGS_AT: (u16, &str) = (9428, "/insert/opentelemetry/v1/logs");

settings! {
    /// Where telemetry goes, and how much of it waits: `[telemetry]`, read at start.
    pub struct TelemetrySettings {
        /// send traces, logs and metrics
        enabled: bool = false;
        /// the stores' machine on the LAN, `http://192.168.50.10`: each store at its usual port
        /// there
        address: Option<String> = None;
        /// Tempo's OTLP traces, in full; none: from the address
        traces_url: Option<String> = None;
        /// VictoriaMetrics' OTLP metrics, in full; none: from the address
        metrics_url: Option<String> = None;
        /// VictoriaLogs' OTLP logs, in full; none: from the address
        logs_url: Option<String> = None;
        /// spans waiting to be sent, at most: more are dropped
        span_queue: u32 = 2048, 256..=65_536, "span_queue must be {}.";
        /// log records waiting to be sent, at most: more are dropped
        log_queue: u32 = 2048, 256..=65_536, "log_queue must be {}.";
        /// how long one export may take, in seconds, before it's given up
        export_timeout_s: u32 = 5, 1..=30, "export_timeout_s must be {}.";
        /// how often the metrics are sent, in seconds
        metric_interval_s: u32 = 30, 10..=300, "metric_interval_s must be {}.";
        /// the share of new traces kept, in percent; a trace begun elsewhere keeps its caller's
        /// choice
        sampling_percent: u32 = 100, 1..=100, "sampling_percent must be {}.";
    }
}

impl Section for TelemetrySettings {
    const TABLE: &'static str = "telemetry";
    const NAMED: bool = true;

    fn check(&self) -> Result<(), String> {
        let urls = [&self.traces_url, &self.metrics_url, &self.logs_url];
        for url in [&self.address].into_iter().chain(urls).flatten() {
            check_address(url)?;
        }
        self.check_bounds()?;
        if self.enabled && self.address.is_none() && urls.iter().any(|url| url.is_none()) {
            return Err(
                "Sending telemetry needs the stores' address, or all three of their URLs.".into(),
            );
        }
        Ok(())
    }
}

impl TelemetrySettings {
    /// Where traces go: the URL given, else Tempo's at the address.
    pub fn traces(&self) -> Option<String> {
        self.at(self.traces_url.as_ref(), TRACES_AT)
    }

    /// Where metrics go: the URL given, else VictoriaMetrics' at the address.
    pub fn metrics(&self) -> Option<String> {
        self.at(self.metrics_url.as_ref(), METRICS_AT)
    }

    /// Where logs go: the URL given, else VictoriaLogs' at the address.
    pub fn logs(&self) -> Option<String> {
        self.at(self.logs_url.as_ref(), LOGS_AT)
    }

    fn at(&self, given: Option<&String>, (port, path): (u16, &str)) -> Option<String> {
        if let Some(url) = given {
            return Some(url.clone());
        }
        let mut url = url::Url::parse(self.address.as_ref()?).ok()?;
        url.set_port(Some(port)).ok()?;
        url.set_path(path);
        Some(url.to_string())
    }
}

/// The telemetry settings in the config file at `path`; the defaults (off) while there are none.
pub fn read_telemetry(path: &Path) -> Result<TelemetrySettings, String> {
    table::read(path)
}
