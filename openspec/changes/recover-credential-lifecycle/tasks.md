# Tasks

A recovered baseline. The behavior already exists; the work is showing that each requirement is enforced and pinned, and getting it ratified.

## 1. Pin the behavior

- [x] 1.1 Add a test for every scenario that no existing test established (`tests/credential_lifecycle.rs`: fifteen tests, one of them an observation cited by no scenario). Every credential in them is an inert string in a temporary directory. Verify: `cargo test --locked` passes with the suite at 403 passed, 0 failed, 6 ignored — 333 at the base commit.
- [x] 1.2 Show the new tests can fail. Verify: each cited one fails against a copy of the production file with the behavior it names removed, or has its limit recorded; table in `design.md` Decision 2.

## 2. Record the evidence and the open decisions

- [x] 2.1 Write the evidence table with one row per scenario, naming the code that enforces it and the test that pins it. Verify: `design.md` § Evidence has one row per scenario in `specs/credential-lifecycle/spec.md`.
- [x] 2.2 Put every behavior no document decides in the decision register instead of a requirement, including the log-redaction claim that was attempted and dropped. Verify: `design.md` § Decision register lists each with a recommendation and names the test or measurement behind it.
- [x] 2.3 Format and structure check. Verify: `openspec validate recover-credential-lifecycle --strict --no-interactive` passes.

## 3. Review

- [x] 3.1 Independent read of the evidence table by a reviewer who did not write it: every cited test read against its row, and every row checked against the spec's wording. Verify: findings are in `design.md` Decision 4.
- [x] 3.2 Address every finding from 3.1 that changes a requirement, a test or a row. Verify: one line per finding in `design.md` Decision 4; six of eleven changed a document, the other five were wording or were recorded as deliberate omissions.

## 4. Ratification

- [ ] 4.1 Owner ratification recorded