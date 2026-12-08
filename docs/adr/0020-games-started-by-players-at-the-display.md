# 20. Games started by players at the display

Date: 2026-12-07

## Status

Accepted

## Context

An installation runs one game at a time, on one of its displays, with
all its sailors
([ADR 18](0018-controllers-over-webrtc-through-harbour-and-gangway.md)).
Players come by, scan the QR code of a display and want to play there;
nobody runs the installation for them. Without rules, anyone could end a
game others are playing, and one player could hold the crew forever.
The concept already says that inactive players get kicked and waiting
players get their turn, later.

Phones reach the captain only from the installation's network, so
whoever acts is standing near one of its displays.

## Decision

The captain keeps the state of its installation and decides; gangway
passes the players' requests and the state over the reliable channel. The
crew plays on the **active** display; a phone belongs to the display whose
QR code opened it.

- **Free**: no game is played. The active display runs the **figurehead**,
  a game from the captain's configuration that shows the display and how to
  join (its details come later). Phones show the games on offer with their
  number of players, and can open one. Opening a game from another display
  makes that display the active one.
- **Lobby**: whoever opens a game has chosen it and takes seat 1. Others
  join until it is full. Once the game's minimum is seated, the opener can
  start it; a full lobby starts by itself, so a game for one starts at
  once. A lobby that does not start within 2 minutes lapses.
- **Running**: phones without a seat see the game, the display it is
  played on and its free seats, and can queue, for their own display.
  Players join a running game only from its display, and only if its
  manifest allows late joining.
- **Over**: the game ends itself (`pg.over`) and every phone shows the
  result. Then the queue comes first: the next lobby is on the display of
  the first player in the queue, and the players queued for that display
  get its seats before the last game's players; the others stay queued.
  If the next lobby is on the last game's display, seats left over are
  offered to the last players as a rematch for 30 seconds. With nobody
  queued, the last players are offered the same game again, on the same
  display, for 30 seconds; when none of them takes it, the installation
  is free again.
- The active display changes only between games, never during one. The
  captain tells the sailors the new display's address and size; they leave
  the old display and draw on the new one. A game learns the display's
  size at its start.
- A player can leave at any time; the game learns it as an event and the
  seat is free. A game ends when all players have left, or when none of
  them has given input for 60 seconds.
- Spectators cannot end or change a running game. The operator can, with a
  token from the captain's configuration.
- The manifest gives the number of players (minimum and maximum) and
  whether late joining is allowed. The game gets events when players join
  and leave, and ends itself with `pg.over`.
- Times are constants, to be tuned once people play.

## Consequences

- Anyone at a display can start a game when the installation is free, and
  nobody can take it away from those playing.
- No sailor stays behind on an empty display, and every game gets the whole
  crew. Displays without a game get nothing; the figurehead is only on the
  active display.
- Waiting players get their turn; a group that keeps playing yields to the
  queue. The queue is shared: players at one display may wait for a game at
  another to end.
- The protocol between captain and sailors gains a message to change the
  display; sailors that log in later get the active display in `Welcome`.
- The game interface grows: join and leave events, `pg.over`, the number of
  players in the manifest.
- Games from GitHub ([ADR 14](0014-games-loaded-from-github-by-anyone.md))
  join the list on offer later; at first the list comes from the captain's
  configuration.
