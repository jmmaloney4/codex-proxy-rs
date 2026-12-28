# Glossary

## account-routing

### Added

**Cooling down**:
The period after an account fails, during which the router does not send a new conversation to it.
_Avoid_: cooldown window, backoff, penalty box

**Alternate account**:
The account a request is handed to when the one chosen for it cannot answer. At most one.
_Avoid_: fallback account, backup, retry target

**Model tier gate**:
A 400 from a backend saying its account's plan does not include the requested model, as distinct from a complaint about the request.
_Avoid_: entitlement error, plan error, tier 400