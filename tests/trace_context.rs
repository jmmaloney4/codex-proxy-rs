//! The span a request produces and whose trace it joins, read through an
//! in-memory span exporter installed for the test's own thread.
//!
//! The middleware that creates the span is the production one. What is the
//! test's own is the tracer provider (a simple exporter and its sampler) and
//! the global propagator, which the binary installs with the same value. The
//! provider the binary builds is not used here: with it nothing is delivered
//! (#31), so `tests/trace_export.rs` observes the gate and this file observes
//! the span.
//!
//! A span is exported as soon as it closes, inside the test, so nothing here
//! depends on a schedule or a shutdown.

mod support;

#[path = "support/operational.rs"]
mod ops;

use std::collections::BTreeMap;
use std::future::Future;
use std::sync::{Arc, Mutex};
use std::time::SystemTime;

use axum::body::Body;
use axum::http::{Request, StatusCode};
use codex_proxy_rs::server::router;
use opentelemetry::Value;
use opentelemetry::trace::TracerProvider as _;
use opentelemetry_sdk::error::OTelSdkResult;
use opentelemetry_sdk::propagation::TraceContextPropagator;
use opentelemetry_sdk::trace::{Sampler, SdkTracerProvider, SpanData, SpanExporter};
use serde_json::json;
use support::{StaticCredentials, TEST_ADMIN_KEY, test_state};
use tower::ServiceExt;

#[derive(Debug, Clone)]
struct RecordedSpan {
    trace_id: String,
    span_id: String,
    parent_span_id: String,
    parent_is_remote: bool,
    sampled: bool,
    name: String,
    attributes: BTreeMap<String, String>,
    start: SystemTime,
    end: SystemTime,
}

/// Keeps every span it is given.
#[derive(Clone, Debug, Default)]
struct MemoryExporter(Arc<Mutex<Vec<RecordedSpan>>>);

fn render(value: &Value) -> String {
    match value {
        Value::Bool(value) => value.to_string(),
        Value::I64(value) => value.to_string(),
        Value::F64(value) => value.to_string(),
        Value::String(value) => value.to_string(),
        other => format!("{other:?}"),
    }
}

impl SpanExporter for MemoryExporter {
    fn export(&self, batch: Vec<SpanData>) -> impl Future<Output = OTelSdkResult> + Send {
        let sink = self.0.clone();
        async move {
            sink.lock().unwrap().extend(batch.into_iter().map(|span| {
                RecordedSpan {
                    trace_id: span.span_context.trace_id().to_string(),
                    span_id: span.span_context.span_id().to_string(),
                    parent_span_id: span.parent_span_id.to_string(),
                    parent_is_remote: span.parent_span_is_remote,
                    sampled: span.span_context.is_sampled(),
                    name: span.name.to_string(),
                    attributes: span
                        .attributes
                        .iter()
                        .map(|kv| (kv.key.as_str().to_string(), render(&kv.value)))
                        .collect(),
                    start: span.start_time,
                    end: span.end_time,
                }
            }));
            Ok(())
        }
    }
}

/// Runs `f` on a current-thread runtime whose thread has a subscriber with
/// an OpenTelemetry layer (the `sampler`, spans to memory) and the log
/// capture. Returns the output, the spans that closed, and the events logged.
fn run<T, F, Fut>(sampler: Sampler, f: F) -> (T, Vec<RecordedSpan>, Vec<BTreeMap<String, String>>)
where
    F: FnOnce() -> Fut,
    Fut: Future<Output = T>,
{
    use tracing_subscriber::layer::SubscriberExt;
    let exporter = MemoryExporter::default();
    let provider = SdkTracerProvider::builder()
        .with_simple_exporter(exporter.clone())
        .with_sampler(sampler)
        .build();
    let otel = tracing_opentelemetry::layer().with_tracer(provider.tracer("test"));
    let logs = ops::LogCapture::default();
    let subscriber = tracing_subscriber::registry().with(otel).with(logs.clone());
    // The propagator the binary installs when an endpoint is configured
    // (`src/config.rs`, `otlp_provider`). Process-global; every test in this
    // file installs the same one.
    opentelemetry::global::set_text_map_propagator(TraceContextPropagator::new());
    let output = tracing::subscriber::with_default(subscriber, || {
        tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap()
            .block_on(f())
    });
    drop(provider);
    (output, exporter.0.lock().unwrap().clone(), logs.take())
}

async fn send(app: &axum::Router, request: Request<Body>) -> StatusCode {
    app.clone().oneshot(request).await.unwrap().status()
}

