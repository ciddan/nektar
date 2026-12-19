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
use opentelemetry::metrics::{Counter, Gauge, Histogram, Meter};

use super::{SERVICE, is_on};

/// Bucket bounds, in seconds: for a request's or a tool's time, for a turn's or a picture's, and
/// for a model's load.
const QUICK: [f64; 14] = [
    0.005, 0.01, 0.025, 0.05, 0.1, 0.25, 0.5, 1.0, 2.5, 5.0, 10.0, 30.0, 60.0, 300.0,
];
const LONG: [f64; 14] = [
    0.1, 0.25, 0.5, 1.0, 2.5, 5.0, 10.0, 20.0, 30.0, 60.0, 120.0, 300.0, 600.0, 1800.0,
];
/// Bucket bounds for speech's real-time factor: the time to make a piece of audio over the time
/// it plays.
const FACTOR: [f64; 12] = [
    0.02, 0.05, 0.1, 0.15, 0.2, 0.3, 0.4, 0.5, 0.75, 1.0, 1.5, 2.0,
];
/// Bucket bounds for tokens a second.
const RATE: [f64; 12] = [
    1.0, 2.5, 5.0, 10.0, 15.0, 20.0, 30.0, 50.0, 75.0, 100.0, 200.0, 500.0,
];

struct Instruments {
    requests: Histogram<f64>,
    turns: Histogram<f64>,
    first_token: Histogram<f64>,
    tokens_per_second: Histogram<f64>,
    tokens: Counter<u64>,
    tools: Histogram<f64>,
    model_loads: Histogram<f64>,
    model_loaded: Gauge<u64>,
    handover_wait: Histogram<f64>,
    handovers: Histogram<f64>,
    picture_queue: Histogram<f64>,
    picture_runs: Histogram<f64>,
    sandbox_runs: Histogram<f64>,
    sandbox_limits: Counter<u64>,
    turn_queue: Gauge<u64>,
    speech_synthesis: Histogram<f64>,
    speech_factor: Histogram<f64>,
    speech_first_audio: Histogram<f64>,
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
            turns: seconds(
                meter,
                names::TURN_DURATION,
                "Chat turns, start to end",
                &LONG,
            ),
            first_token: seconds(
                meter,
                names::TURN_FIRST_TOKEN,
                "Chat turns' time to their first token",
                &LONG,
            ),
            tokens_per_second: meter
                .f64_histogram(names::TURN_TOKENS_PER_SECOND)
                .with_unit("{token}/s")
                .with_description("Chat turns' tokens written a second")
                .with_boundaries(RATE.to_vec())
                .build(),
            tokens: meter
                .u64_counter(names::TOKENS)
                .with_unit("{token}")
                .with_description("Tokens models read and wrote")
                .build(),
            tools: seconds(meter, names::TOOL_DURATION, "A turn's tool calls", &QUICK),
            model_loads: seconds(meter, names::MODEL_LOAD_DURATION, "Model loads", &LONG),
            model_loaded: meter
                .u64_gauge(names::MODEL_LOADED)
                .with_description("1 for the model a runner has loaded, 0 once it's gone")
                .build(),
            handover_wait: seconds(
                meter,
                names::GPU_HANDOVER_WAIT,
                "Waiting for replies in flight before the GPU goes to ComfyUI",
                &LONG,
            ),
            handovers: seconds(
                meter,
                names::GPU_HANDOVER_DURATION,
                "Handing the GPU to ComfyUI: the wait and freeing the model",
                &LONG,
            ),
            picture_queue: seconds(
                meter,
                names::PICTURE_RUN_QUEUE_WAIT,
                "An app's picture run waiting in ComfyUI's queue",
                &LONG,
            ),
            picture_runs: seconds(
                meter,
                names::PICTURE_RUN_DURATION,
                "An app's picture run, from its request to its pictures",
                &LONG,
            ),
            sandbox_runs: seconds(meter, names::SANDBOX_RUN_DURATION, "Sandbox runs", &QUICK),
            sandbox_limits: meter
                .u64_counter(names::SANDBOX_LIMITS_HIT)
                .with_description("Sandbox runs that hit a limit")
                .build(),
            turn_queue: meter
                .u64_gauge(names::TURN_QUEUE_LENGTH)
                .with_description("Messages queued to be sent, in every chat")
                .build(),
            speech_synthesis: seconds(
                meter,
                names::SPEECH_SYNTHESIS_DURATION,
                "Kokoro making a piece of speech",
                &QUICK,
            ),
            speech_factor: meter
                .f64_histogram(names::SPEECH_REAL_TIME_FACTOR)
                .with_unit("1")
                .with_description("A piece of speech's making time over its playing time")
                .with_boundaries(FACTOR.to_vec())
                .build(),
            speech_first_audio: seconds(
                meter,
                names::SPEECH_FIRST_AUDIO,
                "A text's request to its first audio",
                &QUICK,
            ),
        }
    }
}

