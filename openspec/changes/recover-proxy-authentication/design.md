# Design

## Overview

This change writes down a capability the code already has. The design work was deciding what counts as established: a requirement is in the spec only if production code enforces it and a test fails when that code stops doing so. Where behavior exists but nothing decides whether it is wanted, it stays out of the spec and sits in the register below with a recommendation. No production code changes: `git diff 5191d76 -- src` is empty at the end of this branch.

## Context

See `proposal.md` — Why. The gate is `src/server/middleware.rs::admin_auth`, applied as a route layer over both modes' data plane and, on a backend, the credential administration routes (`src/server/mod.rs::router`). The refusals are `src/server/error.rs::ApiError::into_response`, which turns each variant into a status and a `{"error": "..."}` body. The open routes and the 404 fallback are the rest of that route table. ADR 004 records the server shape and the divergence register; ADR 007 §6 records that a router has no credential store.

Constraint that shaped the evidence: the tests could not touch `src/`. They build the real router over a loopback backend (`tests/wp2_support/mod.rs`) and call it through `tower::ServiceExt::oneshot`, so every assertion is about what a client would receive, not about an internal call.

## Goals / Non-Goals

**Goals:**

- One evidence row per scenario in `specs/proxy-authentication/spec.md`, each naming the code that enforces it and the test that pins it.
- Tests that can fail. A test that passes against the real code and against a broken copy of it proves nothing, so every test cited by a requirement was run against a deliberately broken copy of the production file.
- A written record of the behavior no document decides, for the owner to accept, reject or defer.

**Non-Goals:**

- Changing any behavior, including the header precedence the register calls an open question.
- What the proxy does with an authenticated request. Turning a chat-completions request into an upstream request belongs to the data-plane capabilities; which backend a router sends it to belongs to account routing.
- The operator's side of configuration: how `ADMIN_API_KEY` reaches the process, and the startup refusals around it. That belongs to the operational capability.
- Rate limiting, auditing, or any second factor. The gate is one shared secret and nothing else.

## Decisions

### 1. Tests first, then the spec

The spec was drafted from the code and ADRs, then each scenario was checked against the tests that existed. Where no test could tell the behavior from its absence, a test was added. `3f3f60a` holds the fourteen tests; `0c62356` holds the three the mutation pass later showed to be weaker than their rows (two of them in other capabilities' files, listed in that commit's message). The evidence table below names both.

*Alternative considered:* cite the existing tests in `tests/server_http.rs` and add none. Rejected after reading them: they drive a handful of routes through a stub credential and assert nothing about the refusals, the open routes, the methods, or an unconfigured key — the parts a client actually meets.

### 2. A mutation check for every test that pins a requirement

Each test was run against a copy of one production file with the behavior it cites removed, one at a time, and restored afterwards. 68 mutations were run across this branch's five capabilities; the rows for this capability are below, and `src/` is clean after every one.

| Test | Copy of the code it fails on |
| --- | --- |
| `every_gated_route_refuses_a_request_without_a_credential` | the no-credential branch forwards the request instead of refusing it |
| `a_wrong_key_is_refused_in_either_header` | the comparison's result is ignored |
| `x_api_key_authenticates_the_data_plane` | `X-API-Key` is not read |
| `the_bearer_scheme_word_is_matched_case_insensitively` | the scheme word is compared case-sensitively |
| `a_malformed_authorization_header_is_refused_with_its_own_message` | the malformed-header message is replaced by the wrong-credential one |
| `an_unconfigured_key_is_a_500_on_every_gated_route` | the unconfigured key answers 401 instead of 500 |
| `an_empty_configured_key_is_treated_as_unconfigured` | the empty configured key is treated as configured |
| `open_routes_answer_without_a_credential` | `/health` is put behind the gate |
| `a_wrong_key_does_not_lock_the_open_routes` | `/metrics` is put behind the gate |
| `an_unknown_route_is_a_404_json_body_without_the_gate` | the 404 fallback is put behind the gate |
| `a_router_does_not_expose_the_credential_administration_routes` | the credential status route is added to the router's table |
| `the_gate_applies_to_every_method_on_a_gated_path` | the gated route answers any method |

