# Proposal

## Why

Nothing under `openspec/` yet says what an operator can learn about the proxy while it runs. That behavior exists in `src/server/middleware.rs` (the request log line and the request span), `src/metrics.rs` and `src/ratelimit.rs` (quota gauges behind `/metrics`), and `src/config.rs` (`init_tracing`, the export gate), and ADR 005 and ADR 008 record why it was built. But no test read a log line, scraped `/metrics` through the router, or collected a span, so none of it was pinned, and one widely assumed property was false without anyone having shown it.

## Story

This is a recovered baseline: every requirement below describes behavior that exists on `main` today, and this change adds none.

An operator, and whoever reads a dashboard or a trace store on their behalf, relies on three signals. Every request leaves a log line that says what came in and how it went out. An upstream answer's quota ends up as gauges on `/metrics`, labeled by account and window, that hold their last value between answers. And each request produces a span that joins the caller's trace. After this change those promises are written where a reader can find them, each tied to the test that holds the code to it, with their edges marked: the log line's time is the time to the response and not the length of a stream, a router records no quota, and a request with no caller starts a trace of its own.

The operator also learns what the trace side does not deliver. With the OpenTelemetry versions pinned today, no span reaches a collector at all: the exporter's own thread fails at its first attempt and the flush at shutdown fails after it (#31). So the requirements promise the span's shape and whose trace it joins, and that export is off until an endpoint is configured. They do not promise delivery. The log line also carries the request's query string, which no document decided.

## What Changes

- Adds the `observability` capability: twelve requirements on the request log line, `/metrics`, quota gauges and their values, the trace export gate, the request span and the trace it joins.
- Adds characterization tests in new files: `tests/observability.rs` (log lines captured in-process, `/metrics` through the router), `tests/trace_context.rs` (spans through an in-memory exporter behind the real middleware) and `tests/trace_export.rs` (the real binary's export gate). Two tests record behavior no scenario cites, so the register rests on a test.
- Adds this capability's glossary terms. It adds no shared term.
- Changes no production code and no behavior.

## Capabilities

### New Capabilities
- `observability`: what an operator can learn about the proxy while it runs: its log, its metrics and its spans.

### Modified Capabilities

None.

## Impact

`openspec/` (one spec, one glossary); `tests/` (three new files and one shared helper). Read with ADR 005, ADR 008 and #31. Tracker: #40; parent #34. The keepalive interval and the settings are the `configuration-and-lifecycle` capability (`recover-configuration-and-lifecycle`); how an event stream is carried is `streaming-relay`.
