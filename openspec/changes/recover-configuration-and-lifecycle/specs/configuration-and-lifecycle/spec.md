# Spec Delta

## Purpose

The proxy is run by an operator, who starts it with a few settings, watches it, and stops it. This capability is what that operator can count on between one start and the next: how a setting is given and what happens when it is not, which mistakes stop the process before it listens and which only limit it, what the health endpoint says and does not say, how the log is written, and how the process leaves.

Both modes are covered, and a requirement names its mode where it does not hold for both. What the proxy does with a request is the business of the other capabilities; this one ends where the process is up and serving.

The health endpoint reports liveness and nothing else. It answers as long as the process is running, whether or not the proxy can serve: a backend with no credential and a router whose backends are failing both answer ok. An operator who needs to know whether the proxy can serve cannot learn it there.

The settings themselves, every flag and variable with its default and unit, are listed once in this change's `design.md`. The requirements state only what an operator can observe.

## ADDED Requirements

### Requirement: A proxy started with nothing set is a backend on port 9879
The proxy SHALL start as a backend that listens on port 9879, with a keepalive interval of 15 seconds, when no mode, port or keepalive interval is given.

#### Scenario: No setting given
- **WHEN** the proxy is started with no flag and with none of its settings' variables set
- **THEN** it is a backend, its port is 9879 and its keepalive interval is 15 seconds

### Requirement: Each setting is read from a variable and from a flag
The proxy SHALL read each setting from one environment variable and from one flag, by the names recorded in this change's design, and a flag SHALL override its variable.

#### Scenario: Only the variable is given
- **WHEN** a setting's variable is set and its flag is not given
- **THEN** the setting takes the variable's value

#### Scenario: Both are given
- **WHEN** a setting's variable and its flag are both given, and another setting's variable is given without a flag
- **THEN** the first setting takes the flag's value and the other takes its variable's

### Requirement: The proxy serves on the port it is given
The proxy SHALL serve its HTTP API, in both modes, on the port its port setting names.

#### Scenario: Port given by the variable
- **WHEN** the port is set through its variable and the proxy has started
- **THEN** the health endpoint answers on that port

#### Scenario: Flag and variable name different ports
- **WHEN** the port flag and the port variable name different ports
- **THEN** the health endpoint answers on the flag's port and nothing listens on the variable's

### Requirement: A setting the proxy cannot use is a startup refusal
A setting value outside what the proxy accepts SHALL be a startup refusal, with exit status 2 and a message that names the value.

#### Scenario: Keepalive interval of zero
- **WHEN** the keepalive interval is zero, given by the flag or by the variable
- **THEN** the process exits with status 2 before it listens, and the message names the value

#### Scenario: Blank command-line version
- **WHEN** the Codex CLI version setting is blank, or holds a control character
- **THEN** the process exits with status 2 and the message says the version must not be empty or holds an invalid character

#### Scenario: A mode or credential store that does not exist
- **WHEN** the mode is anything other than `backend` or `router`, or the credential store anything other than `env` or `fs`, in any letter case
- **THEN** the process exits with status 2 and the message lists the names it accepts

### Requirement: A mode that cannot be set up is a startup refusal
The proxy SHALL refuse to start, with a message saying what is missing, when its mode is given something it cannot use.

#### Scenario: Router with no usable account
- **WHEN** the proxy is started as a router with no backend account, or with an account that is not written `slug=url`
- **THEN** it exits before it listens, and the message names the account list or the entry

#### Scenario: Filesystem credential store with a relative path
- **WHEN** the proxy is started as a backend with the filesystem credential store and a credential path that is not absolute
- **THEN** it exits before it listens, and the message says the path must be absolute

#### Scenario: Filesystem credential store with no place for its file
- **WHEN** the proxy is started as a backend with the filesystem credential store, no credential path, and neither `XDG_CONFIG_HOME` nor `HOME` set to an absolute path
- **THEN** it exits before it listens, and the message says a credential path is required

### Requirement: A missing credential or affinity store is a warning
The proxy SHALL start, and log why it is limited, when a backend has no credential or a router has no affinity store.

#### Scenario: Backend with no credential
- **WHEN** the proxy is started as a backend with no token and no account id configured
- **THEN** it starts, the health endpoint answers, and the log reports that neither is set

