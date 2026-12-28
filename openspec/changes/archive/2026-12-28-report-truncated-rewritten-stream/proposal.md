# Proposal

## Why

`src/relay.rs` `rewrite_sse_stream_with_callback` writes the sentinel whenever the upstream closes a rewritten stream, whether or not the answer arrived. That is the garden#796 fix, and it is right for the case it was made for: the upstream drops a working stream after the answer is complete, and the client should not be left with a connection that ends without an ending.

It says nothing about the case it does not cover. When the upstream closes *before* the event that completes the answer — after a delta, or without sending any event — the client gets the sentinel alone, so a client that waits only for the sentinel reads a cut-short answer as a complete one. The proxy's own log says nothing either: the relay returns success.

ADR 002 §3 says clients "can distinguish clean completion from error truncation". A clean early close was the case it missed. The ratified `streaming-relay` baseline kept it out of its requirements and listed it as D1 in its decision register with the recommendation to treat it as a defect; the owner decided on 2026-12-27 that it is one (#44).

## Story

This is not a recovered baseline. Streamed chat completions behave differently after this change.

A client asks a backend for a streamed chat completion. The upstream begins the answer, sends part of it, and then stops: the connection ends, with no event that completes the answer and no sentinel. Today the client sees the rest of the answer and then the sentinel, exactly as it sees for a complete answer, and nothing anywhere says otherwise. After this change the client gets a stream error event before the sentinel, and the proxy logs the reason.

An answer the backend reports as failed (`response.failed`) reaches the client the same way. It is an early close as far as the transformer is concerned, because it emits nothing for it, and the stream error event says so. What the backend reported is not in that event; that is #48.

## What Changes

- `src/transform/mod.rs` records whether the answer is complete: on the chunk carrying a finish reason, and on a passed-through chunk that carries one. A new answer clears it.
- `src/relay.rs` reports a stream that ended before that, with the stream error event and the sentinel it already writes for a failed read, and returns the failure to the caller instead of success.
- Modifies two `streaming-relay` requirements: how a rewritten stream ends when the upstream closes without a sentinel, and which endings a failed rewritten stream reports.
- Adds one glossary term, completing event.
- Tests: ten new (nine on the relay, one on the whole HTTP response), one renamed, and six existing tests re-pointed so that they stop asserting the defect or so an orthogonal rule stays their subject. Three of the new ones state the clean endings.
- Changes nothing in a pass-through stream. The Responses API's streams are untouched, and ADR 003 §7 still stands: nothing is injected into them.

## Capabilities

### New Capabilities

None.

### Modified Capabilities
- `streaming-relay`: two requirements modified. One scenario's condition narrows, two scenarios are added, one is unchanged but its outcome is corrected.

## Impact

Code: `src/relay.rs` and `src/transform/mod.rs`. Spec: one capability, plus its glossary. Tests: `tests/relay.rs` and `tests/server_http.rs`.

What a client sees: for such an answer, one frame more than before, `data: {"error":"stream error: upstream closed the stream before the answer was complete"}`, between the answer and the sentinel. A client that reads a frame's `error` as fatal now raises, where before it returned partial text as if it were complete.

Open after this change: what the stream error event should say when the backend reported a failure or a length cut (#48), and what a non-streamed chat completion should do with a truncated stream (#49). Tracker: #34; the defect is #44; ADR 002 §3.
