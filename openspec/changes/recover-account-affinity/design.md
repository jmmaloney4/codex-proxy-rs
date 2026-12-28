# Design

## Overview

This change writes down a capability the code already has, and records one behavior that contradicts an accepted ADR without changing it. A requirement is in the spec only if production code enforces it and a test fails when that code stops doing so. Where behavior exists but nothing decides whether it is wanted, it stays out of the spec and sits in the register below with a recommendation. No production code changes: `git diff 5191d76 -- src` is empty at the end of this branch.

## Context

See `proposal.md` — Why. The pin is written and read in `src/router.rs::proxy` (`maybe_pin`, and the `pinned` lookup through `AccountPool::pinned`), and stored by `src/affinity.rs`: an in-process map for a single instance, a Redis-backed store for several. ADR 007 §4 promises that a store outage "degrades to stateless round-robin, never a failed request"; ADR 006 §5c calls conversation-scoped state best-effort and is proposed, not accepted. Issue #23 is why the pin carries a model at all.

Constraint that shaped the evidence: three of the behaviors — expiry, cross-instance agreement and the outage — exist only against a real store, and no test may require one to be running. Six tests carry `#[ignore]`: the five store-backed requirements plus the outage observation. Each starts its own server bound to 127.0.0.1 on a port it chose, with no persistence and a temporary directory, and stops the child it spawned. A plain `cargo test` reports them as ignored rather than as coverage it did not exercise.

## Goals / Non-Goals

**Goals:**

- One evidence row per scenario in `specs/account-affinity/spec.md`, each naming the code that enforces it and the test that pins it.
- Tests that can fail, checked by running each against a copy of the production file with the behavior it cites removed.
- A written record of the outage behavior, with the measurement behind it, kept out of the requirements.

**Non-Goals:**

- Changing any behavior, including the outage behavior the register calls a suspected defect. Fixing it is a production change and a decision for the owner.
- Which account a conversation is chosen between in the first place. That is account routing; this capability is what happens after the first answer.
- What a conversation is named. That is conversation identity; the pin is keyed by that name and this package does not decide it.
- Operating a store: which Redis, what the TTL is configured to, what happens when the store is deployed. That is the operational capability.

## Decisions

### 1. Tests first, then the spec

The spec was drafted from the code and ADRs, then each scenario was checked against the tests that existed. Where no test could tell the behavior from its absence, a test was added. `3f3f60a` holds the sixteen tests; `0c62356` strengthened `redis_two_routers_over_one_store_agree_on_a_conversations_account`, whose first form could not tell a followed pin from a coincidence. The evidence table below names both.

*Alternative considered:* pin affinity through the router's log line, which names the account and how it was chosen. Rejected: the log is the instrument this branch already learned is unreliable in-process (see `recover-credential-lifecycle/design.md` D2), and a log line is not something a client or an operator can rely on. The tests read the store and count the backends' hits instead.

### 2. A mutation check for every test that pins a requirement

Each test was run against a copy of one production file with the behavior it cites removed, one at a time, and restored afterwards. 68 mutations were run across this branch's five capabilities; the rows for this capability are below, and `src/` is clean after every one.

| Test | Copy of the code it fails on |
| --- | --- |
| `every_turn_of_a_conversation_goes_to_the_account_of_its_first_turn` | the pin is never read |
| `a_conversation_on_the_responses_endpoint_is_pinned_and_followed_too` | the pin is never read |
| `a_later_turn_follows_a_failing_pinned_account_to_another` | the conversation is not re-pinned to the account that answered |
| `a_pin_is_removed_when_no_account_answers_a_later_turn` | the stale pin is left in place |
| `a_model_change_between_turns_does_not_move_the_conversation` | the pin does not record the model the conversation last asked for |
| `a_turn_that_is_answered_writes_the_pin_again` | the pin is written only once |
| `a_pinned_account_in_cooldown_is_not_used` | a pin to a cooling account is followed |
| `a_pin_naming_an_account_not_in_the_pool_is_replaced` | a pin naming an unknown account resolves to the *last* account in the pool rather than to none |
| `a_request_without_an_identity_neither_reads_nor_writes_the_store` | a request with no identity uses a shared key |
| `redis_a_pin_expires_after_the_configured_ttl` | the pin is written without a TTL |
| `redis_each_write_restarts_the_pins_ttl` | the pin is written without a TTL |
| `redis_two_routers_over_one_store_agree_on_a_conversations_account` | each store instance uses its own keys |
| `redis_a_lookup_during_a_store_outage_yields_no_pin` | a failed lookup is an error rather than a miss |

