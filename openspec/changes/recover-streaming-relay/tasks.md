# Tasks

A recovered baseline. The behavior already exists; the work is showing that each requirement is enforced and pinned, and getting it ratified.

## 1. Pin the behavior

- [x] 1.1 Add a test for every scenario that no existing test established (`tests/relay.rs`: eleven tests; `tests/server_http.rs`: one test and two assertions in an existing one). Verify: `cargo test --locked` passes at `3d958c8` with 326 tests, 314 before.
- [x] 1.2 Show the new relay tests can fail. Verify: each fails on a copy of `src/relay.rs` with the behavior it cites removed; table in `design.md` Decision 2.

## 2. Record the evidence and the open decisions

- [x] 2.1 Write the evidence table with one row per scenario, naming the commit measured. Verify: `design.md` § Evidence has 18 rows, one per scenario in `specs/streaming-relay/spec.md`.
- [x] 2.2 Put every behavior no document decides in the decision register instead of a requirement. Verify: `design.md` § Decision register, D1 to D6.
- [x] 2.3 Format check. Verify: `openspec validate recover-streaming-relay --strict --no-interactive` passes.

## 3. Review

- [ ] 3.1 Independent read of the evidence table by a reviewer who did not write it: every cited test read against its row, and every row checked against the spec's wording. Verify: the findings and what each changed are posted on this change's pull request.
- [ ] 3.2 Address every finding from 3.1 that changes a requirement, a test or a row, or say on the pull request why it stands. Verify: the pull request carries one reply per finding.
- [ ] 3.3 The pull request's review gate holds on its current head. Verify: `/review` and `/improve` both analyzed that head with nothing actionable left.

## 4. Ratification

- [ ] 4.1 Owner ratification recorded
