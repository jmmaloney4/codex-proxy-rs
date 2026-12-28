# Spec Delta

## Purpose

A conversation is a sequence of requests from one client about one thread of work. This capability is how the proxy decides that two requests belong to the same conversation, which is what lets a router keep a conversation on one account and what every other statement about a conversation is a statement about.

It settles two sources and their order. A client that names its conversations sends `x-conversation-id`, and that name is the conversation whatever the request says otherwise. A client that does not get a name derived from the head of the request — its system instructions and its first user message — which does not change as the conversation grows. It settles the limits too, because a client meets them: an explicit name that cannot be used is ignored rather than answered with an error, and a field that looks like an identity is not one.

What the proxy does with a conversation once it is named is not decided here: keeping one on an account is account affinity, and what an answer means is the data-plane capabilities.

## ADDED Requirements

### Requirement: An explicit key names the conversation
The proxy SHALL take a conversation's identity from the `x-conversation-id` header when it carries a usable value, SHALL ignore surrounding whitespace, and SHALL prefer it over anything derived from the request.

#### Scenario: A key with surrounding whitespace
- **WHEN** a request carries `x-conversation-id: <the key, padded with spaces>`
- **THEN** the conversation is named by the padded-out key, and the request's own content does not change that name

#### Scenario: A key on two different requests
- **WHEN** two requests carry the same `x-conversation-id` with different models, different instructions and different numbers of turns
- **THEN** both are named by that key

### Requirement: An unusable explicit key is ignored, not refused
The proxy SHALL ignore an `x-conversation-id` that is blank, longer than 256 bytes, contains a control character, or is not text, and SHALL name the conversation from the request instead.

#### Scenario: Blank or too long
- **WHEN** a request carries an `x-conversation-id` that is only whitespace, or is 257 bytes long
- **THEN** the conversation is named from the request's own content

#### Scenario: The bound is inclusive
- **WHEN** a request carries an `x-conversation-id` of exactly 256 bytes
- **THEN** the conversation is named by that key

#### Scenario: A control character, or bytes that are not text
- **WHEN** a request carries an `x-conversation-id` containing a control character, or bytes that are not a UTF-8 string
- **THEN** the conversation is named from the request's own content

### Requirement: Without an explicit key the head names the conversation
The proxy SHALL name a conversation from the head of the request: in the chat shape, its system instructions and its first user message; in the Responses shape, its first user message. The two shapes do not share a head — see the decision register.

#### Scenario: A chat-completions request
- **WHEN** a request with no explicit key carries system instructions and a first user message
- **THEN** the conversation is named from those two, and a request with the same two is named the same

#### Scenario: A Responses request
- **WHEN** a Responses-shaped request with no explicit key carries a first user message in `input`
- **THEN** the conversation is named from that message, and a different first message names a different conversation

### Requirement: The head is the start of the conversation, not its state
The proxy SHALL name a conversation from its head alone, so that appended turns do not change the name, and SHALL NOT include the model in it.

#### Scenario: A conversation that has grown
- **WHEN** twenty turns are appended to a request whose head is unchanged
- **THEN** the conversation keeps the name it had at the first turn

#### Scenario: A different model, the same head
- **WHEN** two requests have the same head and different models
- **THEN** both are named by that head

### Requirement: Only the system messages are the head
The proxy SHALL take a request's instructions from its messages of role `system`, and SHALL NOT let a message of another role shape the conversation's name.

#### Scenario: A second system message
- **WHEN** a request carries two system messages rather than one
- **THEN** the conversation is named differently than it would be from the first alone

#### Scenario: A later turn
- **WHEN** a request carries a system message, a first user message, and later messages of other roles
- **THEN** the later messages do not change the conversation's name

### Requirement: A request with no nameable content has no conversation
The proxy SHALL NOT name a conversation when there is neither an explicit key nor any head, and SHALL name one from a system message alone.

#### Scenario: An empty request
- **WHEN** a request carries no messages and no explicit key
- **THEN** the request has no conversation identity

#### Scenario: A system message alone
- **WHEN** a request carries a system message and no user message, and no explicit key
- **THEN** the conversation is named from that system message

### Requirement: The `user` field does not name a conversation
The proxy SHALL NOT read a request's `user` field as a conversation identity.

#### Scenario: A `user` field alongside a head
- **WHEN** a request carries a `user` field and a head, with no explicit key
- **THEN** the conversation is named from the head, as it would be without the field

### Requirement: A Responses `input` that is a string has no conversation
The proxy SHALL NOT name a conversation from a Responses-shaped request whose `input` is a string rather than a list of items, when there is no explicit key.

#### Scenario: A string `input`
- **WHEN** a request carries `"input": "<text>"` and no explicit key
- **THEN** the request has no conversation identity