Two controls, recorded because each says something about a test rather than about the code:

- Making the Redis keys per-instance leaves `every_turn_of_a_conversation_goes_to_the_account_of_its_first_turn` green, as it must: that test runs against an in-process store, so the Redis key shape is not in its path. It is the evidence that the ten in-memory tests are not quietly exercising a server.
- Never writing a pin leaves `a_request_without_an_identity_neither_reads_nor_writes_the_store` green, as it must: that test pins "no identity means no store access", and a router that never writes anything satisfies it. It is why the row is worded as an absence and not as "pinning happens".

Three tests are not in the table. `without_a_store_turns_of_one_conversation_are_not_kept_together` claims a router with no store routes statelessly, and no one-line removal produces that — the store's absence is a configuration, not a branch. `redis_concurrent_first_turns_of_one_conversation_are_all_answered` is cited by no requirement: see D3. `observation_redis_a_store_outage_stalls_requests_that_have_an_identity` is cited by no requirement and is discussed under Known limits.

One mutation row is worded precisely for a reason worth recording. "A pin naming an unknown account resolves to some account" would *not* fail `a_pin_naming_an_account_not_in_the_pool_is_replaced` if the substitution resolved to the pool's **first** account: that test's fresh pick lands on `a` anyway, so the answer, the re-written pin and the hit counts are identical either way. The mutation that was run resolves to the pool's **last** account, which the test does distinguish. The reviewer of this package raised exactly the first-account case, and was right about it.

### 3. The outage behavior is recorded, not specified

ADR 007 §4 says an outage costs affinity and not the request. Half of that holds and is a requirement: a lookup against a store that has gone away is a miss, at once. The other half does not hold, and writing it as a requirement would be writing a promise the code breaks. So the observation stays an observation, the read keeps its requirement, and the register carries the finding with a recommendation.

### 4. Independent read

A reviewer who did not write this package read all evidence rows against their cited tests and their spec wording, traced every requirement to the code that enforces it, checked every cited file and symbol, scanned for secret-shaped strings, judged all mutation rows against what the named test asserts, and separately interrogated the D1 defect claim against `src/affinity.rs` and `src/router.rs`. It found nine things in this package. What each changed:

1. **A requirement promised the opposite of this package's own register.** "A store that cannot be reached yields no pin" ended "rather than fail it **or wait**", while D1 says such a request is never answered during an outage. A reader of the spec got the reverse of the register's headline. **Changed:** the requirement is scoped to the lookup — a failed lookup is a miss and does not fail the request — and the wait belongs to D1 alone.
2. **D1's recommended fix described the read as bounded when it is not.** `RedisAffinityStore::get` is a bare `await` with an error swallowed; it looked fast only because the socket error surfaced at once. A slow-but-alive store stalls it identically, and `clear` on the failure path is a third unbounded call D1 did not mention. **Changed:** D1 now says none of the three is bounded today and names the one chokepoint where a single timeout would cover all of them.
3. **D1 stated figures no artifact in the tree supports.** The committed test enforces only "more than three seconds", its own timeout. The eight-second and fifth-of-a-millisecond figures came from a throwaway probe that is not in the tree, and the "four minutes" belonged to an earlier version of the test. **Changed:** D1 states the bound the test actually enforces, and records the other figures as measurements that are not reproducible from anything committed. The mechanism claim survives, and the reviewer confirmed why: the test asserts both backends were reached, which proves the lookup returned and localises the stall to the write.
4. **D2 was factually wrong.** It said the pin's `model` is read by the cooling check. Nothing in production reads it — the router maps the pin to its slug only, and the cooling check uses the *request's* model. `src/affinity.rs` says so itself. **Changed:** D2 now records that the field is written and read by nothing, and that it exists for the deferred reasoning phase.
5. **A requirement had no mechanism a mutation could remove.** The concurrency requirement was moved to the register as D3: adding a lock would still answer all eight and still send each once, so the test stays green either way, and it is `#[ignore]`d besides. **Changed:** the requirement and its scenario are gone; the test stays as an observation cited by no requirement.
6. **A mutation row was worded so that the obvious substitution would not fail its test.** Resolving an unknown slug to the pool's *first* account leaves `a_pin_naming_an_account_not_in_the_pool_is_replaced` green, because that test's fresh pick lands on `a` anyway. The mutation run resolved to the *last*. **Changed:** the row names the mutation precisely, and the paragraph after the table records why the wording matters — the reviewer's case was real.
7. **"Five store-backed tests" undercounted**, and contradicted the Evidence section two paragraphs below in the same document. **Changed:** six, consistently.
8. **The reviewer confirmed what held**, so the next reader knows it was checked: every scenario had a row and every row a scenario; all cited symbols are real; no real credential appears; no root glossary term is redefined; and no requirement in this package contradicts one in another package.

