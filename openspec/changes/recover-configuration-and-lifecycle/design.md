# Design

## Overview

This change writes down a capability the code already has. A requirement is in the spec only if production code enforces it and a test fails when that code stops doing so. What the code does where no document decides stays out of the spec and sits in the register below with a recommendation. No production code changes.

The tests were written first and committed before this document (`69d106b`). Each was then run against a broken copy of the file it cites. Two of the behaviors they found were not known before: a router whose affinity store cannot be reached does not begin serving for nearly eight minutes while the redis client retries, and the README is wrong about the log format.

## Context

See `proposal.md`, Why. The settings are `src/config.rs` (`Config`, a command-line parser with an environment variable behind every flag, and `parse_codex_cli_version`). Startup, the bind, the signal handling and the flush are `src/main.rs` (`main`, `default_creds_path`, `shutdown_signal`). The open routes are in `src/server/mod.rs` `router`, their handlers in `src/server/misc.rs`. ADR 004 §7 and its divergence register hold the reasons for the legacy variable names, the two log formats, the redacted startup line and graceful shutdown. ADR 007 holds why a router runs without an affinity store.

One constraint shaped the tests. The binary calls the real upstream at a fixed address that no setting overrides, so a test that sends the binary a data-plane request in backend mode would call a third party. The lifecycle tests therefore make a data-plane request only in router mode, against a loopback backend.

## Goals / Non-Goals

**Goals:**

- One evidence row per scenario in `specs/configuration-and-lifecycle/spec.md`, naming the code that enforces it and the test that pins it.
- Tests that can fail: every cited test fails on a copy of its file with the behavior removed, or the limit of what it can see is recorded.
- The whole operator configuration surface in one table, here, and only the observable contract in the spec.

**Non-Goals:**

- Changing any behavior, including the three the register calls open.
- The tracing side of startup: the export gate and the flush at shutdown are the `observability` capability (`recover-observability`).
- What the admin key gates and what a gated route answers without it: the proxy-authentication capability.
- What a credential store does with a credential: the credential-lifecycle capability.

## Decisions

### 1. The binary itself, with an empty environment, for everything after the settings

The settings are pinned in-process through the parser the binary uses (`tests/config_surface.rs`). Everything else is pinned by running the real binary as a child process with an empty environment plus what the test passes (`tests/lifecycle.rs`). The tests then read what an operator reads: the exit status, stderr, and `/health` over loopback. An empty environment matters: `ENV`, `PORT` and `HOME` are common variables, and a test that inherited them would pass or fail with the shell.

*Alternative considered:* rebuilding the startup sequence in a test (build the state, serve it, call the signal future). Rejected: the code that resolves the credential path, binds the port, installs the signal handlers and exits is in `main`, which a test cannot call. A rebuild would test the rebuild.

### 2. One test for the settings, because it changes the environment

The parser reads the process environment, and there is no way to hand it a different one. `tests/config_surface.rs` holds exactly one test that sets and clears the fourteen variables, restoring them on exit. The suite runs two test threads per test binary; a second test in that file could read the environment while the first changes it. The file says so at its top.

### 3. Liveness is pinned from both sides

`/health` answering ok on a healthy backend was already pinned (`tests/server_http.rs`, `health_and_not_found`). That cannot show the endpoint ignores the proxy's ability to serve: a healthy backend serves. `health_reports_a_live_process_even_when_it_cannot_serve` runs a router whose only backend answers 500, makes a request that is not served, and asks `/health` before and after. The mutation that moves the open routes behind the admin gate fails it, as does the one that makes `/health` answer 503.

### 4. The operator configuration surface

Every setting the binary reads for itself, at `69d106b`. "Refused" is what happens at startup when the value is not acceptable: exit status 2 with a message from the settings parser, or exit status 1 with a message from the mode's setup.

