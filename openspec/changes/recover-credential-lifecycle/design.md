# Design

## Overview

This change writes down a capability the code already has. A requirement is in the spec only if production code enforces it and a test fails when that code stops doing so. Where behavior exists but nothing decides whether it is wanted, it stays out of the spec and sits in the register below with a recommendation. No production code changes: `git diff 5191d76 -- src` is empty at the end of this branch.

## Context

See `proposal.md` — Why. Five files hold this behavior. `src/server/admin.rs` is the operator's surface — `update_credentials` takes a push and `credentials_status` answers a read — and it is the most-cited file in the evidence below. `src/credentials/env.rs` is the store that reads the process environment and cannot refresh. `src/credentials/fs.rs` is the file store: a unique 0600 temporary file beside the target, a rename onto it, and an fsync of the parent directory. `src/credentials/refresher.rs` is the policy: when a refresh is earned, what it must return to be believed, and what is persisted. `src/server/error.rs` turns a credential failure into the 503 a client sees, and `src/upstream.rs` is where a 401 earns its one retry. ADR 004 records the credential stores and the divergence register, including that refresh is a no-op for the environment store.

Constraint that shaped the evidence: the tests could not touch `src/`, and no test may contain a real credential. Every credential here is an inert string (`wp2-access-stand-in`, `wp2-refresh-stand-in`) in a temporary directory, and the token endpoint is a loopback mock that answers from a script. Where a test asserts a body carries no token material, the string it looks for is one of those stand-ins, so the assertion is about this code and not about a secret.

## Goals / Non-Goals

**Goals:**

- One evidence row per scenario in `specs/credential-lifecycle/spec.md`, each naming the code that enforces it and the test that pins it.
- Tests that can fail, checked by running each against a copy of the production file with the behavior it cites removed.
- A written record of the behavior no document decides — including the claim this package could not test, and why.

**Non-Goals:**

- Changing any behavior, including the two the register calls open questions.
- How a request is turned into an upstream request, and what an upstream answer means. Those are the data-plane capabilities; this one stops at "credentials could not be had".
- Where the credentials on disk come from in the first place: the login flow that produces them, and the deployment that mounts the volume.
- The refresh *schedule*: the sixty-minute buffer, the background tick, and the single-flight guard. ADR 004 decides those; this spec records only their observable edges, where a client or an operator can see them.

## Decisions

### 1. Tests first, then the spec

The spec was drafted from the code and ADRs, then each scenario was checked against the tests that existed. Where no test could tell the behavior from its absence, a test was added. `3f3f60a` holds the fifteen tests; `0c62356` strengthened three in other capabilities' files. The evidence table below names both.

*Alternative considered:* test the stores directly and skip the admin routes. Rejected: the operator's contract is the route, and two of the behaviors worth pinning — a refused push creating no file, and a failed push leaving the stored credentials alone — only exist at that boundary. The tests drive the real router over a loopback upstream and a real temporary filesystem.

### 2. A mutation check for every test that pins a requirement

Each test was run against a copy of one production file with the behavior it cites removed, one at a time, and restored afterwards. 68 mutations were run across this branch's five capabilities; the rows for this capability are below, and `src/` is clean after every one.

| Test | Copy of the code it fails on |
| --- | --- |
| `the_environment_store_retries_a_401_once_with_the_same_token` | the environment store's refresh returns an error instead of succeeding as a no-op |
| `a_complete_bootstrap_creates_the_file_and_status_reports_it` | the status route reports the expiry as zero |
| `an_incomplete_bootstrap_is_refused_and_creates_no_file` | the required-field check is skipped |
| `a_bootstrap_without_an_account_is_refused_and_creates_no_file` | a missing account is filled in rather than refused |
| `a_write_that_fails_leaves_no_temporary_file_behind` | the temporary file is not removed when the write fails |
| `an_update_over_an_unwritable_volume_is_a_500_and_keeps_the_stored_credentials` | the failed update answers 400 instead of 500 (run where the volume really is unwritable — the test skips and asserts nothing where the process can still write, see D3) |
| `status_flags_follow_the_stored_expiry` | `needsRefreshSoon` never applies |
| `status_of_a_missing_or_unreadable_file_reports_no_credentials` | a store that cannot be read reports `hasCredentials` true |
| `admin_responses_carry_no_token_material` | the status body carries the access token |
| `a_non_positive_token_lifetime_is_rejected_and_the_stored_token_used` | a non-positive lifetime is accepted |
| `an_unrotated_refresh_token_is_kept` | an empty rotated refresh token erases the stored one |
| `a_failed_forced_refresh_fails_the_request_with_503` | the forced refresh's error is swallowed |
| `a_missing_credential_file_fails_data_plane_requests_with_503` | a credential failure answers 500 instead of 503 |

