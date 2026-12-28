# Design

## Overview

This change writes down a capability the code already has. A requirement is in the spec only if production code enforces it and a test fails when that code stops doing so. What the code does where no document decides stays out of the spec and sits in the register below with a recommendation. No production code changes.

One thing the tests found changed what the spec can say. With the OpenTelemetry versions pinned today, no span reaches a collector: the exporter's thread fails at its first attempt and the flush at shutdown fails after it (#31). So the requirements promise the gate, the span's shape and the trace it joins, and explicitly do not promise delivery.

## Context

See `proposal.md`, Why. The request log line and the request span are both made in `src/server/middleware.rs` `log_requests`. Quota is read by `src/ratelimit.rs` (`RateLimits::from_headers`, `Window::from_headers`) and recorded by `src/metrics.rs` (`Metrics::observe_headers`, `observe_window`, `render`); the only two callers are the backend handlers, `src/server/chat.rs` `chat_completions` and `src/server/responses.rs` `responses`. `/metrics` is served by `src/server/misc.rs` `metrics`, outside the gated routes in `src/server/mod.rs` `router`. The export gate, the log format and the log filter are in `src/config.rs` (`otlp_provider`, `export_enabled`, `init_tracing`). ADR 008 holds why quota is a gauge behind `/metrics` and why only a backend reports it; ADR 005 holds why spans carry metadata only, follow the caller's sampling decision, and are flushed at shutdown.

## Goals / Non-Goals

**Goals:**

- One evidence row per scenario in `specs/observability/spec.md`, naming the code that enforces it and the test that pins it.
- Tests that can fail, with the limit of each recorded where a mutation cannot be seen.
- A clear line between what is promised about traces (the gate, the span, the trace it joins) and what is not (delivery).

**Non-Goals:**

- Changing any behavior, including the five open items in the register.
- Fixing #31. This change records what the exporter does today so that the fix has a before.
- What the admin key gates: the proxy-authentication capability. What a credential is: credential-lifecycle.
- How a request is carried or transformed: streaming-relay, chat-completions, responses-api.

## Decisions

### 1. Tests first, then the spec, and both before this document

The spec was drafted from the code and the two ADRs, then each scenario was checked against the tests that existed. Where none could tell the behavior from its absence, a test was added. The tests were committed as `69d106b` before this document, and the evidence table names that commit.

*Alternative considered:* write the trace scenarios as "a collector receives the span". Rejected on the first run: a loopback collector received nothing, on the schedule or at shutdown. The exporter's thread had panicked at its first export. A requirement of delivery would have been false.

### 2. A span is read in two places, because nothing is delivered

`tests/trace_context.rs` installs, for its own thread, a tracer provider with an in-memory exporter and the same propagator the binary installs, then sends requests through the real router. That shows the span the middleware makes: its name, its attributes, whose trace it is in. What is the test's own is the provider and its sampler; the provider the binary builds is not exercised there.

The propagator install is the test's own too, and that matters more than it looks. `opentelemetry::global::set_text_map_propagator` is called at exactly one place in `src/`, inside `otlp_provider` and after its early return, so with no endpoint configured the binary installs no propagator and the middleware's `get_text_map_propagator` falls back to the crate default, which extracts nothing: a request carrying a sampled `traceparent` would not join its caller's trace, and no span would be recorded at all. Both trace requirements are therefore worded "with trace export configured", and these tests are read as describing the middleware given a provider and a propagator — the state the binary is in only when the gate is open. The gate itself is pinned separately, by `tests/trace_export.rs`.

`tests/trace_export.rs` runs the real binary with a loopback collector and reads whether an exporter was built at all. Today an exporter shows itself in one way: at shutdown the process tries to flush it and logs the outcome. With no exporter, no such line is written. Only `a_traces_endpoint_alone_builds_an_exporter` is sign-agnostic in that way — it accepts a delivery or a logged flush attempt, so fixing #31 does not require changing it. The other two on the "on" side assert today's failure and will fail once #31 is fixed; see Risks.

*Alternative considered:* read the span from the binary's JSON log, which nests span fields. Rejected: the log carries the span's fields, not its trace id or its parent, and only when the log filter allows them.