| Setting | Flag | Variable | Default | Accepted values | Refused | Notes |
| --- | --- | --- | --- | --- | --- | --- |
| Port | `--port` | `PORT` | 9879 | a TCP port number | not a number, out of range (2) | Listens on all interfaces |
| Admin key | `--admin-api-key` | `ADMIN_API_KEY` | unset | any text | nothing | Unset or empty: gated routes answer 500 |
| Environment name | `--env` | `ENV` | `development` | any text | nothing | Unset, empty, `dev`, `development`: text log. Anything else: JSON log. Also exported as `deployment.environment` on traces (ADR 005 §4) |
| Mode | `--mode` | `CODEX_PROXY_MODE` | `backend` | `backend`, `router`, lower case exactly | any other (2) | |
| Backend accounts | `--codex-accounts` | `CODEX_PROXY_ACCOUNTS` | empty | comma-separated `slug=url`; `http` or `https` bare origins; distinct slugs and addresses | router mode: none, or a malformed entry (1) | Not read in backend mode |
| Affinity store address | `--redis-url` | `CODEX_PROXY_REDIS_URL` | unset | a URL | nothing: not a URL is a warning, and the router runs statelessly | An address that accepts no connection: see D1 |
| Affinity lifetime | `--affinity-ttl-secs` | `CODEX_PROXY_AFFINITY_TTL_SECS` | 86400 | seconds, 1 or more | 0, not a number (2) | Router mode only |
| Credential store | `--creds-store` | `CODEX_PROXY_CREDS_STORE` | `env` | `env`, `fs`, lower case exactly | any other (2) | Backend mode only |
| Credential path | `--creds-path` | `CODEX_PROXY_CREDS_PATH` | `$XDG_CONFIG_HOME/codex-proxy/auth.json`, else `$HOME/.config/codex-proxy/auth.json` | an absolute path | relative (1); no default resolvable, when neither variable is an absolute path (1) | Filesystem store only |
| Keepalive interval | `--keepalive-secs` | `CODEX_PROXY_KEEPALIVE_SECS` | 15 | seconds, 1 or more | 0, not a number (2) | The streaming-relay capability says what it does. A departing client's upstream request is ended within one interval when the upstream is silent |
| Codex CLI version | `--codex-cli-version` | `CODEX_PROXY_CODEX_CLI_VERSION` | `0.177.3` | text, trimmed | blank, or holding a control character (2) | Sent upstream in the `version` and `user-agent` headers |
| Upstream token | `--anthropic-api-key` | `ANTHROPIC_API_KEY` | empty | text | nothing | Environment store only |
| Account id | `--claude-user-id` | `CLAUDE_USER_ID` | empty | text | nothing | Environment store only |
| Account alias | `--account` | `CODEX_PROXY_ACCOUNT` | empty, read as `unknown` | text, trimmed | nothing | The `account` label on quota gauges (observability) |

A flag beats its variable; a variable beats the default. Read at startup but not settings of the parser: `XDG_CONFIG_HOME` and `HOME` (the default credential path), `RUST_LOG` (the log filter, `info` when unset), and the `OTEL_*` variables (the observability capability).

Exit statuses: 0 on a normal stop or a signal; 1 when the mode cannot be set up; 2 when the settings parser refuses a value.

The table was checked line by line against `src/config.rs` and `src/main.rs` at `69d106b`. `tests/config_surface.rs` pins every flag name, every variable name and every default in it; `tests/lifecycle.rs` pins each refusal and each resolution rule.

### 5. A mutation check for every cited test

Each mutation below breaks one production file so the behavior is gone; the test named was then run alone. All reverted; `git diff 5191d76 -- src` is empty.

