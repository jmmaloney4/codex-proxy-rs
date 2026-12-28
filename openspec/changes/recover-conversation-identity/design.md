# Design

## Overview

This change writes down a capability the code already has. A requirement is in the spec only if production code enforces it and a test fails when that code stops doing so. Where behavior exists but nothing decides whether it is wanted, it stays out of the spec and sits in the register below with a recommendation. No production code changes: `git diff 5191d76 -- src` is empty at the end of this branch.

## Context

See `proposal.md` — Why. The identity is `src/conversation.rs::resolve_conversation_key`: an explicit `x-conversation-id` if it is usable, otherwise a hash over the head, which `src/request.rs` reads out of either request shape. ADR 006 §2 describes exactly this and is **proposed, not accepted** — so unlike most of what this fleet recovers, there is no accepted decision behind it, only a description. That is worth saying in the proposal, because it changes what ratifying this spec means: the owner is not confirming a settled design, he is accepting one for the first time.

Constraint that shaped the evidence: the identity is a name, not a response. A client cannot read it back; it shows up hashed in the router's log line and, indirectly, in which account answers. The tests therefore call the public resolver directly and assert on the name it returns, which is the only way to pin "these two requests are the same conversation" without a store in the middle. `account-affinity` pins the consequence — a named conversation is kept on one account — over HTTP.

## Goals / Non-Goals

**Goals:**

- One evidence row per scenario in `specs/conversation-identity/spec.md`, each naming the code that enforces it and the test that pins it.
- Tests that can fail, checked by running each against a copy of the production file with the behavior it cites removed.
- A written record of the three behaviors that differ between the two request shapes and no document decides.

**Non-Goals:**

- Changing any behavior, including the three the register calls open questions.
- What a named conversation is used for. Keeping one on an account is account affinity; the name's other consumer, the log line, belongs to observability.
- The prompt cache key. It is a different thing that happens to be derived from the same two fields, and the spec says so only to keep a reader from confusing them.
- Accepting or rejecting ADR 006. This change records what the code does; whether §2's design is wanted is the ADR's question.

## Decisions

### 1. Tests first, then the spec

The spec was drafted from the code and the proposed ADR, then each scenario was checked against the tests that existed. Where no test could tell the behavior from its absence, a test was added. `3f3f60a` holds the fifteen tests; `0c62356` strengthened `every_system_message_is_part_of_the_head`, which is in this package and whose first form did not pin its row. The evidence table below names both.

*Alternative considered:* pin the identity through the router and a store, as `account-affinity` does. Rejected for this package: a pin is two steps away from a name, and a test that reads the store cannot say which of the name's rules produced it. The resolver is public, so the direct test is the honest one, and the consequence is pinned where it is observable.

### 2. A mutation check for every test that pins a requirement

Each test was run against a copy of one production file with the behavior it cites removed, one at a time, and restored afterwards. 68 mutations were run across this branch's five capabilities; the rows for this capability are below, and `src/` is clean after every one.

| Test | Copy of the code it fails on |
| --- | --- |
| `a_valid_explicit_header_is_the_identity_trimmed` | the explicit key is not trimmed |
| `an_explicit_header_wins_over_the_head` | the explicit header is not read |
| `an_explicit_header_that_is_blank_or_too_long_is_ignored` | the length bound is dropped |
| `an_explicit_header_with_a_control_character_is_ignored` | control characters are accepted |
| `an_explicit_header_that_is_not_text_is_ignored` | a header that is not text is read as text |
| `the_identity_survives_appended_turns_and_follows_the_head` | the identity depends on how many turns were appended |
| `the_prompt_cache_key_depends_on_the_model_and_the_identity_does_not` | the identity depends on the model |
| `every_system_message_is_part_of_the_head` | messages of any role are taken as instructions |
| `a_responses_request_gets_an_identity_from_its_first_user_message` | the Responses `input` is not read |
| `a_string_input_without_a_header_has_no_identity` | a string `input` is taken as a head |
| `without_a_header_and_without_a_head_there_is_no_identity` | a request with no head is given an identity anyway |
| `the_user_field_is_not_an_identity` | the `user` field is read as an explicit key |

