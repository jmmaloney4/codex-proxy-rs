# streaming-relay glossary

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

**Completing event**:
The upstream event after which a rewritten stream's answer is complete: the upstream's `response.completed`, or a chat-completion chunk the relay passes through that carries a non-empty finish reason. A sentinel the upstream sends ends a stream cleanly without one.
_Avoid_: terminal event, done event, finish event, EOF event
