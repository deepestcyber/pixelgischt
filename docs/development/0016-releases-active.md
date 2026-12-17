# Releases

Status: active

pixelgischt gets releases
([ADR 38](../adr/0038-releases-versions-binaries-changelog-and-nixos.md)):
one SemVer version for the workspace, tags `vX.Y.Z`, a changelog written
as the work goes, static Linux binaries for x86_64 and aarch64 from
GitHub Actions, and NixOS modules for harbour, captain and sailors. The
first release, 0.1.0, ends the plan. Background: harbour's package,
module and VM test in `flake.nix`, [harbour.md](../harbour.md), the
[protocol](../protocol.md).

Status values: `open`, `in progress`, `done`.

| # | Part | Status |
| --- | --- | --- |
| 1 | The changelog and the version | done |
| 2 | Nix packages for every binary | done |
| 3 | Static binaries and the archive | done |
| 4 | CI: checks on every push, releases on tags | done |
| 5 | harbour's module: Caddy buffers bodies | done |
| 6 | The captain's NixOS module | done |
| 7 | The sailors' NixOS module | done |
| 8 | All three in one VM | done |
| 9 | How to release, and 0.1.0 | in progress |

## 1. The changelog and the version

Status: done

Goal: there is a record of what changed, and every commit keeps it.

- `CHANGELOG.md` at the root, *Keep a Changelog*: an `Unreleased`
  section, and for 0.1.0 a short summary of what pixelgischt is and can
  do so far, as there was no release before.
- `AGENTS.md`: a change someone running or playing notices gets its line
  under `Unreleased` in the same commit.
- A check, run by CI on tags: the tag is the workspace's version, and
  the changelog has a section for it. A script in `tools/`, with tests
  of its own.

