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

**Admin key**:
The one shared secret a client presents to reach the proxy's gated routes, from the `ADMIN_API_KEY` the proxy was started with.
_Avoid_: API key, auth token, master key

**Conversation**:
A sequence of requests from one client about one thread of work, named by the proxy so that its turns can be kept together.
_Avoid_: session, thread, chat