| Test | Copy of the code it fails on |
| --- | --- |
| `tests/config_surface.rs` `configuration_surface` (16 copies) | each of the six defaults changed; the `PORT`, `ENV`, keepalive and account variables no longer read; `--mode` and `--keepalive-secs` renamed; zero keepalive accepted; zero affinity lifetime accepted; a blank command-line version accepted; a control character in it accepted |
| `a_process_started_with_nothing_set_serves_and_exits_cleanly_on_sigterm` (4) | `/health` answers 503; the `/metrics` content type changed; the port no longer in the startup line; the shutdown line no longer written |
| `the_port_flag_beats_the_port_variable_and_sigint_exits_cleanly` (2) | SIGINT no longer handled; exit status 1 after a graceful shutdown |
| `a_signalled_process_finishes_the_request_in_flight_before_it_exits` (1) | the process exits when the signal arrives, without waiting |
| `health_reports_a_live_process_even_when_it_cannot_serve` (2) | `/health` answers 503; the open routes moved behind the admin gate |
| `a_misconfigured_process_refuses_to_start` (4) | a router with no account starts; a relative credential path accepted; the missing-default-path error removed; zero keepalive from the variable accepted |
| `the_filesystem_store_logs_the_path_it_resolves_and_starts_without_a_file` (4) | a relative `XDG_CONFIG_HOME` honored; the `HOME` fallback no longer under `.config`; the path no longer logged; a missing credential file refuses startup |
| `the_log_is_text_for_development_environments_and_json_for_any_other` (2) | JSON for every environment; text for every environment |
| `the_log_level_follows_rust_log_and_defaults_to_info` (2) | `RUST_LOG` ignored; an unparseable `RUST_LOG` silences the log instead of falling back |
| `the_startup_log_says_whether_credentials_are_set_and_never_what_they_are` (3) | the token value logged; each presence flag forced to true |
| `a_router_without_a_usable_affinity_store_starts_and_routes_statelessly` (2) | the stateless warning's text changed; an unusable store address refuses startup |

42 copies. One control, expected to leave its test green, and did:

- `the_log_is_text_for_development_environments_and_json_for_any_other` passes when a request no longer joins its caller's trace. The log line cannot see the trace; `recover-observability` pins that with its own test.

Not mutation-checked: "a flag beats its variable" and "a `RUST_LOG` that names another target silences the log". Both are the command-line parser's and the log filter's own behavior, called from one line each; there is no second line to remove.

### 6. An independent review before ratification

A reviewer who wrote none of this read every cited test against its row and every row against the spec's wording. It confirmed the `src/` invariant, both test counts, the requirement and scenario counts, that every cited test name exists, and that the mutation arithmetic was right. Its first finding overturned the claim this change had been built around; the rest are corrections of overstatement.

| # | Finding | What changed |
| --- | --- | --- |
| 2 | D1 said a router with an unreachable affinity store "never starts serving", on a 5 s test and a 76 s hand run. The reviewer worked out from the pinned crate versions that `ConnectionManager::new` retries six times with a 100x factor and a 60 s cap, so the schedule is bounded at roughly 450 s and the ADR 007 fallback *is* reached. Both observations were far too short to support "never". | Re-measured rather than argued: the binary run against a closed port logged the stateless fallback and began listening **473.5 s** after it started. The reviewer's arithmetic was right and this change's claim was wrong. D1, the ADR 007 reconciliation row, the Overview, the proposal and the test are all corrected to "does not begin serving for nearly eight minutes, then degrades to stateless routing". The test is renamed `a_router_with_an_unreachable_affinity_store_does_not_serve_for_minutes` and its comment now says it pins the start of the blind period, not its length, and why the length is measured rather than asserted. The recommendation stands and is sharper: bound the connect attempt. |
| 4 | The filesystem credential store's requirement did not name the mode, though `src/main.rs` builds `EnvCredentials` in router mode and never reads the credential store. | The requirement now reads "In backend mode", matching Decision 4's own table. |
| 9 | Two real-timer assertions are upper bounds: `elapsed < 400` after a 400 ms sleep, and a 300 ms pre-signal wait after which the process must still be alive. Risks described every wait as having "a deadline well above the measured time", which a deadline is not. | The pre-signal wait is now 2 s and the post-signal control 2 s, with a comment saying the wait is headroom so the assertion is that the request was parked, not that it was parked quickly. Risks is corrected to distinguish the two kinds. |
| 11 | "It exits before it listens" was asserted after the process had already exited, so the check could not distinguish "exited before binding" from "bound, then crashed". | `startup_refusal` now probes the port on every tick while the process is alive and fails if it ever listens, then checks again after exit. The ordering the spec claims is now the ordering the test observes. |
| 12 | A3 attributed "on stderr" to ADR 004 §7, which says only that `ENV` selects tracing output; the stderr claim appears in ADR 005, which back-attributes it. | A3 now cites ADR 004 §7 for the format and ADR 005 for the sink, and says ADR 004 does not mention the sink. |
| 13 | A8 cited the streaming-relay capability for refusing a zero keepalive, but that spec requires keepalives and says nothing about refusing zero; its own design calls the refusal "itself an unrecorded requirement". | A8 now cites the doc comment on `src/config.rs` `keepalive_secs`, and says no ADR or capability spec records it. |

