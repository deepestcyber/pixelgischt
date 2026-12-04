# 2. Rust as platform

Date: 2026-12-04

## Status

Accepted

## Context

pixelgischt competes for a Pixelflut canvas with clients that are heavily
optimised for throughput. It is a distributed system: one captain and any
number of sailors, which volunteers run on their own computers. The way games
are written is still open and does not depend on this decision.

## Decision

We build the engine in Rust, edition 2024, as a Cargo workspace.

- Crates live in `crates/`: the shared library `pixelgischt` and the binaries
  `captain` and `sailor`. Further components become further crates.
- Version, edition and lints are set once at workspace level and inherited by
  every crate.
- Safe Rust only: `unsafe_code = "forbid"` at workspace level.
- `cargo fmt --check`, `cargo clippy --all-targets -- -D warnings` and
  `cargo test` must pass before a change is committed.
- External crates are added, removed or upgraded only after asking.

## Consequences

- Each binary carries only its own dependencies; a sailor stays small and
  quick to build for volunteers.
- Native performance without a garbage collector, for the pixel output path.
- No `unsafe` means some low-level optimisations are out of reach, or need a
  crate that encapsulates them.
- Games in other languages need a defined bridge to the engine; that is
  decided in its own ADR.
