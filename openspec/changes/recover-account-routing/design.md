# Design

## Overview

This change writes down a capability the code already has. A requirement is in the spec only if production code enforces it and a test fails when that code stops doing so. Where behavior exists but nothing decides whether it is wanted, it stays out of the spec and sits in the register below with a recommendation. No production code changes: `git diff 5191d76 -- src` is empty at the end of this branch.

## Context

See `proposal.md` — Why. The router is `src/router.rs`: `AccountPool` chooses an account and tracks cooling, `proxy` resolves the conversation, sends the request with `proxy_to_pod`, and classifies the answer with `classify`. `src/server/stream.rs::sanitized_headers` decides which of the backend's headers cross back. ADR 007 records router mode and promises in §4 that an outage degrades to stateless round-robin rather than failing a request; issue #23 introduced the model-scoped tier-gate cooldown, and the code carries a comment saying the alternate's cooling keeps the pre-#23 asymmetry.

Constraint that shaped the evidence: a router's behavior is only visible from two ends — what the backend was asked, and what the client received. The tests therefore drive the real router over loopback backends that record every request they receive (`tests/wp2_support/mod.rs::MockPod`), which is what makes assertions like "the rate-limited account is asked no further" possible rather than inferred.

## Goals / Non-Goals

**Goals:**

- One evidence row per scenario in `specs/account-routing/spec.md`, each naming the code that enforces it and the test that pins it.
- Tests that can fail, checked by running each against a copy of the production file with the behavior it cites removed.
- A written record of the behaviors no document decides, including the two that a client of a router can feel.

**Non-Goals:**

- Changing any behavior, including the ones the register calls open questions.
- Which account a conversation is *kept* on across turns. That is account affinity; this capability is the choice a conversation starts with.
- What a backend does with a request it is given, and what an answer means. The data-plane capabilities own those.
- How a stream is carried. A router returns what a backend already sent and adds nothing to it; that is a forwarding requirement here, and the carriage itself is `streaming-relay`.

## Decisions

### 1. Tests first, then the spec

The spec was drafted from the code and ADR 007, then each scenario was checked against the tests that existed. Where no test could tell the behavior from its absence, a test was added. `3f3f60a` holds the sixteen tests. The evidence table below names it.

*Alternative considered:* pin the choice through the affinity store, as `account-affinity` does. Rejected: that tests where a conversation ends up, not what the router did to get there. A cooling account that is skipped and a cooling account that is used and failed over from end at the same answer, and only the record of what was asked tells them apart — which is why `MockPod` counts hits rather than only returning a body.

### 2. A mutation check for every test that pins a requirement

Each test was run against a copy of one production file with the behavior it cites removed, one at a time, and restored afterwards. 68 mutations were run across this branch's five capabilities; the rows for this capability are below, and `src/` is clean after every one.

| Test | Copy of the code it fails on |
| --- | --- |
| `new_conversations_are_spread_round_robin` | every pick starts at the same account |
| `a_cooling_account_is_skipped_for_new_conversations` | cooling is not consulted |
| `a_rate_limited_account_hands_the_request_to_another` | a 429 is not retryable |
| `a_server_error_from_the_chosen_account_hands_the_request_to_another` | a 5xx is not retryable |
| `a_client_error_is_returned_as_received_without_trying_another_account` | a client error is retried instead of returned |
| `an_unreachable_account_hands_the_request_to_another` | a connection failure is answered terminally instead of being handed over — `classify`'s connection-error arm returns a terminal response |
| `a_model_tier_gate_hands_the_request_to_another_account_for_that_model_only` | a model tier gate cools the whole account |
| `the_request_path_query_and_body_bytes_reach_the_backend_unchanged` | the target loses its query; separately, the body is not forwarded |
| `only_the_routers_own_headers_and_the_trace_context_reach_the_backend` | the conversation identity is added to the forwarded headers |
| `a_backend_answer_is_returned_with_its_status_body_and_headers_minus_the_stripped_ones` | `set-cookie` is not stripped |
| `an_account_list_is_accepted_only_when_every_entry_is_a_distinct_bare_origin` | a repeated origin is accepted |
| `when_both_accounts_fail_the_client_gets_an_answer_already_in_hand` | the answer already in hand is replaced by a failure |

One control, recorded because it says something about the test rather than the code:

- `no_more_than_one_alternate_account_is_tried` stays green when the exclude argument is dropped from the pick. By the time the alternate is chosen the failed account is already cooling and the round-robin counter has moved past it, so in any pool this test builds the exclude cannot change the outcome. The test pins the two-attempt structure, which is enforced by the code's shape rather than by one expression, and no one-line mutation expresses "try all of them". *Recommendation:* leave the test as the structural pin it is and do not claim the exclude is pinned; if it ever needs to be, the pool needs a case where the failed account is not cooling.