The remaining findings were the observability change's and are recorded in its Decision 6.

## Evidence

Named commit: `69d106b`, the tests commit on top of `5191d76` (the rebased `main`). Re-run at the head of this branch after the review fixes, in a cargo cache no other session writes to (`~/.cache/zeus-cargo-target/codex-proxy-rs-openspec-wp3`): `cargo test --locked -- --test-threads=2` gives 362 passed, 0 failed. Before this change, at `5191d76`: 333. `tests/config_surface.rs` 1 test, `tests/lifecycle.rs` 11. Every test named below was added by this change unless marked existing.

| Requirement and scenario | Code that enforces it | Test that pins it | Result |
| --- | --- | --- | --- |
| **A proxy started with nothing set is a backend on port 9879** — no setting given | `src/config.rs` `Config`: the defaults on the port, mode and keepalive settings | `tests/config_surface.rs` `configuration_surface` (part 1) | pass |
| **Each setting is read from a variable and from a flag** — only the variable | `src/config.rs` `Config`: each setting's variable name | same (part 2) | pass |
| **Each setting is read from a variable and from a flag** — both are given | same; the parser reads a flag before its variable | same (parts 3 and 4) | pass |
| **The proxy serves on the port it is given** — port given by the variable | `src/config.rs` `Config` (port setting); `src/main.rs` `main` (binds on it) | `tests/lifecycle.rs` `a_process_started_with_nothing_set_serves_and_exits_cleanly_on_sigterm` | pass |
| **The proxy serves on the port it is given** — flag and variable name different ports | same | `tests/lifecycle.rs` `the_port_flag_beats_the_port_variable_and_sigint_exits_cleanly` | pass |
| **A setting the proxy cannot use is a startup refusal** — keepalive interval of zero | `src/config.rs` `Config`: the keepalive setting's value parser (`range(1..)`) | `configuration_surface` (part 6, flag and variable); `tests/lifecycle.rs` `a_misconfigured_process_refuses_to_start` (variable, exit status 2, message) | pass |
| **A setting the proxy cannot use is a startup refusal** — blank command-line version | `src/config.rs` `parse_codex_cli_version` | `configuration_surface` (part 6); existing unit test `codex_cli_version_parser_rejects_blank_and_control_chars` in `src/config.rs` | pass |
| **A setting the proxy cannot use is a startup refusal** — a mode or store that does not exist | `src/config.rs` `Config`: the mode and store settings (a fixed set of names) | `configuration_surface` (parts 5 and 6) | pass |
| **A mode that cannot be set up is a startup refusal** — router with no usable account | `src/main.rs` `main` (`AccountPool::parse(...)?`); `src/router.rs` `AccountPool::parse` | `a_misconfigured_process_refuses_to_start` | pass |
| **A mode that cannot be set up is a startup refusal** — relative credential path | `src/main.rs` `main` (the absolute-path check) | same | pass |
| **A mode that cannot be set up is a startup refusal** — no place for the file | `src/main.rs` `default_creds_path` | same | pass |
| **A missing credential or affinity store is a warning** — backend with no credential | `src/main.rs` `main`: the credential check warns and goes on (`src/credentials/env.rs` `get_credentials` returns empty credentials, not an error) | `a_process_started_with_nothing_set_serves_and_exits_cleanly_on_sigterm` (starts, serves); `tests/lifecycle.rs` `the_startup_log_says_whether_credentials_are_set_and_never_what_they_are` (second half: both absent) | pass |
| **A missing credential or affinity store is a warning** — credential file not yet present | `src/main.rs` `main` (the warn arm of the credential check) | `tests/lifecycle.rs` `the_filesystem_store_logs_the_path_it_resolves_and_starts_without_a_file` | pass |
| **A missing credential or affinity store is a warning** — router with no affinity store | `src/main.rs` `main` (the two arms of the affinity match that log and set no store) | `tests/lifecycle.rs` `a_router_without_a_usable_affinity_store_starts_and_routes_statelessly` | pass |
| **The health endpoint reports liveness** — a backend with no key and no credential | `src/server/mod.rs` `router` (`/health` is outside the gated group); `src/server/misc.rs` `health` | existing `tests/server_http.rs` `health_and_not_found`; `a_process_started_with_nothing_set_serves_and_exits_cleanly_on_sigterm` | pass |
| **The health endpoint reports liveness** — a router that cannot serve | same | `tests/lifecycle.rs` `health_reports_a_live_process_even_when_it_cannot_serve` | pass |
| **SIGTERM and SIGINT end in a graceful shutdown** — an idle proxy is signalled | `src/main.rs` `main` (serves with a graceful shutdown and returns `Ok`), `shutdown_signal` | `a_process_started_with_nothing_set_serves_and_exits_cleanly_on_sigterm` (SIGTERM); `the_port_flag_beats_the_port_variable_and_sigint_exits_cleanly` (SIGINT) | pass |
| **SIGTERM and SIGINT end in a graceful shutdown** — a request is in flight | same | `tests/lifecycle.rs` `a_signalled_process_finishes_the_request_in_flight_before_it_exits` (with a control phase) | pass |
| **The log's format follows ENV** — a development environment or none | `src/config.rs` `init_tracing` (the choice of text or JSON layer) | `tests/lifecycle.rs` `the_log_is_text_for_development_environments_and_json_for_any_other` | pass |
| **The log's format follows ENV** — any other environment | same | same | pass |
| **The log's level follows RUST_LOG** — raised above info | `src/config.rs` `init_tracing` (`EnvFilter::try_from_default_env`) | `tests/lifecycle.rs` `the_log_level_follows_rust_log_and_defaults_to_info` | pass |
| **The log's level follows RUST_LOG** — only another target is named | same | same | pass |
| **The log's level follows RUST_LOG** — a level the log does not know | same, and its fallback to `info` | same | pass |
| **The startup log says whether credentials are set, never what they are** — a token and an account id are configured | `src/main.rs` `main` (the `credentials loaded` line) | `tests/lifecycle.rs` `the_startup_log_says_whether_credentials_are_set_and_never_what_they_are` (first half) | pass |
| **The startup log says whether credentials are set, never what they are** — neither is configured | same | same (second half) | pass |
| **The filesystem credential store's path is resolved and logged** — XDG_CONFIG_HOME is an absolute path | `src/main.rs` `default_creds_path`, `main` (the path is logged) | `tests/lifecycle.rs` `the_filesystem_store_logs_the_path_it_resolves_and_starts_without_a_file` | pass |
| **The filesystem credential store's path is resolved and logged** — XDG_CONFIG_HOME is unset or relative | same | same | pass |

