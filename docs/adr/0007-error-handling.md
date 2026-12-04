# 7. Error handling

Date: 2026-12-05

## Status

Accepted

## Context

pixelgischt has hot paths that handle millions of operations per second:
parsing Pixelflut lines in drydock, writing pixels in sailors. It runs many
connections that can fail one at a time: PF clients, sailors, player
controllers. The shared library will hold the protocol between captain and
sailors, whose callers need to tell kinds of failure apart. Start-up and
configuration errors only need a good message.

## Decision

- Library crates (`pixelgischt`, the library part of `drydock` and the like)
  return typed errors: one enum per module, derived with `thiserror`.
- Errors on hot paths are small `Copy` enums that carry no `String` and need no
  allocation.
- Binaries use `anyhow` for start-up and shutdown only: `main` returns
  `anyhow::Result<()>`, and errors get `.context()` naming what was attempted.
- Runtime errors of a single connection are handled where they happen: log,
  count where useful, close or reconnect. They do not end the process.
- Malformed input on a PF connection is not an error path: the line is
  dropped and counted.
- Command line arguments are parsed with `clap` (derive), which reports
  errors and usage itself.
- `unwrap` is for tests. Production code uses `expect` with a reason, and only
  for invariants. Enforced by clippy's `unwrap_used` at workspace level, with
  `allow-unwrap-in-tests` in `clippy.toml`.

## Consequences

- Three external crates: `thiserror`, `anyhow`, `clap`.
- Callers of library code can `match` on failures; binaries get readable
  error chains with little code.
- `anyhow` never appears in a library API or on a hot path.
- One broken connection cannot take down a captain, sailor or drydock.
