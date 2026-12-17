# 38. Releases: versions, binaries, a changelog and NixOS

Date: 2026-12-16

## Status

Proposed

Builds on [ADR 2](0002-rust-as-platform.md) (Rust as the platform) and
[ADR 28](0028-harbour-as-the-administration.md) (harbour on the
internet, deployed with NixOS).

## Context

pixelgischt has never been released. The workspace carries one version,
0.1.0, that nothing reads; there are no tags, no binaries to download and
no record of what changed. harbour has a Nix package and a NixOS module
with a VM test; captain and sailor have neither, though both are meant to
run for hours at an event, unattended, the captain with a key it must
keep.

Who runs what:

- harbour: one server on the internet, run by whoever hosts it, on NixOS.
- captain: one machine per installation, at the event, often the
  organisers' own, NixOS where they can.
- sailors: many machines, brought by volunteers, mostly Linux, some on
  NixOS, some on a Raspberry Pi.

## Decision

- **One version for everything**, the workspace's, in SemVer. While it is
  0.x, the minor number goes up for any change that breaks what an
  installation runs (a protocol, an option, harbour's schema without a
  migration) and the patch number for anything else. captain, helm,
  sailor and harbour of one release work together; across releases, the
  protocol versions the parts already exchange say when they do not.
- **A release is a tag `vX.Y.Z` on main**, whose commit sets that version
  in `Cargo.toml` and has its section in the changelog. Nothing else
  makes a release.
- **The changelog is written by hand, as the work goes**:
  `CHANGELOG.md` at the root, in the form of *Keep a Changelog*. Each
  change someone running or playing pixelgischt notices gets its line
  under `Unreleased` in the commit that makes it; the release turns
  `Unreleased` into its version. Lines say what changed for them, not
  how.
- **Binaries come from CI**: GitHub Actions builds each tag and attaches
  to a GitHub Release one archive per platform, Linux x86_64 and Linux
  aarch64, with every binary (captain, helm, sailor, harbour, drydock,
  spyglass) linked statically, so that they run on any Linux, with the
  shipped games and the changelog, and the SHA-256 sums beside them. The
  release's text is its changelog section. The same workflow runs the
  checks of every commit (fmt, clippy, tests, the Nix checks). No other
  platforms for now.
- **The archives are built with cargo-zigbuild**: Rust's musl targets,
  with zig as the C and C++ compiler for Luau, AWS-LC and SQLite. One
  runner builds both platforms, aarch64 by cross-compiling, and checks
  the aarch64 binaries under qemu. zig and cargo-zigbuild come from the
  flake's release shell, the Rust toolchain is pinned in the workflow.
- **The Nix flake builds what NixOS runs**: a package of each binary,
  dynamically linked, from nixpkgs' cache, and the modules below.
- **NixOS modules for all three that run as services**:
  - `services.pixelgischt-harbour`, as now;
  - `services.pixelgischt-captain`: its key in its state directory, made
    at the first start and kept; harbour's URL, ports and announcing as
    options;
  - `services.pixelgischt-sailor`: any number of sailors on one machine,
    each with its name and the harbour URL of its installation.

  Each with a VM test, and one test with all three on one machine and
  drydock as the display.

## Consequences

- A version means something: installations can say what they run, and a
  bug report can name it.
- Each commit that changes behaviour also touches `CHANGELOG.md`; the
  rules for commits in `AGENTS.md` say so.
- CI is new: GitHub Actions and the actions it uses (Nix's installer, a
  cache) come into the build, not into the crates. A tag whose build
  fails makes no release.
- Static binaries were first built through Nix's `pkgsStatic`; that
  builds a musl C++ toolchain from source, which took hours on CI's
  runners and ran the Nix cache into GitHub's limits. cargo-zigbuild
  builds both archives in minutes. The archives and the NixOS packages
  are built by two toolchains now; both are tested, the archives by
  running them.
- Volunteers on macOS or Windows build a sailor from source, as today,
  until a later decision adds those platforms.
- The NixOS modules carry the hardening of systemd units, as harbour's
  does; the captain needs its state directory for the key, the sailors
  none.
- The first release is 0.1.0, once the plan is done.