Twenty-seven rows, one per scenario. One further test in `tests/lifecycle.rs` holds behavior no scenario cites, so the register rests on one: `a_router_with_an_unreachable_affinity_store_does_not_serve_for_minutes` (D1).

The lifecycle tests bind loopback ports and run against real timers. The in-flight test's request is a request head one line short of its end, sent to the binary over a loopback socket; no test holds a stream open across a signal.

## Reconciliation

What the README and the ADRs say against what the code does, read at `69d106b`. None is edited here.

| Where | It says | The code | Disposition |
| --- | --- | --- | --- |
| `README.md` line 14 | `ENV=production` switches logs to JSON; anything else is pretty console output | JSON for every value other than unset, empty, `dev` and `development`; `staging` and `test` give JSON | Documentation defect. The requirement states what the code does; an issue should correct the README |
| `README.md` line 12 | Listens on `PORT`, default 9879 | Same | Matched |
| `README.md` line 25 | `--creds-path` defaults to `$XDG_CONFIG_HOME/codex-proxy/auth.json` | Same, and falls back to `$HOME/.config/...`, ignores a relative value, and refuses to start when neither is set | Matched; the fallback and the two refusals are unsaid. Minor omission for the same issue |
| `README.md` lines 34 to 35 | `/health` is open and answers `{"status": "ok"}`; `/metrics` is open | Same | Matched |
| ADR 004 §7 | `ENV` selects tracing output: dev is pretty, else JSON | Same | Matched. The README, not the ADR, is the one that is wrong |
| ADR 004, divergence 5 | Graceful shutdown on SIGTERM and SIGINT | Same, with no deadline | Matched; the missing deadline is D2 |
| ADR 004, divergence 7 | Startup credential logging redacted to presence booleans | Same | Matched |
| ADR 007, Decision | A store outage, or no store address, degrades to stateless routing | True for no address and for an address that is not a URL, both at once. For an address that accepts no connection it is true but late: the fallback is reached after 473.5 s of the redis client's own retries (D1) | Not a documentation defect. Open decision D1 |
| ADR 008, Key invariants | The account alias is `unknown` when unset | Same (`src/main.rs`) | Matched; untested here, see Known limits |
| #34 inventory, `src/main.rs` | Listen on all interfaces; no bounded drain guarantee established | Same on both | Matched; the first is untested beyond loopback, the second is D2 |

