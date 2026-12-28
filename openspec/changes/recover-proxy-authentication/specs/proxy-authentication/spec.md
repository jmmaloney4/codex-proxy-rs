# Spec Delta

## Purpose

The proxy's HTTP API is reached by clients that hold one shared secret, the admin key. This capability is what a client can rely on about that boundary: which routes require it, how the key may be presented, what each kind of refusal says, and which routes need no credential at all.

It settles the refusals, because a client's behavior depends on telling them apart. No credential, a wrong credential, and a malformed `Authorization` header are three different answers, and the last names the header rather than the key. It settles the open routes too, so that a health check and a Prometheus scrape need no credential and a client can tell "not allowed" from "no such route".

What the proxy does with an authenticated request is not decided here: how a chat-completions request is turned into an upstream request belongs to the data-plane capabilities, and which backend a router sends it to belongs to account routing. This capability is about the boundary only.

## ADDED Requirements

### Requirement: A request with no credential is refused
The proxy SHALL refuse a request to a gated route that carries no credential, and SHALL NOT forward that request to the upstream or to a backend.

#### Scenario: A gated route in a backend
- **WHEN** a request with no credential reaches `POST /v1/chat/completions`, `POST /v1/responses`, `POST /admin/credentials` or `GET /admin/credentials/status`
- **THEN** the client receives 401 with the body `{"error":"Unauthorized"}`, and the upstream receives nothing

#### Scenario: A gated route in a router
- **WHEN** a request with no credential reaches `POST /v1/chat/completions` or `POST /v1/responses` on a router
- **THEN** the client receives 401 with the body `{"error":"Unauthorized"}`, and no backend receives anything

### Requirement: A credential that does not match is refused
The proxy SHALL refuse a request whose credential is present but does not match the configured admin key, in the same way in either header the key may be carried.

#### Scenario: A wrong key in `Authorization`
- **WHEN** a request carries `Authorization: Bearer <a key that is not the configured one>`
- **THEN** the client receives 401 with the body `{"error":"Unauthorized"}` and nothing is forwarded

#### Scenario: A wrong key in `X-API-Key`
- **WHEN** a request carries `X-API-Key: <a key that is not the configured one>`
- **THEN** the client receives 401 with the body `{"error":"Unauthorized"}` and nothing is forwarded

### Requirement: The key may be carried two ways
The proxy SHALL accept the configured admin key presented either as `Authorization: Bearer <key>`, with the scheme word matched without regard to its case, or as `X-API-Key: <key>`.

#### Scenario: The scheme word in any case
- **WHEN** a request carries `authorization: bearer <key>`, `Bearer <key>` or `BeArEr <key>`
- **THEN** the request is admitted

#### Scenario: The key in `X-API-Key` alone
- **WHEN** a request carries only `X-API-Key: <key>`
- **THEN** the request is admitted, on the data plane of a backend and of a router alike

### Requirement: A malformed `Authorization` header is refused with its own message
The proxy SHALL refuse an `Authorization` header that is not two parts separated by a single space, the first of them the scheme word `bearer`, and SHALL say so rather than saying the credential was wrong.

#### Scenario: No scheme word
- **WHEN** a request carries `Authorization: <a bare key with no scheme word>`
- **THEN** the client receives 401 with the body `{"error":"Invalid Authorization header format"}`

#### Scenario: Another scheme
- **WHEN** a request carries `Authorization: Basic <key>`
- **THEN** the client receives 401 with the body `{"error":"Invalid Authorization header format"}`

#### Scenario: More than two parts, or an empty part
- **WHEN** a request carries `Authorization: Bearer <key> trailing-part` or `Authorization: Bearer  <key>`
- **THEN** the client receives 401 with the body `{"error":"Invalid Authorization header format"}`

### Requirement: With no key configured every gated route is a server error
The proxy SHALL answer every gated route with 500 and `{"error":"Admin API not configured"}` when no admin key is configured, and SHALL treat a configured key of the empty string as none.

#### Scenario: No key configured
- **WHEN** the proxy runs with no admin key and a request reaches any gated route
- **THEN** the client receives 500 with the body `{"error":"Admin API not configured"}`, in a backend and in a router

#### Scenario: An empty key configured
- **WHEN** the proxy runs with an admin key set to the empty string and a client presents the matching empty credential
- **THEN** the client receives 500 with the body `{"error":"Admin API not configured"}`

### Requirement: Three routes need no credential
The proxy SHALL answer `GET /v1/models`, `GET /health` and `GET /metrics` without a credential, and SHALL NOT refuse them because a credential that does not match was presented.

#### Scenario: The open routes, uncredentialed
- **WHEN** a request with no credential reaches `/v1/models`, `/health` or `/metrics`
- **THEN** the client receives 200 with that route's own media type

#### Scenario: The open routes with a wrong credential
- **WHEN** a request carrying a key that does not match reaches `/v1/models`, `/health` or `/metrics`
- **THEN** the client receives 200, as it would with no credential at all

### Requirement: An unknown route is not a refusal
The proxy SHALL answer a request to a path it does not serve with 404 and the JSON body `{"error":"not found"}`, without consulting the admin key.

#### Scenario: An unknown path
- **WHEN** a request with no credential reaches a path the proxy does not serve
- **THEN** the client receives 404 with the body `{"error":"not found"}`

### Requirement: A router does not serve the credential administration routes
The proxy SHALL NOT serve `POST /admin/credentials` or `GET /admin/credentials/status` on a router, which holds no credential store.

#### Scenario: A credentialed request to a credential route on a router
- **WHEN** a request carrying the correct admin key reaches `POST /admin/credentials` or `GET /admin/credentials/status` on a router
- **THEN** the client receives 404 with the body `{"error":"not found"}`, and no backend receives anything

### Requirement: The gate applies to every method on a gated path
The proxy SHALL consult the admin key before the method, so that no method on a gated path is admitted without a credential, and SHALL refuse a credentialed request whose method the route does not serve.

#### Scenario: An uncredentialed request with the wrong method
- **WHEN** a request with no credential reaches a gated path with a method that path does not serve
- **THEN** the client receives 401 with the body `{"error":"Unauthorized"}`

#### Scenario: A credentialed request with the wrong method
- **WHEN** a request carrying the correct admin key reaches a gated path with a method that path does not serve
- **THEN** the client receives 405