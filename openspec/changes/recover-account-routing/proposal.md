# Proposal

## Why

A router is the one component of the proxy that decides something on a client's behalf rather than carrying it: which of several accounts answers. Nothing under `openspec/` says how that choice is made, what happens when the account chosen fails, or what a client is told when none of them can answer. ADR 007 §4 promises an outage "degrades to stateless round-robin, never a failed request", and a reader has to take that on trust today.

## Story

This is a recovered baseline: every requirement below describes behavior that exists on `main` today, and this change adds none.

A client sends a request to a router and gets an answer, without knowing or caring which account produced it. What it can rely on: new conversations are spread across the accounts rather than piling onto one; an account that rate-limited the last request is left alone for a while; and when the account chosen for a request cannot answer — it is rate-limited, it is serving an error, or it cannot be reached — the request is handed to another and the client gets that answer instead. What the client does *not* get is the router second-guessing a real answer: a 400 that is not a model-tier gate, a 403 and a 404 come back as the account sent them, because those are the client's to fix. After this change those promises are written where a reader can find them, each tied to the test that holds the code to it.

The operator gets the other half: what the account list must look like to be accepted at all. Every entry must be a bare origin — scheme and host, no path, no query — and two slugs may not name one origin, because a router that spread a conversation across two names for the same backend would be defeating its own affinity. Today that is a startup refusal with no written statement of the rule.

Two things are written down as open questions rather than promises. A model tier gate cools an account for one model, and it is cooled for the model string the request carried byte for byte — so the same model under another spelling is not cooled and will be routed to the account that just refused it. And the router forwards the W3C trace context to the backend but not the conversation identity, which means a backend cannot tell which conversation a request belongs to; whether that is wanted is not decided anywhere.

## What Changes

- Adds the `account-routing` capability: thirteen requirements over how an account is chosen, what a failing account costs the request, what is and is not forwarded, and the shape of the account list.
- Adds characterization tests for every scenario above, over loopback backends: round-robin, cooling, each of the three kinds of failure that hands a request over, the model tier gate's scope, the errors that are returned as received, the two-attempt limit, the two ways nobody answers, the request and headers as a backend sees them, the answer as a client sees it, and the account list's refusals. One further test records the cooldown's model keying as an observation; no scenario cites it.
- Adds this capability's own glossary terms (cooling down, alternate account, model tier gate).
- Changes no production code and no behavior.

## Capabilities

### New Capabilities
- `account-routing`: how a router chooses an account for a conversation, what happens when that account cannot answer, and what crosses the proxy in each direction.

### Modified Capabilities

None. `streaming-relay` is neither new nor modified here: a router returns what a backend already sent and adds nothing to a stream, which this change records as a forwarding requirement rather than a streaming one.

## Impact

`openspec/` (one spec, one glossary; this capability adds no root glossary term); `tests/account_routing.rs` and `tests/wp2_support/` (added). Read with ADR 007 (router mode) and issue #23 (the model-scoped tier-gate cooldown). Tracker: #39; parent #34.