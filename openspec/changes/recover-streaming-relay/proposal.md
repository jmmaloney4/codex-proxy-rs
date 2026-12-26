# Proposal

## Why

Nothing under `openspec/` yet says how the proxy carries a streamed answer to a client. That behavior exists, is tested and has two accepted ADRs (002 and 003), but someone changing the relay has to read the code to learn what clients depend on. This is also the first capability recovered, so its shape is what the other eleven will be checked against (#34).

## Story

This is a recovered baseline: every requirement below describes behavior that exists on `main` today, and this change adds none.

A client that asks for a streaming answer relies on three things. The events arrive as they were sent. The connection is not dropped while the upstream takes its time. The end of the stream is unambiguous. Today a client of `/v1/chat/completions` gets a stream that always ends with the sentinel, with an event that says so first when the stream fails. A client of `/v1/responses` gets the upstream's events as they came, with keepalives added and nothing else. After this change those promises are written where a reader can find them, each tied to the test that holds the code to it.

The person who changes the relay gets something as well: a list of the places where what the code does was never decided. One matters to clients. When the upstream closes a chat stream cleanly but early, the client gets a normal-looking ending and cannot tell that the answer was cut short.

## What Changes

- Adds the `streaming-relay` capability: nine requirements on how an event stream is carried in a backend (framing, keepalive, how each kind of stream ends, client disconnect, response headers, event size).
- Adds characterization tests where no existing test established a scenario: upstream read failures in both kinds of stream, CRLF and multi-line input, an unclosed last event, keepalive timing relative to the last write, a client that is already gone, and the headers of a streamed Responses answer.
- Adds the root glossary (client, upstream, backend, router) and this capability's own.
- Changes no production code and no behavior.

## Capabilities

### New Capabilities
- `streaming-relay`: how a backend carries an upstream server-sent-event stream to a client.

### Modified Capabilities

None.

## Impact

`openspec/` (one spec, two glossaries); `tests/relay.rs` and `tests/server_http.rs` (added tests). Read with ADR 002, ADR 003 and #5. Tracker: #36; parent #34.
