# 29. Sailors find the captain through harbour

Date: 2026-12-09

## Status

Accepted

Superseded in part by
[ADR 31](0031-gangway-in-the-captain-known-to-harbour-by-its-key.md):
sailors pin the captain's key in place of its certificate's fingerprint, and
harbour knows the key.

Superseded in part by
[ADR 32](0032-the-installations-settings-kept-in-harbour.md):
the captain announces one address for sailors and one for phones.

## Context

A sailor logs in to the captain at an address it is given,
`--captain HOST:PORT`. At an event the captain gets its LAN address only
when its computer joins the event's network, and every volunteer running a
sailor has to learn it and type it in; when the address changes, every
sailor has to be started anew. The connection is plain TCP: anyone in the
network can pose as the captain, or read and change what it tells the
sailors.

harbour has a fixed URL with a public certificate, and the installation is
in touch with it while it plays
([ADR 18](0018-controllers-over-webrtc-through-harbour-and-gangway.md));
it now holds the installations
([ADR 28](0028-harbour-as-the-administration.md)). Without harbour there
is no game anyway, as the phones need it.

The traffic between captain and sailors is bulk traffic and stays in the
wired LAN ([ADR 6](0006-wired-lan-for-bulk-traffic.md)); it cannot go
through harbour.

## Decision

- **harbour tells where the captain is, nothing more.** The installation
  tells harbour, with its token, the captain's address for sailors in the
  LAN and the fingerprint of the captain's certificate, when it docks and
  when either changes. A sailor fetches them over HTTPS from a fixed URL of
  harbour for its installation, `/api/crew/INSTALLATION`. The traffic
  between captain and sailors goes directly in the LAN, as before.
- **A sailor is given that URL instead of an address**: `--harbour URL`.
  It asks harbour where the captain is, connects, and asks again whenever
  it loses the connection or cannot reach the captain, so it follows the
  captain to a new address by itself. `--captain HOST:PORT` stays, for
  development and for a sailor whose network cannot reach harbour.
- **The connection between captain and sailor is TLS.** The captain makes
  a certificate of its own at its first start and keeps it; the sailor
  takes the captain's certificate only if its fingerprint is the one
  harbour gave. The trust comes from harbour's public certificate; no
  certificate authority for the LAN is needed. With `--captain`, a sailor
  is given the fingerprint too, or connects without TLS for development.
  The messages over the connection stay as they are
  ([protocol](../protocol.md)).
- **The captain's address in the LAN** is given to the captain once
  (`--announce HOST:PORT`), or found from the address of its route to
  harbour; gangway's address for the phones comes from the same place, in
  place of its `--ip`.
- **Anyone may ask where the captain is.** Sailors are run by volunteers;
  the address is a private address in the event's network, and the
  fingerprint is no secret. Who may log in as a sailor is the captain's
  decision, as today.

## Consequences

- A sailor needs one fixed URL, the same at every event; nobody has to
  pass an address around, and sailors find the captain again after it
  moves.
- Sailors know they talk to their captain, and the network cannot read or
  change the orders. TLS costs some CPU on the captain, small next to what
  the sailors send to the display.
- harbour carries no game traffic; when the internet goes during a game,
  the connections in the LAN stand, and only a sailor that reconnects
  needs harbour.
- New dependencies, each to be agreed before it is added: rustls for the
  TLS between captain and sailor, a crate to make the captain's certificate
  (such as rcgen), and an HTTPS client in the sailor (ureq, which gangway
  uses already).
- The protocol between harbour and the installation gains the captain's
  address and fingerprint; the protocol between captain and gangway gains
  the captain's address for sailors.
