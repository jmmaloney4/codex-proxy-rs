# Spec Delta

## Purpose

A router has several accounts to send a conversation to. This capability is how it keeps choosing the same one: the first turn's answer is recorded against the conversation, later turns follow that record, and the record has a life of its own — it is renewed while the conversation is alive, moved when the account it names stops answering, set aside when it names an account the router cannot use, and expired when the conversation goes quiet.

It settles what happens when the record cannot be followed, because that is where a client's request is decided: an account in cooldown is not used because of a record, a record naming an account the router does not have is replaced, and a router with no store keeps no conversation together. It settles the store's own behavior too, since the lifetime is the whole eviction story.

Which account is chosen for a conversation that has no record is not decided here — that is account routing — nor is what a conversation is named, which is conversation identity.

## ADDED Requirements

### Requirement: A conversation stays on the account of its first turn
The proxy SHALL record the account that answered a conversation's first turn and SHALL send that conversation's later turns to the same account.

#### Scenario: Two turns of one conversation
- **WHEN** two requests with the same conversation head reach a router over two accounts
- **THEN** both are answered by the first one's account, and the second account is asked nothing

#### Scenario: The same on the Responses endpoint
- **WHEN** two Responses-shaped requests with the same head reach such a router
- **THEN** both are answered by the same account, and a record was written for that conversation

### Requirement: A failing pinned account moves the conversation
The proxy SHALL send a turn to another account when the account its conversation is pinned to cannot answer, and SHALL record the account that answered instead.

#### Scenario: The pinned account starts rate-limiting
- **WHEN** the account a conversation is pinned to answers 429 and another account is available
- **THEN** the client receives the other account's answer, and the conversation is now pinned to that account

### Requirement: A pin no account can honour is removed
The proxy SHALL remove a conversation's pin when neither the pinned account nor an alternate can answer, rather than leave it pointing at an account that has failed.

#### Scenario: The pinned account and the alternate both fail
- **WHEN** the account a conversation is pinned to answers 429 and the only other account also answers 429
- **THEN** the client receives a 429 and the conversation has no pin

### Requirement: A change of model does not move a conversation
The proxy SHALL keep a conversation on its pinned account when a later turn asks for a different model, and SHALL record the model the conversation last asked for.

#### Scenario: A conversation switches models
- **WHEN** a conversation pinned to one account sends its next turn asking for a different model
- **THEN** that turn is answered by the same account, and the conversation's record names the model just asked for

### Requirement: An answered turn renews the conversation's pin
The proxy SHALL write the pin again for every turn it answers, so that a conversation in progress does not lose its account while it is still being used.

#### Scenario: Two answered turns
- **WHEN** two turns of one conversation are answered
- **THEN** the store was written twice, once per turn

### Requirement: A pin the router cannot use is set aside
The proxy SHALL NOT send a conversation to the account a pin names when that account is cooling down or is not in the pool, and SHALL route the conversation as though it had no pin.

#### Scenario: The pinned account is cooling down
- **WHEN** a conversation is pinned to an account that is cooling down and a turn of it arrives
- **THEN** the turn is answered by another account, that account is not asked, and the conversation is re-pinned to the account that answered

#### Scenario: The pin names an account the pool does not have
- **WHEN** a conversation's pin names a slug that is not in the account list
- **THEN** the turn is answered by an account in the pool and the pin is replaced by that account

### Requirement: A router with no store keeps no conversation together
The proxy SHALL route statelessly when it has no affinity store: each turn of a conversation is a fresh choice, and turns of one conversation may be answered by different accounts.

#### Scenario: Two turns, no store
- **WHEN** two turns of one conversation reach a router configured with no affinity store
- **THEN** they are answered by different accounts

### Requirement: A request with no conversation never touches the store
The proxy SHALL NOT read from or write to the affinity store for a request that has no conversation identity.

#### Scenario: A request with no header and no head
- **WHEN** a request with neither an explicit key nor any conversation content reaches a router with a store
- **THEN** the store was neither read from nor written to

### Requirement: A pin expires after the configured lifetime
The proxy SHALL let a pin expire after the configured lifetime without a write, so that a conversation that has gone quiet stops holding an account.

#### Scenario: A pin left alone past its lifetime
- **WHEN** a pin is written and no further turn of that conversation arrives for longer than the configured lifetime
- **THEN** the conversation has no pin

### Requirement: Each write renews the lifetime
The proxy SHALL restart the lifetime on every write, so that a conversation in progress is not evicted mid-flight.

#### Scenario: A write before the lifetime elapses
- **WHEN** a pin is written, written again before its lifetime elapses, and then left alone for less than that lifetime since the second write
- **THEN** the pin is still there, and gone again once that lifetime passes without a write

### Requirement: Routers over one store agree on a conversation
The proxy SHALL make a conversation's pin visible to another router instance reading the same store, so that a conversation follows its account across instances.

#### Scenario: A second router, the same store
- **WHEN** one router instance answers a conversation's turn and another instance, over the same store, is asked the next turn
- **THEN** the second instance answers it from the same account as the first

### Requirement: A store that cannot be reached yields no pin
The proxy SHALL treat a failed lookup against the affinity store as a miss, and SHALL NOT fail the request because of it.

#### Scenario: A lookup against a store that has gone away
- **WHEN** a pin is looked up after the store it lives in has stopped
- **THEN** the lookup returns no pin at once, rather than an error