# 42. Local development through a dev route on harbour

Date: 2026-12-18

## Status

Accepted

Adds a way beside [ADR 32](0032-the-installations-settings-kept-in-harbour.md)
(with harbour, harbour's word counts alone) and
[ADR 28](0028-harbour-as-the-administration.md) /
[ADR 31](0031-gangway-in-the-captain-known-to-harbour-by-its-key.md)
(an admin enters each captain's key), which hold for installations as
before. Builds on [ADR 18](0018-controllers-over-webrtc-through-harbour-and-gangway.md)
(phones over WebRTC through harbour), [ADR 13](0013-games-in-luau-in-a-sandboxed-game-host.md)
(the helm) and drydock, the development display (plan
[0001](../development/0001-dev-display-completed.md)).
Amends [ADR 38](0038-releases-versions-binaries-changelog-and-nixos.md)
(releases for Linux only).

## Context

Writing a game is slow today. Without phones, a game runs from a
directory: drydock, a captain with `--game`, a sailor, input typed into
the captain's port. With phones, everything has to go through harbour:
a page over HTTPS, needed for the motion sensor and the wake lock
(ADR 18), so the game has to be pushed to GitHub, entered in harbour's
office or brought from the phone, and the captain registered with its
key. Every change means a push. Starting the parts by hand is fiddly,
and only possible on Linux.

A game author wants one command on their own machine, Linux, macOS or
Windows: a display with fog, a captain running the game from their
directory, a crew, and a URL with a QR code to play it from their phone
in the same network, tilt included.

The phone needs a page over HTTPS with a certificate it trusts. A local
server cannot have one without installing a CA on the phone or a domain
of one's own per developer, and many routers drop names that point to
LAN addresses. Our harbour on the internet has one. It only passes the
offer and the answer; the channels then run directly between phone and
captain in the LAN (ADR 18), so it carries no game traffic.

## Decision

- **A dev route on harbour.** A captain in dev mode opens a route on a
  public harbour, `/dev/TOKEN` with `TOKEN` random, which serves the
  phones' page as `/d/DISPLAY` does and passes offers and answers between
  phones and that captain. It is not a display, an installation or a
  game in harbour's database: harbour keeps it in memory only, and it is
  gone once its captain has not asked for offers for a minute, or when
  harbour restarts. The captain opens it without an account; it gets the
  token for the phones and a secret of its own for its requests.
- **An admin allows dev routes**, for the whole harbour, in the office;
  off by default. While off, harbour opens none; switched off, it closes
  those open. Limits keep it from being an open relay: few routes per
  address and in all, few phones and offers per route, the sizes of
  ADR 18's offers, and the lifetime above.
- **The page knows it is on a dev route**: it says so, and shows a
  button that restarts the game running from its files as they are now.
  Everything else is as on a display: lobby, settings, controller,
  telemetry.
- **The captain's dev mode** runs games from directories, with a dev
  route instead of an installation: its games and figurehead from
  `--game` and `--figurehead`, its display from `--display`, its sailors
  over the loopback address without TLS, as without harbour. It reads a
  game's directory anew each time a lobby opens or the button restarts
  it. ADR 32 holds for captains of installations; a captain in dev mode
  is none.
- **A launcher**, `shipyard`, starts it all with one command, as child
  processes of the binaries that exist: drydock with fog, the captain in
  dev mode with the game directories given, and two sailors. It finds
  the machine's LAN address for the phones, opens the dev route on the
  harbour given (ours by default), prints its URL and a QR code
  (`qrcodegen`), and stops everything on Ctrl+C. It is not for running
  installations, and keeps nothing between runs.
- **Releases for macOS and Windows**, beside Linux: an archive each with
  shipyard, drydock with its window, captain, helm, sailor and spyglass,
  the shipped games and the changelog. harbour stays on Linux. Built in
  the same release workflow, on runners of each platform where cross
  compiling does not reach.

## Consequences

- A game author plays their game on their phone seconds after saving
  it, on Linux, macOS or Windows, without GitHub, an account or an
  admin, as long as an admin has allowed dev routes on the harbour they
  use.
- Our harbour gains a path anyone can use while it is allowed. It carries
  only offers and answers, limited in number, size and time; the
  switch in the office turns it off.
- A phone opening a dev route's URL learns the developer's LAN address
  from the answer; from outside their network it cannot reach it.
- Development needs the internet for the page and the signalling; the
  game traffic stays in the LAN.
- The code runs on three platforms: what is Unix only (file modes of the
  captain's key) needs a way for the others, drydock's window a backend
  for each, and the C parts (Luau, AWS-LC) their compilers there. CI
  builds and tests on all three.
- Binaries for macOS and Windows are not signed for now: macOS
  quarantines them and Windows warns before the first start; the README
  says how to get past that.
- A captain has two ways to run, an installation's and dev mode, and
  tests cover both.