## Decision register

### Decided elsewhere

Not open. Recorded because a reader of the spec will look for them and find nothing.

| # | Question | Decided by |
| --- | --- | --- |
| A1 | Why do SIGTERM and SIGINT wait for requests in flight? | ADR 004, divergence 5: clean Kubernetes rollouts. |
| A2 | Why does the startup log say only whether a token and an account id are set? | ADR 004, divergence 7. |
| A3 | Why is the log text or JSON by `ENV`? Why does it go to stderr? | The format: ADR 004 §7. The sink: ADR 005, which states logs stay on stderr and attributes that to ADR 004; ADR 004 §7 itself says only that `ENV` selects tracing output. |
| A4 | Why do five settings keep their old names (`PORT`, `ADMIN_API_KEY`, `ANTHROPIC_API_KEY`, `CLAUDE_USER_ID`, `ENV`)? | ADR 004 §7: drop-in parity with the Go deployment. |
| A5 | Why does `ENV` also appear on traces as `deployment.environment`? | ADR 005 §4. |
| A6 | Why does a router run without an affinity store? | ADR 007. |
| A7 | Why does an unset account alias read `unknown`? | ADR 008. |
| A8 | Why is the keepalive interval refused at zero? | The doc comment on `src/config.rs` `keepalive_secs`: the periodic ping is also how the relay notices a client leaving while the upstream is stalled, and the zero-disables semantic exists only at the relay-library level for paused-clock tests. No ADR and no capability spec records it — the streaming-relay spec requires keepalives but says nothing about refusing zero, and names it "itself an unrecorded requirement". |

### Open