Two controls were run against this capability's tests and are recorded because a control that stays green says something about the test, not the code:

- A 429 made terminal (an account-routing mutation) leaves `a_client_error_is_returned_as_received_without_trying_another_account` green, as it must: that test pins "a client error is not retried", not "a 429 is". It is cited by `account-routing`, not here.
- `observation_an_authorization_header_shadows_a_valid_x_api_key` is cited by no requirement and was not mutation-checked. Reading its third leg, an empty `Authorization` header is ignored so `X-API-Key` is used and the answer is 200, so the `X-API-Key` mutation above is *expected* to fail it. That is an inference from the assertion, not a measurement: no run was made against that mutation for this test.

### 3. The gate is specified per route kind, not per handler

The spec says "a gated route" and "an open route" rather than naming each path in a requirement, because the property a client relies on is the kind, and naming paths in the requirement text would make every route-table change a spec change. The paths are listed in the scenarios, where a reader can check them, and in the glossary as the two terms.

### 4. Independent read

A reviewer who did not write this package read all 17 evidence rows against their cited tests and their spec wording, traced all nine requirements to the code that enforces them, checked every cited file and symbol exists, scanned both test files and every document for secret-shaped strings, and judged all 12 mutation rows against what the named test asserts. Five findings changed this package; three of them are shared with `recover-credential-lifecycle` and are recorded in that package's Decision 4. What each changed here:

1. **"Two whitespace-separated parts" was looser than the code.** `middleware.rs` splits on a single ASCII space, so `Bearer\t<key>` is refused as malformed while the requirement's wording would admit it. **Changed:** "two parts separated by a single space". The code is the stricter of the two, so nothing a client concludes from the old wording breaks — but a requirement that admits an input the proxy refuses is still a wrong requirement.
2. **One row cited a dependency as the enforcing production code.** The 405 for a credentialed wrong-method request comes from axum's `MethodRouter`, not from anything in this repository, and an axum upgrade could change it without an edit here. **Changed:** the row now says the promise is inherited rather than owned, so a reader knows where to look when it changes.
3. **One row said "`mod.rs`, as above".** The fact worth checking — that the three open routes are chained *after* `.merge(gated)` and are therefore outside the route layer — was the one thing the row did not say, and it is exactly what a regression would move. **Changed:** the row names the position.
4. **A control's claim was stated as a measurement.** The note that the `X-API-Key` mutation "would also fail" the header-precedence observation is an inference; no run was made against that mutation for that test. **Changed:** marked as inference.
5. **The proposal claimed a root-glossary term this package never uses.** It claimed both *admin key* and *conversation*; only the first is used here, and *conversation* belongs to `recover-conversation-identity`. **Changed:** the proposal claims the one term.

What the review confirmed: every scenario has a row and every row has a scenario; all cited test names exist and assert what their rows claim; the gate's two bounds are right; no real credential appears in any test, spec or document; and this package redefines none of the four root glossary terms.

## Evidence

Commit measured: `3f3f60a` for the tests, `0c62356` for the three strengthened ones. Suite at both: 403 passed, 0 failed, 6 ignored; 333 passed at the base commit `5191d76`.

