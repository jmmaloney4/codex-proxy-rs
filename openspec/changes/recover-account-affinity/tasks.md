# Tasks

A recovered baseline. The behavior already exists; the work is showing that each requirement is enforced and pinned, and getting it ratified — plus deciding what to do about the one behavior in the register that contradicts an accepted ADR.

## 1. Pin the behavior

- [x] 1.1 Add a test for every scenario that no existing test established (`tests/account_affinity.rs`: sixteen tests — ten against an in-memory store double, four against a disposable Redis-compatible server, and two recording behaviors no scenario cites). Verify: `cargo test --locked` passes with the suite at 403 passed, 0 failed, 6 ignored — 333 at the base commit.
- [x] 1.2 Make the store-backed scenarios runnable without pretending they ran: they are `#[ignore]`d unless `CODEX_PROXY_TEST_REDIS_SERVER` names a disposable server, and each starts and stops its own server bound to 127.0.0.1 on a port it chose, killing the child it spawned. Verify: `cargo test --locked --test account_affinity -- --ignored --test-threads=1` with that variable set passes 6 tests; without it, a plain run reports them as ignored.
- [x] 1.3 Show the new tests can fail. Verify: each cited one fails against a copy of the production file with the behavior it names removed, or has its limit recorded; table in `design.md` Decision 2.

## 2. Record the evidence and the open decisions

- [x] 2.1 Write the evidence table with one row per scenario, naming the code that enforces it and the test that pins it, and naming the commit measured. Verify: `design.md` § Evidence has one row per scenario in `specs/account-affinity/spec.md`.
- [x] 2.2 Record the outage finding as a suspected defect against ADR 007 §4, with the measurement behind it and a recommendation, and keep it out of the requirements. Verify: `design.md` § Decision register names the ADR clause, the test that holds the observation, and what a fix would have to change.
- [x] 2.3 Format and structure check. Verify: `openspec validate recover-account-affinity --strict --no-interactive` passes.

## 3. Review

- [x] 3.1 Independent read of the evidence table by a reviewer who did not write it: every cited test read against its row, and every row checked against the spec's wording. Verify: findings are in `design.md` Decision 4.
- [x] 3.2 Address every finding from 3.1 that changes a requirement, a test or a row. Verify: one line per finding in `design.md` Decision 4; seven of nine changed a document, and the ninth is recorded there as a disagreement the wording fixed.

## 4. Ratification

- [ ] 4.1 Owner ratification recorded