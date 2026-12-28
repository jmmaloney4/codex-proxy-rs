//! Whether the real binary builds a trace exporter, observed from outside.
//!
//! What a collector receives is not something these tests can promise. With
//! the OpenTelemetry versions pinned today the batch exporter's thread panics
//! on its first export, and nothing is delivered, on the schedule or at
//! shutdown (#31). `nothing_reaches_a_configured_collector` records that for
//! the register, and no scenario cites it.
//!
//! The other tests pin the gate: with no endpoint configured, no exporter is
//! built. An exporter shows itself today in one way: at shutdown the process
//! tries to flush it and logs the outcome. With none, no such line is
//! written. That is what the gate tests read. `a_traces_endpoint_alone_builds_an_exporter`
//! accepts either sign — a delivery or a logged flush attempt — so it survives
//! a fix to #31 unchanged. The other two on the "on" side assert today's
//! failure and are expected to fail when it is fixed; see the change's design,
//! Risks.

mod support;

#[path = "support/operational.rs"]
mod ops;

use std::time::Duration;

use ops::Proxy;

/// Part of the message logged at shutdown when the flush of buffered spans
/// is attempted and fails.
const FLUSH_LINE: &str = "OTLP spans on shutdown";

/// Runs one process to exit on SIGTERM and returns `(exports the loopback
/// collector received, whether a flush was attempted at shutdown, stderr)`.
async fn run_to_exit(
    env: &[(&str, &str)],
    collector: Option<&ops::Collector>,
) -> (usize, bool, String) {
    let mut proxy = Proxy::start(env, &[], None);
    proxy.wait_ready().await;
    let health = proxy.get("/health").send().await.unwrap();
    assert_eq!(health.status().as_u16(), 200);
    proxy.signal("TERM");
    let (code, stderr) = proxy.wait_exit().await;
    assert_eq!(code, Some(0), "{stderr}");
    let exports = collector.map_or(0, |collector| collector.received().len());
    (exports, stderr.contains(FLUSH_LINE), stderr)
}

#[tokio::test]
async fn no_exporter_is_built_unless_an_endpoint_is_set() {
    // The exporter's default address, where one built with no endpoint of
    // its own would send. Binding it can fail on a machine where something
    // else collects there; then this test watches one sign fewer, and says so.
    let default_target = ops::start_collector_on("127.0.0.1:4318".parse().unwrap()).await;
    if default_target.is_none() {
        eprintln!(
            "LIMIT: port 4318 is in use, so the exporter's default address is \
             not watched in this run"
        );
    }

    for env in [
        vec![],
        vec![("OTEL_EXPORTER_OTLP_ENDPOINT", "  ")],
        vec![("OTEL_EXPORTER_OTLP_TRACES_ENDPOINT", "")],
    ] {
        let label = format!("{env:?}");
        let (_, flush_attempted, stderr) = run_to_exit(&env, None).await;
        assert!(
            !flush_attempted,
            "{label}: a flush was attempted with no endpoint: {stderr}"
        );
        assert!(
            !stderr.contains("OTLP") && !stderr.contains("BatchProcessor"),
            "{label}: {stderr}"
        );
    }
    if let Some(default_target) = &default_target {
        assert!(
            default_target.received().is_empty(),
            "sent with no endpoint configured: {:?}",
            default_target.received()
        );
    }
}

#[tokio::test]
async fn a_configured_endpoint_builds_an_exporter() {
    let collector = ops::start_collector().await;
    let endpoint = collector.url.as_str();
    // The general endpoint: the SDK adds the signal path to it.
    let (exports, flush_attempted, stderr) = run_to_exit(
        &[("OTEL_EXPORTER_OTLP_ENDPOINT", endpoint)],
        Some(&collector),
    )
    .await;
    assert!(
        exports > 0 || flush_attempted,
        "neither delivered nor a flush attempt: {stderr}"
    );
    // Today the flush fails (#31): nothing is delivered, and the failure is
    // logged. These two lines are what changes when #31 is fixed.
    assert_eq!(
        exports, 0,
        "delivered: see nothing_reaches_a_configured_collector"
    );
    assert!(stderr.contains("failed to flush"), "{stderr}");
}

#[tokio::test]
async fn a_traces_endpoint_alone_builds_an_exporter() {
    // Only the per-signal variable for traces, which is an address the span
    // is posted to as it stands.
    let collector = ops::start_collector().await;
    let endpoint = format!("{}/v1/traces", collector.url);
    let (_, flush_attempted, stderr) = run_to_exit(
        &[("OTEL_EXPORTER_OTLP_TRACES_ENDPOINT", endpoint.as_str())],
        Some(&collector),
    )
    .await;
    assert!(
        flush_attempted,
        "no exporter was built for the traces endpoint: {stderr}"
    );
}

/// An observation for the register, cited by no scenario (#31).
#[tokio::test]
async fn nothing_reaches_a_configured_collector() {
    let collector = ops::start_collector().await;
    let endpoint = collector.url.as_str();
    let mut proxy = Proxy::start(&[("OTEL_EXPORTER_OTLP_ENDPOINT", endpoint)], &[], None);
    proxy.wait_ready().await;
    proxy.get("/health").send().await.unwrap();

    // Past the batch schedule (5 s by default), so the scheduled export has
    // had its chance.
    tokio::time::sleep(Duration::from_secs(7)).await;
    assert!(
        collector.received().is_empty(),
        "delivered on the schedule: {:?}",
        collector.received()
    );
    assert!(
        proxy
            .stderr()
            .contains("OpenTelemetry.Traces.BatchProcessor")
            && proxy.stderr().contains("no reactor running"),
        "stderr:\n{}",
        proxy.stderr()
    );

    proxy.signal("TERM");
    let (code, stderr) = proxy.wait_exit().await;
    assert_eq!(code, Some(0), "{stderr}");
    assert!(collector.received().is_empty(), "delivered at shutdown");
    assert!(stderr.contains("failed to flush"), "{stderr}");
    assert!(
        stderr.contains("failed to shut down tracer provider"),
        "{stderr}"
    );
}
