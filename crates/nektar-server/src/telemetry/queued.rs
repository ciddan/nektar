//! The requests that queued messages. A turn started from the queue runs after the request that
//! queued its message has ended, so it begins a trace of its own, linked to that request's span.

use std::collections::VecDeque;

use opentelemetry::trace::{SpanContext, TraceContextExt};
use parking_lot::Mutex;
use tracing_opentelemetry::OpenTelemetrySpanExt;

use super::{applied_settings, is_on};

/// By the queued message's id: the span of the request that queued it, the oldest first.
static QUEUED: Mutex<VecDeque<(String, SpanContext)>> = parking_lot::const_mutex(VecDeque::new());

/// Remembers the current span as the one that queued message `id`. As many are kept as spans
/// may wait to go out (`span_queue`): the oldest are forgotten first.
pub fn remember(id: &str) {
    if !is_on() {
        return;
    }
    let context = tracing::Span::current()
        .context()
        .span()
        .span_context()
        .clone();
    if !context.is_valid() {
        return;
    }
    let most = applied_settings().span_queue as usize;
    let mut queued = QUEUED.lock();
    while queued.len() >= most {
        queued.pop_front();
    }
    queued.push_back((id.to_owned(), context));
}

/// The span that queued message `id`, forgotten here: the message is sent, or taken out.
pub fn take(id: &str) -> Option<SpanContext> {
    let mut queued = QUEUED.lock();
    let at = queued.iter().position(|(queued, _)| queued == id)?;
    queued.remove(at).map(|(_, context)| context)
}
