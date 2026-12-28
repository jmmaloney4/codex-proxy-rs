# Design

## Overview

The relay learns whether the answer it has been carrying is complete, and says so when the stream ends before it is. That is one field on the transformer, one read at the end of the relay's loop, and one branch there.

The design work was deciding what "complete" means for a stream that is not made of the upstream's own protocol, what the client gets when it is not, and where the knowledge should live. Each has a second design below.

## Context

See `proposal.md` for why. The relevant code, before this change:

- `src/relay.rs` `rewrite_sse_stream_with_callback` loops over upstream events, hands each to `SSETransformer`, writes what it produces, and after the loop writes the sentinel unconditionally and returns `Ok(())`.
- `src/relay.rs` `terminate_with_error` writes the stream error event and the sentinel. It is reached from two places: an event that cannot be interpreted, and a read failure.
- `src/transform/mod.rs` `SSETransformer::transform` has one case for `response.completed`, which emits the chunk carrying a finish reason. `response.failed` and `response.incomplete` have no case and are swallowed like an unknown event.
- Chat-completion chunks that are not upstream events — the shape an OpenAI-compatible stream sends — reach the relay through two branches, and both are relayed unchanged: `is_openai_chunk` in `src/relay.rs` decides.

ADR 002 §3 records the promise this change makes true. ADR 003 §7 records the other side: nothing is injected into a pass-through stream, so a Responses stream is untouched here.

## Goals / Non-Goals

**Goals:**

- A client of a streamed chat completion can tell an answer that stopped early from one that completed, without waiting for the connection to close.
- The proxy's log says so, not only the stream.
- Every test that cites this behavior fails when the behavior is removed.

**Non-Goals:**

