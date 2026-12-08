# 24. Player names and the operator's token

Date: 2026-12-08

## Status

Accepted

## Context

[ADR 20](0020-games-started-by-players-at-the-display.md) lets players
gather in lobbies, play, and see who played and how it ended. Players so
far are numbers that gangway hands out by the ticket each page keeps
(plan 0005 part 3): "Player 7" in a lobby tells nobody who is meant.
There are no accounts, and none are wanted: people walk by, scan a code
and play.

ADR 20 also gives the operator a token from the captain's configuration
to end or change a running game. Phones reach the captain only from the
installation's network, through a page that harbour serves from the
internet. The token must reach the captain without passing harbour.

## Decision

- **Names chosen freely.** The page asks for a short name and keeps it in
  the browser next to the ticket, with a random suggestion to start with.
  It sends the name with its hello and again when the player changes it.
  gangway makes it fit to show: no control characters, no spaces at the
  ends, at most 16 characters; nothing left becomes `Player N`. The captain
  shows names to every phone of the installation and gives them to the
  game (`pg.players()`, `join`). Names are not unique and not checked
  against anything; the number stays what tells players apart.
- **The operator's token in the URL fragment.** The operator opens the
  display's page with `#operator=TOKEN`. The fragment never leaves the
  browser for harbour; the page sends the token to gangway over the data
  channel, gangway passes it to the captain, which compares it with the
  token of its configuration. A phone with the right token may end or
  change a running game. Built in plan 0005 part 4b.

## Consequences

- Lobbies, running games and outcomes show names people recognise.
- A name can be rude or pretend to be someone else's; the display does not
  show names yet, and the phones of the installation are the only
  audience. If that changes, a filter or the operator's token can end a
  game; names are not stored beyond the browser and the captain's memory.
- The page's link, as a QR code, carries no secret; the operator's token
  stays in a link the operator keeps, and in nothing harbour logs.