Three tests are not in the table, and the reviewer of this package caught the first one being claimed for a fourth. `when_no_backend_can_be_reached_the_router_answers_500` was **not** mutation-checked: in both of its cases the primary fails to *connect*, so the branch that mutation replaces is never reached and the test stays green. What pins it is the two distinct message strings, one per account-list size, and no one-line removal expresses "the wrong message". `a_single_accounts_failure_is_returned_as_is` claims that a one-account pool returns the failure it got, and every mutation in this file changes whether *another* account is tried — which a one-account pool cannot observe. `observation_the_model_cooldown_is_keyed_by_the_raw_model_string` is cited by no requirement and was not mutation-checked.

### 3. Forwarding is specified from the backend's point of view

The two forwarding requirements are written as what the backend receives and what the client receives, not as a list of headers to copy or strip. A header list would make every change to the set a spec change and would invite reading it as exhaustive; the property — the request reaches the backend as the client sent it, minus the client's own headers, and the client gets the backend's answer minus what must not cross — is what a refactor must preserve. The scenarios name the headers that matter today.

### 4. Independent read

A reviewer who did not write this package read all evidence rows against their cited tests and their spec wording, traced every requirement to the code that enforces it, checked every cited file and symbol, scanned for secret-shaped strings, judged all mutation rows against what the named test asserts, and checked this package against the other four. It found five things here. What each changed:

1. **"An account in cooldown is skipped" was false in the case the code designs for.** `AccountPool::pick` has a second and a third pass that return a cooling account when every account is cooling or excluded, deliberately — "so a request is never dropped for lack of a pick" — and a unit test in `src/router.rs` pins that. The requirement as written promised a skip that does not happen. **Changed:** "while an account that is not cooling is available".
2. **"Without reparsing" was not true.** The router parses every body to read the model and resolve the conversation; the byte-for-byte guarantee is that the original bytes are what gets forwarded, not that the body is unread. A body that fails the parse is refused 400 and never reaches a backend, which the requirement did not mention. **Changed:** "without re-serialising or canonicalising it", plus the parse and its refusal.
3. **A mutation row claimed a kill it could not have.** The row credited `when_no_backend_can_be_reached_the_router_answers_500` to the same mutation as the row above it, but in both of that test's cases the primary fails to connect, so the replaced branch is never reached. **Changed:** the row is gone and the test is recorded as not mutation-checked, with the reason.
4. **An evidence row cited code that does not enforce its scenario.** "The first account was unreachable, the alternate answered" credited `fallback_or_error`, which is only reached when the *alternate* fails to connect; here the alternate answered, so its 429 is classified and built inline. **Changed:** the row names the retry arm.
5. **A mutation row was worded as if it targeted the retry classifier.** Connection failures do not route through `is_retryable` at all; the mutation that was run replaced `classify`'s connection-error arm. **Changed:** the row names the arm it actually broke.

The reviewer also raised one thing that was **not** changed, and the reason is recorded rather than left implicit: it judged `an_unreachable_account_hands_the_request_to_another` unkillable on the grounds that there is no one-line removal for a connection failure. There is one — `classify`'s error arm, which is what was run, and the test fails. The disagreement was about the row's wording, which finding 5 fixes, not about the result.

What the review confirmed: every scenario had a row and every row a scenario (18 and 18); all cited symbols are real and in the files named; no real credential appears; no root glossary term is redefined; and no requirement in this package contradicts one in another package.

## Evidence

Commit measured: `3f3f60a`. Suite at it: 403 passed, 0 failed, 6 ignored; 333 passed at the base commit `5191d76`.