Two tests are not in that table, and the reason is the same in both cases: what they claim is an absence, and removing code cannot produce an absence.

- `an_error_body_for_an_unusable_file_quotes_none_of_the_file` has two legs. The 503 leg is pinned by the last row above. The "quotes none of the file" leg cannot be: no one-line removal makes the file's text appear in an error, because the text never enters the error constructor. The test asserts the property directly instead, with a control beside it — the error does name the file as invalid, so a leak would have been in the same string.
- `observation_a_malformed_admin_body_is_refused_before_the_store` is cited by no requirement and was not mutation-checked.

### 3. The store's promises are written at the boundary a party observes

The spec says what an operator is told and what a client receives, not what the store returns internally. `FsAuthFile` has several error variants and a mutex; none of them is a requirement, because no party outside the process can observe them and a refactor between variants must not need a spec change. The one internal promise worth keeping — that a failed write leaves no credential-bearing file — is specified because a directory listing is observable to an operator with read access to the volume.

### 4. Independent read

A reviewer who did not write this package read all 17 evidence rows against their cited tests and their spec wording, traced all 14 requirements to the code that enforces them, checked every cited file and symbol exists, scanned both test files and every document for secret-shaped strings, and judged all 13 mutation rows against what the named test asserts. It found eleven things; six changed a document, five were wording. What each changed:

1. **The 0600/0700 promise was broader than the code.** `fs.rs` sets 0700 only on directories it *creates*, and says why in a comment: a pre-mounted volume may rely on group bits that a blanket chmod would strip. The requirement said the file and "its directory" are private, which is true of a bootstrap and false of a steady-state backend on a pre-existing volume. **Changed:** the requirement now promises the modes for what the proxy creates and says a pre-existing directory keeps the mode its deployment gave it. This was the reviewer's clearest catch and the only one that would have published a promise the code does not keep.
2. **"Without refreshing" was stronger than the guarantee.** The status route does not refresh; the background tick does, and it can fire between two reads. **Changed:** "SHALL NOT refresh credentials in order to answer", scoping the promise to the route's own work — which is what both the code and the test's `endpoint.hits == 0` assertion actually establish.
3. **The two "No credential file" rows were indistinguishable.** They belong to different requirements (the status route and the data plane) with different code and different tests, but shared a label, so the table could not be audited as written. **Changed:** the labels now name the route.
4. **The unwritable-volume row stated its result unconditionally.** That test probes its volume and returns without asserting anything where the process can still write. **Changed:** the row and the mutation table both carry the caveat, so the claim is not read as verified everywhere.
5. **Nine rows described `admin.rs` functions by role rather than by name.** **Changed:** `admin::update_credentials` and `admin::credentials_status`.
6. **The Context said "Three files hold this behavior" and named five**, omitting the file the evidence cites most. **Changed:** five, with `admin.rs` leading.

The reviewer also found one thing it did not change, recorded here so the omission is deliberate: the malformed-body observation's claim that a mutation "would also fail it" is an inference the author did not run, and the reviewer was right to call it unverifiable from the table. It is marked as inference in `recover-proxy-authentication/design.md`, which holds that test.

What the review confirmed, so the next reader knows these were checked rather than assumed: every scenario has a row and every row has a scenario, in both packages; all 29 cited test names exist and assert what their rows claim; the two bounds that could have been exclusive-versus-inclusive wrong are right (`needsRefreshSoon` at 60 minutes against a 30-minute token, `isExpired` at zero against a one-hour-old token); no real credential appears anywhere; and neither package redefines a root glossary term.

## Evidence

Commit measured: `3f3f60a` for the tests, `0c62356` for the three strengthened ones. Suite at both: 403 passed, 0 failed, 6 ignored; 333 passed at the base commit `5191d76`.

