# streaming-relay Specification

## Purpose

A client that asks for a streaming answer keeps one response open while the answer is being produced. A backend carries the upstream's event stream to that client over the open response, and this capability is what the client can count on about how the stream is carried.

It settles what counts as one event, keeps the connection from looking idle while the upstream has nothing to send, and says how each kind of stream ends. The two kinds end differently, on purpose. A rewritten stream always ends with the sentinel, so a client of chat completions is never left with a connection that closes without an ending; when the stream fails, an event says so first — and a stream that ends before the answer is complete has failed, whether the upstream broke off, said nothing at all, or reported the answer itself as failed. A pass-through stream ends as the upstream ended it, because the Responses protocol has no sentinel of its own and an invented one would corrupt it.

What the events mean is not decided here. Which upstream event becomes which chat-completion chunk belongs to chat completions, and what a Responses event contains belongs to the Responses API. This capability is about the carriage only, and only an event stream is carried. When the upstream answers with anything else, the answer belongs to upstream communication, which says the client gets it as it came. A router does not carry streams itself: it forwards what a backend already sent.

## Requirements

### Requirement: An event's data lines are kept
The proxy SHALL send each event it forwards as one event whose data is written with one `data:` line per line of that data.

#### Scenario: An event whose data spans several lines
- **WHEN** the upstream sends one event whose data is split over two `data:` lines
- **THEN** the client receives one event with the same two `data:` lines and nothing between them

### Requirement: Upstream framing variations are accepted
The proxy SHALL accept comment lines, CRLF line endings, and a last event with no closing empty line and no final newline when it reads an upstream event stream.

#### Scenario: Comment lines and CRLF line endings
- **WHEN** the upstream sends a comment line and an event with CRLF line endings
- **THEN** the event reaches the client exactly as it would have with LF line endings and no comment line

#### Scenario: Last event left unclosed
- **WHEN** the upstream ends with an event that has no closing empty line and no final newline
- **THEN** that event still reaches the client

### Requirement: A rewritten stream ends with the sentinel
The proxy SHALL send the sentinel as the last event of every rewritten stream.

#### Scenario: Upstream sends the sentinel and then another event
- **WHEN** the upstream sends the sentinel followed by another event
- **THEN** the client receives nothing after the sentinel

#### Scenario: The upstream's sentinel comes before the answer is complete
- **WHEN** the upstream sends the sentinel before a completing event
- **THEN** the sentinel is the last event the client receives, and no stream error event precedes it

#### Scenario: Upstream ends without the sentinel
- **WHEN** the upstream closes the stream after a completing event, without sending the sentinel
- **THEN** the sentinel is the last event the client receives, and no stream error event precedes it

#### Scenario: Upstream sends no event
- **WHEN** the upstream closes the stream without sending any event
- **THEN** the sentinel is the last event the client receives, and a stream error event precedes it

#### Scenario: A passed-through chunk carries a finish reason
- **WHEN** a rewritten stream's last event is a chat-completion chunk that carries a finish reason, and the upstream then closes the stream
- **THEN** the sentinel is the last event the client receives, and no stream error event precedes it

### Requirement: A failed rewritten stream reports the failure
When a rewritten stream cannot continue, the proxy SHALL send a stream error event and then the sentinel.

#### Scenario: An event is not valid JSON
- **WHEN** the upstream sends an event whose data is not valid JSON
- **THEN** the client receives a stream error event, then the sentinel, and no other event after that

#### Scenario: The upstream cannot be read
- **WHEN** reading the upstream stream fails
- **THEN** the client receives a stream error event, then the sentinel

#### Scenario: The upstream stops before the answer is complete
- **WHEN** the upstream closes the stream cleanly before a completing event and without sending the sentinel
- **THEN** the client receives a stream error event, then the sentinel, and no other event after that

### Requirement: Nothing is added to a pass-through stream
The proxy SHALL NOT send an event the upstream did not send in a pass-through stream, including the sentinel and the stream error event.

#### Scenario: Upstream ends without the sentinel
- **WHEN** the upstream closes a pass-through stream without sending the sentinel
- **THEN** the client receives no sentinel

#### Scenario: Upstream sends the sentinel
- **WHEN** the upstream sends the sentinel in a pass-through stream
- **THEN** the client receives it

#### Scenario: The upstream cannot be read
- **WHEN** reading a pass-through stream fails
- **THEN** the stream ends after the events already sent, with no event added

### Requirement: The client is kept connected while nothing is written
The proxy SHALL write a keepalive into an event stream whenever nothing has been written to the client for one keepalive interval.

#### Scenario: The upstream is silent
- **WHEN** the stream has begun and one keepalive interval passes with nothing written to the client
- **THEN** the first bytes the client receives are a keepalive

#### Scenario: The upstream resumes after a keepalive
- **WHEN** the upstream sends an event after one or more keepalives
- **THEN** the event's output is sent after the keepalives and the stream ends as it would have without them

#### Scenario: Writes keep arriving within the interval
- **WHEN** the time between two writes to the client stays shorter than the keepalive interval
- **THEN** the client receives no keepalive

### Requirement: A departing client ends the upstream request
The proxy SHALL stop reading the upstream event stream once the client of that stream has gone away.

#### Scenario: Client disconnects while the upstream is silent
- **WHEN** the client closes the connection while the upstream is sending nothing
- **THEN** the upstream request is ended

### Requirement: An event stream response carries stream headers
The proxy SHALL send an event stream with content type `text/event-stream; charset=utf-8` and cache control `no-cache`.

#### Scenario: Streamed chat completion
- **WHEN** a client asks for a streamed chat completion and the upstream answers with an event stream
- **THEN** the response has content type `text/event-stream; charset=utf-8` and cache control `no-cache`

#### Scenario: Streamed Responses answer
- **WHEN** a client asks for a streamed Responses answer and the upstream answers with an event stream
- **THEN** the response has content type `text/event-stream; charset=utf-8` and cache control `no-cache`

### Requirement: No fixed size limit on an event
The proxy SHALL NOT reject an upstream event for its size.

#### Scenario: An 11 MiB event
- **WHEN** the upstream sends one event carrying an 11 MiB text delta
- **THEN** the delta reaches the client and the stream ends with the sentinel
