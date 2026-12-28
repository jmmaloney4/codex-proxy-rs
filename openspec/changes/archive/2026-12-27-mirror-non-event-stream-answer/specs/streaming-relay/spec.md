## MODIFIED Requirements

### Requirement: An event stream response carries stream headers
The proxy SHALL send an event stream with content type `text/event-stream; charset=utf-8` and cache control `no-cache`.

#### Scenario: Streamed chat completion
- **WHEN** a client asks for a streamed chat completion and the upstream answers with an event stream
- **THEN** the response has content type `text/event-stream; charset=utf-8` and cache control `no-cache`

#### Scenario: Streamed Responses answer
- **WHEN** a client asks for a streamed Responses answer and the upstream answers with an event stream
- **THEN** the response has content type `text/event-stream; charset=utf-8` and cache control `no-cache`
