# Glossary

## shared

### Added

**Client**:
A program that calls the proxy's HTTP API.
_Avoid_: caller, consumer, user, downstream

**Upstream**:
The OpenAI Codex service that a backend sends a client's request to.
_Avoid_: Codex backend, backend-api, the backend

**Backend**:
An instance of the proxy that holds one account's credentials and turns client requests into upstream requests.
_Avoid_: server, node, pod

**Router**:
An instance of the proxy that sends each client request to one of several backends and returns its answer.
_Avoid_: gateway, proxy mode

## streaming-relay

### Added

**Event stream**:
A response, sent by a backend, in server-sent-events format, made of events.
_Avoid_: SSE response, SSE stream, the stream

**Rewritten stream**:
An event stream in which the upstream's events are replaced by chat-completion chunks. A streamed chat completion is one.
_Avoid_: rewrite relay, chat stream, transformed stream

**Pass-through stream**:
An event stream in which each upstream event's data is sent on as it arrived and nothing else about the event is kept. A streamed Responses answer is one.
_Avoid_: raw pass-through, verbatim, wire-exact, byte-for-byte

**Sentinel**:
The event whose data is `[DONE]`, which ends a rewritten stream.
_Avoid_: DONE marker, terminator, done frame

**Stream error event**:
The event a backend sends before the sentinel when a rewritten stream cannot continue. Its data is a JSON object with one field, `error`.
_Avoid_: error frame, error chunk

**Keepalive**:
A comment line that a backend writes into an event stream when it has written nothing to the client for one keepalive interval.
_Avoid_: ping, heartbeat

**Keepalive interval**:
The configured time without a write to the client after which a keepalive is written.
_Avoid_: idle timeout, keepalive timeout
