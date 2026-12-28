# Proposal

## Why

Nothing under `openspec/` says which of the proxy's routes a client may reach without a credential, or what a refused request is told. That behavior exists, is tested, and is the proxy's only access boundary, so a client that gets a 401 today has to read `src/server/middleware.rs` to learn why — and an operator who sets `ADMIN_API_KEY` to the empty string has no written statement of what they will see.

## Story

This is a recovered baseline: every requirement below describes behavior that exists on `main` today, and this change adds none.

A client of the HTTP API presents one shared secret, the admin key, and gets an answer or a refusal. Today the refusal is specific: a request with no credential is told `Unauthorized`, a request whose credential does not match is told the same, and a request whose `Authorization` header is not shaped like `Bearer <key>` is told `Invalid Authorization header format` — a different message that says the header is malformed rather than the key wrong. The three open routes (`/v1/models`, `/health`, `/metrics`) answer anyone, and an unknown path is a 404 JSON body rather than a refusal, so a client can tell "you are not allowed" from "there is no such route" without a credential. After this change those promises are written where a reader can find them, each tied to the test that holds the code to it.

An operator gets the other half: what the proxy does when no key is configured. It answers every gated route with a 500 and `Admin API not configured`, and an empty `ADMIN_API_KEY` counts as none — so a deployment that meant to open the proxy has not opened it, and a deployment that meant to secure it is not silently serving an empty key. Today that is visible only in the code.

One behavior is written down as an open question rather than a promise, because no document decides it: when both `Authorization` and `X-API-Key` are present, the first is read and the second is not. A client that sends both — a malformed `Authorization` and a valid `X-API-Key` — is refused. A test records it; no scenario relies on it.

## What Changes

- Adds the `proxy-authentication` capability: nine requirements on which routes the admin key gates, how the key may be carried, what each kind of refusal says, and what is open.
- Adds characterization tests for the scenarios no existing test established: every gated route in both modes, a wrong key in either header, the scheme word's case, each malformed-`Authorization` shape, an unconfigured and an empty configured key, the open routes with a wrong credential, the 404 fallback, the absent credential routes in a router, every method on a gated path, and a body that is not JSON. One further test records the header-precedence behavior as an observation; no scenario cites it.
- Adds this capability's own glossary terms (gated route, open route) and the one shared term it introduces to the root glossary (admin key).
- Changes no production code and no behavior.

## Capabilities

### New Capabilities
- `proxy-authentication`: which routes the admin key gates, how a client presents the key, what a refused request is told, and which routes are open.

### Modified Capabilities

None. `streaming-relay` is neither new nor modified here; this change adds no requirement about how an answer is carried.

## Impact

`openspec/` (one spec, one glossary, two root glossary terms); `tests/proxy_authentication.rs` and `tests/wp2_support/` (added). Read with ADR 004 (the server shape and the divergence register) and ADR 007 §6 (a router has no credential store). Tracker: #39; parent #34.