fn request(method: &str, target: &str) -> Request<Body> {
    Request::builder()
        .method(method)
        .uri(target)
        .header("content-type", "application/json")
        .body(Body::from("{}"))
        .unwrap()
}

/// `request` with one more header.
fn request_with_header(
    method: &str,
    target: &str,
    name: &'static str,
    value: String,
) -> Request<Body> {
    let mut request = request(method, target);
    request.headers_mut().insert(name, value.parse().unwrap());
    request
}

/// The events whose `message` is `message`.
fn with_message<'a>(
    logs: &'a [BTreeMap<String, String>],
    message: &str,
) -> Vec<&'a BTreeMap<String, String>> {
    logs.iter()
        .filter(|event| event.get("message").map(String::as_str) == Some(message))
        .collect()
}

const NO_PARENT: &str = "0000000000000000";

#[test]
fn each_request_produces_one_span_named_for_its_method_and_path() {
    let (statuses, spans, _) = run(Sampler::AlwaysOn, || async {
        let upstream = ops::start_upstream(vec![]).await;
        let app = router(test_state(
            &upstream.url,
            Arc::new(StaticCredentials::new("t", "a")),
        ));
        [
            send(&app, request("GET", "/health?probe=1")).await,
            // Refused at the admin gate.
            send(&app, request("POST", "/v1/chat/completions")).await,
            // No such route.
            send(&app, request("GET", "/nowhere")).await,
        ]
    });
    assert_eq!(
        statuses.map(|status| status.as_u16()),
        [200, 401, 404],
        "the three outcomes the spans must report"
    );

    let names: Vec<&str> = spans.iter().map(|span| span.name.as_str()).collect();
    assert_eq!(
        names,
        ["GET /health", "POST /v1/chat/completions", "GET /nowhere"]
    );
    let expected: [(&str, &str, &str); 3] = [
        ("GET", "/health", "200"),
        ("POST", "/v1/chat/completions", "401"),
        ("GET", "/nowhere", "404"),
    ];
    // The three attributes the proxy records. (The tracing layer adds its own
    // to every span: the code location, the target, the thread, and timers.
    // Those are listed under Known limits in design.md, not asserted here.)
    for (span, (method, path, status)) in spans.iter().zip(expected) {
        assert_eq!(span.attributes["http.request.method"], method);
        // The path without its query string.
        assert_eq!(span.attributes["url.path"], path);
        assert_eq!(span.attributes["http.response.status_code"], status);
        assert_eq!(span.trace_id.len(), 32, "a 16-byte trace id");
        assert_eq!(span.span_id.len(), 16, "an 8-byte span id");
        assert_eq!(span.parent_span_id, NO_PARENT, "no caller, so a root span");
        assert!(span.sampled);
        assert!(span.start <= span.end, "{span:?}");
    }
    assert_ne!(
        spans[0].trace_id, spans[1].trace_id,
        "each request is its own trace"
    );
    assert_ne!(spans[1].trace_id, spans[2].trace_id);
}

#[test]
fn a_request_with_a_trace_parent_joins_the_callers_trace() {
    let caller_trace = "4bf92f3577b34da6a3ce929d0e0e4736";
    let caller_span = "00f067aa0ba902b7";

    let (statuses, spans, _) = run(Sampler::AlwaysOn, || async {
        let upstream = ops::start_upstream(vec![]).await;
        let app = router(test_state(
            &upstream.url,
            Arc::new(StaticCredentials::new("t", "a")),
        ));
        let joined = send(
            &app,
            request_with_header(
                "GET",
                "/health",
                "traceparent",
                format!("00-{caller_trace}-{caller_span}-01"),
            ),
        )
        .await;
        let alone = send(&app, request("GET", "/health")).await;
        [joined, alone]
    });
    assert_eq!(statuses.map(|status| status.as_u16()), [200, 200]);
    assert_eq!(spans.len(), 2);

    let joined = &spans[0];
    assert_eq!(joined.trace_id, caller_trace, "in the caller's trace");
    assert_eq!(
        joined.parent_span_id, caller_span,
        "under the caller's span"
    );
    assert!(joined.parent_is_remote);
    assert_ne!(joined.span_id, caller_span);

    // Control: the request with no caller context started its own trace.
    let alone = &spans[1];
    assert_ne!(alone.trace_id, caller_trace);
    assert_ne!(alone.trace_id, joined.trace_id);
    assert_eq!(alone.parent_span_id, NO_PARENT);
}

