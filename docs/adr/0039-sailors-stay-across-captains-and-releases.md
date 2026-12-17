# 39. Sailors stay across captains and releases

Date: 2026-12-17

## Status

Proposed

Amends [ADR 38](0038-releases-versions-binaries-changelog-and-nixos.md)
(the parts of one release work together) and
[ADR 9](0009-binary-protocol-with-postcard.md) (the protocol). Builds on
[ADR 29](0029-sailors-find-the-captain-through-harbour.md) (sailors find
the captain through harbour) and
[ADR 21](0021-sailor-statistics-self-reported-summed-by-the-captain.md)
(the sailors' statistics).

## Context

Every sailor someone brings to an event is worth a lot: it is the crew's
bandwidth, and its operator may set it up once and walk away. The
software is young, so during an event we may release a new version, or
at least restart the captain. We cannot count on operators setting up
their sailors again, or even restarting them.

Today a sailor logs in again after the captain went, for as long as it
takes, and asks harbour each time where the captain is. But:

- a panic in any of its threads ends the process, and so does an error
  while it starts or stops its connections to the display;
- the captain takes only sailors of its own protocol version, and
  postcard does not describe itself: an older sailor cannot read an order
  it does not know, drops the connection, logs in again and is dropped
  again, without end;
- ADR 38 says the parts of one release work together, and nothing about
  parts of different releases;
- nobody can see which version a sailor runs.

There are no installations yet, so the protocol's first version can
still be shaped for what follows without keeping anything older.

## Decision

- **A sailor, once started, keeps going.** It catches every panic of its
  own code, in every thread, logs it and starts over what panicked: a
  connection to the display, the stay with the captain, the mover. No
  error ends it after it started; what fails is tried again, the captain
  and harbour without limit in time, waiting longer each time up to a
  minute, with a little chance in it so sailors do not all come at once.
  What no program can catch in itself, such as running out of memory,
  is for whatever started it: the NixOS module restarts it always, and
  the archive's README says how to do the same without NixOS.
- **Compatibility is the captain's work.** A sailor speaks one protocol
  version, its own, and stays simple. The captain speaks every version
  from its minimum to its newest: it is the part we run at an event and
  can update. `Hello` stays the first message for all time, in the form
  version 1 gives it: the sailor's protocol version, its seed, its name
  and its software version. The captain then speaks that version with
  it. A sailor older than the captain's minimum or newer than its newest
  gets `Refused` with a reason saying so, and tries again later, so a
  newer sailor logs in once the captain is updated.
- **A new version only adds.** Messages, their variants and their fields
  stay as they are once a version that has them is released. A new
  version adds variants at the end; a change to one is a new variant.
  The captain sends each sailor only what its version has, and does
  without what an older sailor cannot do, as far as the game allows.
- **The minimum moves only on purpose**: raising it is a line in the
  changelog, under `Removed`, naming the releases whose sailors it
  leaves behind.
- **harbour shows each sailor's versions**, software and protocol, on
  its public statistics page and in the office, the captain passing them
  on with the sailors' numbers. A sailor the captain refused for its
  version is shown as too old (or too new) for a while, so its operator
  sees why it does not draw.
- **ADR 38 changes in one point**: captain, helm and harbour of one
  release belong together; sailors of other releases work with them, as
  far as their protocol versions meet.

## Consequences

- A captain can be restarted or replaced by a newer release in the
  middle of an event, and the sailors come back by themselves.
- The captain keeps code for older protocol versions until the minimum
  moves past them; the sailor keeps none. Each version's bytes are fixed in tests,
  so a change that breaks one shows at once; once a release exists, a
  test runs the sailor of the last release against the current captain.
- Every change to the protocol has to be thought of as an addition, and
  a feature for new sailors needs a way to do without it for old ones.
- A sailor running for hours against a missing harbour asks it about
  once a minute.
- A sailor newer than the captain does not draw until the captain is
  updated; at an event the captain is updated first.
- Version 1 changes once more before the first release: `Hello` carries
  the software version.
