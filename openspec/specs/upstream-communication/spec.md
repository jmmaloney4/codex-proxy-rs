# upstream-communication Specification

## Purpose

A backend sends each client request to the upstream and passes the upstream's answer back to the client. This capability is what a client can count on about that answer reaching them: which answers arrive as the upstream sent them, and what stands between a client and the upstream.

It draws one line the other capabilities rest on. An answer that is an event stream is carried by streaming relay, and what its events mean belongs to chat completions or to the Responses API. Any other answer is not interpreted at all: it is the upstream's answer, and the client gets it as it came.

The requirements below are what this capability promises. The rest of the exchange, including the request a backend makes and how a refusal is passed on, is not promised here until it has a requirement.

## Requirements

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