/// The metrics' names, as the stores get them: the dashboard's list is in the plan, and in
/// docs/observability.md.
pub mod names {
    pub const REQUEST_DURATION: &str = "http.server.request.duration";
    pub const TURN_DURATION: &str = "nektar.turn.duration";
    pub const TURN_FIRST_TOKEN: &str = "nektar.turn.time_to_first_token";
    pub const TURN_TOKENS_PER_SECOND: &str = "nektar.turn.tokens_per_second";
    pub const TOKENS: &str = "nektar.tokens";
    pub const TOOL_DURATION: &str = "nektar.tool.duration";
    pub const MODEL_LOAD_DURATION: &str = "nektar.model.load.duration";
    pub const MODEL_LOADED: &str = "nektar.model.loaded";
    pub const GPU_HANDOVER_WAIT: &str = "nektar.gpu.handover.wait";
    pub const GPU_HANDOVER_DURATION: &str = "nektar.gpu.handover.duration";
    pub const PICTURE_RUN_QUEUE_WAIT: &str = "nektar.picture_run.queue_wait";
    pub const PICTURE_RUN_DURATION: &str = "nektar.picture_run.duration";
    pub const SANDBOX_RUN_DURATION: &str = "nektar.sandbox.run.duration";
    pub const SANDBOX_LIMITS_HIT: &str = "nektar.sandbox.limits_hit";
    pub const TURN_QUEUE_LENGTH: &str = "nektar.turn.queue.length";
    pub const SPEECH_SYNTHESIS_DURATION: &str = "nektar.speech.synthesis.duration";
    pub const SPEECH_REAL_TIME_FACTOR: &str = "nektar.speech.real_time_factor";
    pub const SPEECH_FIRST_AUDIO: &str = "nektar.speech.time_to_first_audio";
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

fn kv(key: &'static str, value: &str) -> KeyValue {
    KeyValue::new(key, value.to_owned())
}

/// A chat turn ended: `outcome` is done, stopped or failed. Its time to the first token and its
/// tokens a second, when the reply had them.
pub fn turn(
    model: &str,
    runner: &str,
    outcome: &str,
    took: Duration,
    first_token: Option<f64>,
    tokens_per_second: Option<f64>,
) {
    let Some(m) = instruments() else { return };
    let by = [
        kv("gen_ai.request.model", model),
        kv("nektar.runner", runner),
    ];
    let mut ended = by.to_vec();
    ended.push(kv("nektar.outcome", outcome));
    m.turns.record(took.as_secs_f64(), &ended);
    if let Some(first) = first_token {
        m.first_token.record(first, &by);
    }
    if let Some(rate) = tokens_per_second {
        m.tokens_per_second.record(rate, &by);
    }
}

/// A model call's tokens: those it read and those it wrote, as its usage counted them.
pub fn tokens(model: &str, runner: &str, input: Option<u64>, output: Option<u64>) {
    let Some(m) = instruments() else { return };
    for (kind, count) in [("input", input), ("output", output)] {
        if let Some(count) = count {
            let labels = [
                kv("gen_ai.request.model", model),
                kv("nektar.runner", runner),
                kv("gen_ai.token.type", kind),
            ];
            m.tokens.add(count, &labels);
        }
    }
}

/// A turn's tool call ended: `outcome` is ok, stopped or failed.
pub fn tool(tool: &str, outcome: &str, took: Duration) {
    let Some(m) = instruments() else { return };
    let labels = [kv("gen_ai.tool.name", tool), kv("nektar.outcome", outcome)];
    m.tools.record(took.as_secs_f64(), &labels);
}

/// A model loaded: why (`asked` for, by a request), and how long it took.
pub fn model_load(model: &str, runner: &str, reason: &str, took: Duration) {
    let Some(m) = instruments() else { return };
    let labels = [
        kv("gen_ai.request.model", model),
        kv("nektar.runner", runner),
        kv("nektar.reason", reason),
    ];
    m.model_loads.record(took.as_secs_f64(), &labels);
}

/// A runner has `model` loaded now, or no longer.
pub fn model_loaded(model: &str, runner: &str, loaded: bool) {
    let Some(m) = instruments() else { return };
    let labels = [
        kv("gen_ai.request.model", model),
        kv("nektar.runner", runner),
    ];
    m.model_loaded.record(u64::from(loaded), &labels);
}

/// The GPU went to ComfyUI: how long the replies in flight were waited for, and the whole
/// hand-over, the model freed.
pub fn gpu_handover(wait: Duration, took: Duration) {
    let Some(m) = instruments() else { return };
    m.handover_wait.record(wait.as_secs_f64(), &[]);
    m.handovers.record(took.as_secs_f64(), &[]);
}

/// An app's picture run ended: `outcome` is done, stopped or failed. How long it waited in
/// ComfyUI's queue, when it was seen to start.
pub fn picture_run(
    app: &str,
    workflow: &str,
    outcome: &str,
    queue_wait: Option<Duration>,
    took: Duration,
) {
    let Some(m) = instruments() else { return };
    let by = [kv("nektar.app", app), kv("nektar.workflow", workflow)];
    if let Some(wait) = queue_wait {
        m.picture_queue.record(wait.as_secs_f64(), &by);
    }
    let mut ended = by.to_vec();
    ended.push(kv("nektar.outcome", outcome));
    m.picture_runs.record(took.as_secs_f64(), &ended);
}

/// A sandbox run ended: `outcome` is ok, error (the code exited with an error) or failed (the
/// sandbox didn't run it); `limit`, the one it hit, if any: time, memory or room.
pub fn sandbox_run(language: &str, outcome: &str, limit: Option<&str>, took: Duration) {
    let Some(m) = instruments() else { return };
    let labels = [
        kv("nektar.language", language),
        kv("nektar.outcome", outcome),
    ];
    m.sandbox_runs.record(took.as_secs_f64(), &labels);
    if let Some(limit) = limit {
        let labels = [kv("nektar.language", language), kv("nektar.limit", limit)];
        m.sandbox_limits.add(1, &labels);
    }
}

/// How many messages wait in chats' queues now.
pub fn turn_queue(length: u64) {
    let Some(m) = instruments() else { return };
    m.turn_queue.record(length, &[]);
}

/// Kokoro made a piece of speech, or failed to: `outcome` is done or failed; `audio`, how long
/// it plays, when it was made.
pub fn speech_synthesis(outcome: &str, took: Duration, audio: Option<Duration>) {
    let Some(m) = instruments() else { return };
    m.speech_synthesis
        .record(took.as_secs_f64(), &[kv("nektar.outcome", outcome)]);
    if let Some(audio) = audio.filter(|audio| !audio.is_zero()) {
        m.speech_factor
            .record(took.as_secs_f64() / audio.as_secs_f64(), &[]);
    }
}

/// A text's first audio was ready this long after it was asked for.
pub fn speech_first_audio(took: Duration) {
    let Some(m) = instruments() else { return };
    m.speech_first_audio.record(took.as_secs_f64(), &[]);
}
