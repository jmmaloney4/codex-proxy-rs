# Glossary

## proxy-authentication

### Added

**Gated route**:
A route that answers only a request carrying the admin key: the data plane and, on a backend, the credential administration routes.
_Avoid_: protected route, secure route, authenticated route

**Open route**:
A route that answers any request, with or without a credential: `/v1/models`, `/health` and `/metrics`.
_Avoid_: public route, unauthenticated route