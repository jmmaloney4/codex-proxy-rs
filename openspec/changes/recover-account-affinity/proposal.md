# Proposal

## Why

Account routing decides where a conversation goes once; affinity decides that it stays. Nothing under `openspec/` says either that it stays or for how long, and the two documents that speak to it disagree with the code on the one case that matters most: ADR 007 §4 promises a store outage "degrades to stateless round-robin, never a failed request", and a request that has a conversation identity is not answered at all during an outage.

## Story

This is a recovered baseline: every requirement below describes behavior that exists on `main` today, and this change adds none — including the one behavior in the register that contradicts an accepted ADR.

A client that sends several turns of one conversation expects them to be answered by the same account, because an account's context is warm on the backend that has been serving it. Today they are: the first turn's answer writes a pin, later turns follow it, and every answered turn writes it again so a conversation in progress does not expire mid-flight. When the pinned account stops answering, the turn goes to another and the pin follows; when no account answers, the pin is removed rather than left pointing at a failure; when the pinned account is cooling down or is no longer in the pool, the pin is set aside rather than obeyed. A router with no store keeps no conversation together at all, and a request with no conversation identity never touches the store. After this change those promises are written where a reader can find them, each tied to the test that holds the code to it.

The store's own behavior is part of the promise, because the TTL is the whole eviction story: a pin expires after the configured lifetime, each write restarts that lifetime, two routers over one store agree on a conversation's account, and a lookup against a store that has gone away is a miss rather than an error.

The last of those is where the code and ADR 007 §4 part company, and it is recorded rather than specified. The lookup half of that promise holds. The write half does not: after the store stops, a write does not return, so a request that has a conversation identity — which writes its pin after the backend answers — is never answered during an outage. The first run of the test recording this waited more than four minutes and was cut off; the backend had answered, and the client never heard it. A test holds that observation, no scenario cites it, and the recommendation in `design.md` is that the write be made best-effort the way the read already is. Whether that is the fix the owner wants is his to decide; it is a production behavior change and this change makes none.

## What Changes

- Adds the `account-affinity` capability: twelve requirements over the pin's life — written, followed, renewed, re-pointed, set aside, removed, expired — and over the store's own behavior.
- Adds characterization tests for every scenario above: ten against an in-memory store double, four against a disposable Redis-compatible server, and two recording behaviors that no scenario cites — the outage defect, and the absence of any per-conversation lock. The six store-backed ones are `#[ignore]`d unless an environment variable names a disposable server, so a plain `cargo test` never reports Redis coverage it did not exercise.
- Adds this capability's own glossary terms (pin, affinity store, re-pin).
- Changes no production code and no behavior.

## Capabilities

### New Capabilities
- `account-affinity`: how a router keeps a conversation on one account, what a pin costs and how long it lasts, and what happens when the store cannot be reached.

### Modified Capabilities

None. `streaming-relay` is neither new nor modified here.

## Impact

`openspec/` (one spec, one glossary; this capability adds no root glossary term); `tests/account_affinity.rs` and `tests/wp2_support/` (added). Read with ADR 007 §4 and §5c (conversation-scoped state, best-effort) and ADR 006 (proposed). The outage finding above is the reason this capability's register matters more than its requirements. Tracker: #39; parent #34.