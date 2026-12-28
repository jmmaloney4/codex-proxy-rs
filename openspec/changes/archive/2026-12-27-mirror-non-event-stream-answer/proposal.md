# Proposal

## Why

`src/server/responses.rs` already sends on a success answer that is not an event stream: when the upstream answers 200 with any other content type, `mirror_success_response` gives the client the upstream's body. ADR 004, item 8, records this as a deliberate divergence from the Go proxy, which emptied such a body.

The chat handler, `src/server/chat.rs`, has no such check. The proxy asks the upstream for a stream whatever the client asked for, so it matters what happens when the upstream answers with the finished object instead:

- A client that asked to stream gets stream headers and `data: [DONE]` alone. The relay finds no event in the body.
- A client that did not ask to stream gets a completion with no content and `finish_reason: "stop"`: an empty answer that looks complete.

The ratified `streaming-relay` baseline keeps the first case out of its requirements and lists it in its decision register as D7, with the recommendation to treat it as a defect. The owner decided on 2026-12-27 that it is one (#45). The second case was found while fixing the first and has the same cause.

## Story

This is not a recovered baseline. The chat endpoints behave differently after this change.

A client asks a backend for a chat completion. The backend asks the upstream for a stream, whether or not the client wanted one, and the upstream answers 200 with the finished object instead of a stream. What the client should get is that object: the upstream produced an answer and the proxy has nothing to add to it. Today a client that asked to stream gets an empty stream and a client that did not gets an empty completion. After this change both get the upstream's answer with its content type, as a client of `/v1/responses` already does.

## What Changes

- `src/server/chat.rs` checks whether the upstream's answer is an event stream, and sends on the answer when it is not. One check, ahead of both chat paths.
- Adds one requirement, with three scenarios, to a new capability, `upstream-communication`. #38 recovers the rest of that capability.
- Modifies `streaming-relay`: the scenario for a streamed chat completion now says the upstream answered with an event stream. Until now it said only that the upstream answered 200, which this change makes false.
- Adds three tests to `tests/server_http.rs`. One of them replaces the test the baseline added to observe the defect.
- Changes nothing in `/v1/responses`. Its handler already behaves this way; its test is the control for the other two.

## Capabilities

### New Capabilities
- `upstream-communication`: how a backend passes an upstream's answer on to the client. It holds one requirement for now.

### Modified Capabilities
- `streaming-relay`: one scenario's condition narrows (an event stream response's headers).

## Impact

Code: `src/server/chat.rs`, one added check and no removed line. Specs: two deltas, and a Purpose for the new capability when it is archived. Tests: `tests/server_http.rs`.

One behavior a client can see: for such an answer, a streamed chat completion now comes with content type `application/json` instead of `text/event-stream`. A client that reads the answer strictly as a stream of events will now fail to parse it, where before it read an empty answer as a complete one.

Read with ADR 004 item 8, #38 and #45. Tracker: #34.