Each is a place where the code does something no document decides, or does not do what an ADR says. None is resolved in the spec.

| # | Question | What the code does today | Recommendation |
| --- | --- | --- | --- |
| D1 | Should a router start serving while its affinity store cannot be reached? | It does start, but not for a long time. Given an address nothing listens on, the redis client retries on its own schedule before the fallback is reached: measured by running the binary by hand against a closed port on 2026-12-28, the process logged `router mode: affinity store unavailable; routing statelessly` and began listening **473.5 s** after it started, having logged nothing after the account pool line. The schedule is the redis crate's (`ConnectionManager::new`, six retries, 100x factor, 60 s cap); `RedisAffinityStore::connect` sets no timeout of its own. `a_router_with_an_unreachable_affinity_store_does_not_serve_for_minutes` pins the start of the blind period; its length is measured, not asserted, because asserting it would hold the suite for eight minutes. In a cluster the pod would fail its liveness probe for the whole of that period and be restarted into the same state. | Treat as a defect. In a separate change, bound the connection attempt — a connect timeout of a few seconds — and take the stateless fallback when it expires. File an issue; this is the most operator-affecting item in either register. |
| D2 | Should graceful shutdown have a deadline? | No. The process waits for every request in flight, however long. A stream that runs for minutes holds the pod for minutes after SIGTERM, until the platform kills it. | Decide a bound and make it a setting with a default, so a rollout is not held by one stream. Until then an operator should keep the platform's termination grace period short. |
| D3 | Should anything report whether the proxy can serve? | Only `/health`, which says the process is running. A backend with no credential and a router whose backends all fail both answer ok. | Keep `/health` as liveness. If an operator needs readiness, add a separate endpoint that reports credentials loaded and backends reachable; do not change `/health`. |

## Known limits

Operator-visible, read from the code, not tested, and not requirements.

- The proxy listens on all interfaces. Tests reach it on loopback only.
- A blank account alias becomes the label `unknown`. That mapping is in `main` and no test reaches it.
- No test holds a stream open across a signal. The in-flight request is a request head inside one process.
- The text log carries terminal color escapes between each field name and its value, whether or not stderr is a terminal. The tests strip them before comparing.
- In the JSON log, the request line nests the request's span fields and a `spans` array, and `duration_ms` is a whole number of milliseconds, 0 for a fast request.
- A signal that arrives before the server listens is not handled: the process ends by the signal, with no exit status. D1 is one way to get there.
- The `--help` text is not pinned.
- The exit status of a process killed by a signal is not asserted anywhere.

## Risks / Trade-offs

- [A requirement reads as a promise the owner does not want to keep] → Nothing is archived until the owner ratifies. The `baseline-ratified` action in `openspec/config.yaml` blocks archive without a record, and the last task in `tasks.md` links it.
- [The lifecycle tests are sensitive to timing] → Each waits on an observable (a 200 from `/health`, an exit) with a deadline well above the measured time, and the one that asserts something does not happen yet pairs it with a control phase showing it would otherwise. A deadline bounds how long a test waits for something to happen; two assertions are upper bounds instead, which fail on a slow machine rather than waiting. Both now carry several times the headroom they did — a 2 s wait before a signal that must not end the process, and a 500 ms bound against a 2 s stream — and are described as headroom in the tests, not as measurements.
- [A test is cited for more than it shows] → The mutation checks in Decision 5, with their recorded limits, and the independent review in Decision 6.
- [The evidence table goes stale] → It names a commit and is a record of one measurement. The tests are the durable part.

## Open Questions

- Should the two refusals that come from the mode's setup (exit status 1) and the ones that come from the settings parser (exit status 2) share one exit status? An operator writing a probe or a wrapper has to know both today.
- Should `ENV` keep its two jobs, the log format and the trace resource attribute? A staging deployment that wants JSON logs labels its traces `staging` only if it names the environment `staging`; one that runs `development` gets text logs in a deployed pod.
