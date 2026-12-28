# Tasks

A recovered baseline. The behavior already exists; the work is showing that each requirement is enforced and pinned, and getting it ratified.

## 1. Pin the behavior

- [x] 1.1 Add a test for every scenario that no existing test established (`tests/observability.rs`: nine tests; `tests/trace_context.rs`: four; `tests/trace_export.rs`: four, plus `nothing_reaches_a_configured_collector`, which records an observation no scenario cites; `tests/support/operational.rs`: the shared helpers). Verify: `cargo test --locked` passes with 362 tests, 333 before, measured in `~/.cache/zeus-cargo-target/codex-proxy-rs-openspec-wp3` at the head of this branch on the rebased `5191d76`.
- [x] 1.2 Show the new tests, and the existing unit tests this change cites, can fail. Verify: each cited one fails on a copy of its file with the behavior it names removed, or has its limit recorded; 35 copies in `design.md` Decision 5.
- [x] 1.3 Show that a span's delivery cannot be promised today. Verify: `tests/trace_export.rs` `nothing_reaches_a_configured_collector` asserts an empty collector, the exporter thread's panic, and the two shutdown warnings.

## 2. Record the evidence and the open decisions

- [x] 2.1 Write the evidence table with one row per scenario, naming the commit measured. Verify: `design.md` § Evidence has 19 rows, one per scenario in `specs/observability/spec.md`.
- [x] 2.2 Put every behavior no document decides in the decision register instead of a requirement, and list what an ADR already decides separately. Verify: `design.md` § Decision register, A1 to A9 and D1 to D5, with Known limits below them.
- [x] 2.3 Disposition each reconciliation item the tracker names for this package. Verify: `design.md` § Items from #40 has one row per item.
- [x] 2.4 Reconcile the README and the ADRs against the code without editing either. Verify: `design.md` § Reconciliation has one row per statement checked, each matched, a documentation defect, or an open decision.
- [x] 2.5 Format check. Verify: `openspec validate recover-observability --strict --no-interactive` passes.

## 3. Review

- [x] 3.1 Independent read of the evidence table by a reviewer who did not write it: every cited test read against its row, and every row checked against the spec's wording. Verify: findings and what each changed are in `design.md` Decision 6.
- [x] 3.2 Address every finding from 3.1 that changes a requirement, a test or a row. Verify: one line per finding in `design.md` Decision 6.
- [ ] 3.3 The pull request's review gate holds on its current head. Verify: `/review` and `/improve` both analyzed that head with nothing actionable left.
- [ ] 3.4 When #31 is fixed, remove or rewrite the two tests that record today's failure, and make delivery a requirement. Verify: linked to #31; noted in `design.md` Risks.

## 4. Ratification

- [ ] 4.1 Owner ratification recorded