| Scenario | Code that enforces it | Test that pins it |
| --- | --- | --- |
| The upstream rejects the given credential | `env.rs` refresh as a no-op; the one 401 retry in `upstream.rs` | `the_environment_store_retries_a_401_once_with_the_same_token` |
| A push of all four fields | `admin::update_credentials`; `fs.rs` write path (0600 file, 0700 on directories it creates); `admin::credentials_status` | `a_complete_bootstrap_creates_the_file_and_status_reports_it` |
| A push missing any required field | `admin::update_credentials` required-field check | `an_incomplete_bootstrap_is_refused_and_creates_no_file` |
| A push with no or an empty account | `refresher.rs` bootstrap account check | `a_bootstrap_without_an_account_is_refused_and_creates_no_file` |
| The final rename fails | `fs.rs` temporary-file cleanup on failure | `a_write_that_fails_leaves_no_temporary_file_behind` |
| The volume cannot be written | `fs.rs` write path; `admin::update_credentials` | `an_update_over_an_unwritable_volume_is_a_500_and_keeps_the_stored_credentials` (this test probes its volume and skips where the process can still write — see D3) |
| A token inside the refresh window | `admin::credentials_status` | `status_flags_follow_the_stored_expiry` |
| A token long expired | `admin::credentials_status` | `status_flags_follow_the_stored_expiry` |
| No credential file (status route) | `admin::credentials_status` over a failing store read | `status_of_a_missing_or_unreadable_file_reports_no_credentials` |
| A credential file that is not readable as credentials | `fs.rs` read; `admin::credentials_status` | `status_of_a_missing_or_unreadable_file_reports_no_credentials` |
| The status route over stored credentials | `admin::credentials_status` | `admin_responses_carry_no_token_material` |
| A credential push | `admin::update_credentials` | `admin_responses_carry_no_token_material` |
| A request against an unreadable credential file | `fs.rs` read; `error.rs` upstream variant | `an_error_body_for_an_unusable_file_quotes_none_of_the_file` |
| The token endpoint answers with a zero lifetime | `refresher.rs` lifetime check | `a_non_positive_token_lifetime_is_rejected_and_the_stored_token_used` |
| The token endpoint answers with no new refresh token | `refresher.rs` rotated-token selection | `an_unrotated_refresh_token_is_kept` |
| An expired token whose refresh fails | `upstream.rs` forced refresh; `error.rs` upstream variant | `a_failed_forced_refresh_fails_the_request_with_503` |
| No credential file (data plane) | `upstream.rs` credential fetch; `error.rs` upstream variant | `a_missing_credential_file_fails_data_plane_requests_with_503` |

## Decision register

**D1 — what the admin endpoint does with a body it cannot read as its request type.** *Open.* A push that is not JSON, has a field of the wrong type, or carries no content type is refused before the store is touched, with a client error whose exact status and body are the framework's rather than a decision anyone made. Recorded by `observation_a_malformed_admin_body_is_refused_before_the_store`; cited by no scenario. *Recommendation:* specify the status and the body, because an operator scripting a push meets it; the alternative is to leave it to the framework and say so.

**D2 — the log output carries no credential.** *Not tested, deliberately.* This claim was attempted and dropped. A log line captured in-process is not reliable enough to fail when a credential leaked into it: `tracing-core` caches each log site's enabled state for the whole process, and while a capture subscriber is the only registered one that cache is rebuilt against whichever thread reaches the site first, so another test's thread can silently switch a line off for the rest of the process. Measured: the middleware's own request line went missing in about one run in eight of this target, at two test threads, whether or not the log sites were pre-registered. A control cannot fix it — the line the control checks may be the line that disappears. The measurement is recorded in `tests/credential_lifecycle.rs` beside the tests, so nobody re-attempts it without reading why. *Recommendation:* if the promise is wanted, make the instrument a separate process: run the proxy, drive it, and read its stderr. That can fail for the right reason. Until then the claim stays unmade rather than half-made.

**D3 — a failed push over an unwritable volume is only tested where the volume really is unwritable.** *Known limit, not an open question.* The test makes its directory read-only and then probes: if this process can still write — running as root, or a filesystem that ignores the mode — it prints and returns rather than passing vacuously. On this machine the probe fails and the test runs. *Recommendation:* leave it; a vacuous pass would be worse than a skip, and the skip is loud.

## Known limits

**The refresh schedule is not pinned here.** The sixty-minute buffer, the ten-minute background tick and the single-flight guard are ADR 004's, and no test in this package observes them: the buffer shows up only as the `needsRefreshSoon` flag, and the tick is not exercised at all. *Recommendation:* if the schedule is to be promised, it needs its own capability or an extension of this one with tests that can observe a tick without waiting for one.

**Concurrency across processes is out of scope.** The file store's mutex is in-process; two backends sharing one volume is not covered by any test and not decided by any document read here. *Recommendation:* record it as fog — written down, not built — unless a deployment actually shares a volume.