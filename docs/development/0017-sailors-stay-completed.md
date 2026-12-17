# Sailors stay

Status: completed

A sailor once started keeps drawing, across restarts of the captain and
across releases
([ADR 39](../adr/0039-sailors-stay-across-captains-and-releases.md)).
It comes before the first release, 0.1.0
([plan 0016](0016-releases-active.md), part 9), so that version 1 of the
protocol is the first that later captains speak. Background: the
[protocol](../protocol.md), `crates/sailor/src/main.rs`, the sailor's
NixOS module in `flake.nix`.

Status values: `open`, `in progress`, `done`.

| # | Part | Status |
| --- | --- | --- |
| 1 | Version 1 for the long run | done |
| 2 | Each version's bytes fixed in tests | done |
| 3 | The sailor never ends | done |
| 4 | Restarted from outside | done |
| 5 | harbour shows the sailors' versions | done |
| 6 | Docs and release notes | done |
| 7 | The last release's sailor against the current captain | moved to the backlog |

## 1. Version 1 for the long run

Status: done

Goal: the protocol can grow without leaving sailors behind.

- `Hello { protocol, seed, name, software }`: the sailor's protocol
  version, its only one, and its software version (the crate's, as
  `0.1.0`, at most 32 printable ASCII characters).
- `pixelgischt::protocol`: `PROTOCOL`, the version the sailor speaks;
  the captain's `MIN_PROTOCOL..=PROTOCOL`, both 1 for now.
- The captain keeps each sailor's version with it, for what it sends
  later, and refuses one outside its range with a reason naming the
  range, too old or too new; the sailor logs it and tries again later,
  as for any other failure.
