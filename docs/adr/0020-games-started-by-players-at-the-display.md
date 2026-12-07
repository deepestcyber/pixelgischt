# 20. Games started by players at the display

Date: 2026-12-07

## Status

Accepted

## Context

A display runs one game at a time. Players come by, scan the QR code and
want to play; nobody runs the display for them. Without rules, anyone could
end a game others are playing, and one player could hold a display forever.
The concept already says that inactive players get kicked and waiting
players get their turn, later.

Phones reach the captain only from the display's network
([ADR 18](0018-controllers-over-webrtc-through-harbour-and-gangway.md)), so
whoever acts is standing near the display.

## Decision

The captain keeps the state of its display and decides; gangway passes the
players' requests and the state over the reliable channel.

- **Free**: no game is played. The display runs an idle game from the
  captain's configuration that advertises the display and how to join (its
  details come later). Phones show the games on offer with their number of
  players, and can open one.
- **Lobby**: whoever opens a game has chosen it and takes seat 1. Others
  join until it is full. Once the game's minimum is seated, the opener can
  start it; a full lobby starts by itself, so a game for one starts at
  once. A lobby that does not start within 2 minutes lapses.
- **Running**: phones without a seat see the game and its free seats, and
  can queue. Players join a running game only if its manifest allows late
  joining.
- **Over**: the game ends itself (`pg.over`) and every phone shows the
  result. Then the queue comes first: queued players get the seats of the
  next lobby before the last game's players; for 30 seconds, seats left
  over are offered to the last players as a rematch. Then the display is
  free again.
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

- Anyone at the display can start a game when it is free, and nobody can
  take it away from those playing.
- Waiting players get their turn; a group that keeps playing yields to the
  queue.
- The game interface grows: join and leave events, `pg.over`, the number of
  players in the manifest.
- Games from GitHub ([ADR 14](0014-games-loaded-from-github-by-anyone.md))
  join the list on offer later; at first the list comes from the captain's
  configuration.
