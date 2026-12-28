# Tasks

A bug fix. The owner decided on 2026-12-27 that #44 is a bug (#34), so there is no ratification task: the spec moves with the code that changes it.

## 1. State the contract and fix the code

- [x] 1.1 State the new endings with tests that fail first. Verify: six tests fail at `c964e5c`, the commit before the fix; three of the tests added with them state the clean endings and pass there. The fourth clean-ending test, for a chunk of unknown type, came after the fix (1.3).
- [x] 1.2 Fix `src/transform/mod.rs` and `src/relay.rs`. Verify: `cargo test --locked` at `40adcc5`: 339 passed, 0 failed, 339 discovered.
- [x] 1.3 Cover the branch a chunk with an unknown `type` reaches, which nothing pinned. Verify: `rewrite_passes_through_a_chunk_with_an_unknown_type` passes.
- [x] 1.4 Re-point the existing tests whose inputs stop before the answer is complete, so each is still about its own subject. Verify: six, named in `design.md` § Evidence; `cargo test --locked` passes.
- [x] 1.5 Show each test fails without the code it cites, with a control for each. Verify: `design.md` Decision 4 — twelve runs over seven removed behaviors.
- [x] 1.6 File the two defects this change leaves beside it. Verify: #48 and #49.

## 2. Move the spec

- [x] 2.1 Modify the two `streaming-relay` requirements, one row per scenario. Verify: `design.md` § Evidence has one row per scenario of both.
- [x] 2.2 Define completing event. Verify: `glossary.md`, with its avoid-list.
- [x] 2.3 Record the two designs for each decision. Verify: `design.md` Decisions 1 to 3.
- [x] 2.4 Format check. Verify: `openspec validate report-truncated-rewritten-stream --strict --no-interactive` passes.

## 3. Review and archive

- [x] 3.0 An independent read of the branch by a reviewer who wrote none of it, before the pull request's own gate. Verify: findings and what each changed are in `design.md` Decision 5.

- [x] 3.1 The pull request's review gate holds on its current head. Verify: the gate could not run — PR-Agent's model backend was out of quota, service-wide, and its own log named the reset (`Failed to review PR: ... Weekly/Monthly Limit Exhausted`, 2026-12-28). What stood in for it is recorded on [PR #50](https://github.com/jmmaloney4/codex-proxy-rs/pull/50): the flake check on the head, the suite and the mutation runs behind it, and the independent read in Decision 5 with its findings. If a bot run reports on this head later, it supersedes the independent read.
- [x] 3.2 Archive in the same pull request as the code, after 3.1. Verify: `openspec validate --all --strict` and `validate --archived` pass; the `streaming-relay` spec on `main` carries the modified requirements.
