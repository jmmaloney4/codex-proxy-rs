# Tasks

A bug fix. The owner decided on 2026-12-27 that #45 is a bug (#34), so this change has no ratification task: it does not publish a recovered baseline, and the spec moves with the code that changes it.

## 1. State the contract and fix the code

- [x] 1.1 State the streamed chat case with a test that fails first. Verify: `chat_streaming_mirrors_an_answer_that_is_not_an_event_stream` fails at `32a1fe9`, the commit before the fix.
- [x] 1.2 Fix `src/server/chat.rs`: one check for an event stream, ahead of both chat paths. Verify: `32b8c9a` adds the check and removes nothing; `chat_streaming_mirrors_an_answer_that_is_not_an_event_stream` passes there.
- [x] 1.3 Cover the non-streaming chat request, which had the same hole, and keep `/v1/responses` as the control. Verify: `chat_non_streaming_mirrors_an_answer_that_is_not_an_event_stream` and `responses_streaming_mirrors_an_answer_that_is_not_an_event_stream` pass at `32b8c9a`.
- [x] 1.4 Show each test fails without the code it cites. Verify: six runs against two copies of the code, table in `design.md` Decision 4.
- [x] 1.5 The suite passes. Verify: `cargo test --locked` at `32b8c9a`: 333 passed, 0 failed.

## 2. Move the spec

- [x] 2.1 Add the requirement and its three scenarios to `upstream-communication`, with one evidence row per scenario. Verify: `design.md` § Evidence has three rows for it.
- [x] 2.2 Narrow the `streaming-relay` scenario that said "the upstream answers 200". Verify: `specs/streaming-relay/spec.md` carries the whole modified requirement.
- [x] 2.3 Record the two designs for each decision. Verify: `design.md` Decisions 1 to 3.
- [x] 2.4 Format check. Verify: `openspec validate mirror-non-event-stream-answer --strict --no-interactive` passes.

## 3. Review and archive

- [x] 3.1 The pull request's review gate holds on its current head. Verify: held on `304105e` (#47): `/review` found no major issue, `/improve` found no code suggestion; `nix flake check -L` passed on the same commit.
- [x] 3.2 Archive in the same pull request as the code, after 3.1. Verify: `openspec/specs/upstream-communication/spec.md` has a Purpose and the requirement; the `streaming-relay` spec carries the modified scenario and one added sentence in its Purpose; `openspec validate --all --strict` and `validate --archived` pass.
