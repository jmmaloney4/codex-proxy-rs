# Design

## Overview

One check in one handler. `src/server/chat.rs` now asks whether the upstream's answer is an event stream and, when it is not, hands the answer to `mirror_success_response`, which the `/v1/responses` handler already uses for the same case. No other production code changes.

The design work was in three decisions: what the client should get instead, which capability owns the rule, and how far the fix reaches. Each has a second design below.

## Context

See `proposal.md` for why. The relevant code:

- `src/server/stream.rs` `is_event_stream` reads the upstream content type and says whether its media type is `text/event-stream`.
- `src/server/stream.rs` `mirror_success_response` reads the whole body and returns it with the upstream's status and the headers the proxy forwards.
- `src/server/responses.rs` calls both, in that order, before either Responses path.
- `src/server/chat.rs` called neither. It went by the client's `stream` field alone.

ADR 004, item 8, records why a non-event-stream body is mirrored and not emptied: the Go proxy pushed every 2xx through its pass-through relay, which silently emptied such a body, and this port does not. The item names `/v1/responses` only, because that was the only handler with the check. Its reason does not depend on the endpoint.

## Goals / Non-Goals

**Goals:**

- A client of `/v1/chat/completions` gets the upstream's answer when that answer is not an event stream, whether or not the client asked for a stream.
- The spec says so, with a test behind each scenario that fails without the check.
- The ratified `streaming-relay` baseline stops saying something this change makes false.

**Non-Goals:**

- What happens to a non-200 answer (`mirror_error_response`). It works the same way today and no scenario in this change covers it; #38 recovers it.
- A 200 whose body cannot be read to the end. `mirror_response` answers 502 in that case. That is a different failure and no scenario here covers it.
- An event stream that carries something other than what the handler expects, such as chat chunks on the Responses endpoint.
- How a router forwards an answer. A router returns what a backend already sent (`proxy_response`) and has neither a relay nor a check to make.
- Whether a client that asked for a stream should be told, some other way, that it did not get one. See Risks.

## Decisions

### 1. The answer is sent on, not refused

**Chosen: mirror the answer.** The client gets the upstream's body with the upstream's content type.

*Alternative: refuse it.* Answer 502 with a JSON error saying the upstream did not send a stream. The client then knows something went wrong, and no client mistakes a plain object for a stream.

Why mirror: the upstream produced an answer and the request succeeded. Refusing it turns a success into a failure the proxy invented, and it throws away the one thing the client wanted. ADR 004 already made this call for `/v1/responses`, so mirroring makes the two endpoints agree; refusing would need the Responses handler changed too, which is outside a fix for #45. The cost of mirroring is in Risks: a client that reads strictly as a stream of events now has a body it cannot read that way. It used to get an empty answer that looked complete, which is worse, because nothing tells anyone.

### 2. The rule belongs to `upstream-communication`, not to `streaming-relay`

**Chosen: a new capability, `upstream-communication`, holding this one requirement.** #38 recovers the rest of it (status and error forwarding, authentication, the retry on 401).

*Alternative: put it in `streaming-relay`*, as the boundary of what that capability carries: "only an event stream is relayed; anything else is sent on as it came".

Why not the relay: the rule is not about how a stream is carried. It is about what reaches the client when there is no stream, and one of its three scenarios, the chat completion that did not ask for a stream, never goes near the relay. The `streaming-relay` Purpose says the capability is about the carriage only. A reader looking for "what do I get back when the upstream answers with a plain object" is asking about the upstream's answer, not about streams, and the inventory in #34 already lists non-event-stream forwarding under `upstream-communication`.

The cost: a capability spec starts with one requirement and a Purpose that describes mostly what is coming. #38 fills it in. The Purpose is written for the capability, not for this change, so it should not need rewriting.

`streaming-relay` still changes in one place. Its scenario "Streamed chat completion" began with "the upstream answers 200". After this change a 200 can be a plain object, so the scenario's condition is now "the upstream answers with an event stream", matching the one beside it for Responses.

### 3. One check, ahead of both chat paths

**Chosen: the check comes before the split on the client's `stream` field.**

*Alternative: the check inside the streaming branch only.* That is the smallest change that closes #45 as filed.

Why the wider one: the non-streaming branch had the same hole and a worse symptom. `buffer_chat_completion` read no event from the body, so the client got a completion with no content and `finish_reason: "stop"`. The streamed case at least ended with the sentinel and nothing else, which a client can notice; the buffered case was indistinguishable from a model that chose to say nothing. Both come from one missing check, so one check closes both. Fixing the filed case alone would have left the same defect one line below it.

Nothing about the event-stream paths changes. A chat request whose upstream answer is an event stream is relayed or buffered exactly as before.

### 4. Each test can fail, and the failure is the one it names

The three tests were run against two copies of the code. The script lives outside the repository; its method is the one the `streaming-relay` baseline used.

| Test (`tests/server_http.rs`) | No check in the chat handler | The check says "event stream" for every answer |
| --- | --- | --- |
| `chat_streaming_mirrors_an_answer_that_is_not_an_event_stream` | fails: stream headers, body `data: [DONE]` | fails |
| `chat_non_streaming_mirrors_an_answer_that_is_not_an_event_stream` | fails: body is a completion with no content | fails |
| `responses_streaming_mirrors_an_answer_that_is_not_an_event_stream` | passes (control) | fails |