| Scenario | Code that enforces it | Test that pins it |
| --- | --- | --- |
| A gated route in a backend | `middleware.rs` no-credential branch; `mod.rs` backend arm under `route_layer` | `every_gated_route_refuses_a_request_without_a_credential` |
| A gated route in a router | `middleware.rs` no-credential branch; `mod.rs` router arm under `route_layer` | `every_gated_route_refuses_a_request_without_a_credential` |
| A wrong key in `Authorization` | `middleware.rs` comparison | `a_wrong_key_is_refused_in_either_header` |
| A wrong key in `X-API-Key` | `middleware.rs` comparison | `a_wrong_key_is_refused_in_either_header` |
| The scheme word in any case | `middleware.rs` scheme-word match | `the_bearer_scheme_word_is_matched_case_insensitively` |
| The key in `X-API-Key` alone | `middleware.rs` header read | `x_api_key_authenticates_the_data_plane` |
| No scheme word | `middleware.rs` two-part check | `a_malformed_authorization_header_is_refused_with_its_own_message` |
| Another scheme | `middleware.rs` scheme-word check | `a_malformed_authorization_header_is_refused_with_its_own_message` |
| More than two parts, or an empty part | `middleware.rs` part-count check | `a_malformed_authorization_header_is_refused_with_its_own_message` |
| No key configured | `middleware.rs` configured-key read; `error.rs` unconfigured variant | `an_unconfigured_key_is_a_500_on_every_gated_route` |
| An empty key configured | `middleware.rs` empty-key filter | `an_empty_configured_key_is_treated_as_unconfigured` |
| The open routes, uncredentialed | `mod.rs` routes chained after `.merge(gated)`, so outside `route_layer` | `open_routes_answer_without_a_credential` |
| The open routes with a wrong credential | `mod.rs`, the same three routes in the same position | `a_wrong_key_does_not_lock_the_open_routes` |
| An unknown path | `mod.rs` fallback; `misc.rs` not-found handler | `an_unknown_route_is_a_404_json_body_without_the_gate` |
| A credentialed request to a credential route on a router | `mod.rs` router arm, which omits both routes | `a_router_does_not_expose_the_credential_administration_routes` |
| An uncredentialed request with the wrong method | `middleware.rs`, which runs before routing | `the_gate_applies_to_every_method_on_a_gated_path` |
| A credentialed request with the wrong method | Inherited, not owned: axum's `MethodRouter` answers 405 when no route serves the method, and the proxy adds no method handling of its own. The promise is the framework's and an axum upgrade could change it without an edit here | `the_gate_applies_to_every_method_on_a_gated_path` |

Every row's test fails against the copy of the code named in Decision 2, except the two controls listed there.

## Decision register

Behavior the code has and no document decides. None of it is a requirement; each is a recommendation for the owner.

**D1 — `Authorization` shadows `X-API-Key`.** *Open. Most client-affecting item in this capability.* The middleware reads `Authorization` first and, when it is present and non-empty, does not look at `X-API-Key`: a malformed or wrong `Authorization` header is refused even when `X-API-Key` carries the right key, and an empty `Authorization` header is treated as absent. A client that sends both — an SDK that sets one and middleware that adds the other — is refused for the one it did not mean to send. Recorded by `observation_an_authorization_header_shadows_a_valid_x_api_key`; cited by no scenario. *Recommendation:* specify it, because a client can rely on it once written down; the alternative is to try both headers and accept either, which is a behavior change and needs its own decision.

**D2 — an empty `X-API-Key` value is treated as absent.** *Open.* The same filter that treats an empty `Authorization` as absent is applied to `X-API-Key`, so a client that sends the header with an empty value is refused as uncredentialed rather than as wrong. No test names it and no document decides it. *Recommendation:* fold into D1's decision — whichever way header precedence goes, the empty-value case should be written down with it.

**D3 — a body that is not JSON is a 400 before anything is sent on.** *Decided elsewhere; recorded, not specified here.* `tests/proxy_authentication.rs` holds a test for it in both modes, because the ordering is worth pinning: the gate and the parse both happen before the upstream is asked. Which capability owns the parse is not this one — it is the data-plane capability on a backend and account routing on a router. *Recommendation:* leave the test where it is and cite it from whichever of those two owns request parsing.

## Known limits

**The comparison is constant-time, and no test says so.** `middleware.rs` compares the presented key with the configured one byte by byte, folding XOR rather than short-circuiting — a hardening over the Go original's `!=`. It is not observable to a client, and an in-process timing assertion would be flaky on a shared machine, so it is out of the requirements. *Recommendation:* leave it out; if it is ever to be promised, it belongs to a threat model, not to a spec a client reads.

**Nothing here says what the proxy's log output carries.** The gate logs the request URI on every refusal and the configured key is never logged, but no test in this package asserts that, and the one that was written for it was dropped as unreliable — see `recover-credential-lifecycle/design.md` for the measurement. *Recommendation:* treat log redaction as the observability capability's claim, with an instrument that runs the proxy as its own process.