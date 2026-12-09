# 32. The installation's settings kept in harbour

Date: 2026-12-09

## Status

Accepted

Supersedes, of [ADR 18](0018-controllers-over-webrtc-through-harbour-and-gangway.md),
the captain's configuration as the one list of displays; of
[ADR 21](0021-sailor-statistics-self-reported-summed-by-the-captain.md),
the totals kept by the captain in a file; of
[ADR 30](0030-games-on-offer-kept-in-harbour.md), the captain's own game
directories next to harbour's list; of
[ADR 29](0029-sailors-find-the-captain-through-harbour.md), the one
address for sailors and phones alike. Their other decisions stand.

## Context

harbour is the administration
([ADR 28](0028-harbour-as-the-administration.md)), and since
[ADR 31](0031-gangway-in-the-captain-known-to-harbour-by-its-key.md) the
captain logs in to it with its own key. The games on offer are kept
there already (ADR 30). The rest of what an installation is still lives
in the captain's options and its TOML file: the displays, the game shown
while nothing is played (the figurehead), the file with the sailors'
totals, the tick rate. Changing any of it means a shell on the captain's
computer and a restart; the totals are lost with that computer.

The displays are in harbour already in part: the captain tells it their
names when it docks, harbour keeps them unique across installations and
refuses a name another installation has, and the phones find a display
by its name.

## Decision

- **Admins keep the displays in harbour**, per installation: a name and
  a Pixelflut address, `HOST:PORT`. The host is an IP address or a name
  that only means something in the captain's network; harbour checks the
  form and the name's uniqueness when a display is entered, and resolves
  nothing. Renaming a display breaks its QR code (`/d/NAME`); the office
  says so before it does.
- **The captain gets the displays from harbour** after it logs in. The
  answer to the dock's long poll carries a version of the list, and the
  captain fetches the list anew when the version changes. It resolves a
  display's host itself, with the system's resolver, each time it
  connects to the display, and hands the sailors the address it resolved,
  so that the crew draws where the captain looked. A game running on a
  display that is removed or moved plays to its end; the change counts
  from the next game on. The dock no longer sends display names.
- **harbour keeps the sailors' totals**, per installation and sailor
  name, in its database. The captain reports, every few seconds, the
  totals since its own start together with an id of that run; harbour
  adds what grew since the last report of the same run. A report that is
  repeated or lost costs nothing but its own few seconds, and a restarted
  captain starts a new run.
- **The figurehead** is an entry of harbour's games (ADR 30) that an
  admin marks as such, one per installation.
- **The tick rate belongs to the game**: its manifest says it, within
  fixed bounds, and a game that says nothing gets 30 ticks a second. The
  captain plays each game, the figurehead too, at its own rate.
- **With harbour, harbour's word counts alone.** Displays, games and the
  figurehead come only from harbour, and the captain keeps no totals of
  its own.
- **What stays in the captain** is what belongs to its computer: the URL
  of harbour, the key file, where sailors log in (`--listen`), its
  addresses in the LAN, the input port for development and the path of
  the helm. The TOML file, `--stats` and `--tick-rate` go.
- **The captain announces two addresses**, both optional:
  - `--announce HOST:PORT`, where sailors reach it, which harbour hands
    out at `/api/crew/INSTALLATION`; without it, the address of the
    captain's route to harbour (a UDP socket connected to harbour, which
    sends nothing) with the port of `--listen`;
  - `--announce-phones IP`, the address the phones send to, given as
    the host candidate in the WebRTC answer; without it, the host of
    `--announce` as given or found. It replaces gangway's `--ip`.

  Two addresses let phones in the WLAN and sailors in the wired LAN
  reach the captain through different interfaces.
- **IPv6 works everywhere an address goes**, and is the expected case at
  events: `--listen`, both announced addresses and the displays'
  addresses take IPv6 (`[fd00::5]:1339`), and harbour checks and hands
  them out in that form. The route to harbour is looked for over IPv6
  first, then IPv4. A link-local address (`fe80::/10`) is refused, as
  it means nothing without its interface. When a display's host
  resolves to several addresses, the captain uses the first it can
  connect to. The captain checks its addresses as it checks the display
  list and announces anew when they change, so a rotating temporary
  IPv6 address is followed; `--announce` pins a stable one.
- **Without harbour, for development**, `--display`, `--game` and
  `--figurehead` stay, as `--captain` stays for the sailor; the totals
  are then kept only while the captain runs.

## Consequences

- An installation is set up and changed in a browser: displays,
  games and figurehead, without a shell on the captain's computer and
  without a restart. At the event the captain runs as
  `captain --harbour URL`.
- The totals outlast the captain's computer, and harbour shows them from
  its own database; the captain writes no file but its key.
- A name in a display's address has to resolve on the captain's computer;
  the sailors get an IP address and need not resolve it.
- An event network with IPv6 only works without any setting, as long as
  harbour is reachable over IPv6; otherwise the captain's route to
  harbour is IPv4, and `--announce` gives the IPv6 address for the LAN.
- Sailors and phones that reach the captain over IPv6 need IPv6
  themselves; the str0m in the captain has to give IPv6 host candidates,
  which part of the work is to test.
- An admin can make the captain connect to any address in its network.
  It sends Pixelflut there and asks for the size, nothing more; admins
  are trusted with the installation anyway.
- The captain cannot play without harbour except in development, as it
  could not before without the phones.
- Games gain a field in their manifest ([interface](../games/interface.md));
  the protocol between harbour and the installation gains the display
  list, its version and the run's id in the statistics
  ([protocol](../protocol.md)).
