# Spec Delta

## Purpose

A router fronts several backends, each holding one account's credentials. This capability is the router's own behavior: which account a conversation is sent to, what happens when that account cannot answer, and what crosses the proxy in each direction.

It settles the failures, because that is where a client's answer comes from. An account that is rate-limited, erroring, or unreachable does not cost the client a failure — the request is handed to another account and the client gets that answer. An account that answers with something the client must fix does cost the client its answer, returned exactly as it was sent. The two are told apart by the status, and the difference is the whole of what a client can predict.

It settles the forwarding too, in both directions, because a router that rewrote a request would be answering on the client's behalf: the request reaches the backend with its path, query and body bytes intact and none of the client's headers but the trace context, and the client gets the backend's status, body and headers minus the ones that must not cross.

What a backend does with a request it is given, and what an answer means, is not decided here. Nor is which account a conversation is *kept* on across turns — that is account affinity, which this capability's choice is the input to.

## ADDED Requirements

### Requirement: New conversations are spread over the accounts
The proxy SHALL send each new conversation to a different account in turn, so that no account receives every new conversation while the others are idle.

#### Scenario: Four new conversations, two accounts
- **WHEN** four requests, each a new conversation, reach a router over two accounts
- **THEN** they are answered alternately by the two accounts, two requests each

### Requirement: An account in cooldown is skipped
The proxy SHALL NOT send a new conversation to an account that has just failed, for as long as that account is cooling down, while an account that is not cooling is available.

#### Scenario: A new conversation after a rate limit
- **WHEN** an account rate-limits one conversation and a new conversation arrives
- **THEN** the new conversation is answered by the other account, and the rate-limited account is asked no further

### Requirement: A failing account hands the request to another
The proxy SHALL send a request to another account when the account chosen for it answers with 429, answers with a 5xx, or cannot be reached, and SHALL return the answer it gets.

#### Scenario: The chosen account is rate-limited
- **WHEN** the account chosen for a request answers 429 and another account is available
- **THEN** the client receives the other account's answer

#### Scenario: The chosen account errors
- **WHEN** the account chosen for a request answers 5xx and another account is available
- **THEN** the client receives the other account's answer

#### Scenario: The chosen account cannot be reached
- **WHEN** the account chosen for a request cannot be reached and another account is available
- **THEN** the client receives the other account's answer

### Requirement: A model tier gate is scoped to that model
The proxy SHALL treat a 400 that says the account's plan does not include the requested model as that account being unable to answer, and SHALL cool it for that model only, leaving it available for other models.

#### Scenario: A gated model, then another model
- **WHEN** an account refuses a model as not on its plan and a new conversation asks for a different model
- **THEN** the gated model's request is answered by the other account, and the other model is still answered by the account that refused the first

### Requirement: An answer the client must act on is returned as received
The proxy SHALL NOT try another account when the chosen account answers with a client error that is not a model tier gate, and SHALL return that answer's status and body unchanged.

#### Scenario: A bad request, a 403 and a 404
- **WHEN** the account chosen for a request answers 400 with a complaint about the request, 403, or 404
- **THEN** the client receives that status and body, and no other account is asked

### Requirement: No more than one alternate account is tried
The proxy SHALL try at most two accounts for one request: the one chosen, and one alternate.

#### Scenario: Three accounts, all rate-limited
- **WHEN** a request reaches a router over three accounts, every one of which answers 429
- **THEN** exactly two of the three accounts are asked, and the client receives a 429

### Requirement: A router with one account returns that account's failure
The proxy SHALL return the failure of the only account it has, rather than answering with one of its own.

#### Scenario: The only account is rate-limited
- **WHEN** a router over one account sends a request and that account answers 429 with a body
- **THEN** the client receives that 429 and that body

### Requirement: A request no account can answer fails at the router
The proxy SHALL answer 500 when no account can answer a request, and SHALL say whether the list held one account or several.

#### Scenario: One account, unreachable
- **WHEN** a router over one unreachable account is asked
- **THEN** the client receives 500 with `{"error":"router: codex account unreachable"}`

#### Scenario: Several accounts, none reachable
- **WHEN** a router over two unreachable accounts is asked
- **THEN** the client receives 500 with `{"error":"router: all codex accounts unreachable"}`

### Requirement: An answer already in hand is returned rather than a failure of its own
The proxy SHALL return the answer it has when the account it tried second cannot be reached, rather than replacing a real answer with a failure.

#### Scenario: The first account answered, the alternate is unreachable
- **WHEN** the chosen account answers 429 and the alternate cannot be reached
- **THEN** the client receives the first account's 429 and its body

#### Scenario: The first account was unreachable, the alternate answered
- **WHEN** the chosen account cannot be reached and the alternate answers 429
- **THEN** the client receives the alternate's 429 and its body

### Requirement: The request reaches the backend unchanged
The proxy SHALL send the chosen account the request's method, its path and query exactly as received, and its body byte for byte, without re-serialising or canonicalising it. The proxy does read the body to learn the model and the conversation, and a body it cannot read as JSON is refused with 400 before any backend is asked.

#### Scenario: A request with a query and non-canonical JSON
- **WHEN** a request with a query string and a body whose spacing and key order are not canonical reaches a router
- **THEN** the backend receives the same method, the same target including the query, and the same body bytes

### Requirement: The client's headers do not reach the backend
The proxy SHALL send the backend its own credential for that account and the W3C trace context, and SHALL NOT forward the client's credential, its conversation identity, its user agent, or any other of the client's headers.

#### Scenario: A client request carrying its own credential and headers
- **WHEN** a request authenticated through `X-API-Key` reaches a router carrying a conversation identity, a user agent, a custom header and a trace context
- **THEN** the backend receives the router's own bearer credential, the content type, the trace context, and none of the client's four headers

### Requirement: The backend's answer is returned minus the headers that must not cross
The proxy SHALL return the backend's status, body and headers to the client, minus any header that must not cross the proxy.

#### Scenario: A backend answer with a cookie
- **WHEN** a backend answers 200 with a body, two ordinary headers and a `set-cookie`
- **THEN** the client receives that status, that body, the two ordinary headers, and no `set-cookie`

### Requirement: An account list is accepted only when every entry is a distinct bare origin
The proxy SHALL refuse an account list in which an entry is missing a slug, is not a bare origin, or names an origin another entry already names.

#### Scenario: An entry that is not a bare origin
- **WHEN** an operator configures an account whose URL carries a path, a query, a port-bearing host with no scheme, or a scheme other than HTTP or HTTPS
- **THEN** the list is refused

#### Scenario: Two slugs, one origin
- **WHEN** an operator configures two accounts with different slugs and the same origin
- **THEN** the list is refused