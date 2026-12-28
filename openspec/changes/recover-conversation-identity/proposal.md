# Proposal

## Why

Two capabilities depend on the proxy being able to say "these two requests are the same conversation" and nothing under `openspec/` says how that name is derived: account routing keeps a conversation on one account, and both of them are wrong about which requests belong together if the name is wrong. ADR 006 §2 sketches it, but it is proposed rather than accepted, and the rules a client actually meets — what happens to a header that is too long, to a `user` field, to a Responses-shaped body — are nowhere written.

## Story

This is a recovered baseline: every requirement below describes behavior that exists on `main` today, and this change adds none.

A client that cares about being kept on one account names its conversations. It sends `x-conversation-id`, and whatever the request says otherwise, that name is the conversation: the proxy trims it, takes it as given, and does not reinterpret it when the head of the request changes. A client that does not send the header still gets a stable name — the head of the request, its system instructions and first user message — which does not change as the conversation grows, so the third turn of a conversation is recognisably the same conversation as the first. After this change both are written where a reader can find them, each tied to the test that holds the code to it.

The limits matter as much as the rules, because they decide what a client may rely on. A header that is blank, longer than 256 bytes, carries a control character, or is not text at all is ignored rather than answered with an error: the request is served, under a name derived from its head. A client that puts an end-user identifier in the body's `user` field is not naming a conversation — that field is not read — so two different end users sharing a head share a conversation, and one end user changing their head has two. A Responses request is named from its first user message; a Responses request whose `input` is a plain string, with no header, has no name at all. Those are the behaviors a client of either endpoint meets today.

Three of them are written down as open questions rather than promises, because no document decides them and two of them differ between the request shapes: system items in a Responses `input` do not shape the identity, so the same words in the same conversation give one name on one endpoint and another on the other.

## What Changes

- Adds the `conversation-identity` capability: eight requirements on how a conversation is named — the explicit header and its limits, the derived head, and what does not name a conversation.
- Adds characterization tests for every scenario above, for both request shapes, including the two bounds an explicit key meets (length and character) and the field that looks like an identity and is not. Three further tests record the shape-dependent behavior as observations; no scenario cites them.
- Adds this capability's own glossary terms (conversation identity, conversation head, explicit key).
- Changes no production code and no behavior.

## Capabilities

### New Capabilities
- `conversation-identity`: how the proxy names a conversation, from an explicit header or from the head of the request, and what does not name one.

### Modified Capabilities

None. `streaming-relay` is neither new nor modified here.

## Impact

`openspec/` (one spec, one glossary, and the one root glossary term it introduces, *conversation*); `tests/conversation_identity.rs` (added). Read with ADR 006 §2 (conversation-scoped state — proposed, not accepted) and used by `account-routing` and `account-affinity`. Tracker: #39; parent #34.