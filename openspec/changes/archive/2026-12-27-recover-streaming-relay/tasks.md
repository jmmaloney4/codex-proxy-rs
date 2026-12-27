# Tasks

A recovered baseline. The behavior already exists; the work is showing that each requirement is enforced and pinned, and getting it ratified.

## 1. Pin the behavior

- [x] 1.1 Add a test for every scenario that no existing test established (`tests/relay.rs`: fifteen tests; `tests/server_http.rs`: two tests and two assertions in an existing one). Verify: `cargo test --locked` passes at `390e47d` with 331 tests, 314 before.
- [x] 1.2 Show the new relay tests can fail. Verify: each cited one fails on a copy of `src/relay.rs` with the behavior it names removed, or has its limit recorded; table in `design.md` Decision 2.

## 2. Record the evidence and the open decisions

- [x] 2.1 Write the evidence table with one row per scenario, naming the commit measured. Verify: `design.md` § Evidence has 18 rows, one per scenario in `specs/streaming-relay/spec.md`.
- [x] 2.2 Put every behavior no document decides in the decision register instead of a requirement, and list what an ADR already decides separately. Verify: `design.md` § Decision register, A1 to A4 and D1, D5, D6, D7.
- [x] 2.3 Format check. Verify: `openspec validate recover-streaming-relay --strict --no-interactive` passes.

## 3. Review

- [x] 3.1 Independent read of the evidence table by a reviewer who did not write it: every cited test read against its row, and every row checked against the spec's wording. Verify: findings and what each changed are in `design.md` Decision 5.
- [x] 3.2 Address every finding from 3.1 that changes a requirement, a test or a row. Verify: one line per finding in `design.md` Decision 5.
- [x] 3.3 The pull request's review gate holds on its current head. Verify: `/review` and `/improve` both analyzed that head with nothing actionable left. Held on `45b5c50` (#43): `/review` found no major issue, `/improve` found no code suggestion.

## 4. Ratification

- [x] 4.1 Owner ratification recorded: [all nine requirements stand, Jack's words of 2026-12-27 recorded on the change's pull request](https://github.com/jmmaloney4/codex-proxy-rs/pull/43#issuecomment-8131905627).
