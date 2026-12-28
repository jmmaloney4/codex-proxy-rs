# Glossary

## credential-lifecycle

### Added

**Credential store**:
The place a backend reads one account's credentials from: the process environment, or a credential file on a volume.
_Avoid_: keychain, secret store, vault

**Bootstrap**:
The act of giving a backend that holds no credentials its first ones, by pushing them to the credential administration route.
_Avoid_: enrollment, registration, seeding

**Forced refresh**:
The refresh a request earns when the upstream rejects the token it was sent with, as distinct from the refresh a nearing expiry earns on its own.
_Avoid_: reactive refresh, on-demand refresh