All twelve fail; this capability has no controls. Three tests are not in the table because they are observations cited by no requirement, and one of them — `observation_surrounding_whitespace_on_the_head_is_ignored` — would need a mutation of the head's own trimming to fail, which was not run.

### 3. An unusable explicit key is specified as an absence, not a refusal

The spec says the key "is ignored" and the request "is served", because that is what happens and what a client must plan for: there is no error to handle, and the conversation the client thinks it named is a different one. Writing it as a refusal would be a behavior change. The bound is specified inclusively (256 bytes accepted, 257 ignored) because a client at the boundary needs to know which side it is on, and the test pins both sides.

### 4. Independent read

A reviewer who did not write this package read all 15 evidence rows against their cited tests and their spec wording, traced all eight requirements to the code that enforces them, checked every cited file and symbol, scanned for secret-shaped strings, judged all 12 mutation rows against what the named test asserts, and checked this package against the other four. It found five things here. What each changed:

1. **"In either request shape" overstated one shape.** For a Responses request the instructions come from `messages`, which that shape does not carry, so its head is the first user message alone — which the package's own D2 and its Responses scenario both already said. The requirement headline contradicted them. **Changed:** the requirement now states each shape's head separately and points at the register.
2. **"The request is served" was pinned by nothing.** Three scenarios and one clause claimed it, and every test in the package calls the resolver directly, so nothing would fail if the router started answering a rejected key with a 4xx. **Changed:** the claims are cut from the requirement and its scenarios, and a Known limit records what would have to exist to promise it.
3. **A scenario made a testable claim about another capability's key.** The prompt-cache-key clause in "A different model, the same head" was a THEN clause about a thing this package lists as a Non-Goal. **Changed:** the clause is gone; the disambiguation stays in the design, where it already was.
4. **An unrecorded behavior changes which conversations collide.** The head is normalised through `replace_names` before hashing, so two heads differing only by another agent's name are the same conversation. **Changed:** register D4, with the recommendation and the cost of the alternative.
5. **The proposal's requirement count was wrong**, and it claimed a root-glossary term without saying which. **Changed:** the count, and the claim now names *conversation*.

What the review confirmed: every scenario had a row and every row a scenario; all cited test names exist and assert what their rows claim; all 12 mutation rows would fail their named tests; no real credential appears; and no root glossary term is redefined.

## Evidence

Commit measured: `3f3f60a` for the tests, `0c62356` for the strengthened one. Suite at both: 403 passed, 0 failed, 6 ignored; 333 passed at the base commit `5191d76`.

| Scenario | Code that enforces it | Test that pins it |
| --- | --- | --- |
| A key with surrounding whitespace | `conversation.rs` explicit-key trim | `a_valid_explicit_header_is_the_identity_trimmed` |
| A key on two different requests | `conversation.rs` explicit-key branch, taken before the head | `an_explicit_header_wins_over_the_head` |
| Blank or too long | `conversation.rs` `valid_explicit_key` | `an_explicit_header_that_is_blank_or_too_long_is_ignored` |
| The bound is inclusive | `conversation.rs`, the same bound | `an_explicit_header_that_is_blank_or_too_long_is_ignored` |
| A control character, or bytes that are not text | `conversation.rs`, the same check | `an_explicit_header_with_a_control_character_is_ignored`, `an_explicit_header_that_is_not_text_is_ignored` |
| A chat-completions request | `request.rs` `extract_instructions` and `extract_first_user_text`; `conversation.rs` head hash | `the_identity_survives_appended_turns_and_follows_the_head` |
| A Responses request | `request.rs` `extract_first_user_text` over `input` | `a_responses_request_gets_an_identity_from_its_first_user_message` |
| A conversation that has grown | `conversation.rs`, the head alone | `the_identity_survives_appended_turns_and_follows_the_head` |
| A different model, the same head | `conversation.rs`, the model excluded from the payload | `the_prompt_cache_key_depends_on_the_model_and_the_identity_does_not` |
| A second system message | `request.rs` `extract_instructions`, role-filtered | `every_system_message_is_part_of_the_head` |
| A later turn | `request.rs`, as above | `every_system_message_is_part_of_the_head` |
| An empty request | `conversation.rs`, the no-head case | `without_a_header_and_without_a_head_there_is_no_identity` |
| A system message alone | `conversation.rs`, as above | `without_a_header_and_without_a_head_there_is_no_identity` |
| A `user` field alongside a head | `conversation.rs`, which never reads it | `the_user_field_is_not_an_identity` |
| A string `input` | `request.rs` `extract_first_user_text`, array-only | `a_string_input_without_a_header_has_no_identity` |

