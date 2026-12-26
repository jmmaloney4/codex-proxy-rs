# Design

## Overview

This change writes down a capability the code already has. The design work was deciding what counts as established: a requirement is in the spec only if production code enforces it and a test fails when that code stops doing so. Where behavior exists but nothing decides whether it is wanted, it stays out of the spec and sits in the decision register below with a recommendation. No production code changes.

## Context

See `proposal.md` — Why. The relay is `src/relay.rs`: `SseEventReader` reads one event at a time, `rewrite_sse_stream_with_callback` and `pass_through_sse_stream` are the two loops, and `src/server/stream.rs::relay_response` runs a loop in a detached task and pipes its output into the HTTP response body. ADR 002 records why the sentinel, the error event, the keepalive and the absence of a size cap exist; ADR 003 records why the loops are built as they are. Neither says what a client may count on in the cases the register lists.

Constraint that shaped the evidence: the characterization tests could not touch `src/`. They call the public relay functions with in-memory readers and writers, and where a whole response matters they drive the router against a loopback upstream (`tests/support/mod.rs`).

## Goals / Non-Goals

**Goals:**

- One evidence row per scenario in `specs/streaming-relay/spec.md`, each naming the code that enforces it and the test that pins it.
- Tests that can fail. A test that passes against the real code and against a broken copy of it proves nothing, so the new tests were run against deliberately broken copies of `src/relay.rs`.
- A written record of the places where the code's behavior was never decided, for the owner to accept, reject or defer.

**Non-Goals:**

- Changing any behavior, including behavior the register calls a suspected defect.
- Deciding what an upstream event means. Which event becomes which chat-completion chunk is the chat-completions capability; what a Responses event contains is the Responses capability.
- How a router forwards bytes. A router returns what a backend already sent and has no relay of its own; that belongs to the account-routing capability.
- The operator's side of the keepalive: its default, its command-line flag, and the refusal of a zero interval. Those belong to the operational capability (#40).

## Decisions

### 1. Tests first, then the spec, and both before this document

The spec was drafted from the code and ADRs, then each scenario was checked against the tests that existed. Where no test could tell the behavior from its absence, a test was added. Two commits on the branch reflect that order: `3d958c8` holds the tests and the spec delta, and the evidence table below names that commit.

*Alternative considered:* write the spec from the ADRs and cite the existing tests. Rejected after reading the tests: `rewrite_flushes_trailing_event_without_blank_line` feeds `data: [DONE]` with no closing blank line and asserts the sentinel, but the relay writes the sentinel at the end of every stream, so the assertion holds whether or not the last event was read.

### 2. A mutation check for every new test that pins relay logic

Each new test was run against a copy of `src/relay.rs` with the behavior it cites removed. All reverted; `git status` shows no change under `src/`.

| Test | Copy of the code it fails on |
| --- | --- |
| `rewrite_upstream_read_error_emits_error_event_then_done` | the error event is not written when an upstream read fails |
| `rewrite_keepalive_fires_one_interval_after_the_last_write` | a keepalive does not restart the interval |
| `pass_through_upstream_read_error_ends_without_injection` | the sentinel is written when an upstream read fails |
| `pass_through_flushes_trailing_event_without_blank_line` | the last unclosed line is dropped at end of stream |
| `rewrite_flushes_trailing_delta_event_without_blank_line` | the last unclosed line is dropped at end of stream |
| `pass_through_accepts_crlf_comments_and_multiline_data` | the carriage return is kept; separately, the data lines are joined with a space |
| `pass_through_reconstructs_multiline_events_with_per_line_data_prefix` | the data lines are joined with nothing |

Two copies were *expected* to leave their test green, and did. They are limits of what that test can show, not gaps in the behavior:

- With the carriage return kept, `rewrite_reads_crlf_comments_and_multiline_data` still passes. The rewrite joins an event's data lines and parses the result as JSON, and a carriage return is whitespace to that parser. Only the pass-through test pins that the carriage return is removed.
- With the branch for comment lines deleted, the same test still passes. Only lines with a `data:` prefix contribute to an event, so a comment line contributes nothing with or without that branch.

Not mutation-checked: `rewrite_stops_one_interval_after_a_silent_client_leaves` and its pass-through twin (each asserts an exact instant and an error kind that the code produces in one place), the three whole-response tests (the mutation harness drives `tests/relay.rs` only), and `pass_through_zero_keepalive_interval_disables_pings` (it is not cited by a scenario).

### 3. The client-disconnect scenario gets a control

`client_disconnect_cancels_upstream` existed and asserts that the upstream channel closes after the client goes. Nothing in it showed that the channel would have stayed open otherwise. The pass-through twin added here, `client_disconnect_cancels_upstream_in_pass_through`, first waits 300 ms with the client connected (six keepalive intervals in the test state) and asserts the channel is still open, then drops the client.

### 4. Requirements stop where a test stops

