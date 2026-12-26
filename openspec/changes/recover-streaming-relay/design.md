# Design

## Overview

This change writes down a capability the code already has. The design work was deciding what counts as established: a requirement is in the spec only if production code enforces it and a test fails when that code stops doing so. Where behavior exists but nothing decides whether it is wanted, it stays out of the spec and sits in the register below with a recommendation. No production code changes.

## Context

See `proposal.md` — Why. The relay is `src/relay.rs`: `SseEventReader` reads one event at a time, `rewrite_sse_stream_with_callback` and `pass_through_sse_stream` are the two loops, and `src/server/stream.rs::relay_response` runs a loop in a detached task and pipes its output into the HTTP response body. ADR 002 records why the sentinel, the error event, the keepalive and the absence of a size cap exist; ADR 003 records why the loops are built as they are. Neither says what a client may count on in the cases the register lists.

Constraint that shaped the evidence: the characterization tests could not touch `src/`. They call the public relay functions with in-memory readers and writers, and where a whole response matters they drive the router against a loopback upstream (`tests/support/mod.rs`).

## Goals / Non-Goals

**Goals:**

- One evidence row per scenario in `specs/streaming-relay/spec.md`, each naming the code that enforces it and the test that pins it.
- Tests that can fail. A test that passes against the real code and against a broken copy of it proves nothing, so the new relay tests were run against deliberately broken copies of `src/relay.rs`.
- A written record of the behavior no document decides, or that an ADR decides but a reader of the spec would look for, for the owner to accept, reject or defer.

**Non-Goals:**

- Changing any behavior, including behavior the register calls a suspected defect.
- Deciding what an upstream event means. Which event becomes which chat-completion chunk is the chat-completions capability; what a Responses event contains is the Responses capability.
- How a router forwards bytes. A router returns what a backend already sent and has no relay of its own (`src/router.rs` uses `proxy_response` only); that belongs to the account-routing capability.
- The operator's side of the keepalive: its default, its command-line flag, and the refusal of a zero interval. Those belong to the operational capability (#40).

## Decisions

### 1. Tests first, then the spec, and both before this document

The spec was drafted from the code and ADRs, then each scenario was checked against the tests that existed. Where no test could tell the behavior from its absence, a test was added. The commits on the branch reflect that order: `3d958c8` holds the first tests and the spec delta, `390e47d` the tests added after the independent review (Decision 5). The evidence table below names `390e47d`.

*Alternative considered:* write the spec from the ADRs and cite the existing tests. Rejected after reading the tests: `rewrite_flushes_trailing_event_without_blank_line` feeds `data: [DONE]` with no closing blank line and asserts the sentinel, but the relay writes the sentinel at the end of every stream, so the assertion holds whether or not the last event was read. The same trap caught two of the first tests this change added; see Decision 5.

### 2. A mutation check for every new test that pins relay logic

Each new test was run against a copy of `src/relay.rs` with the behavior it cites removed. All reverted; `git status` shows no change under `src/`.

| Test | Copy of the code it fails on |
| --- | --- |
| `rewrite_upstream_read_error_emits_error_event_then_done` | the error event is not written when an upstream read fails |
| `rewrite_keepalive_fires_one_interval_after_the_last_write` | a keepalive does not restart the interval; separately, the loop returns after its first keepalive |
| `pass_through_upstream_read_error_ends_without_injection` | the sentinel is written when an upstream read fails |
| `pass_through_flushes_trailing_event_without_blank_line` | the last unclosed line is dropped at end of stream |
| `rewrite_flushes_trailing_delta_event_without_blank_line` | the last unclosed line is dropped at end of stream |
| `rewrite_reads_crlf_comments_and_multiline_data` | none that it can see (two limits below) |
| `pass_through_accepts_crlf_comments_and_multiline_data` | the carriage return is kept; separately, the data lines are joined with a space |
| `pass_through_reconstructs_multiline_events_with_per_line_data_prefix` (an older test, checked because the spec relies on it) | the data lines are joined with nothing |
| `rewrite_keepalive_counts_from_the_last_event_write` | an event's write does not restart the keepalive clock |
| `pass_through_resumes_after_a_keepalive` | the pass-through loop returns after its first keepalive |
| `rewrite_keepalive_inside_an_event_loses_nothing` | a partly read line is not kept across a keepalive |
| `pass_through_keepalive_inside_an_event_loses_nothing` | a partly read line is not kept across a keepalive |
| `rewrite_stops_when_the_client_is_already_gone` | a failed write of an event is ignored |