- What the stream error event says when the backend reported a failure or a length cut (#48).
- A non-streamed chat completion whose stream stops early (#49): a decision about a 200's body, not about a stream.
- Whether `response.failed` should end the stream immediately rather than when the upstream closes it after it. Same decision as #48.
- Pass-through streams: nothing is added there, and nothing here changes that.
- The buffered path: `buffer_chat_completion` is not touched.

## Decisions

### 1. The stream says so; the sentinel stays last

**Chosen: a stream error event, then the sentinel.** The client gets one more frame before the sentinel, and the relay returns the failure so the caller logs it.

*Alternative: end the stream without the sentinel.* A client of chat completions is left with a connection that closes with no ending — exactly what garden#796 fixed, and what the ratified requirement "A rewritten stream ends with the sentinel" promises unconditionally.

*Alternative: keep the sentinel alone and return an error anyway.* The operator learns, the client does not. The client is the party that acted on a partial answer.

The sentinel stays last because the requirement is unconditional and because a client that reads the stream to its end has no way to tell "the answer failed" from "the answer was empty" if the two end the same way.

### 2. The transformer knows; the relay reads it once

**Chosen: `SSETransformer.finish_sent`,** set where a chunk carrying a finish reason is produced, cleared by `response.created`.

*Alternative: the relay infers it from the frames it writes.* It would have to parse every frame a second time to find a finish reason, and it would be learning chunk shape — which belongs to chat completions, not to the relay.

*Alternative: a new `TransformResult::Finished` variant.* One caller would want it, and every `match` over the result would change to carry the question.

The field is public, like the transformer's other state. It is read once, at end of stream.

**What counts as completing.** The upstream's `response.completed`, because that is the event that produces the finish chunk. And a passed-through chat-completion chunk that carries a finish reason, because a stream made of those never produces a `response.completed` at all: without it, a stream cut between its finish chunk and a missing sentinel would be reported as failing when the answer was complete. The two branches that relay such a chunk are reached by different events — one for a chunk with no `type`, which fails the event envelope's parse, and one for a chunk whose `type` the transformer does not know — so both record it, and both have a test that fails without them.

**What does not.** A `response.failed` or `response.incomplete` produces no chunk, so the answer is not complete and the stream is reported as stopping early. That is a change for those two cases too: before, they ended as a complete answer. What the backend said is not in the message; that is #48.

### 3. The failure is returned as an upstream read failure

**Chosen: `RelayError::UpstreamRead` with an `UnexpectedEof` cause.**

*Alternative: a new `RelayError::Truncated` variant.* Clearer at the call site. `RelayError` is public, the caller logs it through `Display` and does not match on it, and the io::Error kind already names what happened: the stream ended before its end. A new variant would add a public arm for one caller and one log line.

The error is written best-effort before the return, as `terminate_with_error` does on the paths that already fail: if the client is gone, nothing can be said to it anyway.

### 4. Each test can fail, and fails for the reason it names

Each test was run against a copy of the code without the behavior it cites, and against a control mutation that cannot change what it observes. The script lives outside the repository; the method is the one the `streaming-relay` baseline used.

| Behavior removed | Copy of the code | Test under it | Result |
| --- | --- | --- | --- |
| The early-close branch | `src/relay.rs`, the branch gone: the code before the fix | `rewrite_reports_an_upstream_that_stops_before_the_answer_is_complete` | fails, as it did at `c964e5c` |
| | | `rewrite_ends_cleanly_when_the_upstream_closes_after_the_answer_is_complete` (control) | passes |
| A completing event | `src/transform/mod.rs`, `handle_completed` no longer marks the answer complete | `rewrite_ends_cleanly_when_the_upstream_closes_after_the_answer_is_complete` | fails |
| | | `rewrite_reports_an_upstream_that_stops_before_the_answer_is_complete` (control) | passes |
| A typeless chunk | `src/relay.rs`, the error arm's recording removed | `rewrite_passes_through_openai_chunks_unchanged` | fails |
| | | `rewrite_reports_a_passed_through_stream_cut_before_its_finish_chunk` (control) | passes |
| A chunk of unknown type | `src/relay.rs`, the swallowed branch's recording removed | `rewrite_passes_through_a_chunk_with_an_unknown_type` | fails |
| | | `rewrite_passes_through_openai_chunks_unchanged` (control) | passes |
| A new answer | `src/transform/mod.rs`, `reset_response_state` no longer clears the flag | `rewrite_reports_a_later_answer_cut_short_after_an_earlier_one_completed` | fails |
| | | `rewrite_reports_an_upstream_that_stops_before_the_answer_is_complete` (control) | passes |

Ten runs, five removed behaviors each with a test that depends on it and a control. Both source files were byte-identical after the last run.

One correction the run forced: the first pass of this table had one row wrong in the other direction. Removing the recording from the swallowed branch had been expected to fail `rewrite_passes_through_openai_chunks_unchanged`, and it passed. A chunk with no `type` fails the event envelope's parse and reaches the *error* arm, so the test depends on that one, not on the swallowed branch. The swallowed branch — a chunk whose `type` is unknown to the transformer — had no test, and `rewrite_passes_through_a_chunk_with_an_unknown_type` was added for it.

## Evidence

Named commit: `40adcc5` (tests first at `c964e5c`, fix at `525b330`, the added pass-through test at `40adcc5`). `cargo test --locked -- --test-threads=2` there, in a cargo cache built from empty for this branch: 339 passed, 0 failed, 339 discovered. `tests/relay.rs` 38, `tests/server_http.rs` 26. Before this change, at `5191d76`: 331 discovered, 331 passed, `tests/relay.rs` 33, `tests/server_http.rs` 25.

Rows: one per scenario in `specs/streaming-relay/spec.md` for the two modified requirements. "New" marks a test this change adds; "changed" marks an existing test re-pointed so that its subject stays its subject.

| Requirement and scenario | Code that enforces it | Test that pins it | Result |
| --- | --- | --- | --- |
| **A rewritten stream ends with the sentinel** — upstream sends the sentinel and then another event | `src/relay.rs` `rewrite_sse_stream_with_callback`, the `TransformResult::Done` arm | `rewrite_ends_cleanly_when_the_upstream_sends_the_sentinel` (changed; `rewrite_stops_after_upstream_done` before) | pass |
| **A rewritten stream ends with the sentinel** — upstream ends without the sentinel, after a completing event | `src/transform/mod.rs` `finish_sent`, set in `handle_completed`; the end-of-stream branch of the relay loop | new: `rewrite_ends_cleanly_when_the_upstream_closes_after_the_answer_is_complete`; also `rewrite_flushes_trailing_delta_event_without_blank_line` (changed) | pass |
| **A rewritten stream ends with the sentinel** — a passed-through chunk carries a finish reason | `src/transform/mod.rs` `note_pass_through_chunk`; the two pass-through branches of `src/relay.rs` | new: `rewrite_passes_through_openai_chunks_unchanged` (changed) and `rewrite_passes_through_a_chunk_with_an_unknown_type` (new) | pass |
| **A rewritten stream ends with the sentinel** — upstream sends no event | the end-of-stream branch, reached with nothing written: `terminate_with_error` then the sentinel | new: `rewrite_reports_an_empty_upstream` (replaces `rewrite_emits_done_for_empty_upstream`) | pass |
| **A failed rewritten stream reports the failure** — an event is not valid JSON | `src/relay.rs` `terminate_with_error`, from the transform-error arm | `rewrite_invalid_json_emits_error_event_then_done` | pass |
| **A failed rewritten stream reports the failure** — the upstream cannot be read | `src/relay.rs` `terminate_with_error`, from the upstream-read-error arm | `rewrite_upstream_read_error_emits_error_event_then_done` | pass |
| **A failed rewritten stream reports the failure** — the upstream stops before the answer is complete | the end-of-stream branch: `terminate_with_error` and the returned error | new: `rewrite_reports_an_upstream_that_stops_before_the_answer_is_complete`, `rewrite_reports_a_passed_through_stream_cut_before_its_finish_chunk`, `rewrite_reports_a_failed_answer_rather_than_a_complete_one`, `rewrite_reports_a_later_answer_cut_short_after_an_earlier_one_completed`; whole response: new `tests/server_http.rs` `chat_streaming_reports_an_upstream_that_stops_before_the_answer_is_complete` | pass |

What no scenario cites, and why the tests hold the code to it anyway: the reset of `finish_sent` on `response.created`, which the later-answer test covers; the pass-through of a chunk with an unknown `type`, which is the other of the two branches above and is what its finish reason means.

Limits: every test's upstream is in memory or a loopback mock. No test closes a real socket mid-answer; the effect on the client is the same, but nothing here measures what a network half-close looks like.

## Risks / Trade-offs

- [A client that reads an `error` frame as fatal now raises where it returned partial text] → That is the point of the change. A client that wants the partial answer can keep it: every frame before the error event was already written.
- [Streams that used to end quietly now log an error] → Intended, and it is what tells an operator. The rate is however often upstreams end early; nothing in the repository measures it today.
- [The message does not distinguish a broken connection from a failed or length-cut answer] → Filed as #48, with the bounded-payload precedent from `src/buffered.rs`.
- [A non-streamed chat completion still answers a truncated stream with `finish_reason: "stop"`] → Filed as #49. It needs a decision about a 200's body, so it is not folded into a stream change.
- [The five existing tests changed with the fix] → Each is named in the evidence table or under "What no scenario cites", and each keeps the subject it had. `rewrite_flushes_trailing_delta_event_without_blank_line` became a stronger test of its own subject: the unclosed event is now the one that completes the answer, so dropping it would show up as a truncated stream.

## Open Questions

- Should `response.failed` end a rewritten stream the moment it arrives, rather than when the upstream closes it? With #48.
- Should the pass-through branches share one call site? They are reached by different events and both record the finish reason; merging them would mean one branch that both parses the envelope and relays the chunk. Not a requirement either way.