### 3. The request log line is compared as a whole set of fields

`tests/observability.rs` captures, on the test thread, every log event with exactly the fields the event carries, through a subscriber that adds nothing. The assertion is on the whole key set, not on the presence of five keys, so a sixth field added later fails the test. That is what "no other detail of the request" rests on.

### 4. The streamed-response scenario has a control phase

"A streamed response is logged when its head is sent" could pass by accident if the test looked at the log after the stream ended. The test holds the upstream open, confirms the response head has arrived, waits 400 ms, and only then reads the log: the line is there, with a time under the wait. It then lets the stream end and checks that nothing more is logged. The mutation that suppresses the line for event-stream responses fails it.

### 5. A mutation check for every cited test

Each mutation below breaks one production file so the behavior is gone; the test named was then run alone. All reverted; `git diff 5191d76 -- src` is empty.

| Test | Copy of the code it fails on |
| --- | --- |
| `tests/observability.rs` `every_request_is_logged_with_its_method_target_user_agent_status_and_duration` (6) | a sixth field added to the request line; the method wrong; the target cut to its path; the user agent dropped; the status wrong; a refused request not logged |
| `a_streamed_response_is_logged_when_its_head_is_sent_not_when_it_ends` (2) | the time replaced by a constant; a streamed response not logged at its head |
| `metrics_are_served_without_a_key_and_stay_empty_until_quota_is_seen` (2) | `/metrics` moved behind the admin gate; its content type changed |
| `quota_on_an_upstream_answer_becomes_gauges_by_account_and_window` (6) | the window length left in minutes; the account label replaced; quota never recorded; chat-completions requests no longer record quota; Responses requests no longer record quota; the quota read moved after the status check, so a refused answer is not recorded |
| `gauges_keep_their_last_value_when_an_answer_reports_no_quota` (1) | the gauges cleared when an answer reports no quota |
| `metrics_carry_the_quota_headers_values_and_no_other_header_value` (1) | the value of the answer's cookie header added to a gauge label |
| `a_malformed_quota_value_is_left_out_and_the_request_still_succeeds` (2) | the clamp removed; a window anchored by its window-minutes header instead of its used percentage |
| `a_window_that_reports_no_used_percentage_records_nothing` (1) | the anchor removed, so a window materialises on its window-minutes and reset headers alone: `/metrics` serves four series instead of one, including a `window="secondary"` series the test asserts absent |
| `tests/trace_context.rs` `each_request_produces_one_span_named_for_its_method_and_path` (3) | the status not recorded on the span; the span named without its method; the span carrying the query string (this last one run against `a_span_carries_no_request_header_value`) |
| `a_request_with_a_trace_parent_joins_the_callers_trace` (1) | a request no longer joined to its caller |
| `tests/trace_export.rs` `no_exporter_is_built_unless_an_endpoint_is_set` (2) | the gate always open; a blank endpoint turning export on |
| `a_configured_endpoint_builds_an_exporter` (3) | the gate always closed; no flush at shutdown; the flush failure not logged |
| `a_traces_endpoint_alone_builds_an_exporter` (1) | the traces endpoint no longer read |
| Existing unit tests the spec cites (5) | `used_percent_is_the_anchor`: a window recorded without a used percentage. `used_percent_is_clamped_to_domain`: the clamp removed. `non_finite_and_garbage_are_dropped`: a non-finite percentage accepted. `export_gate_requires_a_non_blank_endpoint`: a blank endpoint turning export on. `renders_labeled_gauges_in_seconds`: the window length left in minutes |

Thirty-six copies. Five controls, each expected to leave its test green, and each did:

- `metrics_are_served_without_a_key_and_stay_empty_until_quota_is_seen` passes when quota is never recorded. An empty registry renders nothing whether or not anything would have been recorded; that test shows the endpoint and its emptiness, not the recording.
- `a_router_records_no_quota` passes when the Responses handler stops recording. There is no recording in the router to remove; the test shows the absence, and the mutation shows there is nothing it could have seen in the backend handler.
- `nothing_reaches_a_configured_collector` passes with the gate always open. Delivery does not depend on the gate, which is the point of D1.
- `each_request_produces_one_span_named_for_its_method_and_path` passes when a request is no longer joined to its caller. A request with no caller has nothing to join; only the dedicated test sees the joining.
- `every_request_is_logged_with_its_method_target_user_agent_status_and_duration` passes when the span's method attribute is wrong. No log test reads the span; the first draft of the mutation table aimed one mutation at the wrong line and found this.