Three behaviors are tested at the relay level with a configuration an operator cannot reach, and are therefore not in the spec: with a zero keepalive interval no keepalive is written (`zero_keepalive_interval_disables_pings_without_busy_looping`, `pass_through_zero_keepalive_interval_disables_pings`). The command line rejects zero (`src/config.rs`, `keepalive_secs`, `range(1..)`), so no client can observe it. The comment on that field gives the reason, which is itself an unrecorded requirement: the keepalive is also how a silent stream notices that its client left. With keepalives off and a silent upstream, that notice would never come. The refusal has no test of its own; that is a gap for #40.

## Evidence

Named commit: `3d958c8` (tests and spec delta on top of `f15cb16`). `cargo test --locked -- --test-threads=2` there: 326 passed, 0 failed, 326 discovered. `tests/relay.rs` 29, `tests/server_http.rs` 22. Before this change, at `a04e912`: 314 passed, 18 and 21. "New" marks a test this change adds; "added assertion" marks lines added to an existing test.

| Requirement and scenario | Code that enforces it | Test that pins it | Result |
| --- | --- | --- | --- |
| **An event's data lines are kept** — an event whose data spans several lines | `src/relay.rs` `write_data_frame` (one `data:` line per line of the payload), called by `pass_through_sse_stream` | `tests/relay.rs` `pass_through_reconstructs_multiline_events_with_per_line_data_prefix`; new: `pass_through_accepts_crlf_comments_and_multiline_data` | pass |
| **Upstream framing variations are accepted** — comment lines and CRLF line endings | `src/relay.rs` `SseEventReader::process_line` (skips `:` lines, strips one trailing `\r`) | new: `tests/relay.rs` `pass_through_accepts_crlf_comments_and_multiline_data` (output compared in full) | pass |
| **Upstream framing variations are accepted** — last event left unclosed | `src/relay.rs` `SseEventReader::next_event`, end-of-stream branch | new: `pass_through_flushes_trailing_event_without_blank_line`, `rewrite_flushes_trailing_delta_event_without_blank_line` | pass |
| **A rewritten stream ends with the sentinel** — upstream sends the sentinel and then another event | `src/relay.rs` `rewrite_sse_stream_with_callback`, `TransformResult::Done` arm (writes the sentinel, returns) | `rewrite_stops_after_upstream_done` | pass |
| **A rewritten stream ends with the sentinel** — upstream ends without the sentinel | same function, after the loop | `rewrite_appends_done_when_upstream_ends_without_sentinel` | pass |
| **A rewritten stream ends with the sentinel** — upstream sends no event | same function, after the loop | `rewrite_emits_done_for_empty_upstream` | pass |
| **A failed rewritten stream reports the failure** — an event is not valid JSON | `src/relay.rs` `terminate_with_error`, from the transform-error arm | `rewrite_invalid_json_emits_error_event_then_done` | pass |
| **A failed rewritten stream reports the failure** — the upstream cannot be read | `src/relay.rs` `terminate_with_error`, from the upstream-read-error arm | new: `rewrite_upstream_read_error_emits_error_event_then_done` | pass |
| **Nothing is added to a pass-through stream** — upstream ends without the sentinel | `src/relay.rs` `pass_through_sse_stream`, `Ok(None)` returns without writing | `pass_through_relays_done_but_does_not_inject_it` (first half); `tests/server_http.rs` `responses_passes_through_without_done_injection` | pass |
| **Nothing is added to a pass-through stream** — upstream sends the sentinel | same function (the sentinel is data like any other) | `pass_through_relays_done_but_does_not_inject_it` (second half) | pass |
| **Nothing is added to a pass-through stream** — the upstream cannot be read | same function, `Err` branch returns without writing | new: `pass_through_upstream_read_error_ends_without_injection` | pass |
| **The client is kept connected while nothing is written** — the upstream is silent | `src/relay.rs` `keepalive_deadline` and the keepalive arm of both loops | `rewrite_emits_keepalive_when_upstream_is_silent`, `pass_through_emits_keepalive_when_upstream_is_silent`; `tests/server_http.rs` `chat_streaming_keepalive_on_stalled_upstream` | pass |
| **The client is kept connected while nothing is written** — the upstream resumes after a keepalive | same arm; the loop returns to reading | new: `rewrite_keepalive_fires_one_interval_after_the_last_write` (last third); `rewrite_emits_keepalive_when_upstream_is_silent` (after the first keepalive) | pass |
| **The client is kept connected while nothing is written** — writes keep arriving within the interval | `src/relay.rs` `last_write`, reset on every write; `keepalive_deadline` | `rewrite_does_not_keepalive_while_actively_streaming`; new: `rewrite_keepalive_fires_one_interval_after_the_last_write` (first two thirds: no keepalive before one interval, then one at exactly one interval and one at exactly two) | pass |
| **A departing client ends the upstream request** — client disconnects while the upstream is silent | `src/server/stream.rs` `relay_response` (response body is a pipe to the relay; a dropped body fails the relay's next write); `src/relay.rs` keepalive arm, `map_err(RelayError::DownstreamWrite)`; the returned error ends the task and drops the upstream reader | new: `rewrite_stops_one_interval_after_a_silent_client_leaves`, `pass_through_stops_one_interval_after_a_silent_client_leaves` (relay level); `tests/server_http.rs` `client_disconnect_cancels_upstream`, new: `client_disconnect_cancels_upstream_in_pass_through` (whole response, with a control) | pass |
| **An event stream response carries stream headers** — streamed chat completion | `src/server/stream.rs` `relay_response`, the two `headers.insert` calls | `tests/server_http.rs` `chat_streaming_happy_path` | pass |
| **An event stream response carries stream headers** — streamed Responses answer | same | `tests/server_http.rs` `responses_passes_through_without_done_injection` (added assertion) | pass |
| **No fixed size limit on an event** — an 11 MiB event | `src/relay.rs` `SseEventReader` (`read_until` into a growable buffer, no cap) | `rewrite_has_no_token_size_cap` | pass |

Tests added that hold the code to behavior in no scenario: `rewrite_stops_when_the_client_is_already_gone` (the write to a client that left before the first write fails), `rewrite_reads_crlf_comments_and_multiline_data` and `rewrite_flushes_trailing_delta_event_without_blank_line` (rewrite twins of framing tests that could not be written at the HTTP level), `pass_through_zero_keepalive_interval_disables_pings` (Decision 4). Together with the six cited above that is the twelve new tests.

The whole-response tests bind loopback ports and run against real timers; the relay-level timing tests use a paused tokio clock, so their instants are exact.

## Decision register

Open decisions. Each is a place where the code does something no document decides. None is resolved in the spec.

| # | Question | What the code does today | Recommendation |
| --- | --- | --- | --- |
| D1 | Should a client be able to tell a chat stream that was cut short from one that completed? | When the upstream closes a rewritten stream cleanly without the sentinel, the client gets the sentinel and nothing else, the same as after a complete answer. A failed read gets a stream error event first; a clean early close does not. ADR 002 §3 says clients "can distinguish clean completion from error truncation"; for this case they cannot. | Treat as a defect. In a separate change, end a rewritten stream with a stream error event when the upstream closes before the event that completes the response was seen. That is a behavior change and needs its own review. |
| D2 | Should a client of `/v1/responses` be able to tell a truncated answer? | No. A pass-through stream ends as the upstream ended it, on a clean close or a failed read alike. ADR 003 §7 decides that nothing is injected, because the Responses protocol has no sentinel and an error event would be foreign to it; the failure goes to the proxy's log. | Keep. Record it as a known limit. A client that needs to know must look for the upstream's own final event. |
| D3 | Are `event:`, `id:` and `retry:` lines dropped on purpose? | Yes, in both kinds of stream: only `data:` lines are kept. #5 records this for pass-through and was deferred on purpose. | Keep #5 open and decide it with the Responses capability. The spec says only that an event's data is sent on. |
| D4 | Does this capability say anything about a router? | No. A router forwards the backend's bytes without reading events: no keepalive is added and no error event can be written. | Nothing to decide here. Name it when the account-routing capability is recovered. |
| D5 | How long after a client leaves is its upstream request ended? | At the next write to that client, so within one keepalive interval when the upstream is silent. The whole-response tests allow 5 s with a 50 ms interval. | Keep. The one-interval bound is worth a line in the operational capability, next to the keepalive flag. |
| D6 | Is the text of a stream error event meant for clients? | It is `"stream error: "` followed by the error's own display text: for a failed read, the I/O error; for a bad event, the transformer's message. | Decide with the chat-completions capability, which owns the shape of what a client receives. |

## Risks / Trade-offs

- [A requirement reads as a promise the owner does not want to keep] → Nothing is archived until the owner ratifies. The `baseline-ratified` action in `openspec/config.yaml` blocks archive without a record, and the last task in `tasks.md` links it.
- [A test is cited for more than it shows] → The mutation checks in Decision 2, with their two recorded limits. The reviewer should read each cited test's assertions against its row.
- [The evidence table goes stale] → It names a commit and is a record of one measurement, not a live check. The tests are the durable part.
- [Later capabilities inherit this shape, including its mistakes] → #42 reviews the method once this change has been through review, before the other packages start.

## Open Questions

- Should the mutation check become a committed script, so the other capability packages can run it? It lives outside the repository for now. Decide in #42.
- In a pass-through stream, are events after the sentinel relayed? The loop has no special case for the sentinel in that position, so they are. Nothing pins it and no document says which is right. Not a requirement until decided; raise it with the Responses capability.
- In a pass-through stream, an event whose data is empty is skipped. Same status.
