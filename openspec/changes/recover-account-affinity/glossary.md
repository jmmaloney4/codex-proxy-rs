# Glossary

## account-affinity

### Added

**Pin**:
The record that ties a conversation to one account: the account's slug and the model the conversation last asked for.
_Avoid_: stickiness record, session record, sticky session

**Affinity store**:
Where pins live: an in-process map in a single instance, or a shared store several routers read and write.
_Avoid_: cache, session store, KV

**Re-pin**:
Replacing a conversation's pin with the account that answered a turn the pinned account could not answer.
_Avoid_: re-stick, migrate, failover record