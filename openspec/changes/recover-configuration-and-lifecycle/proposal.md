# Proposal

## Why

Nothing under `openspec/` yet says what a person who configures and runs the proxy can count on. That behavior exists in `src/config.rs` (the settings), `src/main.rs` (startup, signals) and `src/server/{mod,misc}.rs` (the open routes), and ADR 004 records why several of its choices were made. But none of it was tested the way it is used: before this change nothing under `tests/` parsed the settings, started the binary, or sent it a signal.

## Story

This is a recovered baseline: every requirement below describes behavior that exists on `main` today, and this change adds none.

An operator who deploys the proxy gives it a handful of settings, expects it either to come up or to say why it did not, watches a health endpoint, reads its log, and relies on it leaving cleanly when a pod is replaced. Today all of that works and none of it was written down as a promise. After this change the operator can read what the defaults are, that a flag beats a variable, which mistakes stop the process and which are only warnings, that `/health` says the process is alive and nothing more, that SIGTERM and SIGINT let a request in flight finish, and what decides whether the log is text or JSON.

The operator also learns three things the code does that no document decided. A router whose affinity store cannot be reached does not begin serving for nearly eight minutes, while the redis client retries on its own schedule, which is not what ADR 007's fallback reads like. Shutdown has no deadline: one long stream holds the process open. And the README is wrong about the log: any environment name other than `dev` and `development` produces JSON.

## What Changes

- Adds the `configuration-and-lifecycle` capability: twelve requirements on settings and their defaults, startup refusals and warnings, `/health`, signals, the log's format and level, and what the startup log says about credentials.
- Adds characterization tests in new files: `tests/config_surface.rs` (the settings, through the parser the binary uses) and `tests/lifecycle.rs` (the real binary with an empty environment). Two tests in `tests/lifecycle.rs` record behavior no requirement cites, so the register rests on a test.
- Records the full operator configuration surface once, in `design.md`.
- Adds two shared glossary terms (operator, liveness) and this capability's own.
- Changes no production code and no behavior.

## Capabilities

### New Capabilities
- `configuration-and-lifecycle`: what an operator who configures and runs the proxy can count on, from the command line to exit.

### Modified Capabilities

None.

## Impact

`openspec/` (one spec, one glossary); `tests/` (two new files and one shared helper). Read with ADR 004, ADR 005, ADR 007 and #31. Tracker: #40; parent #34. The tracing side of startup (the export gate, the flush at shutdown) belongs to the `observability` capability and is specified in `recover-observability`.
