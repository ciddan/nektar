//! Nektar's metrics: OpenTelemetry instruments, pushed with the rest when telemetry goes out.
//!
//! Their labels are few-valued: a route, a model, a runner, a tool, an app, a workflow, an
//! outcome. Never an id: chats, turns and runs are told apart in traces and logs only.
//! Durations are in seconds.
//!
//! Each function does nothing while telemetry is off. The instruments are made on first use,
//! once telemetry has its meter.

use std::sync::OnceLock;
use std::time::Duration;

use opentelemetry::KeyValue;
use opentelemetry::metrics::{Histogram, Meter};

use super::{SERVICE, is_on};

/// Bucket bounds, in seconds, for a request's time.
const QUICK: [f64; 14] = [
    0.005, 0.01, 0.025, 0.05, 0.1, 0.25, 0.5, 1.0, 2.5, 5.0, 10.0, 30.0, 60.0, 300.0,
];

struct Instruments {
    requests: Histogram<f64>,
}

static INSTRUMENTS: OnceLock<Instruments> = OnceLock::new();

/// The instruments, while telemetry goes out.
fn instruments() -> Option<&'static Instruments> {
    is_on().then(|| {
        INSTRUMENTS.get_or_init(|| Instruments::new(&opentelemetry::global::meter(SERVICE)))
    })
}

fn seconds(
    meter: &Meter,
    name: &'static str,
    description: &'static str,
    bounds: &[f64],
) -> Histogram<f64> {
    meter
        .f64_histogram(name)
        .with_unit("s")
        .with_description(description)
        .with_boundaries(bounds.to_vec())
        .build()
}

impl Instruments {
    fn new(meter: &Meter) -> Self {
        Self {
            requests: seconds(
                meter,
                names::REQUEST_DURATION,
                "HTTP requests Nektar answered, until the reply's head",
                &QUICK,
            ),
        }
    }
}

/// The metrics' names, as the stores get them: the dashboard's list is in the plan, and in
/// docs/observability.md.
pub mod names {
    pub const REQUEST_DURATION: &str = "http.server.request.duration";
}

/// A request answered: its route (`/v1/chat/completions`), method, status, and the app that
/// sent it, if one did.
pub fn request(route: &str, method: &str, status: u16, app: Option<&str>, took: Duration) {
    let Some(m) = instruments() else { return };
    let mut labels = vec![
        KeyValue::new("http.route", route.to_owned()),
        KeyValue::new("http.request.method", method.to_owned()),
        KeyValue::new("http.response.status_code", i64::from(status)),
    ];
    if let Some(app) = app {
        labels.push(KeyValue::new("nektar.app", app.to_owned()));
    }
    m.requests.record(took.as_secs_f64(), &labels);
}