#[test]
fn a_span_carries_no_request_header_value() {
    const QUERY: &str = "QUERYVALUE-0123456789";
    const KEY: &str = TEST_ADMIN_KEY;

    /// The secrets that occur anywhere in `text`.
    fn leaked(text: &str, secrets: &[&'static str]) -> Vec<&'static str> {
        secrets
            .iter()
            .filter(|secret| text.contains(**secret))
            .copied()
            .collect()
    }

    /// A chat request carrying the key on both headers the gate reads, or
    /// carrying none.
    fn chat(key: Option<&str>) -> Request<Body> {
        let mut builder =
            Request::post("/v1/chat/completions").header("content-type", "application/json");
        if let Some(key) = key {
            builder = builder
                .header("authorization", format!("Bearer {key}"))
                .header("x-api-key", key);
        }
        builder
            .body(Body::from(
                json!({"model": "gpt-5", "messages": [{"role": "user", "content": "hi"}]})
                    .to_string(),
            ))
            .unwrap()
    }

    let (statuses, spans, logs) = run(Sampler::AlwaysOn, || async {
        // Router mode, so the key can be shown to have been read and acted
        // on by this process without any call leaving loopback.
        let backend = ops::start_upstream(vec![ops::Reply::json(200, r#"{"ok":true}"#)]).await;
        let app = router(ops::router_state(&backend.url));
        [
            // Without the key: refused.
            send(&app, chat(None)).await,
            // With it: served.
            send(&app, chat(Some(KEY))).await,
            send(
                &app,
                Request::get(format!("/health?probe={QUERY}"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await,
        ]
    });
    assert_eq!(statuses.map(|status| status.as_u16()), [401, 200, 200]);

    let served = spans
        .iter()
        .find(|span| {
            span.attributes["url.path"] == "/v1/chat/completions"
                && span.attributes["http.response.status_code"] == "200"
        })
        .expect("the served request's span");
    assert_eq!(served.attributes["http.request.method"], "POST");
    assert_eq!(served.attributes["url.path"], "/v1/chat/completions");
    assert_eq!(served.attributes["http.response.status_code"], "200");

    // No attribute of any span carries the key or the query string.
    let attributes: Vec<String> = spans
        .iter()
        .flat_map(|span| span.attributes.values().cloned())
        .collect();
    assert!(
        leaked(&attributes.join("\n"), &[KEY, QUERY]).is_empty(),
        "a header value or the query string reached a span: {attributes:?}"
    );
    // Control for the search: the same search finds a planted copy.
    assert_eq!(
        leaked(&format!("{}\n{KEY}", attributes.join("\n")), &[KEY]),
        vec![KEY]
    );

    // The request log line carries the whole request target, query string
    // included, and no header value.
    let requests = with_message(&logs, "request");
    assert_eq!(requests.len(), 3);
    assert_eq!(requests[2]["uri"], format!("/health?probe={QUERY}"));
    let logged: Vec<String> = requests
        .iter()
        .flat_map(|event| event.values().cloned())
        .collect();
    assert!(
        leaked(&logged.join("\n"), &[KEY]).is_empty(),
        "{requests:?}"
    );
}

/// An observation for the register, cited by no scenario. The sampler is the
/// one `otlp_provider` configures, chosen here by the test.
#[test]
fn under_a_parent_based_sampler_an_unsampled_caller_leaves_no_span() {
    let caller_span = "00f067aa0ba902b7";
    let (_, spans, _) = run(
        Sampler::ParentBased(Box::new(Sampler::AlwaysOn)),
        || async {
            let upstream = ops::start_upstream(vec![]).await;
            let app = router(test_state(
                &upstream.url,
                Arc::new(StaticCredentials::new("t", "a")),
            ));
            for (trace, sampled) in [
                ("4bf92f3577b34da6a3ce929d0e0e4736", "01"),
                ("4bf92f3577b34da6a3ce929d0e0e4737", "00"),
            ] {
                send(
                    &app,
                    request_with_header(
                        "GET",
                        "/health",
                        "traceparent",
                        format!("00-{trace}-{caller_span}-{sampled}"),
                    ),
                )
                .await;
            }
            send(&app, request("GET", "/health")).await;
        },
    );
    // The sampled caller's request and the request with no caller. The
    // unsampled caller's request left nothing.
    assert_eq!(spans.len(), 2, "{spans:?}");
    assert_eq!(spans[0].trace_id, "4bf92f3577b34da6a3ce929d0e0e4736");
    assert_eq!(spans[1].parent_span_id, NO_PARENT);
}