- The first column is the code before the fix. It is what a reader can reproduce by taking the check out of `src/server/chat.rs`.
- The second column changes `is_event_stream` alone, in `src/server/stream.rs`. It shows each test depends on the check it cites: the two chat tests on the chat handler's call, the Responses test on the Responses handler's call.
- The control in the first column, third row, is what makes the first two rows mean something. A change confined to the chat handler cannot alter what the Responses endpoint does, and it does not.

`src/` was byte-identical after the last copy was reverted. The table was measured twice, the second time in a cargo cache built from empty for this branch alone, with the same six results. The first measurement used a cache that other checkouts of this repository were building into at the same time, which is not a sound place to measure: a test binary there may have been built from another checkout's sources.

The first test also fails at `32a1fe9`, the commit before the fix, where it was committed without the fix.

### 5. What this change does not decide

- ADR 004, item 8, still names `/v1/responses` alone. The ADR is left as written: its statement of the divergence is true, and the spec, not the ADR, now says which endpoints it holds for. #41 reconciles ADRs with ratified contracts and can decide whether the item should be amended.
- Whether a streamed request should get a signal that the answer is not a stream, beyond the content type. See Risks.
- Whether the non-event-stream path should log. `mirror_success_response` logs nothing today, for either endpoint.

## Evidence

Named commit: `32b8c9a`. `cargo test --locked -- --test-threads=2` there, in a cargo cache built from empty for this branch: 333 passed, 0 failed, 333 discovered. `tests/server_http.rs` 25. Before this change, at `cd63b7e`: 331 and 23. All three tests are new; `chat_streaming_mirrors_an_answer_that_is_not_an_event_stream` replaces `chat_streaming_gets_only_the_sentinel_when_upstream_answers_json`, which asserted the defect and was cited by no scenario.

| Requirement and scenario | Code that enforces it | Test that pins it | Result |
| --- | --- | --- | --- |
| **A success answer that is not an event stream is sent on as it came** — a chat completion request that asked for a stream | `src/server/chat.rs` `chat_completions`, the `is_event_stream` check and its `mirror_success_response` branch; `src/server/stream.rs` `is_event_stream`, `mirror_success_response` | `tests/server_http.rs` `chat_streaming_mirrors_an_answer_that_is_not_an_event_stream` (content type, whole body) | pass |
| **A success answer that is not an event stream is sent on as it came** — a chat completion request that did not ask for a stream | same | `tests/server_http.rs` `chat_non_streaming_mirrors_an_answer_that_is_not_an_event_stream` (content type, whole body) | pass |
| **A success answer that is not an event stream is sent on as it came** — a Responses request that asked for a stream | `src/server/responses.rs`, the `is_event_stream` check and its `mirror_success_response` branch; `src/server/stream.rs` as above | `tests/server_http.rs` `responses_streaming_mirrors_an_answer_that_is_not_an_event_stream` (content type, whole body) | pass; unchanged by this change |
| **An event stream response carries stream headers** — streamed chat completion (condition narrowed) | `src/server/stream.rs` `relay_response`, the two `headers.insert` calls; reached only when `is_event_stream` is true | `tests/server_http.rs` `chat_streaming_happy_path` (stream headers); `chat_streaming_mirrors_an_answer_that_is_not_an_event_stream` (the other content type when the answer is not an event stream) | pass |

Limits of these tests: the upstream is a loopback mock that answers with one `application/json` body. No test sends a 200 with no content type, with another content type such as `text/plain`, or with a body that stops midway. The requirement's wording covers the first two, and the check does treat them alike (anything that is not `text/event-stream` is mirrored), but no scenario names them and no test pins them.

The requirement says "backend". Nothing here runs the proxy as a router.

## Risks / Trade-offs

- [A client that asked for a stream cannot read the answer] → It gets `application/json` with a complete object, where before it got an event stream carrying only the sentinel. A strict stream reader now raises an error; before, it returned an empty answer. The error is the better outcome and it is the one `/v1/responses` has given since PR #18. Not mitigated further: adding an in-stream error event would mean fabricating a failure for a request that succeeded.
- [The upstream answers this way often, and clients depended on the old empty stream] → Nothing in the repository says how often it happens. The handler logs nothing for a mirrored success, so an operator cannot count it today. If that matters, the operational capability (#40) is where a log line or a metric would be specified.
- [A new capability starts with one requirement] → `upstream-communication` gets its full recovery in #38. Until then its spec is short but true. #38 must list it as a modified capability, not a new one; #38's issue says so.
- [`streaming-relay` and `upstream-communication` drift apart on where one ends] → The `streaming-relay` Purpose gains one sentence pointing to `upstream-communication` for an answer that is not an event stream. That edit is made when this change is archived.

## Open Questions

- Should a mirrored success be visible to an operator, by a log line or a metric? Raised under Risks; for #40.
- ADR 004 item 8 names one endpoint. Amend it, or leave ADRs as dated records and let the spec carry the scope? For #41.
