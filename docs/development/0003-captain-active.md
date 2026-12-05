# Captain

Status: active

The captain is the central process: it knows the display, the sailors log in
to it, and the game runs on it. This plan builds the captain, the protocol
between captain and sailors, and what the sailor needs to follow it, until the
two [pioneer games](../games/pioneers.md) run on drydock. Players'
controllers on smartphones are a later plan; here input comes from a
development stand-in.

Background in [concept.md](../concept.md) (Distributed architecture; Games;
Erasing) and in the [pioneer games](../games/pioneers.md), whose last section
lists the requirements this plan meets. Names follow
[ADR 3](../adr/0003-names-pixelgischt-and-ship-terminology.md); nothing reads
from the display ([ADR 5](../adr/0005-no-back-channel-from-the-display.md));
captain and sailors talk over wired LAN
([ADR 6](../adr/0006-wired-lan-for-bulk-traffic.md)). The sailor is
[plan 0002](0002-sailor-completed.md); the development display is drydock,
[plan 0001](0001-dev-display-completed.md).

Status values: `open`, `in progress`, `done`.

| # | Part | Status |
| --- | --- | --- |
| 1 | Tracer: a captain makes one sailor draw one sprite | done |
| 2 | Protocol: the full set of messages, format decided in an ADR | open |
| 3 | Common clock: sailors keep the captain's time | open |
| 4 | Sailor follows the captain: velocities, animations, layers, POIs | open |
| 5 | Game host: tick loop, game interface, development input | open |
| 6 | Pioneer game Labyrinth on drydock | open |
| 7 | Several sailors: logging in and out, spreading the sprites | open |
| 8 | Pioneer game Duel on drydock | open |
| 9 | Measurements: latency, messages, load, visibility | open |

## 1. Tracer

Status: done

Goal: the thinnest path through captain, sailor and display, end to end, to
build the rest on.

- The captain asks the display for its size (`SIZE`) and listens for
  sailors.
- A sailor started with `--captain HOST:PORT` logs in and learns from the
  captain where the display is and how big it is.
- The captain sends one sprite and one instance of it; the sailor draws it
  through its battery. A second message moves it, the wake clears the old
  place.
- The simplest protocol that does this; part 2 replaces it.
- The sailor's standalone mode (`--sprite`, `--display`) stays for testing.

Done:

- `pixelgischt::orders`: the tracer's protocol, one text line per order.
  The sailor sends `HELLO sailor`; the captain answers `DISPLAY address
  width height`, then sends `SPRITE id width height pixels` (8 hex digits
  per pixel, `rrggbbaa`), `PLACE instance sprite x y`, `REMOVE instance` and
  `PUBLISH`, which ends a batch. Part 2 replaces it.
- `display` (connecting, asking for `SIZE`) moved from the sailor into the
  library, as the captain needs it too.
- The captain is a library and a binary: it asks the display for its size,
  retrying until it answers, listens for sailors (`--listen`, default port
  1339), and gives each one a built-in test pattern that moves back and
  forth across the middle of the display (`--speed`). That avoids loading
  images in the captain before the protocol is settled.
- The sailor follows the captain with `--captain HOST:PORT` (excluding
  `--sprite`, `--display` and `--velocity`): it logs in, starts its
  connections with an empty fleet, carries out orders through its battery
  (`Battery::add` for new instances) and ends when the captain closes the
  connection. Slots of removed instances are kept; part 4 revisits that.
- An end-to-end test runs drydock, captain and sailor in one process: the
  sprite shows where it starts, its wake clears that place once it moves
  on, and the display gets only valid lines. Run by hand on drydock, the
  sprite crosses the display without a trail.

## 2. Protocol

Status: open

Goal: all messages the pioneer games need, in a format fit for many small
instances per tick.

- Messages, from the requirements in the pioneer games: logging in, display
  address and size, sprites with frames (once, by id), background, creating
  an instance (sprite, frame, layer, position, velocity from a time),
  changing its velocity or frame, playing an animation, removing it, points
  of interest, end of a tick's batch, clock exchange.
- Format and framing decided in an ADR, written as `Proposed`: text or
  binary, hand-written or with a crate (asked before adding one).
- Both ends tested against each other: every message, malformed input, a
  connection lost mid-message.

## 3. Common clock

Status: open

Goal: velocities and animations come out the same on every sailor as on the
captain, so the captain's hit detection sees what the display shows.

- The captain's clock is the reference; each sailor estimates its offset by
  exchanging timestamps, and keeps doing so.
- How exact it has to be follows from the games: a projectile at 500 px/s
  moves a pixel in 2 ms.
- Measured on loopback and on a LAN.

## 4. Sailor follows the captain

Status: open

Goal: the sailor does on its own what the captain asks for once, so the
captain sends changes only.

- Instances move by their velocity, positions worked out from the common
  clock every frame; the test movement of plan 0002 gives way to this.
- Animations step through their frames on their own and remove themselves at
  the end.
- Layers: a background below the sprites. Every sailor holds the background;
  wakes take its colours instead of black.
- Points of interest set by command, changing every tick. A moving point
  leaves no wake.
- The background is rendered only within the reach of the points of
  interest, not all of its pixels.
- A batch is applied whole, then published once.

## 5. Game host

Status: open

Goal: the captain runs a game at a fixed tick rate and turns what it does
into batches for the sailors.

- A game interface: the game gets the display size and the players' input
  each tick and answers with what changed (sprites, instances, velocities,
  points of interest).
- Pioneer games are written in Rust against this interface; other languages
  come later, through the same interface.
- Development input until there are controllers: to be decided (see open
  questions).

## 6. Labyrinth

Status: open

Goal: the first pioneer game playable on drydock with fog.

- Maze generated at random, start at a random point, exit at a random place
  on the edge; the figure moves freely and stops at walls.
- One sprite for the figure, the maze as background, a point of interest on
  the figure.
- What it shows about the engine goes back into the pioneer games document.

## 7. Several sailors

Status: open

Goal: the crew shares the work.

- Sailors log in and out at any time; the captain notices a sailor that is
  gone.
- Instances are spread over the sailors by their number of pixels; the
  background goes to every sailor.
- A lost sailor's instances move to the others.

## 8. Duel

Status: open

Goal: the second pioneer game: many short-lived instances, animations, two
players.

- Two figures, projectiles in any direction, explosions on hits; the field
  is empty; no points of interest.
- Projectiles as instances with a velocity, created and removed often;
  explosions as animations played by the sailors.

## 9. Measurements

Status: open

Goal: numbers for what the design costs, recorded in this plan.

- Latency from a game's change to the display.
- Messages and bytes per tick between captain and sailors, in the Duel with
  many projectiles.
- Render load on the sailors, and visibility in fog as in plan 0002.

## Decided

- **Velocities, not positions per tick.** The captain says where an instance
  starts, when, and how fast it moves; sailors work out the positions. Needs
  a common clock (part 3).
- **Background on every sailor**, so every sailor colours its wakes right.
- **Batches per tick**, applied whole and published once.
- **Display size from the display** (`SIZE`), handed to the game; background
  black unless a background sprite says otherwise.
- **Controllers later**: smartphones in the browser are their own plan.

## Open questions

- Protocol format and framing: for the ADR in part 2.
- Development input: a small text port on the captain for scripted players
  (also good for tests), a keyboard window, or both.
- How the sailor tells the captain what it can take, for spreading the
  instances (part 7): pixels per second measured, or only counts.
- Several games at once on one display, or one at a time.
