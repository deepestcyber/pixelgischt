# 25. Waiting for a seat in a running game

Date: 2026-12-08

## Status

Accepted

## Context

[ADR 20](0020-games-started-by-players-at-the-display.md) lets players
join a running game late, if its manifest allows it, while it has free
seats. A full game turns everyone else away; they can only queue a lobby
for the next game, which comes when this one ends.

Some games never end by themselves. Pixel Pirates, redesigned for plan
0005 part 6, is such a game: up to 8 ships sail and fight, players come
and go, kills are counted per ship, and nobody wins. Such a game needs a
way for a player at the display to get the next free seat, and a way for
the game to give a seat up: a ship that sinks should make room for
someone waiting rather than respawn at once.

## Decision

- **A waiting list per running game.** A player at the game's display
  who asks to join a running game that takes late players, but is full,
  waits for a seat instead of being turned away. The waiting list is in
  the state of play every phone sees; a waiting player can leave it, and
  counts as placed, like a seated or queued player. When a seat frees,
  the first one waiting takes it, and the game gets the join event. At
  most 16 players wait.
- **The game knows how many wait.** `pg.waiting()` gives the number, so
  that a game can decide whether to keep a player or let them go.
- **The game can let a player go.** `pg.player(n):leave()` frees the
  player's seat. The captain handles it as if the player had left: the
  game gets the leave event on the next tick, and the first one waiting
  takes the seat. The player can join or wait again like anyone else.
- When the game ends, the waiting list ends with it. Its players are
  invited to the rematch with the last game's players.

## Consequences

- Games without an end, such as the redesigned Pixel Pirates, can run as
  long as people play, and newcomers get their turn without ending the
  game for everyone.
- The rules of who keeps a seat stay in the game: the captain only frees
  seats and fills them in order. A game that never lets anyone go keeps
  its players until they leave or stop playing (ADR 20's 60 seconds).
- Tick and answer between captain and helm carry the number waiting and
  the players let go; the state of play carries the waiting list.
- A player let go may wait again at once and so stand behind everyone
  already waiting, which is fair to those who waited.
