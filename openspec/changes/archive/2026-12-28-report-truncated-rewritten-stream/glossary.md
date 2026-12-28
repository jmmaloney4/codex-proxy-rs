# Glossary

## shared

No new or changed terms.

## streaming-relay

### Added

**Completing event**:
The upstream event after which a rewritten stream's answer is complete: the upstream's `response.completed`, or a chat-completion chunk the relay passes through that carries a finish reason. A sentinel the upstream sends ends a stream cleanly without one.
_Avoid_: terminal event, done event, finish event, EOF event