| Scenario | Code that enforces it | Test that pins it |
| --- | --- | --- |
| Four new conversations, two accounts | `router.rs` `AccountPool::pick`, round-robin over healthy accounts | `new_conversations_are_spread_round_robin` |
| A new conversation after a rate limit | `router.rs` cooling check in `pick` | `a_cooling_account_is_skipped_for_new_conversations` |
| The chosen account is rate-limited | `router.rs` `is_retryable`; the alternate branch in `proxy` | `a_rate_limited_account_hands_the_request_to_another` |
| The chosen account errors | `router.rs` `is_retryable`, as above | `a_server_error_from_the_chosen_account_hands_the_request_to_another` |
| The chosen account cannot be reached | `router.rs` `classify`, connection-error arm | `an_unreachable_account_hands_the_request_to_another` |
| A gated model, then another model | `router.rs` tier-gate classification and the model-scoped cooldown | `a_model_tier_gate_hands_the_request_to_another_account_for_that_model_only` |
| A bad request, a 403 and a 404 | `router.rs` `classify`, terminal arm | `a_client_error_is_returned_as_received_without_trying_another_account` |
| Three accounts, all rate-limited | `router.rs`, one alternate branch rather than a loop | `no_more_than_one_alternate_account_is_tried` |
| The only account is rate-limited | `router.rs` `fallback_or_error_single` | `a_single_accounts_failure_is_returned_as_is` |
| One account, unreachable | `router.rs`, the single-account error message | `when_no_backend_can_be_reached_the_router_answers_500` |
| Several accounts, none reachable | `router.rs`, the multi-account error message | `when_no_backend_can_be_reached_the_router_answers_500` |
| The first account answered, the alternate is unreachable | `router.rs` `fallback_or_error` | `when_both_accounts_fail_the_client_gets_an_answer_already_in_hand` |
| The first account was unreachable, the alternate answered | `router.rs`, the alternate's retry arm — the alternate's 429 is classified and its response built inline, never reaching `fallback_or_error` | `when_both_accounts_fail_the_client_gets_an_answer_already_in_hand` |
| A request with a query and non-canonical JSON | `router.rs` `proxy_to_pod`, target and body forwarded as bytes | `the_request_path_query_and_body_bytes_reach_the_backend_unchanged` |
| A client request carrying its own credential and headers | `router.rs` `FORWARDED_HEADERS` and the router's own bearer | `only_the_routers_own_headers_and_the_trace_context_reach_the_backend` |
| A backend answer with a cookie | `stream.rs` `sanitized_headers` | `a_backend_answer_is_returned_with_its_status_body_and_headers_minus_the_stripped_ones` |
| An entry that is not a bare origin | `router.rs` `AccountPool::parse` | `an_account_list_is_accepted_only_when_every_entry_is_a_distinct_bare_origin` |
| Two slugs, one origin | `router.rs`, the same parse | `an_account_list_is_accepted_only_when_every_entry_is_a_distinct_bare_origin` |

## Decision register

**D1 — the model cooldown is keyed by the model string the request carried.** *Open.* A tier gate cools the account for that `(slug, model)` pair byte for byte, so the same model under another spelling — `GPT-5.4` for `gpt-5.4` — is not cooled and is routed straight back to the account that just refused it. Recorded by `observation_the_model_cooldown_is_keyed_by_the_raw_model_string`; cited by no scenario. *Recommendation:* normalise the model before keying the cooldown, or state that the spelling is part of the key. The first is a behavior change and the right one if model names are case-insensitive upstream; the second costs a sentence.

**D2 — the conversation identity does not cross to the backend.** *Open, and a reconciliation item from #39.* The router forwards the W3C trace context and its own credential, and nothing else of the client's, so a backend cannot tell which conversation a request belongs to. That is right for the credential and the conversation identity alike — a backend must not see the client's key — but it means the trace a client starts does not carry the conversation through to the backend's logs. *Recommendation:* decide whether the conversation's *hash* (not the client's key, which is the client's to send) belongs in the forwarded set. If it does, it is a new header and a new requirement; if it does not, say so here so nobody re-adds it by accident.

**D3 — which failures cool the alternate, and which cool the primary.** *Open.* A completed failing attempt cools the account that made it; an attempt that could not be sent cools nothing, because a pod that was unreachable said nothing about its health. The code comments this as matching the pre-#23 asymmetry, and no document states the rule. No test asserts it: `when_both_accounts_fail_the_client_gets_an_answer_already_in_hand` covers what the client receives, not what was cooled. *Recommendation:* specify it, because it decides how long a dead pod stays in rotation, and it is currently only a comment.

**D4 — the length of the cooldown.** *Decided nowhere; not pinned here.* Sixty seconds is a constant in `router.rs` and no test observes its length, because a test that waited for it would be slow and a test that read it would be asserting a number nobody decided. *Recommendation:* either accept the constant in an ADR so it is a decision, or make it configurable and specify the default. Leaving it as an unexamined constant is the one option that costs nothing now and everything later.

## Known limits

**The tests do not cover a router with more than three accounts, or an account list that changes while the router runs.** The pool is parsed once at startup and no test reloads it, so the behavior of a configuration change is unspecified and untested. *Recommendation:* record as fog — written down, not built — unless a deployment actually rotates the list.

**One origin per slug is enforced, but two slugs behind one pod is not detectable.** The parse refuses two slugs naming one origin, which is the case that would defeat affinity; it cannot tell that two *different* origins are the same pod behind a load balancer, and no test claims otherwise. *Recommendation:* leave it; the refusal covers the case the code can see.