# Glossary

## conversation-identity

### Added

**Conversation identity**:
The name the proxy gives a conversation: the string two requests share when they belong to the same conversation.
_Avoid_: conversation key, session id, correlation id

**Conversation head**:
The part of a request the identity is derived from when no explicit key is given: its system instructions and its first user message.
_Avoid_: first message, prefix, seed

**Explicit key**:
A conversation identity a client supplies itself, in the `x-conversation-id` header, as against one derived from the request.
_Avoid_: client conversation id, supplied key