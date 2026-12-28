# Spec Delta

## Purpose

The proxy is run by an operator, and someone watching it needs to know what came in, how it went out, how much of the account's allowance is used, and how a request fits into a caller's trace. This capability is what they can count on from the proxy's three signals: the log, `/metrics`, and the spans it records.

The log line is the per-request record. It says the method, the target, the user agent, the response status and the time to the response, and nothing else about the request. For a streamed response it is written when the response begins, so its time is not the length of the stream. `/metrics` carries the quota an upstream answer reports, as gauges labeled by account and window that keep their last value between answers. A backend reports quota; a router does not, because it sees a blend of several accounts.

The third signal has two edges the reader must know.

First, its two requirements hold only when trace export is configured. The propagator and the OpenTelemetry layer are both installed behind the export gate (`src/config.rs` `otlp_provider`, which returns early before either), so with no endpoint configured the middleware extracts no trace context and records no span at all. "Each request produces one request span" and "A request joins its caller's trace" therefore describe the proxy with an endpoint configured; the tests for them install a provider and a propagator, which is what the binary does only when the gate is open.

Second, those requirements do not promise that a span is delivered. With the OpenTelemetry versions pinned when this baseline was recovered, none is (#31, recorded in this change's design). Delivery becomes a requirement when that is fixed and a test can show it.

## ADDED Requirements

### Requirement: Every request is logged once
Both modes SHALL write one request log line per request, carrying the request method, the request target, the user agent, the response status and the time to the response, and no other detail of the request.

#### Scenario: Served, refused and unknown
- **WHEN** a client makes a request, whether it is served, refused at the admin gate or sent to a route that does not exist
- **THEN** exactly one request log line is written for it, carrying that outcome as its status, and those five fields and the event message and nothing else

#### Scenario: A streamed response
- **WHEN** a request is answered with an event stream
- **THEN** its line is written when the response begins, while the stream is still open, and its time is the time to the response

### Requirement: /metrics is open and empty until quota is seen
Both modes SHALL serve `GET /metrics` without a key, as Prometheus text, and SHALL serve no series until an upstream answer has reported quota.

#### Scenario: Before any quota
- **WHEN** a client calls `GET /metrics` on a backend or a router that has not received an upstream answer reporting quota
- **THEN** the answer is status 200 with content type `text/plain; version=0.0.4` and an empty body

#### Scenario: An answer without quota
- **WHEN** a backend relays an upstream answer that carries no quota headers
- **THEN** `/metrics` still serves an empty body

### Requirement: A backend records the quota of every upstream answer
A backend SHALL record, for each chat-completions request and each Responses request, the quota an upstream answer reports: for each quota window reported, the used percentage, the window length in seconds and the reset time as an absolute timestamp in seconds, each as a gauge labeled by account and by window.

#### Scenario: Both windows reported
- **WHEN** a chat-completions request is answered with both quota windows reported
- **THEN** `/metrics` serves six series, three per window, carrying the reported values, with the window length in seconds and the labels `account` and `window`

#### Scenario: A later answer moves the gauges
- **WHEN** a Responses request is later answered with new values
- **THEN** the gauges for the values it reports take the new values

#### Scenario: An answer the upstream refuses
- **WHEN** a Responses request is answered with status 429 and a quota window
- **THEN** that window's gauges take the reported values

### Requirement: Each gauge holds its last value
At a backend, a gauge SHALL keep its last-observed value until an upstream answer reports its quota window again.

#### Scenario: An answer without quota headers
- **WHEN** an upstream answer, after one that reported quota, carries no quota headers
- **THEN** every series on `/metrics` is as it was

### Requirement: A router records no quota
A router SHALL record no quota, whatever its backends' answers report.

#### Scenario: Answers with quota through a router
- **WHEN** a router forwards a chat-completions request and a Responses request and both answers carry quota headers
- **THEN** `/metrics` serves no series

### Requirement: A used percentage outside 0 to 100 is recorded at the nearer bound
At a backend, the proxy SHALL record a reported used percentage outside 0 to 100 at the nearer bound of that range, and SHALL still answer the request.

#### Scenario: An over-range percentage
- **WHEN** an upstream answer reports a used percentage of 150
- **THEN** the request is answered and the used percentage is recorded as 100

### Requirement: A quota value the proxy cannot read is left out
At a backend, the proxy SHALL record no value for a quota field it cannot parse, and SHALL still answer the request.

#### Scenario: An unreadable window length
- **WHEN** an upstream answer reports a window length that is not a number
- **THEN** the request is answered and no window length is recorded

### Requirement: A quota window with no used percentage is not recorded
At a backend, the proxy SHALL record no gauge for a quota window that reports no used percentage, whatever else that window reports.

#### Scenario: A window with no used percentage
- **WHEN** an upstream answer reports a window length and a reset time but no used percentage
- **THEN** no gauge is recorded for that window

### Requirement: The metrics carry no value that is not quota
`/metrics` SHALL carry the account alias, the quota window name and values read from the quota headers of upstream answers, and no value from any other header.

#### Scenario: An answer carrying other headers
- **WHEN** an upstream answer carries a cookie, an authorization value and a session header besides its quota headers
- **THEN** none of those three values appears on `/metrics`

### Requirement: Trace export is off unless an endpoint is configured
The proxy SHALL build no trace exporter unless `OTEL_EXPORTER_OTLP_ENDPOINT` or `OTEL_EXPORTER_OTLP_TRACES_ENDPOINT` holds a non-blank address, and SHALL build one when either does.

#### Scenario: No endpoint, or a blank one
- **WHEN** neither variable is set, or the one that is set holds only whitespace
- **THEN** no exporter is built: the process starts, serves and exits without attempting to export

#### Scenario: Only the traces endpoint
- **WHEN** only `OTEL_EXPORTER_OTLP_TRACES_ENDPOINT` holds a non-blank address
- **THEN** an exporter is built for it: at shutdown the process attempts to flush buffered spans and the log records the outcome

### Requirement: Each request produces one request span
With trace export configured, both modes SHALL record one request span per request, named for the request method and path, carrying the method, the path without its query string and the response status, and no value from a request header.

#### Scenario: Served, refused and unknown
- **WHEN** a client makes a request, whether it is served, refused at the admin gate or sent to a route that does not exist
- **THEN** exactly one request span is recorded for it, carrying that outcome as its status

#### Scenario: A request carrying a key
- **WHEN** a client sends its admin key on a request
- **THEN** the request's span carries no part of the key, and neither does any other span

### Requirement: A request joins its caller's trace
With trace export configured, a request carrying a sampled trace context SHALL have its request span in the caller's trace, under the caller's span; a request with no trace context SHALL start a new trace.

#### Scenario: A sampled caller
- **WHEN** a request carries a sampled trace context naming a trace and a span
- **THEN** its request span is in that trace and has that span as its parent

#### Scenario: No caller
- **WHEN** a request carries no trace context
- **THEN** its request span is in a trace of its own, with no parent