Two copies were *expected* to leave `rewrite_reads_crlf_comments_and_multiline_data` green, and did. They are limits of what that test can show, not gaps in the behavior:

- With the carriage return kept, the test still passes. The rewrite joins an event's data lines and parses the result as JSON, and a carriage return is whitespace to that parser. Only the pass-through test pins that the carriage return is removed.
- With the branch for comment lines deleted, the test still passes. Only lines with a `data:` prefix contribute to an event, so a comment line contributes nothing with or without that branch.

Not mutation-checked: the two `*_one_interval_after_a_silent_client_leaves` tests (the harness has no copy that leaves their instant unchanged but the upstream held), the whole-response tests (the harness drives `tests/relay.rs` only), and `pass_through_zero_keepalive_interval_disables_pings` (no scenario cites it).

### 3. The client-disconnect scenario gets a control

`client_disconnect_cancels_upstream` existed and asserts that the upstream channel closes after the client goes. Nothing in it showed that the channel would have stayed open otherwise. The pass-through twin added here, `client_disconnect_cancels_upstream_in_pass_through`, first waits 300 ms with the client connected (six keepalive intervals in the test state) and asserts the channel is still open, then drops the client. The relay-level tests for the same scenario wrap the upstream reader so the test can see it was dropped.

What the whole-response tests do not show: the client side is a dropped response body inside the process, not a closed socket. No test here closes a real TCP connection.

### 4. Requirements stop where an operator can reach

With a zero keepalive interval no keepalive is written (`zero_keepalive_interval_disables_pings_without_busy_looping`, `pass_through_zero_keepalive_interval_disables_pings`). That is not in the spec, because no operator can configure it: the command line rejects zero (`src/config.rs`, `keepalive_secs`, `range(1..)`, for the flag and the environment variable alike). `RelayConfig` is a public type, so a library caller could still set it. The comment on that field gives the reason for the refusal, which is itself an unrecorded requirement: the keepalive is also how a silent stream notices that its client left. The refusal has no test of its own; that is a gap for #40.

### 5. An independent review before ratification

A reviewer who had not written the table read every cited test against its row (task 3.1). Their findings, and what each changed:

| Finding | Change |
| --- | --- |
| No test showed an event write moving the keepalive deadline; every test's last write coincided with the relay's start. | Added `rewrite_keepalive_counts_from_the_last_event_write`. |
| "The upstream resumes after a keepalive" was pinned only by the sentinel, which the loop writes whether or not it read anything after the keepalive. No pass-through test sent an event after a keepalive. | The rewrite timing test now resumes with an event that produces a finish chunk. Added `pass_through_resumes_after_a_keepalive`. |
| Nothing exercised a keepalive landing between the halves of one event. | Added `rewrite_keepalive_inside_an_event_loses_nothing` and its pass-through twin. |
| D1 said a client cannot tell a truncated chat stream from a complete one. A complete one carries a chunk with a finish reason first. | D1 narrowed to a client that waits only for the sentinel. |
| The register listed four items as undecided that an ADR decides. | Split into "decided elsewhere" and "open". |
| A streamed chat request answered with a non-event-stream body was nowhere in the record. | Observed with a test and listed as D7. |
| Several framing and backpressure limits were nowhere in the record. | Listed under Known limits. |
| Counts, a wrong spec path in a test comment, a scenario whose WHEN clause was narrower than its requirement, and "events as they came" in the proposal. | Corrected. |

## Evidence

Named commit: `390e47d` (on top of `f15cb16`). `cargo test --locked -- --test-threads=2` there: 331 passed, 0 failed, 331 discovered. `tests/relay.rs` 33, `tests/server_http.rs` 23. Before this change, at `a04e912`: 314 passed, 18 and 21. "New" marks a test this change adds; "added assertion" marks lines added to an existing test.