#### Scenario: Credential file not yet present
- **WHEN** the proxy is started as a backend with the filesystem credential store and its file does not exist
- **THEN** it starts, the health endpoint answers, and the log says credentials could not be loaded

#### Scenario: Router with no affinity store
- **WHEN** the proxy is started as a router with no affinity store address, or with an address that is not a URL
- **THEN** it starts without affinity and the log says it is routing statelessly

### Requirement: The health endpoint reports liveness
The proxy SHALL answer `GET /health`, in both modes and without a key, with status 200 and `{"status":"ok"}` for as long as the process is running, whatever the state of its credentials, its backends or its affinity store.

#### Scenario: A backend with no key and no credential
- **WHEN** a client calls `GET /health` on a backend that has no key configured and no credential
- **THEN** the answer is status 200 with the body `{"status":"ok"}`

#### Scenario: A router that cannot serve
- **WHEN** a router's only backend fails every request and `GET /health` is called before and after such a request
- **THEN** both calls answer status 200 with the body `{"status":"ok"}`

### Requirement: SIGTERM and SIGINT end in a graceful shutdown
The proxy SHALL stop on SIGTERM or on SIGINT, answer the requests already in flight, and then exit with status 0.

#### Scenario: An idle proxy is signalled
- **WHEN** an idle proxy receives SIGTERM, or receives SIGINT
- **THEN** it exits with status 0

#### Scenario: A request is in flight
- **WHEN** a request is in flight when SIGTERM arrives
- **THEN** the process keeps running, the request is answered, and only then does the process exit with status 0

### Requirement: The log's format follows ENV
The proxy SHALL write its log to standard error: the JSON log when `ENV` holds any value other than unset, empty, `dev` or `development`, and the text log otherwise.

#### Scenario: A development environment or none
- **WHEN** `ENV` is unset, empty, `dev` or `development`
- **THEN** every line of the log is text, and a request produces a line carrying its method, target, user agent, status and duration

#### Scenario: Any other environment
- **WHEN** `ENV` holds any other value, such as `production` or `staging`
- **THEN** every line of the log is one JSON object, and a request produces an object with a `fields.method`, `fields.uri`, `fields.user_agent`, `fields.status` and `fields.duration_ms`

### Requirement: The log's level follows RUST_LOG
The proxy SHALL log events at info level and above unless `RUST_LOG` says otherwise, and SHALL keep that default when `RUST_LOG` names a level the log does not know.

#### Scenario: Raised above info
- **WHEN** `RUST_LOG` is `error` or `off`
- **THEN** neither the request line nor the shutdown line is written, and the proxy still serves and still exits

#### Scenario: Only another target is named
- **WHEN** `RUST_LOG` names a level for a target that is not the proxy's own
- **THEN** nothing is written to the log, and the proxy still serves and still exits

#### Scenario: A level the log does not know
- **WHEN** `RUST_LOG` names a level the log does not know
- **THEN** events at info level and above are logged, as if `RUST_LOG` were unset

### Requirement: The startup log says whether credentials are set, never what they are
The proxy SHALL say at startup, for a backend, only whether a token and an account id are present.

#### Scenario: A token and an account id are configured
- **WHEN** a backend is started with a token and an account id configured
- **THEN** the log reports both as present and contains neither value

#### Scenario: Neither is configured
- **WHEN** a backend is started with neither a token nor an account id configured
- **THEN** the log reports both as absent

### Requirement: The filesystem credential store's path is resolved and logged
In backend mode, when the filesystem credential store is selected with no credential path, the proxy SHALL use `$XDG_CONFIG_HOME/codex-proxy/auth.json` and SHALL log the path it uses.

#### Scenario: XDG_CONFIG_HOME is an absolute path
- **WHEN** the store is selected with no credential path and `XDG_CONFIG_HOME` is an absolute path
- **THEN** the path the proxy uses and logs is that directory joined with `codex-proxy/auth.json`

#### Scenario: XDG_CONFIG_HOME is unset or relative
- **WHEN** the store is selected with no credential path and `XDG_CONFIG_HOME` is unset or not an absolute path
- **THEN** the path the proxy uses and logs is `$HOME/.config/codex-proxy/auth.json`
