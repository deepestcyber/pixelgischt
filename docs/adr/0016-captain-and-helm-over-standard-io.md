# 16. Captain and helm talk over standard input and output

Date: 2026-12-06

## Status

Accepted

## Context

[ADR 13](0013-games-in-luau-in-a-sandboxed-game-host.md) puts the game into a
game host, the **helm**, a process of its own next to the captain. The two
need a link: the captain starts the game, hands it time and input each tick,
and takes its changes; it must notice a helm that fails, hangs or ends, and
end it.

The options:

- TCP or a Unix socket: a port or path to agree on, and a helm that could be
  reached by others.
- Standard input and output of the child process: private to the two,
  nothing to configure, and the end of the process closes the link.

What the helm hands back could be the game's changes in a form of its own,
or orders of the sailors' protocol ([protocol.md](../protocol.md)) right
away.

## Decision

- The captain starts the helm as a child process, `helm GAME-DIRECTORY`, and
  talks to it over its standard input and output. Standard error stays the
  captain's, for the game's `print` and the helm's messages.
- Messages are frames as in the sailors' protocol
  ([ADR 9](0009-binary-protocol-with-postcard.md)): a length, then postcard.
  The captain sends `Command`, the helm answers `Answer`
  (`pixelgischt::game`):
  - `Start { width, height, t }`, answered by `Ready { name, orders }` or
    `Failed { reason }`.
  - `Tick { n, t, input }`, answered by `Orders { n, orders }` or
    `Failed { reason }`.
- The helm answers with orders of the sailors' protocol, images first: the
  captain passes them on and keeps a chart of them for sailors that log in
  later, without knowing the game.
- One command, one answer. The captain waits a bounded time for each (5
  seconds for `Start`, 1 second for a tick); a late or missing answer ends
  the game as a failure does.
- A game that is over is cleared with the order `Clear`, the last variant of
  `Order`, added without a new protocol version: the sailors forget every
  sprite and image, as on the loss of the captain.

## Consequences

- The helm needs no address, and nothing but the captain can reach it.
- The captain stays small: no Luau, no game state beyond the chart.
- Ticks come at the captain's pace and wait for the answer: a slow game slows
  its own ticks, never the sailors. Ticks missed are not caught up.
- Tests run the helm's loop in a thread over pipes instead of a process.
- A second runtime (WebAssembly, ADR 13) can be a second helm with the same
  link.