- `protocol.md`: the rules of ADR 39 (what a new version may change, the
  captain speaks the sailor's version), the new field.
- Tests: a sailor of each version in range is welcomed, one below and
  one above is refused with its reason, the version kept with the
  sailor.

Built: `PROTOCOL` replaces `VERSION` in `pixelgischt::protocol`, with
`SOFTWARE` (the crate's version) and `check_software`; `Hello` is
`{ protocol, seed, name, software }`. The captain's `MIN_PROTOCOL` lives
in `captain::sailor`, as only the captain speaks a range; `admit` decides
from the range and words the reason, and is tested with a range of
three, as only version 1 exists. The captain checks version, name and
software in that order and refuses with the first reason. What the
sailor says of itself besides name and seed is `crew::Papers`, kept with
each member and shown in `Crew::roster`, ready for part 5.
`protocol.md` has a section on versions with the rules of ADR 39.

## 2. Each version's bytes fixed in tests

Status: done

Goal: a change that breaks a version on the wire turns a test red.

- Fixed bytes of every message of version 1, both directions, written
  out in the test source; the test encodes and decodes each and compares.
  When version 2 comes, the captain's side of version 1 keeps these
  bytes; the sailor only needs those of its own version.

Built: `crates/pixelgischt/tests/protocol_v1.rs` holds every report and
order of version 1, `Animate` with each `End` and `Watch` and `Lantern`
with and without their optional fields, each with its whole frame in
hex; each is written and compared, and read back from the hex. An
exhaustive `match` over the variants does not compile when a variant is
added, and the list of variants seen must be complete. The bytes were
taken from the encoder as it is; swapping two fields of `Tile` turns the
test red.
- A note in `protocol.md` and next to the test: these bytes change
  never; a new version gets its own.

## 3. The sailor never ends

Status: done

Goal: nothing in the sailor's own code stops it after it started.

- Every thread (each connection to the display, the stay with the
  captain with its ping thread, the mover) runs under `catch_unwind`;
  a panic is logged with its message and the part starts over, after a
  wait that grows on repeated panics.
- `follow`: no `?` that leaves it; starting or stopping the connections
  to the display is tried again when it fails.
- Waiting between attempts at captain and harbour doubles up to 60 s,
  with up to a fifth of chance added; drawing to the display keeps its
  short waits.
- Tests, each starting with one that fails today: a connection thread
  that panics is started again and draws; the stay with the captain
  panicking leads to a new login; a captain gone for longer than the
  longest wait is found again; the waits grow and stay within their
  bounds.

Built: `sailor::keep` with `Backoff` (doubling, up to a fifth more by
chance, reset after something worked), `guard` (catches a panic, gives
what it said) and `keep_going` (starts a part over after a panic until
it returns or is stopped). Each connection to the display runs under
`keep_going`; the ping thread under `guard`, whose end ends the stay as
silence does. `follow` never returns: one stay (login, muster, serve) is
`stay`, run under `guard`; after a panic the crew is disbanded and
mustered anew, as what it held may be half done; errors, a failed
muster among them, are logged and tried again, waiting longer after
stays shorter than 10 s. `join` logs a thread that panicked instead of
failing. Logging in waits up to `CAPTAIN_WAIT`, 60 s; the display's
connections keep their 5 s. The mover of the sailor without a captain
cannot start over, as what it moves goes with it; its panic is logged
and the sprites stand still.

Found on the way: a sailor whose output nobody reads any more, as when
the terminal it was started in is gone, died at its next `println!`,
which panics on a failed write. Its lines now go through `note!` and
`warn!`, which carry on. The test that starts a sailor with its pipes
closed failed before.

Tests: `keep`'s waits, bounds and chance, caught panics with their
messages, a part started again until it returns and not after a stop;
`tests/staying.rs` runs the sailor binary against a fake captain: it is
refused, logs in again, the captain is gone for 3 s and comes back at
the same address, welcomes it, leaves, and the sailor logs in again; and
a sailor nobody listens to logs in twice and runs on. Not tested: a
panic inside the binary, as nothing in it is known to panic and there
is no way in to cause one; and a captain gone for more than a minute,
which would make the test that long. The waits are bounded by the unit
tests, and `retry` has no end.

## 4. Restarted from outside

Status: done

Goal: what the process cannot catch, the system catches.

- The sailor's NixOS module: `Restart = "always"`, `RestartSec = 5`,
  and no limit on start bursts. The same for the captain's module.
- The archive's README: running a sailor as a systemd user service, or
  in a shell loop, so it comes back.
- The sailor VM test: killing the sailor with `SIGKILL` brings it back.

Built: both modules restart with `Restart = "always"` after 5 s and
have `startLimitIntervalSec = 0`. The sailor VM test checks that there
is no start limit and kills the sailor six times, alternately with
`SIGKILL` and `SIGTERM`; it comes back each time. With the old
`on-failure` it failed: systemd counts an end by `SIGTERM` as clean and
did not restart. The archive's README has a section on keeping a sailor
running: a systemd user service with lingering, or a loop under
`nohup`, as a sailor started in a terminal ends with it otherwise
(`SIGHUP`, which the sailor cannot ignore without `unsafe` or a crate).

## 5. harbour shows the sailors' versions

Status: done

Goal: operators see what their sailor runs, and why a refused one does
not draw.

- The captain keeps each sailor's software and protocol version and
  passes them on with the sailors' numbers to harbour.
- The captain remembers sailors it refused for their version, by name,
  for ten minutes, and passes them on as well.
- harbour's public statistics page and the office's telemetry show both
  versions per sailor, and the refused ones marked as too old or too
  new.
- Tests in captain and harbour; the crew VM test checks the versions on
  the public page.

Built: `stats::Sailor` and `telemetry::Sailor` carry `protocol` and
`software`, checked with `check_software`; `Stats` has `refused`, at
most `MAX_REFUSED` (50), each with name, versions, `Too::Old` or
`Too::New` and when. `admit` says which; the captain remembers a sailor
refused for its version in the crew, by name, the latest try only, for
`REMEMBER_REFUSED` (ten minutes), and only under a proper name and
software version. `Crew::watches` gives `telemetry::Sailor` with the
versions. harbour shows `0.1.0, protocol 1` per sailor on `/stats` and
in the office's live page, and on `/stats` a section "Refused", only
when there are any, with what the operator can do: update the sailor,
or wait for the captain's update. Leaving out the record in the captain
turns its test red. The crew VM test finds both sailors with their
versions on `/stats`.

## 6. Docs and release notes

Status: done

Goal: the docs say what ADR 39 decides.

- `docs/release.md`: captain, helm and harbour of a release go
  together; sailors of other releases keep working; raising
  `MIN_PROTOCOL` is a line under `Removed`.
- The changelog: sailors keep going on their own, harbour shows their
  versions.

Built: `docs/release.md` says which parts go together, that a new
protocol version breaks no sailor and raising `MIN_PROTOCOL` does, and
how sailors follow an update: by themselves, the captain first. The
changelog's first release lists sailors that keep going, the modules'
restarts, the captain speaking older protocols and harbour showing the
versions; the archive's line names the README's section.

## 7. The last release's sailor against the current captain

Status: moved to the backlog

Goal: an old sailor binary, not only old bytes, works with the new
captain.

- Only once a release exists: a flake check fetches the sailor from the
  last release's archive, pinned by its hash, and runs it in a VM with
  the current harbour, captain and drydock, like the crew test.
- `docs/release.md`: after each release, the pin moves to it.
- Until 0.1.0 exists, this part waits; the plan may be completed
  without it, with the part moved to the backlog.

Moved to the [backlog](backlog.md) (2026-12-17), as no release exists
yet.