| Requirement and scenario | Code that enforces it | Test that pins it | Result |
| --- | --- | --- | --- |
| **An event's data lines are kept** — an event whose data spans several lines | `src/relay.rs` `write_data_frame` (one `data:` line per line of the payload), called by `pass_through_sse_stream` | `tests/relay.rs` `pass_through_reconstructs_multiline_events_with_per_line_data_prefix`; new: `pass_through_accepts_crlf_comments_and_multiline_data` | pass |
| **Upstream framing variations are accepted** — comment lines and CRLF line endings | `src/relay.rs` `SseEventReader::process_line` (skips `:` lines, strips one trailing `\r`) | new: `tests/relay.rs` `pass_through_accepts_crlf_comments_and_multiline_data` (output compared in full); new: `rewrite_reads_crlf_comments_and_multiline_data` (the event's output reaches the client; see the two limits in Decision 2) | pass |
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
| **The client is kept connected while nothing is written** — the upstream resumes after a keepalive | the keepalive arm `continue`s and the loop reads again; `SseEventReader` keeps a partly read event across the interrupted read (ADR 003 §2) | new: `rewrite_keepalive_fires_one_interval_after_the_last_write` (a finish chunk after two keepalives), `pass_through_resumes_after_a_keepalive`, `rewrite_keepalive_inside_an_event_loses_nothing`, `pass_through_keepalive_inside_an_event_loses_nothing` | pass |
| **The client is kept connected while nothing is written** — writes keep arriving within the interval | `src/relay.rs` `last_write`, reset after every write; `keepalive_deadline` | new: `rewrite_keepalive_counts_from_the_last_event_write` (event written 14 s in, keepalive at 29 s); new: `rewrite_keepalive_fires_one_interval_after_the_last_write` (no keepalive before one interval); `rewrite_does_not_keepalive_while_actively_streaming` | pass |
| **A departing client ends the upstream request** — client disconnects while the upstream is silent | `src/server/stream.rs` `relay_response` (the response body is a pipe to the relay; a dropped body fails the relay's next write); `src/relay.rs` keepalive arm, `map_err(RelayError::DownstreamWrite)`; the return drops the upstream reader, which cancels the request (ADR 004) | new: `rewrite_stops_one_interval_after_a_silent_client_leaves`, `pass_through_stops_one_interval_after_a_silent_client_leaves` (return, instant, and the reader dropped); `tests/server_http.rs` `client_disconnect_cancels_upstream`, new: `client_disconnect_cancels_upstream_in_pass_through` (whole response, the second with a control) | pass |
| **An event stream response carries stream headers** — streamed chat completion | `src/server/stream.rs` `relay_response`, the two `headers.insert` calls | `tests/server_http.rs` `chat_streaming_happy_path` | pass |
| **An event stream response carries stream headers** — streamed Responses answer | same | `tests/server_http.rs` `responses_passes_through_without_done_injection` (added assertion) | pass |
| **No fixed size limit on an event** — an 11 MiB event | `src/relay.rs` `SseEventReader` (`read_until` into a growable buffer, no cap) | `rewrite_has_no_token_size_cap` | pass |

Seventeen tests were added. Fourteen are cited above (thirteen in `tests/relay.rs`, one in `tests/server_http.rs`). The other three hold the code to behavior in no scenario: `rewrite_stops_when_the_client_is_already_gone` (the write to a client that left before the first write fails, and the upstream is let go of), `pass_through_zero_keepalive_interval_disables_pings` (Decision 4), and `chat_streaming_gets_only_the_sentinel_when_upstream_answers_json` (D7; an observation, so that the register rests on one).

The whole-response tests bind loopback ports and run against real timers; the relay-level timing tests use a paused tokio clock, so their instants are exact.

## Decision register

### Decided elsewhere

Not open. Recorded because a reader of the spec will look for them and find nothing.

| # | Question | Decided by |
| --- | --- | --- |
| A1 | Can a client of `/v1/responses` tell a truncated answer from a complete one? No. A pass-through stream ends as the upstream ended it, on a clean close or a failed read alike. | ADR 003 §7: nothing is injected, because the Responses protocol has no sentinel; the failure goes to the proxy's log. |
| A2 | Are `event:`, `id:` and `retry:` lines dropped on purpose? Yes, in both kinds of stream: only `data:` lines are kept. | ADR 003 §2. #5 asks whether pass-through should keep them and was deferred; decide it with the Responses capability. The spec says only that an event's data is sent on. |
| A3 | How is a departed client noticed? Its next write fails, the loop returns, and the upstream reader is dropped. | ADR 004. |
| A4 | What does a stream error event look like? Data `{"error":"stream error: <message>"}`. | ADR 002 §3. |

### Open

Each is a place where the code does something no document decides. None is resolved in the spec.

| # | Question | What the code does today | Recommendation |
| --- | --- | --- | --- |
| D1 | Should a client that waits only for the sentinel be able to tell a chat stream that was cut short from one that completed? | When the upstream closes a rewritten stream cleanly without the sentinel, the client gets the sentinel and nothing else. A complete answer carries a chunk with a finish reason before the sentinel; a cut-short one carries none, and no event says so. A failed read does get a stream error event first; a clean early close does not. ADR 002 §3 says clients "can distinguish clean completion from error truncation". | Treat as a defect. In a separate change, end a rewritten stream with a stream error event when the upstream closes before the event that completes the response was seen. That is a behavior change and needs its own review. |
| D5 | Is the delay before a departed client's upstream request is ended bounded in writing anywhere? | No. In practice it is the next write to that client: within one keepalive interval when the upstream is silent, and at the next event otherwise. | Keep the behavior. State the one-interval bound in the operational capability, next to the keepalive flag. |
| D6 | Is the text after `stream error:` meant for clients to read? | It is the error's own display text: for a failed read, the I/O error; for a bad event, the transformer's message. | Decide with the chat-completions capability, which owns the shape of what a client receives. |
| D7 | What should a streamed chat request get when the upstream answers 200 with a body that is not an event stream? | Stream headers and the sentinel, nothing else: the relay finds no event in the body. The Responses handler mirrors such a body to the client instead (`src/server/responses.rs`, the `is_event_stream` check). Observed by `chat_streaming_gets_only_the_sentinel_when_upstream_answers_json`. | Treat as a defect. In a separate change, mirror the body as the Responses handler does. |

## Known limits

Client-visible, read from the code, not tested, and not requirements. Listed so that no one mistakes their absence from the spec for an oversight.

- A byte-order mark at the start of the upstream body makes the first line fail its `data:` prefix match. The first event loses that line, and is dropped if it had no other.
- A line reading `data` with no colon, which the server-sent-events format defines as an empty data line, is ignored. A line of only spaces ends the event.
- The relay waits for each write to finish before it reads or keeps the client alive. A client that reads slowly holds back its own stream and the upstream with it.
- When an upstream event and the keepalive deadline are ready at the same instant, either can be written first, so a keepalive may precede an event that arrived exactly on time.

## Risks / Trade-offs

- [A requirement reads as a promise the owner does not want to keep] → Nothing is archived until the owner ratifies. The `baseline-ratified` action in `openspec/config.yaml` blocks archive without a record, and the last task in `tasks.md` links it.
- [A test is cited for more than it shows] → The mutation checks in Decision 2, with their recorded limits, and the independent review in Decision 5, which found two such tests in the first draft. The reviewer of this change should still read each cited test's assertions against its row.
- [The evidence table goes stale] → It names a commit and is a record of one measurement, not a live check. The tests are the durable part.
- [Later capabilities inherit this shape, including its mistakes] → #42 reviews the method once this change has been through review, before the other packages start.

## Open Questions

- Should the mutation check become a committed script, so the other capability packages can run it? It lives outside the repository for now. Decide in #42.
- In a pass-through stream, are events after the sentinel relayed? The loop has no special case for the sentinel in that position, so they are. Nothing pins it and no document says which is right. Not a requirement until decided; raise it with the Responses capability.
- In a pass-through stream, an event whose data is empty is skipped. Same status.