## Evidence

Commit measured: `3f3f60a` for the tests, `0c62356` for the strengthened one. Suite at both: 403 passed, 0 failed, 6 ignored; 333 passed at the base commit `5191d76`. The six ignored tests were run separately, against a disposable server, and all six pass.

| Scenario | Code that enforces it | Test that pins it |
| --- | --- | --- |
| Two turns of one conversation | `router.rs` pin lookup and `maybe_pin` | `every_turn_of_a_conversation_goes_to_the_account_of_its_first_turn` |
| The same on the Responses endpoint | `router.rs`, the same path for either request shape | `a_conversation_on_the_responses_endpoint_is_pinned_and_followed_too` |
| The pinned account starts rate-limiting | `router.rs` alternate branch and re-pin | `a_later_turn_follows_a_failing_pinned_account_to_another` |
| The pinned account and the alternate both fail | `router.rs` pin removal before the alternate is tried | `a_pin_is_removed_when_no_account_answers_a_later_turn` |
| A conversation switches models | `router.rs` pin write carrying the latest model | `a_model_change_between_turns_does_not_move_the_conversation` |
| Two answered turns | `router.rs` `maybe_pin`, called on every answered turn | `a_turn_that_is_answered_writes_the_pin_again` |
| The pinned account is cooling down | `router.rs` `AccountPool::pinned` | `a_pinned_account_in_cooldown_is_not_used` |
| The pin names an account the pool does not have | `router.rs` `AccountPool::pinned`, slug lookup | `a_pin_naming_an_account_not_in_the_pool_is_replaced` |
| Two turns, no store | `router.rs`, the store absent from the state | `without_a_store_turns_of_one_conversation_are_not_kept_together` |
| A request with no header and no head | `router.rs`, the key resolved to none | `a_request_without_an_identity_neither_reads_nor_writes_the_store` |
| A pin left alone past its lifetime | `affinity.rs` write with the configured TTL | `redis_a_pin_expires_after_the_configured_ttl` |
| A write before the lifetime elapses | `affinity.rs`, the same write | `redis_each_write_restarts_the_pins_ttl` |
| A second router, the same store | `affinity.rs` key shape; `router.rs` pin lookup | `redis_two_routers_over_one_store_agree_on_a_conversations_account` |
| A lookup against a store that has gone away | `affinity.rs` lookup treating a failure as a miss | `redis_a_lookup_during_a_store_outage_yields_no_pin` |

## Decision register

**D1 — a store outage stalls the requests that have a conversation identity.** *Suspected defect against ADR 007 §4. The most consequential item on this branch.* Measured against a disposable server: after it stops, a lookup returns a miss at once, but a write does not return. A request that has a conversation identity writes its pin after the backend answers, so during an outage such a request is never answered: the backend answered, and the client never heard it. A request with no identity is unaffected, which is why this reads as "the proxy works" until a real client sends a real conversation. Held by `observation_redis_a_store_outage_stalls_requests_that_have_an_identity`; cited by no scenario.

