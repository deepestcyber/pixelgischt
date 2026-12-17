# Releasing pixelgischt

A release is a tag `vX.Y.Z` on main whose commit sets that version and has
its section in the changelog
([ADR 38](adr/0038-releases-versions-binaries-changelog-and-nixos.md)).
GitHub Actions does the rest.

## Making one

1. **main is green** in CI, and `CHANGELOG.md` says under `Unreleased`
   everything someone running, playing or writing a game notices.
2. **Choose the version.** While it is 0.x: the minor number goes up when
   something an installation runs breaks (a protocol, an option, harbour's
   schema without a migration), the patch number for anything else.
   captain, helm and harbour of one release belong together; sailors of
   other releases keep working with them
   ([ADR 39](adr/0039-sailors-stay-across-captains-and-releases.md)).
   A new protocol version is no break for sailors: the captain still
   speaks the older ones. Raising the captain's `MIN_PROTOCOL` is one:
   it leaves the sailors of older releases behind, and gets a line under
   `Removed` naming those releases.
3. **The changelog.** Turn `## [Unreleased]` into `## [X.Y.Z] - YYYY-MM-DD`,
   today's date, and put a new, empty `## [Unreleased]` above it.
4. **The version.** Set `version` under `[workspace.package]` in the root
   `Cargo.toml` and bring `Cargo.lock` along with `cargo update --workspace`.
5. **Check.** `python3 tools/release/check.py vX.Y.Z` says whether tag,
   version and changelog agree; then the checks of every commit
   ([AGENTS.md](AGENTS.md)) and `nix flake check`. The archives can be
   tried before CI makes them:

   ```sh
   rustup target add x86_64-unknown-linux-musl aarch64-unknown-linux-musl
   nix develop .#release -c python3 tools/release/archive.py build x86_64-unknown-linux-musl
   nix develop .#release -c python3 tools/release/archive.py check dist/pixelgischt-X.Y.Z-x86_64-linux.tar.gz
   ```

   and for aarch64 the same with its target and `--emulator qemu-aarch64`
   on the check.
6. **Commit** as "Release X.Y.Z", push to main, and wait for CI.
7. **Tag** that commit and push the tag:

   ```sh
   git tag -a vX.Y.Z -m "pixelgischt X.Y.Z"
   git push origin vX.Y.Z
   ```

## What CI does with the tag

`.github/workflows/release.yml`:

- checks that the tag is on main and passes `check.py`;
- runs `nix flake check`;
- builds both archives with cargo-zigbuild on one runner and checks them,
  aarch64 under qemu;
- makes the GitHub Release "pixelgischt X.Y.Z" with the changelog's
  section as its text, both archives and `SHA256SUMS`.

When a job fails, no release is made. Fix it on main, then move the tag
to the new commit: `git tag -d vX.Y.Z`, `git push --delete origin vX.Y.Z`,
and tag again. Once the release exists, its tag stays: a fix is the next
patch version.

## Updating an installation

On NixOS, the flake input names the release:

```nix
pixelgischt.url = "github:deepestcyber/pixelgischt/vX.Y.Z";
```

then `nix flake update pixelgischt` and `nixos-rebuild switch`. harbour
and the captains it serves run the same release: the phones' web app
comes from harbour, gangway is in the captain, and the app refuses a
captain of another version.

Sailors need nothing: they log in again by themselves when the captain
restarts, and a newer captain still speaks their protocol. Update the
captain before the sailors, as a sailor newer than its captain waits
until the captain is updated. harbour's statistics page shows each
sailor's version, and the ones the captain refused for it. Sailors on
other people's machines are updated by their operators, when they
like.

Without NixOS, download the archive for the machine from the release,
check it with `sha256sum -c SHA256SUMS --ignore-missing`, unpack it and
start the binaries from its directory; its README says how.
