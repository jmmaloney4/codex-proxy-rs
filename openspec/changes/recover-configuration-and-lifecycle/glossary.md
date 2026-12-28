# Glossary

## shared

### Added

**Operator**:
The person who configures and runs the proxy and watches its log, its health endpoint and its metrics.
_Avoid_: user, administrator, admin (that is the key), SRE

**Liveness**:
The property of a running proxy that it answers its health endpoint. It says the process is up, not that it can serve a request.
_Avoid_: readiness, health status, alive check

## configuration-and-lifecycle

### Added

**Setting**:
A value the operator gives the proxy when it starts, as a flag or as an environment variable.
_Avoid_: option, config entry, parameter, knob

**Mode**:
What a proxy process does: backend or router. The words backend and router are defined in the root glossary.
_Avoid_: proxy mode, process mode, role

**Startup refusal**:
A process exit before the proxy listens, caused by a setting it cannot use or a mode it cannot set up.
_Avoid_: startup failure, config error, validation error

**Graceful shutdown**:
Stopping on SIGTERM or SIGINT after the requests already in flight have been answered.
_Avoid_: drain, termination, stop

**Text log**:
The log written when `ENV` is unset, empty, `dev` or `development`: one human-readable line per event.
_Avoid_: pretty log, console log, dev log

**JSON log**:
The log written for every other value of `ENV`: one JSON object per line.
_Avoid_: structured log, production log