What the committed test can and cannot show. It asserts, under a three-second timeout, that the request is *not* answered, and separately that both backends were reached. The second assertion is what makes the localisation airtight: a backend was reached, so the lookup returned, so the stall is in the write and not the read. The first assertion establishes only "more than three seconds" — the test's own timeout. A throwaway probe run during this work measured the lookup at a fifth of a millisecond and each write at more than eight seconds, and an earlier run of this test was cut off past four minutes; neither figure is reproducible from anything in the tree, so neither is claimed here.

Neither store call is bounded today, and there are three on the request path: the lookup, the pin write, and the `clear` on the failure path. The lookup only *appeared* bounded in the measurement, because the socket error surfaced immediately; a store that is slow but alive would stall it identically. *Recommendation:* bound all three at one chokepoint rather than per call — `RedisAffinityStore::connect` builds a `ConnectionManager` with default configuration, so a response timeout there covers every operation. That is what ADR 007 §4 and ADR 006 §5c both describe, so the fix is to bring the code to the decision rather than to make a new one. It changes production behavior, so it is not this change's to make.

**D2 — the pin's `model` field is written and read by nothing in production.** *Open, minor.* `src/affinity.rs` says so itself: the field is recorded for the deferred reasoning phase, because the upstream's `encrypted_content` blob is account-and-model scoped, and is unused by affinity routing. The router writes it (`maybe_pin`) and reads only the slug back; the cooling check uses the *request's* model, never the pin's. So today it is carried through three functions for no consumer. *Recommendation:* say so in the spec, or drop the field until the phase that reads it exists. It is dead weight now, and a reader who assumes it drives routing will misread `a_model_change_between_turns_does_not_move_the_conversation`.

**D3 — the router holds no per-conversation lock, so concurrent first turns are unserialised by absence.** *Open.* Eight simultaneous first turns of one conversation are all answered and each is sent on exactly once, but that is not because anything coordinates them: there is no lock, no compare-and-set, and no reservation. The first turn's pin is written after the backend answers, so the others choose independently and may land on different accounts. `redis_concurrent_first_turns_of_one_conversation_are_all_answered` holds the behavior; no requirement cites it, because no one-line removal expresses it — adding a mutex would still answer all eight and still send each once, just serially, so the test stays green either way. *Recommendation:* decide whether a conversation's first turns should be serialised onto one account. If they should, this is a feature request, not a baseline; if they should not, the test is the record that the absence is deliberate.

**D4 — what the TTL should be, and who sets it.** *Decided elsewhere.* The lifetime is a configured value on the store; the operational capability owns its default and its configuration surface, and this package specifies only that a pin expires and that each write restarts the expiry. *Recommendation:* no action here; recorded so the two capabilities are not read as disagreeing.

## Known limits

**The store-backed tests ran against Valkey, not Redis.** The disposable server is Valkey 9.1.3 from `nixpkgs`, a Redis-protocol-compatible fork, because that is what the pinned flake offers. The behaviors pinned — `SET` with `EX`, `GET`, `DEL`, key expiry, and a connection that fails when the server is gone — are core to both, and nothing in the tests depends on a Redis-specific feature. *Recommendation:* if the deployment runs a Redis whose expiry or reconnection behavior differs, re-run these five against it; the requirement text does not change.

**The observation test fails when the defect is fixed, on purpose.** It asserts that a request is *not* answered during an outage, and its failure message says so: "the request was answered during the outage: this suspected defect is gone; update the register". That is the opposite of a regression test, and it is deliberate — a fix should not be able to land silently. *Recommendation:* whoever fixes D1 deletes the test and moves the register entry to the requirements in the same commit.

**No test covers a store that is slow rather than gone.** The outage tests kill the server; a store that answers slowly is not covered, and the write path would stall a request for as long as it took, which is the same defect by another route. *Recommendation:* fold into D1's fix — a bounded wait covers both.