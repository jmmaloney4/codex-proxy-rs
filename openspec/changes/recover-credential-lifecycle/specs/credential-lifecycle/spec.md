# Spec Delta

## Purpose

A backend holds one account's credentials and nothing else about an account's life: how the operator got them there, what the proxy does with them as they age, and what a client is told when they cannot be had. This capability is those three things.

It settles the admin contract, because that is the only way credentials reach a backend that was not started with them: what a push must contain, what a refusal says, and what the proxy promises about the credentials already stored when a push fails. It settles the client's side too — a request that cannot be authenticated upstream is a 503, not an upstream answer and not a silent retry — because a client's behavior depends on being able to tell "the proxy has no credentials" from "the upstream refused".

How a request is turned into an upstream request, and what the upstream's answer means, is not decided here. This capability is about the credentials only.

## ADDED Requirements

### Requirement: The environment credential store never refreshes
The proxy SHALL serve a backend configured from the environment with the credential it was given, and SHALL retry a request the upstream rejects with 401 exactly once, carrying that same credential.

#### Scenario: The upstream rejects the given credential
- **WHEN** a backend running on environment credentials sends a request and the upstream answers 401
- **THEN** the client receives the upstream's 401 and its body, the upstream was asked exactly twice, and both requests carried the same bearer token and account

### Requirement: A complete credential push is stored privately
The proxy SHALL create the credential file at mode 0600 and any directory it must create at mode 0700, and SHALL report the result through the status route. A directory that already exists is left with the mode its deployment gave it.

#### Scenario: A push of all four fields
- **WHEN** an operator pushes an access token, a refresh token, an expiry eight hours out and an account to a backend with no credential file
- **THEN** the push answers 200, the file exists at mode 0600 inside a directory the proxy created at mode 0700, and the status route reports the account, that expiry, `isExpired` false and `needsRefreshSoon` false

### Requirement: An incomplete credential push is refused
The proxy SHALL refuse a push that omits the access token, the refresh token or the expiry, SHALL say which fields it wants, and SHALL create no credential file.

#### Scenario: A push missing any required field
- **WHEN** an operator pushes a body missing the access token, the refresh token, or the expiry — including an empty refresh token and an expiry of zero
- **THEN** the push answers 400 with `{"error":"Missing required fields: accessToken, refreshToken, expiresAt"}` and no file is created

### Requirement: A credential push with no account is refused
The proxy SHALL refuse a push that names no account, because a file without one would be rejected by every later read, and SHALL create no credential file.

#### Scenario: A push with no or an empty account
- **WHEN** an operator pushes complete credentials with no `userID`, or with an empty one
- **THEN** the push answers 500 with `{"error":"Failed to update credentials"}` and no file is created

### Requirement: A failed write leaves no credential-bearing file
The proxy SHALL write credentials through a temporary file beside the target and SHALL remove that file when the write fails, so that no token material is left behind.

#### Scenario: The final rename fails
- **WHEN** a write reaches the point of renaming the temporary file onto the target and that rename fails
- **THEN** the failure is reported as a storage failure and the directory holds nothing but the target name — no `*.tmp.*` file

### Requirement: A failed credential update keeps the stored credentials
The proxy SHALL answer a credential push it cannot store with 500, and SHALL leave the credentials already stored untouched.

#### Scenario: The volume cannot be written
- **WHEN** an operator pushes new credentials to a backend whose credential volume is not writable
- **THEN** the push answers 500 with `{"error":"Failed to update credentials"}`, the file still holds the credentials it held before, and no temporary file remains

### Requirement: The status route reports the stored expiry without refreshing
The proxy SHALL report, on the status route, the stored expiry, whether it has passed, and whether the token is within the refresh window, and SHALL NOT refresh credentials in order to answer.

#### Scenario: A token inside the refresh window
- **WHEN** the status route is asked about a token that expires in thirty minutes
- **THEN** the answer reports `needsRefreshSoon` true and `isExpired` false

#### Scenario: A token long expired
- **WHEN** the status route is asked about a token that expired an hour ago
- **THEN** the answer reports both flags true, and the token endpoint was never asked

### Requirement: Status over credentials that cannot be read reports none
The proxy SHALL answer the status route with 200 and `hasCredentials` false, plus an error saying so, when the credential file is missing or cannot be read.

#### Scenario: No credential file
- **WHEN** the status route is asked of a backend whose credential file does not exist
- **THEN** the answer is 200 with `hasCredentials` false and a non-empty error

#### Scenario: A credential file that is not readable as credentials
- **WHEN** the status route is asked of a backend whose credential file holds text that is not credentials
- **THEN** the answer is 200 with `hasCredentials` false, an error naming the file as invalid, and none of the file's text

### Requirement: The admin routes disclose no token material
The proxy SHALL NOT include an access token or a refresh token in the answer to a credential push or to the status route.

#### Scenario: The status route over stored credentials
- **WHEN** the status route is asked of a backend with stored credentials
- **THEN** the answer names the account but contains neither the access token nor the refresh token

#### Scenario: A credential push
- **WHEN** an operator pushes credentials that are accepted
- **THEN** the answer says the push succeeded and contains neither the pushed access token nor the pushed refresh token

### Requirement: A failure caused by credentials quotes no credential material
The proxy SHALL NOT quote the contents of a credential file, or any token, in an error it returns to a client.

#### Scenario: A request against an unreadable credential file
- **WHEN** a data-plane request is made against a backend whose credential file holds text that is not credentials
- **THEN** the client receives 503 with an error that says the upstream could not be reached, contains none of the file's text, and nothing was sent upstream

### Requirement: A refreshed token with no usable lifetime is rejected
The proxy SHALL reject a refreshed token whose lifetime is not positive, SHALL keep using the stored token, and SHALL persist nothing bogus.

#### Scenario: The token endpoint answers with a zero lifetime
- **WHEN** a refresh returns a new access token with `expires_in` of zero
- **THEN** the token endpoint was asked once, the stored access token is what the proxy goes on to use, and the file still holds the stored token

### Requirement: An unrotated refresh token is kept
The proxy SHALL keep the stored refresh token when a refresh returns an empty one, rather than erasing it.

#### Scenario: The token endpoint answers with no new refresh token
- **WHEN** a refresh returns a new access token and an empty refresh token
- **THEN** the new access token is used and the file still holds the refresh token it held before

### Requirement: A refresh that fails fails the request
The proxy SHALL answer 503 when a request's credential cannot be refreshed, and SHALL NOT make a second attempt after the refresh that a 401 earned has failed.

#### Scenario: An expired token whose refresh fails
- **WHEN** a request whose stored token has expired is sent, the upstream answers 401, and the refresh the 401 earns fails
- **THEN** the client receives 503 with an error saying the token expired and the refresh failed, and the upstream was asked once

### Requirement: Credentials that cannot be had fail the request
The proxy SHALL answer 503 and SHALL NOT send anything upstream when a data-plane request cannot obtain credentials.

#### Scenario: No credential file
- **WHEN** a data-plane request is made against a backend with no credential file
- **THEN** the client receives 503 with an error saying credentials could not be had, on `/v1/chat/completions` and on `/v1/responses` alike, and the upstream was never asked