# pixelgischt

pixelgischt is a distributed game engine for games that run on a contested Pixelflut display,
where the fog caused by other clients is the central game mechanic.

Read [concept.md](concept.md) before designing or changing any part of the system. It defines the
project's vocabulary: fog, captain, sailor, crew, sprites and images, pre-rendering, points of
interest, development display, wired LAN only.

Rust project, edition 2024, organised as a Cargo workspace. Crates live in `crates/`:

- `pixelgischt`: shared library (colours, images, broadsides, protocol, game manifests, and
  the GitHub loader behind the feature `loader`)
- `captain`: binary, the central process; runs the game through a helm
- `helm`: game host, runs one Luau game in a sandbox for the captain (library plus binary)
- `sailor`: binary, writes sprites to the display
- `drydock`: simulated, contested PF display for development (library plus binary)
- `spyglass`: sits between sailors and captain and prints what they say (library plus binary)
- `harbour`: server on the internet; serves the phones' web app and passes WebRTC offers and
  answers between phones and gangway (library plus binary)
- `gangway`: holds the players' phones over WebRTC and passes their input to the captain; a
  library the captain runs in its own process
  ([ADR 31](adr/0031-gangway-in-the-captain-known-to-harbour-by-its-key.md))
- `shipyard`: binary, starts drydock, the captain in dev mode and sailors
  for writing games, and prints the phones' QR code
  ([ADR 42](adr/0042-local-development-through-a-dev-route-on-harbour.md))

Version, edition and lints are set once in the root `Cargo.toml` (`[workspace.package]`,
`[workspace.lints]`); every crate inherits them with `version.workspace = true`,
`edition.workspace = true` and `[lints] workspace = true`.

Names follow ship terminology (captain, sailor, crew). Keep new component names in that theme
([ADR 3](adr/0003-names-pixelgischt-and-ship-terminology.md)).

## Docs

- [concept.md](concept.md) describes what pixelgischt is and how it works, as currently known.
- [adr/](adr/) holds the architecture decisions with their reasoning. Read the ADRs that touch an
  area before changing it. A new or changed structural decision gets its own ADR, following
  [ADR 1](adr/0001-record-architecture-decisions.md); write it as `Proposed` and let the user
  accept it.
- [protocol.md](protocol.md) specifies the messages between captain and sailors.
- [harbour.md](harbour.md) says how harbour runs on the internet, behind its reverse proxy.
- [games/](games/) holds sketches of games, such as the [pioneer games](games/pioneers.md) that
  set the engine's requirements, and the [game interface](games/interface.md) for writing one.
  Games themselves live in `games/` at the root.
- [CHANGELOG.md](../CHANGELOG.md) says what changed in each release
  ([ADR 38](adr/0038-releases-versions-binaries-changelog-and-nixos.md));
  [release.md](release.md) says how to make one.
- [development/](development/) holds the plans. Before starting work, check for `active` plans and
  work within them. Update a plan as part of the work, following
  [development/README.md](development/README.md).

## Seeing the display

To see what is drawn, run drydock headless and ask it for screenshots:
`cargo run --release -p drydock -- --headless`, draw over Pixelflut on port 1337, send
`SCREENSHOT` to the control port 1338 and open the PNG whose path comes back. Details in plan
[0001](development/0001-dev-display-completed.md), part 4.

## Language

English is the project language: code, identifiers, comments, commit messages, specs and docs.
British and American spelling are both fine ([ADR 4](adr/0004-english-as-project-language.md)).

## Safety

See [ADR 2](adr/0002-rust-as-platform.md) for the platform rules in this and the next sections.

Write safe Rust only. Every line of code in this workspace stays free of `unsafe` blocks, functions,
traits and impls. When a task seems to need `unsafe`, stop and ask instead.
The root `Cargo.toml` enforces this with `unsafe_code = "forbid"`; that lint stays as it is.

## Errors

Follow [ADR 7](adr/0007-error-handling.md): `thiserror` enums in libraries, `anyhow` only for
start-up and shutdown in binaries, runtime errors of a connection handled where they happen,
`expect` with a reason instead of `unwrap` outside tests.

## Dependencies

Ask before adding, removing or upgrading an external crate. Name the crate, what it is needed for, and the
alternative without it.

Versions of external crates are set once in `[workspace.dependencies]` of the root `Cargo.toml`;
crates use them with `<name>.workspace = true`.

## Testing

Every change to behaviour ships with tests that cover it: the normal path, edge cases and error
paths. A bug fix starts with a test that fails on the bug.

## Changelog

A change that someone running pixelgischt, playing it or writing a game
notices gets its line in [CHANGELOG.md](../CHANGELOG.md), under
`Unreleased`, in the commit that makes it: under `Added`, `Changed`,
`Deprecated`, `Removed`, `Fixed` or `Security`. The line says what changed
for them, not how it was built. Refactoring, tests and docs of the
development need none.

## Checks

Before every commit, run these checks and commit only when all pass:

- `cargo fmt --check` (run `cargo fmt` to fix)
- `cargo clippy --all-targets -- -D warnings`
- `cargo test`
- `python3 -m unittest discover -s tools/release`, when `CHANGELOG.md` or
  `tools/release/` changed

CI runs all of them, with the toolchain of `flake.lock`, as `nix flake check`.

Fix clippy findings in the code. An `#[allow(clippy::...)]` needs a comment saying why, and only
where the lint is wrong for that spot.
