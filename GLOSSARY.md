# Glossary

Terms several capabilities share. A term one capability owns is defined in that capability's own glossary under `openspec/specs/<capability>/glossary.md`.

**Client**:
A program that calls the proxy's HTTP API.
_Avoid_: caller, consumer, user, downstream

**Upstream**:
The OpenAI Codex service that a backend sends a client's request to.
_Avoid_: Codex backend, backend-api, the backend

**Backend**:
An instance of the proxy that holds one account's credentials and turns client requests into upstream requests.
_Avoid_: server, node, pod

**Router**:
An instance of the proxy that sends each client request to one of several backends and returns its answer.
_Avoid_: gateway, proxy mode