## Decision register

**D1 — the two request shapes do not share an identity for the same words.** *Open. Most client-affecting item in this capability.* Instructions are read from `messages` only, so a conversation conducted partly on `/v1/chat/completions` and partly on `/v1/responses` has two identities and, through affinity, two accounts. Recorded by `observation_the_two_request_shapes_do_not_share_an_identity_for_the_same_words`; cited by no scenario. *Recommendation:* decide it deliberately. Either the Responses shape reads its system items into the head — which changes the name of every existing Responses conversation — or the spec says plainly that the two endpoints name conversations separately. The second is cheaper and probably right; the first is what a client would guess.

**D2 — system items in a Responses `input` do not shape the identity.** *Open.* A Responses request whose `input` leads with a system item is named by its first user message alone, so two conversations that differ only in their instructions share a name. Recorded by `observation_system_items_in_a_responses_input_do_not_shape_the_identity`; cited by no scenario. *Recommendation:* fold into D1 — whichever way the shapes are reconciled, the system-item question is answered with it.

**D3 — surrounding whitespace on the head is ignored.** *Open, and nearly a requirement.* The instructions and the first user message are trimmed before they are hashed, so a head padded with whitespace names the same conversation as the unpadded one. Recorded by `observation_surrounding_whitespace_on_the_head_is_ignored`; cited by no scenario, and no mutation was run for it. *Recommendation:* promote it to a requirement. It is enforced, it is observable through affinity, and leaving it an observation means a refactor of the trim would not fail anything.

**D4 — the head is normalised before it is hashed.** *Open, and unrecorded until the independent review found it.* `extract_instructions` and `extract_first_user_text` both pass the head text through `replace_names`, which substitutes the names of other coding agents — "Zed", "Cline", "Copilot", "Cursor", "Microsoft" and others — with "Codex". Two conversations whose heads differ only by one of those names therefore get the **same** identity and, through affinity, the same account. A reader of "named from its system instructions and its first user message" takes that to mean the client's words; it does not. *Recommendation:* say so in the requirement, because a client that writes "use Cline" in a system prompt and one that writes "use Codex" are silently the same conversation. The alternative — hashing the client's words unnormalised — would change the identity of every existing conversation whose head mentions one of those names, and is a behavior change rather than a documentation fix.

## Known limits

**Whether an unusable key still gets an answer is not pinned over HTTP.** Every test in this package calls the resolver directly, so nothing would fail if the router began answering a rejected `x-conversation-id` with a 4xx. The requirements were reworded to claim only what the resolver establishes — the key is ignored and the conversation is named from the request — and the "the request is served" claims were cut rather than left as an inference. *Recommendation:* if the served-ness is to be promised, `account-routing` or `proxy-authentication` is where an HTTP-level test belongs.

**The identity is not something a client can see.** Every test in this package asserts on the resolver's return value rather than on a response, because the name never crosses the wire: the router logs a hash of it and affinity uses it as a key. A client's only observable consequence is which account answers, which `account-affinity` pins. *Recommendation:* keep the two packages linked in review — a change to the name's rules that does not also change a pin is a change nobody would notice from outside.

**ADR 006 is proposed.** The design this spec describes has no accepted decision behind it. *Recommendation:* ratify this spec and ADR 006 together, or not at all; ratifying the spec alone would leave the requirements describing behavior that the fleet's own decision record still calls a proposal.