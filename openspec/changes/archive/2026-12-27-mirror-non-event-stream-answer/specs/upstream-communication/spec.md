## ADDED Requirements

### Requirement: A success answer that is not an event stream is sent on as it came
On a backend, when the upstream answers a request with success and a body that is not an event stream, the proxy SHALL send the client that body unchanged, with the content type the upstream sent.

#### Scenario: A chat completion request that asked for a stream
- **WHEN** a client asks a backend for a streamed chat completion and the upstream answers 200 with a body that is not an event stream
- **THEN** the client receives the upstream's body unchanged, with the upstream's content type

#### Scenario: A chat completion request that did not ask for a stream
- **WHEN** a client asks a backend for a chat completion without asking for a stream, and the upstream answers 200 with a body that is not an event stream
- **THEN** the client receives the upstream's body unchanged, with the upstream's content type

#### Scenario: A Responses request that asked for a stream
- **WHEN** a client asks a backend for a streamed Responses answer and the upstream answers 200 with a body that is not an event stream
- **THEN** the client receives the upstream's body unchanged, with the upstream's content type
