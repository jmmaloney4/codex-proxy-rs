# Proposal

## Why

Nothing under `openspec/` says what the proxy does with an account's credentials: how a deployment gets its first ones onto a backend, what an operator is told about them, and what a client sees when they cannot be had. That behavior exists, is tested, and is the part of the proxy that holds live token material, so the promises around it are the ones worth writing down.

## Story

This is a recovered baseline: every requirement below describes behavior that exists on `main` today, and this change adds none.

An operator bootstraps a backend by pushing credentials to it once. Today a complete push writes the file privately — the file at 0600, its directory at 0700 — and `GET /admin/credentials/status` then reports the account, the expiry, and whether the token is expired or within an hour of it, without ever refreshing as a side effect of being asked. An incomplete push is refused with 400 and names the fields it wants; a push with no account is refused with 500, because a file without an account would be rejected by every later read. If the volume cannot be written, the operator gets a 500 and the credentials already stored are untouched — a failed push does not cost a working backend its tokens. After this change those promises are written where a reader can find them, each tied to the test that holds the code to it.

A client's side of the same behavior is the refusal. When credentials cannot be had — no file, an unreadable file, a token that expired and whose refresh failed — the client gets 503 and an error that says the upstream could not be reached, and nothing is sent upstream. Today a client that gets that 503 has to read `src/credentials/` to learn whether the proxy tried.

Two things are written down as open questions rather than promises. The first is what the admin endpoint does with a body it cannot read as its request type; a test records it and no scenario relies on it. The second is the claim that the proxy's log output carries no credential. That claim was attempted as a test and dropped: a log line captured in-process was measured to disappear in about one run in eight at two test threads, so the test could not fail when a credential leaked into it. `design.md` records the measurement and what an instrument that could fail would have to be.

## What Changes

- Adds the `credential-lifecycle` capability: fourteen requirements over the two credential stores, the admin contract for pushing and reading credentials, the refresh policy's observable edges, and what a client sees when credentials cannot be had.
- Adds characterization tests for the scenarios no existing test established: the environment store's retry, a complete and an incomplete bootstrap over a real filesystem, a push with no account, a failed write leaving no temporary file, an update over an unwritable volume, the status flags against the stored expiry, status over a missing and an unreadable file, the absence of token material from admin responses, the refresh policy's two edges, and the three ways a request fails when credentials cannot be had. One further test records the admin endpoint's behavior over an unreadable body as an observation; no scenario cites it.
- Adds this capability's own glossary terms (credential store, bootstrap, forced refresh).
- Changes no production code and no behavior.

## Capabilities

### New Capabilities
- `credential-lifecycle`: how a backend holds one account's credentials, what an operator may push and read back, and what a client is told when they cannot be had.

### Modified Capabilities

None. `streaming-relay` is neither new nor modified here.

## Impact

`openspec/` (one spec, one glossary, two root glossary terms); `tests/credential_lifecycle.rs` and `tests/wp2_support/` (added). Read with ADR 004 (the server shape, the credential stores and the divergence register). Tracker: #39; parent #34.