Not mutation-checked: the "no caller" half of the trace scenario (its control is the sampled half), the unit test `w3c_traceparent_extracts_into_remote_parent` (it exercises the OpenTelemetry crates' own propagator), and the two tests no scenario cites.

### 6. An independent review before ratification

A reviewer who wrote none of this read every cited test against its row and every row against the spec's wording. It confirmed the `src/` invariant, both test counts, the requirement and scenario counts, that every cited test name exists, and that the mutation arithmetic was right. It found fifteen defects across both changes; the eleven below are this change's. Each was fixed except where a reason is given.

| # | Finding | What changed |
| --- | --- | --- |
| 1 | Both trace requirements hold only when the export gate is open: `set_text_map_propagator` is called only inside `otlp_provider`, after its early return, and `otel_layer` is `None` when the gate is closed — yet the requirements were unconditional and `tests/trace_context.rs` installs a provider and a propagator itself. | Both requirements now read "With trace export configured". The Purpose states the condition and why the tests install what the binary would not. The two evidence rows name the gate. Decision 2 discloses that the propagator install is the test's own and what follows from it. |
| 3 | D2 asked whether the log line should carry the query string while a scenario made carrying it a requirement — resolving in a requirement a question `config.yaml` says belongs in the register. | The scenario and its evidence row are dropped; D2 stays open and now says the scenario was dropped and why. The behaviour is still pinned by the whole-field-set test. |
| 4 | Four requirements described backend-only behaviour without naming the mode: the last-observed gauge, the out-of-range/unreadable/windowless quota requirement, and the metrics' contents. | Each now says "At a backend". (`observe_headers` has exactly two callers, both backend handlers.) |
| 5 | A comment claimed the secondary window's reset time "was not reported again", but the scripted reply reported it with the same value, so the retention assertion would pass whether the gauge held or was rewritten. | The second reply now reports the secondary used percentage and window length but no reset time, so the assertion tests retention. `observe_window` sets reset only when the header is present, which is what makes the omission meaningful. |
| 6 | "A window with no used percentage" was evidenced only by a parser unit test, which pins the anchor rule but not the gauge surface; nothing asserted that no series appears. | New test `a_window_that_reports_no_used_percentage_records_nothing` asserts `/metrics` carries no `window="secondary"` series while the window that did report one does. Mutation-checked: removing the anchor serves four series instead of one. |
| 7 | One requirement carried three independently mutable promises. | Split into three: the clamp, the unreadable value, and the window with no anchor. Twelve requirements now, still nineteen scenarios. |
| 8 | The planted-value controls append the secret to the string they then search, so they show the search is not vacuously empty — not that it would find a secret placed elsewhere. | The Items-from-#40 row now says exactly that, rather than claiming the controls cover "no credential reaches logs, traces or metrics". |
| 9 | `elapsed < 400` after a 400 ms sleep is an upper bound, not a deadline, and fails on a slow machine. | The wait is now 2 s against a 500 ms bound, with a comment saying the bound is headroom. (The same shape in `tests/lifecycle.rs` was widened there.) |
| 10 | Decision 2 said the "on"-side tests accept either sign so #31's fix needs no change; Risks said two of them will fail. The test file's header agreed with Risks. | Decision 2 and the header now say only `a_traces_endpoint_alone_builds_an_exporter` is sign-agnostic, matching Risks. |
| 14 | Known limits stated the gRPC warning unconditionally; it sits behind the export gate's early return. | The bullet now says it is drawn only when trace export is configured. |
| 15 | "Exactly those five fields" against an assertion of six keys, the sixth being the event message. | The scenario now says "those five fields and the event message and nothing else". |

Two findings were the other change's and are recorded there: the router/affinity-store claim, which measurement corrected, and the startup-refusal ordering.

## Evidence

Named commit: `69d106b`, the tests commit on top of `5191d76` (the rebased `main`). Re-run at the head of this branch after the review fixes, in a cargo cache no other session writes to (`~/.cache/zeus-cargo-target/codex-proxy-rs-openspec-wp3`): `cargo test --locked -- --test-threads=2` gives 362 passed, 0 failed. Before this change, at `5191d76`: 333. `tests/observability.rs` 9 tests, `tests/trace_context.rs` 4, `tests/trace_export.rs` 4. Every test named below was added by this change unless marked existing.

| Requirement and scenario | Code that enforces it | Test that pins it | Result |
| --- | --- | --- | --- |
| **Every request is logged once** — served, refused and unknown | `src/server/middleware.rs` `log_requests`: the `request` line (method, `uri`, user agent, status, time to the response); the same middleware serves both modes | `tests/observability.rs` `every_request_is_logged_with_its_method_target_user_agent_status_and_duration` (backend, whole field set); `tests/trace_context.rs` `a_span_carries_no_request_header_value` (router, three lines); `tests/lifecycle.rs` `the_log_is_text_for_development_environments_and_json_for_any_other` (the binary's own log) | pass |
| **Every request is logged once** — a streamed response | same: the line is written where the handler returns its response, before the body is streamed | `tests/observability.rs` `a_streamed_response_is_logged_when_its_head_is_sent_not_when_it_ends` | pass |
| **/metrics is open and empty until quota is seen** — before any quota | `src/server/mod.rs` `router` (`/metrics` outside the gated routes); `src/server/misc.rs` `metrics` (content type); `src/metrics.rs` `Metrics::render` (a registry with no series renders nothing) | `tests/observability.rs` `metrics_are_served_without_a_key_and_stay_empty_until_quota_is_seen` (backend and router); `tests/lifecycle.rs` `a_process_started_with_nothing_set_serves_and_exits_cleanly_on_sigterm` (the binary) | pass |
| **/metrics is open and empty until quota is seen** — an answer without quota | `src/metrics.rs` `Metrics::observe_headers` (returns when nothing was parsed) | `metrics_are_served_without_a_key_and_stay_empty_until_quota_is_seen`, second half | pass |
| **A backend records the quota of every upstream answer** — both windows reported | `src/server/chat.rs` `chat_completions` (the read); `src/ratelimit.rs` `RateLimits::from_headers`, `Window::from_headers`; `src/metrics.rs` `Metrics::observe_headers`, `observe_window` (minutes times 60) | `tests/observability.rs` `quota_on_an_upstream_answer_becomes_gauges_by_account_and_window`, first request; existing unit test `renders_labeled_gauges_in_seconds` | pass |
| **A backend records the quota of every upstream answer** — a later answer moves the gauges | `src/server/responses.rs` `responses` (the read) | same test, second request | pass |
| **A backend records the quota of every upstream answer** — an answer the upstream refuses | same, with the read before the status check | same test, third request | pass |
| **Each gauge holds its last value** — an answer without quota headers | `src/metrics.rs` `Metrics::observe_headers` (nothing is reset when nothing was parsed) | `tests/observability.rs` `gauges_keep_their_last_value_when_an_answer_reports_no_quota` | pass |
| **A router records no quota** — answers with quota through a router | `src/server/mod.rs` `router`: in router mode the data plane is `router::proxy`, which has no read; the only two reads are in the backend handlers | `tests/observability.rs` `a_router_records_no_quota` | pass |
| **A used percentage outside 0 to 100 is recorded at the nearer bound** — an over-range percentage | `src/ratelimit.rs` `Window::from_headers` (the clamp) | `tests/observability.rs` `a_malformed_quota_value_is_left_out_and_the_request_still_succeeds`; existing unit test `used_percent_is_clamped_to_domain` | pass |
| **A quota value the proxy cannot read is left out** — an unreadable window length | `src/ratelimit.rs` `parse_i64` (nothing on an unreadable value), `Window::from_headers` | `tests/observability.rs` `a_malformed_quota_value_is_left_out_and_the_request_still_succeeds` (one series, not two); existing unit test `non_finite_and_garbage_are_dropped` | pass |
| **A quota window with no used percentage is not recorded** — a window with no used percentage | `src/ratelimit.rs` `Window::from_headers` (no window without a used percentage) | `tests/observability.rs` `a_window_that_reports_no_used_percentage_records_nothing`; existing unit test `used_percent_is_the_anchor` | pass |
| **The metrics carry no value that is not quota** — an answer carrying other headers | `src/ratelimit.rs` `RateLimits::from_headers`, `Window::from_headers`: three named headers per window, nothing else | `tests/observability.rs` `metrics_carry_the_quota_headers_values_and_no_other_header_value` | pass |
| **Trace export is off unless an endpoint is configured** — no endpoint, or a blank one | `src/config.rs` `otlp_provider` (the gate), `export_enabled` | `tests/trace_export.rs` `no_exporter_is_built_unless_an_endpoint_is_set`; existing unit test `export_gate_requires_a_non_blank_endpoint` | pass |
| **Trace export is off unless an endpoint is configured** — only the traces endpoint | `src/config.rs` `otlp_provider` (reads the traces endpoint); `src/main.rs` `main` (the flush at shutdown and its log line) | `tests/trace_export.rs` `a_traces_endpoint_alone_builds_an_exporter`; `a_configured_endpoint_builds_an_exporter` (the general endpoint) | pass |
| **Each request produces one request span** — served, refused and unknown | `src/server/middleware.rs` `log_requests`: the `http.request` span (its name from the method and path, the method, `url.path`, the status recorded on the response). Holds with the export gate open: `src/config.rs` `otlp_provider` returns before either the layer or the propagator is installed | `tests/trace_context.rs` `each_request_produces_one_span_named_for_its_method_and_path` | pass |
| **Each request produces one request span** — a request carrying a key | same: `url.path` is the path, and no request header is read into the span | `tests/trace_context.rs` `a_span_carries_no_request_header_value` (router mode, key shown accepted) | pass |
| **A request joins its caller's trace** — a sampled caller | `src/server/middleware.rs` `log_requests` (`get_text_map_propagator`, `span.set_parent`); `src/config.rs` `otlp_provider` installs the propagator, behind the same gate | `tests/trace_context.rs` `a_request_with_a_trace_parent_joins_the_callers_trace`; existing unit test `w3c_traceparent_extracts_into_remote_parent` | pass |
| **A request joins its caller's trace** — no caller | same | same test, second half | pass |

Nineteen rows, one per scenario. Two tests hold behavior no scenario cites, so the register rests on a test: `nothing_reaches_a_configured_collector` (D1) in `tests/trace_export.rs`, and `under_a_parent_based_sampler_an_unsampled_caller_leaves_no_span` in `tests/trace_context.rs`.

The trace-context tests run in-process with real timers; the trace-export tests run the binary against a loopback collector.

## Items from #40

Each reconciliation item the tracker names, and where it is dispositioned.

| Item | Disposition |
| --- | --- |
| `/health` is liveness, not readiness | A requirement of the configuration-and-lifecycle capability, with a router that cannot serve as its scenario. Whether to add readiness: that change's D3. |
| Request latency is handler time, not stream duration | A scenario: "a streamed response". Whether the request *span* covers the stream is untested; see Known limits. |
| Export is gated by the standard endpoint setting | A requirement, both sides. The per-signal endpoint alone counts; ADR 005 §1 says otherwise (Reconciliation). |
| What a collector actually receives (#31) | Nothing. Not a requirement; recorded by a test and as D1. |
| Quota header semantics and last-observed gauges | Three requirements, on what is recorded, on the last-observed value, and on values out of range or malformed. |
| Which routes are instrumented | Stated in the requirements: both data-plane routes in a backend, none in a router. `/v1/models`, `/health` and `/admin/*` never report quota. |
| That no credential reaches logs, traces or metrics | Not claimed as a whole. Four narrow requirements are: the request log line's whole field set, the startup line's two flags, the metrics' contents, and the span's contents. Each has a control that plants the secret in the string it then searches, which shows the search is not vacuously empty — it does not show the search would find a secret the production code placed somewhere the test did not think to look. |
| The README's logging wording | A requirement, and a documentation defect in the other change's Reconciliation. |
| The README and ADRs against the ratified contracts | Reconciliation tables in both changes, with no document edited. |

## Reconciliation

What the README and the ADRs say against what the code does, read at `69d106b`. None is edited here.

| Where | It says | The code | Disposition |
| --- | --- | --- | --- |
| ADR 005 §1 | Export is enabled only when `OTEL_EXPORTER_OTLP_ENDPOINT` is set | Enabled when either that or `OTEL_EXPORTER_OTLP_TRACES_ENDPOINT` holds a non-blank value | Documentation defect. The code is the wider and the useful one; the requirement states it. An issue should amend the ADR |
| ADR 005 §10 | An `OTEL_EXPORTER_OTLP_PROTOCOL` of `grpc` would be silently ineffective | A plain-text warning is printed to stderr at startup | Documentation defect: the code improved and the ADR did not follow. Untested; see Known limits |
| ADR 005 §2 | `rt-tokio` is not required for the HTTP batch path | Without a runtime on its thread the batch thread panics at its first export, and nothing is exported | Not a documentation defect. Open decision D1; the ADR's claim is contradicted by the observation |
| ADR 005 §8 | Buffered spans are flushed on shutdown | A flush is attempted and fails, because the batch thread is gone | Open decision D1 |
| ADR 005 §6 | The server span carries method, path, status and duration | Method, path and status are attributes; the duration is the span's own, not an attribute | Matched in substance |
| ADR 005 §6 | Metadata only on any span | True of what the proxy sets. The tracing layer adds eight attributes of its own to every span | Open decision D4 |
| ADR 005 §9 | The sampler follows the caller's decision | Configured so. Untested, because nothing is delivered | Matched; see Known limits |
| ADR 005 §7 | The request span covers the whole of a streamed response | The relay runs inside a copy of the request span. Untested | Matched by reading; see Known limits |
| ADR 008, Technical Details | Quota is captured on success and on 429s | Captured on every status | Matched in effect; the ADR is the narrower |
| ADR 008, Decision | `/metrics` exposes per-account, per-window gauges | None until the first upstream answer that reports quota | Open decision D3 |
| `README.md` line 35 | `/metrics` is open and serves Prometheus subscription-usage gauges | Same | Matched |
| #34, inventory | No claim of exporter delivery or of complete redaction without verification | Delivery: none. Redaction: narrowed to four tested claims | Dispositioned in Items from #40 |

## Decision register

### Decided elsewhere

Not open. Recorded because a reader of the spec will look for them and find nothing.

| # | Question | Decided by |
| --- | --- | --- |
| A1 | Why does a router record no quota? | ADR 008, Context: a router sees a blend of accounts, so attribution is only sound at a backend. |
| A2 | Why do the gauges hold their last value? Why is the reset time an absolute timestamp? Why seconds? | ADR 008. |
| A3 | Why are only the named quota headers read? | ADR 008, key invariants. |
| A4 | Why is `/metrics` served without the key? | ADR 008: the series carry no secrets and exposure is bounded by the Service. |
| A5 | Why does a span carry no message content, and why is no trace context sent upstream? | ADR 005 §5 and §6. |
| A6 | Why does the sampler follow the caller's decision? | ADR 005 §9. |
| A7 | Why is there a flush at shutdown? | ADR 005 §8. |
| A8 | Which fields does the request log line carry? | The port of the Go logging middleware (ADR 004). |
| A9 | Why is an unsampled caller's request not exported? | ADR 005 §9. The observation test in `tests/trace_context.rs` shows it under that sampler. |

### Open

Each is a place where the code does something no document decides, or does not do what an ADR says. None is resolved in the spec.

| # | Question | What the code does today | Recommendation |
| --- | --- | --- | --- |
| D1 | Should a configured trace export deliver spans? | It does not. With an endpoint configured, the exporter's batch thread panics at its first export ("there is no reactor running"), so nothing is sent on the schedule; at shutdown the flush fails and two warnings are logged. Observed against a loopback collector by `nothing_reaches_a_configured_collector`, over 7 s of running and through shutdown, and first seen in production (#31). | Treat as a defect, in #31. Give the batch thread a runtime, or export from the tokio runtime the server already has. Until it is fixed, every deployment with an `OTEL_*` endpoint configured is paying for an exporter that sends nothing. |
| D2 | Should the request log line carry the query string? | It carries the whole request target, query string included. The span carries the path only. A client that puts a secret in a query string gets it into the log. No scenario asserts it: the first draft of this change did, which would have ratified the behaviour while recommending against it, so the scenario was dropped and the question left here. The behaviour is still pinned by `every_request_is_logged_with_its_method_target_user_agent_status_and_duration`, which compares the whole field set. | Log the path only, as the span does. Until then, operators should treat the log as carrying whatever a client puts in its target. |
| D3 | Should `/metrics` show anything before the first quota report? | An empty body. A fresh pod scraped before its first data-plane request exposes no series at all, not zero-valued ones. An alert on "no series" would fire on every rollout; one on a value would show nothing. | Keep the behavior. Say it in ADR 008 and in the dashboard: no series means no answer yet. |
| D4 | Should every span carry the tracing layer's own attributes? | Each span also carries `code.file.path`, `code.line.number`, `code.module.name`, `target`, `thread.id`, `thread.name`, `busy_ns` and `idle_ns`. ADR 005 §6 lists three attributes. They hold no content and no secret, but they are noise in a trace store and eight more fields to store per span. | Decide once #31 is fixed and spans are visible. If they are not wanted, the layer can be told not to record them. |
| D5 | Should the log filter gate spans? | A request span is created through the log's filter. With `RUST_LOG` raised above info for the proxy's target, no request span is created, so none could be exported. Read from the code; not tested. | Create the request span outside the filter's reach, or state wherever `RUST_LOG` is documented that it turns traces off too. |

## Known limits

Operator-visible or reader-visible, read from the code, not tested, and not requirements.

- No span is delivered (D1). When that is fixed, what has not been observed becomes testable: the signal path added to a general endpoint, the protobuf content type, the flush's success.
- The request span is meant to cover the whole of a streamed response (ADR 005 §7). No test shows a span's duration: nothing is delivered, and the in-process tests hold no stream open.
- The request span's kind is not set to server.
- The request span's duration and its sampling flags are exported by the library; nothing here asserts either.
- A blank account alias becomes the label `unknown`. That mapping is in `main`; the in-process tests set the label directly.
- Quota is read from the final answer of a request, after any retry, and from that answer alone.
- A panic in the exporter's thread is printed to stderr as plain text, outside the log's format, whatever `ENV` is. Seen in `nothing_reaches_a_configured_collector`.
- `OTEL_EXPORTER_OTLP_PROTOCOL` naming `grpc` draws a plain-text warning at startup, also outside the log's format — and only when trace export is configured, since the warning sits in `otlp_provider` after its early return.
- `OTEL_SERVICE_NAME` and a `service.name` entry in `OTEL_RESOURCE_ATTRIBUTES` are honored before the default `codex-proxy`. The decision function is unit-tested; the line that reads the variables is not.
- Whether a filter raised above info stops span creation (D5) is read from the code, not observed.
- The traces endpoint alone is an address the span is posted to as it stands, with no signal path added. Read from the SDK; unobserved.

## Risks / Trade-offs

- [A requirement reads as a promise the owner does not want to keep] → Nothing is archived until the owner ratifies. The `baseline-ratified` action in `openspec/config.yaml` blocks archive without a record, and the last task in `tasks.md` links it.
- [The span requirements are read as a promise of delivery] → The Purpose says they are not, in so many words, and D1 is the first open item.
- [A test is cited for more than it shows] → The mutation checks in Decision 5, with their five recorded controls, and the independent review in Decision 6.
- [The trace-export tests change when #31 is fixed] → They accept either sign on the "on" side by design. The two that record today's failure, `nothing_reaches_a_configured_collector` and the last two assertions of `a_configured_endpoint_builds_an_exporter`, will fail when it is fixed, and should be removed in that change.

## Open Questions

- Should the quota headers be recorded for the admin routes if a future change gives them an upstream answer? Today the answer is no by construction: only two handlers read them.
- Should `/metrics` name the unit in its help text for the reset time, which is seconds but reads as a timestamp? The help text already says so; nothing asserts it.