Built: `CHANGELOG.md`, whose `Unreleased` holds the summary that becomes
0.1.0. `tools/release/check.py` (Python's standard library only): without
a tag it checks the changelog is well formed (`Unreleased` first and
undated, then versions with dates, newest first, none empty); with
`vX.Y.Z` also that it is the workspace's version and the newest section;
`--notes` prints that section for the release's text.
`tools/release/test_check.py` tests it and that the repository's
changelog is well formed; `AGENTS.md` has the rule for changelog lines
and runs the tests among the checks when the changelog or the tool
changes. Python, not Rust: CI and the release run it before anything is
built.

## 2. Nix packages for every binary

Status: done

Goal: the flake builds what an installation runs.

- `packages.captain` with the helm beside it (the captain finds the
  helm next to itself), `packages.sailor`, `packages.drydock`,
  `packages.spyglass`, and `packages.default` with all of them; harbour
  as now.
- `checks` build them and run the workspace's tests once.

Built: one derivation builds the whole workspace and runs all its tests,
with `games/` in its source for the tests that play them. `harbour`,
`captain` (with `helm`), `sailor`, `drydock` and `spyglass` each copy
their binaries out of it, so that none holds on to the others (about
55 to 70 MiB each, glibc and the C++ runtime included); `default` joins
them. drydock is wrapped with libX11 and libXcursor on its library path,
which it loads only for its window. `checks.packages` asks each binary
for `--version` and finds the helm beside the captain; harbour's VM test
uses the new package. The helm has no `--version`: it takes no options.

## 3. Static binaries and the archive

Status: done

Goal: binaries that run on any Linux, x86_64 and aarch64.

- Built statically through Nix (musl); to find out: Luau's C++ in mlua,
  AWS-LC, SQLite. If one does not link statically, it is said here and
  decided anew.
- The archive `pixelgischt-X.Y.Z-x86_64-linux.tar.gz` (and `aarch64`):
  the binaries, `games/`, `CHANGELOG.md`, a short README on starting
  them; `SHA256SUMS` beside the archives.
- Tests: each binary starts with `--version` and says X.Y.Z; drydock,
  captain and a sailor from the archive draw on a headless drydock.

Built first through Nix: `packages.static` with nixpkgs' `pkgsStatic`
(musl). Luau, AWS-LC and SQLite linked, but only as static executables,
not static PIEs, as nixpkgs' static libstdc++ is not position-independent;
and it built a musl C++ toolchain from source, which on CI ran for hours
and ran the Magic Nix Cache into GitHub's API limits. Replaced
(2026-12-17) by cargo-zigbuild, as ADR 38 now says.

Built: `tools/release/archive.py build TARGET` builds the workspace with
`cargo zigbuild --release --locked` for `x86_64-unknown-linux-musl` or
`aarch64-unknown-linux-musl` and packs `pixelgischt-X.Y.Z-SYSTEM.tar.gz`
with its `.sha256`, alike on every run (names sorted, owner 0, fixed
times and modes, gzip without a date): the six binaries, the games git
keeps, `CHANGELOG.md` and the README from `tools/release/archive/`. About
14 MiB each; both build on one x86_64 machine in under three minutes
each. `archive.py check ARCHIVE [--emulator qemu-aarch64]` checks the
sum, that no binary asks for a dynamic loader (no `PT_INTERP`), that
each says the version, and runs drydock, captain (its helm through the
emulator too) and a sailor from it until the sailor has drawn. Both
archives passed it locally, the aarch64 one under qemu; on x86_64 a
sailor also logged in over TLS with the captain's pin, and harbour made
its database and answered. Not yet run on real aarch64 hardware. The
binaries are static executables, not PIEs. drydock from the archive runs
only headless: a static binary cannot load libX11, and drydock says so.
`nix develop .#release` has zig, cargo-zigbuild, qemu and Python; the
musl targets come from rustup. `tools/release/test_archive.py` tests the
packing and the static check.

## 4. CI: checks on every push, releases on tags

Status: done

Goal: GitHub Actions checks each push and makes each release.

- On each push and pull request: `cargo fmt --check`, clippy with
  `-D warnings`, `cargo test`, `nix flake check`.
- On a tag `vX.Y.Z`: part 1's check, the archives of part 3 for both
  platforms (aarch64 natively or through Nix), a GitHub Release with the
  changelog's section as its text and the archives and sums attached.
- The actions used are named, with their versions pinned; ask before
  adding one that is not Nix's installer, a cache or GitHub's own.

Built: the flake's checks now hold everything AGENTS.md runs before a
commit: `fmt`, `clippy` (with `clippy.toml` in the source, without which
the tests' `unwrap`s fail) and the workspace's tests, all with the
toolchain of `flake.lock`, plus `release` (the tool's tests and the
changelog). `.github/workflows/ci.yml` runs `nix flake check` on
x86_64 on each push to main and each pull request, harbour's VM test
included; on GitHub's aarch64 runner, which has no KVM, it builds and
tests the packages and the archive. `.github/workflows/release.yml`, on
a tag `v*`: the tag must be on main and pass `check.py`; each platform
builds its archive natively, after the packages' tests and the archive's
check; the last job sums both into `SHA256SUMS` and makes the GitHub
Release with `gh`, the changelog's section as its text. Actions, pinned
to commits: `actions/checkout`, `actions/upload-artifact`,
`actions/download-artifact`, `cachix/install-nix-action` (which opens
KVM) and `DeterminateSystems/magic-nix-cache-action`; `gh` instead of a
release action. actionlint finds nothing. Not run on GitHub yet: the
first push shows CI, the first tag the release.

Changed with part 3's move to cargo-zigbuild (2026-12-17): the first CI
run on GitHub was still building Nix's static toolchain after hours, the
Magic Nix Cache throttled by GitHub's API. Push CI no longer builds
archives: x86_64 runs `nix flake check`, aarch64 the packages' check.
release.yml runs `nix flake check` and, on one x86_64 runner, builds both
archives with `archive.py build` in the release shell (Rust pinned in the
workflow, installed with rustup), checks them, aarch64 under qemu, and
hands them to the release job; no aarch64 runner and no cache for it.

## 5. harbour's module: Caddy buffers bodies

Status: done

Goal: the module puts harbour behind a proxy that reads bodies whole, as
[harbour.md](../harbour.md) says it must
([plan 0015](0015-hardening-completed.md), part 5).

- The module's Caddy host sets `request_buffers` on its
  `reverse_proxy`, enough for harbour's 64 KiB bodies; harbour.md shows
  Caddy beside nginx.
- The VM test sends a body slowly and sees another request answered
  meanwhile.

Built: the module's Caddy host has `request_body { max_size 1MB }` and
`reverse_proxy … { request_buffers 128KiB }`: Caddy streams bodies by
default, so until now a deployment with the module was open to finding
5. 128 KiB, more than harbour's 64 KiB, so that a body too large reaches
harbour whole and is refused at once instead of holding it for the rest.
harbour.md shows the same host for Caddy beside nginx. The VM test puts
Caddy in front over plain HTTP, opens 300 requests whose bodies come a
byte every two seconds, and asks for a page and a challenge five times
each, within 5 s: without the buffers the first challenge failed, with
them all answered in about a second.

## 6. The captain's NixOS module

Status: done

Goal: a captain runs as a service on NixOS.

- `services.pixelgischt-captain`: harbour's URL, `listen`, `input`,
  `announce` and `announce-phones`, the sounding's options, extra
  arguments; the key in the state directory, made at the first start;
  a command that prints the key to register in harbour.
- Hardening as for harbour; the ports opened in the firewall when asked.
- VM test: the service starts, makes its key once, keeps it across a
  restart, and prints it.

Built: `nixosModules.captain` with `services.pixelgischt-captain`:
`harbour`, `listen` (`[::]:1339`), `announce`, `announcePhones`,
`soundEvery`, `openFirewall` (the sailors' port) and `extraArgs` for the
rest. The service runs with a dynamic user and harbour's hardening; the
key (mode 0600) and the sailors' totals live in
`/var/lib/pixelgischt-captain` (mode 0700), the games from GitHub in
`/var/cache/pixelgischt-captain`. `pixelgischt-captain key`, as root,
prints the key as the service's user, to paste into the installation's
page in the office; the captain also logs it at each start. The phones'
WebRTC needs no open port: the captain picks one per phone and sends
first, so the firewall lets the answers in; plan 0009's field test is to
confirm that on a NixOS captain. VM test with harbour beside it: key
made once, same after a restart, printed; registered, the captain logs
in and asks for its displays.

## 7. The sailors' NixOS module

Status: done

Goal: one machine runs any number of sailors as services.

- `services.pixelgischt-sailor.instances.<name>`: harbour's URL for the
  installation, the name, extra arguments; one unit each, no state.
- VM test: two instances start and look for their captain.

Built: `nixosModules.sailor` with
`services.pixelgischt-sailor.instances.<key>`: `harbour` (the crew URL
of the installation), `name` (the key by default, checked as the sailor
checks it), `connections` and `extraArgs`; each a service
`pixelgischt-sailor-<key>` with a dynamic user, no state and harbour's
hardening, `AF_UNIX` allowed for name lookups through nscd (the captain's
module allows it too). VM test with harbour: two sailors, one with its
own name and two connections, start with their names, keep asking
harbour while no captain is registered, and keep running.

## 8. All three in one VM

Status: done

Goal: the modules work together.

- One machine: harbour, an installation with the captain's key, the
  captain, two sailors and a headless drydock as the display; the sailors
  find the captain through harbour (plain HTTP on the same host), log in
  over TLS, and drydock shows their pixels.

Built: `checks.crew`, a VM with the three modules and drydock as a
headless service. The admin's work comes first, as in the office: an
installation, its display at drydock's address (with a title, which a
display needs), then the key `pixelgischt-captain key` prints. The
captain logs in and lists the display, both sailors log in over TLS with
the pin from harbour, and drydock counts more than 1000 pixels: the
soundings', each minute here, as no game can be loaded from GitHub in
the VM. The first sounding ran before the sailors had joined and saw
nothing, which the test allows for.

It found a bug: `pixelgischt-captain key`, run while the service made
its key at the first start, made one too, and the rename of the later
replaced the earlier's file. The captain ran with one key, the file and
the office had the other, and the captain was refused until restarted.
The key is now linked into place, which never replaces a file, under a
temporary name unique to each attempt; who finds one there meanwhile
takes it. Tests: a key made meanwhile is kept, and 16 makers at once end
with one key; both fail with the rename.

## 9. How to release, and 0.1.0

Status: in progress

Goal: the first release, and the way to the next ones written down.

- `docs/release.md`: choose the version, move `Unreleased` into it, set
  it in `Cargo.toml`, commit, tag, push; what CI does then; how to
  update a NixOS machine.
- Release 0.1.0.

`docs/release.md` written: the version, the changelog, `Cargo.toml` and
`Cargo.lock`, the checks, the archives tried locally, commit, tag; what
release.yml does, how to retag after a failed run and why a made release
keeps its tag; how a NixOS installation follows a release by its tag,
and the archive with `SHA256SUMS` without NixOS. ADR 38 accepted
(2026-12-17).
