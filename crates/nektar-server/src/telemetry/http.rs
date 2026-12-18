//! Trace context over HTTP: a request's span joins the trace its caller's `traceparent` names,
//! and Nektar's own requests carry theirs on.

use std::future::Future;
use std::time::Instant;

use axum::extract::{MatchedPath, Request};
use axum::middleware::Next;
use axum::response::Response;
use opentelemetry::propagation::TextMapPropagator as _;
use opentelemetry::trace::Status;
use opentelemetry_http::{HeaderExtractor, HeaderInjector};
use tracing::Instrument;
use tracing::field::Empty;
use tracing_opentelemetry::OpenTelemetrySpanExt;

use super::metrics;

/// The app a request came from, by name: the guard puts it on the response once it knows the
/// app's key (see [`crate::guards`]).
#[derive(Clone, Debug)]
pub struct AppName(pub String);

/// The route of a request no route took: a page's file, or nothing.
const UNMATCHED: &str = "unmatched";

/// Opens each request's span, under the trace its caller's `traceparent` (and `tracestate`)
/// names, if any; named by its route, as `POST /v1/chat/completions`. Records its status and the
/// app that sent it, never the app's key, and counts it.
///
/// Any caller's header is taken: it decides only which trace the request's spans join.
pub async fn trace_requests(request: Request, next: Next) -> Response {
    if !super::is_on() {
        return next.run(request).await;
    }
    let method = request.method().clone();
    let route = request
        .extensions()
        .get::<MatchedPath>()
        .map_or(UNMATCHED, MatchedPath::as_str)
        .to_owned();
    let name = if route == UNMATCHED {
        method.to_string()
    } else {
        format!("{method} {route}")
    };
    let span = tracing::info_span!(
        "request",
        otel.name = name.as_str(),
        otel.kind = "server",
        otel.status_code = Empty,
        http.request.method = %method,
        http.route = route.as_str(),
        http.response.status_code = Empty,
        nektar.app = Empty,
    );
    let caller = opentelemetry_sdk::propagation::TraceContextPropagator::new()
        .extract(&HeaderExtractor(request.headers()));
    let _ = span.set_parent(caller);

    let started = Instant::now();
    let response = next.run(request).instrument(span.clone()).await;
    let status = response.status();
    let app = response
        .extensions()
        .get::<AppName>()
        .map(|app| app.0.clone());
    span.record("http.response.status_code", status.as_u16());
    if let Some(app) = &app {
        span.record("nektar.app", app.as_str());
    }
    if status.is_server_error() {
        span.set_status(Status::error(status.to_string()));
    }
    metrics::request(
        &route,
        method.as_str(),
        status.as_u16(),
        app.as_deref(),
        started.elapsed(),
    );
    response
}

/// [`send`] as a method of the request.
pub trait SendTraced {
    fn send_traced(self) -> impl Future<Output = reqwest::Result<reqwest::Response>> + Send;
}

impl SendTraced for reqwest::RequestBuilder {
    fn send_traced(self) -> impl Future<Output = reqwest::Result<reqwest::Response>> + Send {
        send(self)
    }
}

/// Sends a request of Nektar's own, to a model runner, ComfyUI, Hugging Face or a web page: in a
/// client span that times it until its reply's head, and whose context its `traceparent` carries
/// on. The span names the host it went to, never the rest of the address.
pub async fn send(request: reqwest::RequestBuilder) -> reqwest::Result<reqwest::Response> {
    if !super::is_on() {
        return request.send().await;
    }
    let (client, request) = request.build_split();
    let mut request = request?;
    let method = request.method().to_string();
    let host = request.url().host_str().unwrap_or_default().to_owned();
    let span = tracing::info_span!(
        "http client",
        otel.name = method.as_str(),
        otel.kind = "client",
        otel.status_code = Empty,
        http.request.method = method.as_str(),
        server.address = host.as_str(),
        http.response.status_code = Empty,
    );
    inject(&span, request.headers_mut());
    let sent = client.execute(request).instrument(span.clone()).await;
    match &sent {
        Ok(response) => {
            span.record("http.response.status_code", response.status().as_u16());
            if response.status().is_server_error() {
                span.set_status(Status::error(response.status().to_string()));
            }
        }
        Err(error) => span.set_status(Status::error(error_kind(error))),
    }
    sent
}

/// Puts `span`'s context in `headers`, as `traceparent`, in place of any there.
pub fn inject(span: &tracing::Span, headers: &mut axum::http::HeaderMap) {
    opentelemetry_sdk::propagation::TraceContextPropagator::new()
        .inject_context(&span.context(), &mut HeaderInjector(headers));
}

/// The current span's `traceparent`, when telemetry goes out and there is one: for a request
/// that isn't made with `reqwest`, such as ComfyUI's websocket or a prompt's `extra_data`.
pub fn traceparent() -> Option<String> {
    if !super::is_on() {
        return None;
    }
    let mut headers = axum::http::HeaderMap::new();
    inject(&tracing::Span::current(), &mut headers);
    headers
        .get("traceparent")
        .and_then(|value| value.to_str().ok())
        .map(str::to_owned)
}

/// What went wrong with a request, by kind: never its address or a body.
fn error_kind(error: &reqwest::Error) -> &'static str {
    if error.is_timeout() {
        "timeout"
    } else if error.is_connect() {
        "connect"
    } else if error.is_body() || error.is_decode() {
        "body"
    } else if error.is_redirect() {
        "redirect"
    } else {
        "request"
    }
}
