  # Captain

Status: completed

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
| 2 | Protocol: the full set of messages, format decided in an ADR | done |
| 3 | Common clock: sailors keep the captain's time | done |
| 4 | Sailor follows the captain: velocities, animations, layers | done |
| 5 | Game host: Luau sandbox, tick loop, game interface, development input | done |
| 6 | Pioneer game Pixel Pirates on drydock | done |
| 7 | Several sailors: logging in and out, spreading the sprites | done |
| 8 | World model, for the Labyrinth: designed, perhaps its own plan | done |
| 9 | Measurements: latency, messages, load, visibility | done |

## 1. Tracer

Status: done

Goal: the thinnest path through captain, sailor and display, end to end, to
build the rest on.

- The captain asks the display for its size (`SIZE`) and listens for
  sailors.
- A sailor started with `--captain HOST:PORT` logs in and learns from the
  captain where the display is and how big it is.
- The captain sends one image and one sprite showing it; the sailor draws it
  through its battery. A second message moves it, the wake clears the old
  place.
- The simplest protocol that does this; part 2 replaces it.
- The sailor's standalone mode (`--sprite`, `--display`) stays for testing.

Done:

- `pixelgischt::orders`: the tracer's protocol, one text line per order.
  The sailor sends `HELLO sailor`; the captain answers `DISPLAY address
  width height`, then sends `IMAGE id width height pixels` (8 hex digits
  per pixel, `rrggbbaa`), `PLACE sprite image x y`, `REMOVE sprite` and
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
  (`Battery::add` for new sprites) and ends when the captain closes the
  connection. Slots of removed sprites are kept; part 4 revisits that.
- An end-to-end test runs drydock, captain and sailor in one process: the
  sprite shows where it starts, its wake clears that place once it moves
  on, and the display gets only valid lines. Run by hand on drydock, the
  sprite crosses the display without a trail.

## 2. Protocol

Status: done

Goal: all messages the pioneer games need, in a format fit for many small
sprites per tick.

- Messages, from the requirements in the pioneer games: logging in, display
  address and size, images with frames (once, by id), creating a sprite
  (image, frame, layer, position, velocity from a time), changing its
  velocity or frame, playing an animation, removing it, end of a tick's
  batch, clock exchange.
- Sprite model only (see the [pioneer games](../games/pioneers.md)): no
  points of interest and no background until the world model is designed.
- Format and framing decided in an ADR, written as `Proposed`: text or
  binary, hand-written or with a crate (asked before adding one).
- Both ends tested against each other: every message, malformed input, a
  connection lost mid-message.

Done:

- [ADR 9](../adr/0009-binary-protocol-with-postcard.md): binary, serde with
  postcard, length-prefixed frames. Messages in
  [protocol.md](../protocol.md), version 1, in `pixelgischt::protocol`:
  `Report` (sailor to captain), `Order` (captain to sailor), `End`,
  `read_frame`, `write_frame`, and image frames to and from bytes. The
  tracer's line protocol is gone.
- Liveness: the sailor pings every second; either side counts the other
  gone after 3 seconds of silence. The sailor then logs in again.
- When the sailor loses the captain, it takes the captain's sprites off
  the display and forgets its images; the wake goes out before it logs in
  again. Its connections to the display stay while the next captain names
  the same display and size, and the next captain's sprites take the free
  battery slots. Seen on drydock: the display is clear while no captain
  runs, and a restarted captain's sprite is the only one.
- The sailor takes every order in. Placing, moving, changing frames,
  removing and ticks work; trajectories, layers, animations and expiry
  are checked for a known sprite but carried out only in part 4. Slots of
  removed sprites are reused.
- The tracer speaks version 1: refuses other versions, answers pings,
  notices a silent sailor.
- Tested: every message both ways, frames in a row, cut in header and
  body, over the size limit, unknown variants, left-over bytes, images that
  do not fit, unknown images, frames and sprites, a captain without pongs,
  a silent sailor, abandoning a captain's sprites; end to end on drydock as
  before.

- `spyglass` watches a connection: sailors log in at it
  (`--listen`, default port 1340) instead of at the captain
  (`--captain`), it passes every frame on unchanged and prints one line
  per message, with the time, the connection and the side. Image pixels
  are counted, not printed; a frame it cannot decode is passed on and
  reported. `pixelgischt::protocol` reads and writes frames undecoded for
  it (`read_raw`, `write_raw`, `decode`).
- Found with the spyglass: writing a frame as header and body in two
  writes, without `TCP_NODELAY`, held each pong back by 40 ms (Nagle's
  algorithm waiting for a delayed ACK). The spyglass now writes each frame
  at once with `TCP_NODELAY`. Captain and sailor write whole frames
  through buffers but do not set `TCP_NODELAY` either; part 3 checks that
  when it measures the round trip.

## 3. Common clock

Status: done

Goal: velocities and animations come out the same on every sailor as on the
captain, so the captain's hit detection sees what the display shows.

- The captain's clock is the reference; each sailor estimates its offset by
  exchanging timestamps, and keeps doing so.
- How exact it has to be follows from the games: a projectile at 500 px/s
  moves a pixel in 2 ms.
- Measured on loopback and on a LAN.
- `TCP_NODELAY` on the connection between captain and sailor, so pings
  and pongs are not held back (see part 2).

Done:

- `sailor::clock::Clock` takes every `Pong` as a sample: offset
  `time − (sent + received) / 2`, wrong by at most half the round trip.
  The estimate follows the sample with the shortest round trip among the
  last 8, so a slow answer does not move it and drift is followed as
  samples leave the window. Before the first `Pong` there is no captain's
  time.
- The sailor pings 5 times, 50 ms apart, right after logging in, then
  once a second; it prints its estimate after that burst and about once a
  minute. A pong for a ping not sent yet ends the connection.
- Captain and sailor set `TCP_NODELAY`.
- Measured on loopback, captain and sailor in one process, where the true
  offset is known (test `captain/tests/clock.rs`, release build): round
  trip 150 to 260 µs, error of the estimate 7 to 46 µs. A projectile at
  500 px/s moves a pixel in 2 ms, so the clock is some 40 times finer than
  needed. Between processes on drydock the round trip is about 200 µs as
  well.
- Measuring on a LAN moved to part 9.
- Left for part 4: when the best sample leaves the window, the estimate
  may step by up to half a round trip, also backwards. At these sizes that
  is far below a pixel; part 4 sees whether positions need a clock that
  never runs back.

## 4. Sailor follows the captain

Status: done

Goal: the sailor does on its own what the captain asks for once, so the
captain sends changes only.

- Sprites move by their velocity, positions worked out from the common
  clock every frame; the test movement of plan 0002 gives way to this.
- Animations step through their frames on their own and remove themselves at
  the end.
- Layers: where a sailor draws overlapping sprites, the higher layer is
  seen.
- A batch is applied whole, then published once.

Done:

- `sailor::orders::Orders` keeps what the captain ordered: images, and
  sprites with trajectory, frame, animation and expiry. `step(now)` brings
  the battery in line for a time on the captain's clock: positions from
  the trajectories, frames from the animations, sprites gone by expiry or
  at the end of an animation removed. Battery slots are taken when a
  sprite is first drawn and freed when it goes.
- `obey` reads orders on a thread of its own. Batches are held back until
  their `Tick` and until the clock knows the captain's time, then carried
  out whole and published once; in between, the sprites are stepped every
  frame (`--frame-rate`, 60 by default) and published when something
  changed. The captain's time used never runs back, even when the estimate
  steps back (the question left from part 3). Silence is noticed on time,
  not only when an order comes.
- Orders for a sprite that went by itself a moment ago are ignored for 3
  seconds rather than errors: the captain may have sent them before it
  knew. Velocities and frame rates that are no numbers are errors, and so
  is an image replaced without the frame a sprite shows. In
  [protocol.md](../protocol.md).
- The tracer gives its sprite a velocity and sends a `Move` only where it
  turns. On drydock at 300 px/s across 1920 pixels: `Place` and one
  `Move` in 8 seconds, where it sent a `Move` per pixel before; the sprite
  crosses the display smoothly and without a trail.
- The standalone test movement (`--velocity`) stays for testing without a
  captain.

- Layers, by [ADR 12](../adr/0012-layers-by-leaving-out-covered-pixels.md):
  the output is interleaved, so no sprite is written last, and
  overlapping sprites flickered into each other. Now each battery slot
  has a rank (layer, then sprite id) and is rendered without what slots
  ranked above it cover. A slot that moves, changes its image, comes or
  goes marks the slots below it that it covered or covers now, and those
  are rendered again with the next publish. A wake pixel that any sprite
  covers is left to that sprite. On drydock two overlapping sprites show
  a clean edge, the upper one whole.
- Finding each slot's neighbours scans all slots, so a change costs in
  proportion to the number of sprites a sailor draws, and so does
  filtering the wake. Part 9 measures whether that matters with many
  cannonballs.

## 5. Game host

Status: done

Goal: the captain runs a Luau game in a sandboxed game host at a fixed tick
rate and turns what it does into batches for the sailors
([ADR 13](../adr/0013-games-in-luau-in-a-sandboxed-game-host.md)).

- The game host: a process of its own, embedding Luau (crate asked for
  first), with limits on computing time per tick, memory and output. A game
  that breaks them, fails or hangs ends; the captain clears its sprites and
  starts a new host.
- The game interface: a world of sprites with state; each tick the game gets
  the time, the display size and the players' input and changes sprites.
  The captain turns the changes into orders. Specified with the host.
- Games come from local directories in the manifest format of
  [ADR 14](../adr/0014-games-loaded-from-github-by-anyone.md); loading them
  from GitHub, and the controllers of
  [ADR 15](../adr/0015-declarative-controllers.md), are a plan of their
  own.
- The pioneer games are written in Luau.
- Development input until there are controllers.

Done:

- The helm (`crates/helm`), the game host, by
  [ADR 16](../adr/0016-captain-and-helm-over-standard-io.md): the captain
  starts it with the game's directory and talks to it in frames over its
  standard input and output. It embeds Luau through `mlua`; the manifest is
  read with `toml`.
- The sandbox: only `math`, `string`, `table`, `utf8` and `bit32`;
  `require` for the game's own scripts only; a deadline on every call into
  the script through Luau's interrupt (2 s for loading, 100 ms a tick); a
  memory limit (64 MiB); limits on sprites and on changes per call. A
  failed tick's changes are dropped.
- The game interface in [games/interface.md](../games/interface.md): `pg`
  with the display's size, the images, the time and `pg.sprite`; sprites
  with `move`, `position`, `frame`, `animate`, `expire`, `remove`. The deck
  turns the calls into orders of the sailors' protocol and knows where each
  sprite is, as the sailors work it out.
- The captain's bridge ticks the game at `--tick-rate` (30 by default).
  Ticks wait for the answer and are not caught up when late; a tick
  without changes sends nothing to the sailors. A game that fails, answers
  late or whose helm ends is over: the captain clears it with the new
  order `Clear` and starts it anew after 2 seconds.
- The crew sends every batch to every sailor. Its chart keeps what was
  ordered, so a sailor that logs in later gets the state so far. The
  tracer of part 1 is gone; it is now the game `games/tracer`.
- Development input: a text port on the captain (`--input`, 1341), lines of
  `PLAYER CONTROL VALUE`, shaped like the controls of ADR 15. A keyboard
  window may follow if testing needs it.
- On drydock: the tracer crosses the display at 60 px/s and turns on
  `1 turn 1`; a helm killed is noticed at once, the pattern cleared, and
  the game back after 2 seconds.

## 6. Pixel Pirates

Status: done

Goal: the first pioneer game playable on drydock with fog: sea battles of
two sailing ships, many short-lived sprites, animations.

- Ships with a heading, a limited turn rate and a speed that depends on the
  wind; cannons fired from the sides, cannonballs flying straight to the end
  of their range; hits and splashes as animations played by the sailors.
- Ships turn their image with their heading: frames per direction or a
  rotation by the sailor, decided here.
- What it shows about the engine goes back into the pioneer games document.

Done:

- `games/pirates`: two ships for players 1 and 2, controls `rudder` (-1 to
  1, held until changed), `port` and `starboard`. Speed by the heading
  against the wind, which turns now and then and shows as an arrow in the
  top left corner. Three guns a side, reloading for 3 seconds;
  cannonballs fly at 140 px/s plus the ship's speed for 220 pixels, then
  splash. A hit plays a blast and costs a hit point, shown by a bar above
  the ship; at none the ship sinks and comes back after 4 seconds. Ships
  leaving the display come back on the other side. The numbers are in
  `rules.luau`, loaded with `require`.
- Ships turn by **frames per direction**: 32, one every 11.25°, chosen with
  `Frame`. It needs nothing new in the protocol or the sailor; rotating
  in the sailor stays an open question.
- The images are drawn by `draw.py` next to them, so they can be changed
  and drawn again.
- `play.sh` plays both ships from one keyboard over the captain's input
  port.
- Tests in `crates/helm/tests/pirates.rs` play the game tick by tick:
  sailing, turning, guns and reloading, splashes, hits, sinking and coming
  back. Rules are changed for a test by rewriting `rules.luau` in a copy.
- On drydock with fog 3 (each pixel overwritten three times a second):
  ships, bars and cannonballs stand out from the noise; the wakes of ship
  and bar leave a short black trail that the fog fills in.
- What the game showed about the engine is in the
  [pioneer games](../games/pioneers.md#what-pixel-pirates-showed).

## 7. Several sailors

Status: done

Goal: the crew shares the work.

- Sailors log in and out at any time; the captain notices a sailor that is
  gone.
- A sprite may be drawn by several sailors, each in its own random order
  ([ADR 11](../adr/0011-several-sailors-draw-a-sprite.md)). The captain
  decides how many sailors draw which sprite, by its number of pixels and
  its weight, and spreads the work over the crew.
- Every sailor has a seed of its own; the captain notices two sailors with
  the same seed (a test seed given twice) and warns.
- A lost sailor's sprites go to others where too few sailors are left
  drawing them.

Done, by [ADR 17](../adr/0017-spreading-sprites-over-the-crew.md):

- A sprite's weight is the share of the crew that draws it, set by the game
  with `pg.sprite{weight = ...}` (default 1, every sailor). The helm hands
  the weights to the captain beside the orders; sailors never see them.
- The crew hands a new sprite to the sailors with the least load, the
  opaque pixels of their sprites. Images go to every sailor, sprite orders
  only to the sailors drawing the sprite, and a sailor gets a batch only
  when there is something for it.
- A sailor that logs in, or goes, makes the crew hand sprites that want
  more sailors to more; those get the sprites' state in a batch of their
  own. Nothing else moves.
- Two sailors with the same seed: the captain warns.
- Pixel Pirates draws cannonballs by a quarter of the crew, splashes and
  blasts by half.
- End to end in `crates/captain/tests/crew.rs`: sailors log in and out
  while the tracer runs, and the pattern stays drawn. The test pieces
  (display, captain, sailor) are shared in `tests/common`.
- On drydock with fog: three sailors at about 17 Mpx/s each; one killed,
  the two left go on at 21 Mpx/s each and draw everything.

## 8. World model

Status: done

Goal: a design for games that send views of a world rather than single
sprites, starting from the Labyrinth.

- The questions are in the [pioneer games](../games/pioneers.md#labyrinth):
  a model of its own or everything as a world with views; holding the
  world on the sailors; views following sprites; spreading views over the
  crew.
- May well become a plan of its own once the sprite model runs.

Became [plan 0006](0006-irrpixel-completed.md), on
[ADR 26](../adr/0026-a-map-of-tiles-lit-by-lanterns.md): a map of tiles
and dark sprites, seen by lanterns, with sprites drawn whole above.

## 9. Measurements

Status: done

Goal: numbers for what the design costs, recorded in this plan.

- Latency from a game's change to the display.
- Messages and bytes per tick between captain and sailors, in Pixel Pirates
  with many cannonballs.
- Render load on the sailors, and visibility in fog as in plan 0002.
- The clock on a LAN, between two hosts (from part 3): round trips and the
  estimates they allow. There the true offset is not known; the round trip
  bounds the error.

Measured on loopback (16 cores), release builds. The measurements are
ignored tests, run with `--ignored --nocapture`:
`crates/sailor/tests/load.rs` and `crates/captain/tests/measure.rs` (one at
a time, `--test-threads=1`).

**Latency** from a player's input to the display, a 16x16 sprite placed and
removed again, 40 times each at any point of a tick, one sailor; with the
sailor's display connection idle before, and with 100 other sprites
(25 000 pixels a round) streaming on it:

| Other sprites | Ticks/s | Shown: median | 90 % | max | Gone: median | 90 % | max |
| --- | --- | --- | --- | --- | --- | --- | --- |
| 0 | 30 | 26.9 ms | 36.1 | 38.5 | 35.7 ms | 47.2 | 57.1 |
| 0 | 100 | 8.6 ms | 14.9 | 16.9 | 30.2 ms | 39.2 | 47.0 |
| 100 | 30 | 25.6 ms | 32.1 | 47.2 | 22.0 ms | 29.2 | 44.9 |
| 100 | 100 | 26.5 ms | 43.7 | 66.6 | 24.9 ms | 39.8 | 63.8 |

- Into an idle connection a change takes the wait for the next tick (half
  a tick on average) plus about 6 ms for helm, captain, sailor and display.
- **Into a busy connection it waits behind what is queued.** A sailor
  writes as fast as the connection takes it, so the operating system's
  send and receive buffers stay full: the wake of a removed sprite, or a
  new broadside, reaches the display only after them, 15 to 20 ms on
  loopback here. On a slower link the same buffers take longer to drain:
  at 1 GbE a few megabytes of buffer are tens of milliseconds. Smaller
  socket buffers would shorten it; the standard library cannot set them.
- A first run sent the removal right after the sprite showed, just after a
  tick, and so measured a whole tick more for removing. That looked like
  Nagle's algorithm holding back the short wake; `TCP_NODELAY` on the
  display connections changed nothing measurable and was left out.

**Messages** in Pixel Pirates with both ships firing whatever is loaded
and turning, 10 s at 30 ticks a second, by reload time (3 s is the game's;
shorter means more cannonballs), cannonballs at weight 0.25:

| Reload | Sailors | Sprites | Game orders/s | Per sailor: batches/s | orders/s | kB/s | pixels a round |
| --- | --- | --- | --- | --- | --- | --- | --- |
| 3 s | 1 | 14 | 34 | 3.3 | 37 | 21.2 | 847 |
| 3 s | 4 | 14 | 34 | 3.3 | 26 | 21.0 | 594 |
| 0.2 s | 1 | 112 | 221 | 10.4 | 231 | 24.9 | 5 095 |
| 0.2 s | 4 | 112 | 221 | 10.2 | 102 | 22.4 | 2 465 |
| 0.05 s | 1 | 348 | 679 | 16.3 | 696 | 33.9 | 15 539 |
| 0.05 s | 4 | 348 | 679 | 16.3 | 274 | 25.8 | 7 060 |

- The images, about 210 kB, go once to every sailor and make up 21 kB/s of
  the 10 s; the orders themselves are 0 to 13 kB/s. The link between
  captain and sailors is no concern.
- With 16 sailors the numbers per sailor are those of 4: each cannonball
  goes to a quarter of the crew either way.

**Render load** on a sailor: a frame (stepping the orders, then
publishing) with sprites moving at random over 1920x1080:

| Sprites | Size | ms a frame | max | Step | Publish |
| --- | --- | --- | --- | --- | --- |
| 10 | 4x4 | 0.020 | 0.044 | 0.010 | 0.010 |
| 100 | 4x4 | 0.264 | 0.484 | 0.124 | 0.140 |
| 1 000 | 4x4 | 15.6 | 21.2 | 7.1 | 8.5 |
| 3 000 | 4x4 | 144 | 172 | 66 | 78 |
| 10 000 | 4x4 | 1 819 | 1 966 | | |
| 100 | 24x24 | 1.30 | 1.65 | 0.78 | 0.52 |
| 1 000 | 24x24 | 59.4 | 106 | 17.8 | 41.6 |

- **The cost grows with the square of the sprites**, as part 4 feared: each
  moved sprite scans all others for overlaps, each render does, and each
  wake pixel is tested against every sprite. At 60 frames a second a
  sailor has 16.7 ms: about 1 000 small moving sprites per sailor is the
  limit now. Weights spread them; a spatial index is
  [plan 0004](0004-spatial-index-planned.md).

**Visibility in fog**, from the model of plan 0002 and the pixels a round
above, at fog 10/s, for the throughput a sailor gets (6.5 Mpx/s on 1 GbE;
less where the display is shared):

| Case | 6.5 Mpx/s | 1 Mpx/s | 0.2 Mpx/s |
| --- | --- | --- | --- |
| Quiet, 1 sailor | 99.9 % | 99.6 % | 97.9 % |
| Battle (0.05 s), 1 sailor | 98.8 % | 92.6 % | 69.5 % |
| Battle (0.05 s), 4 sailors | 99.7 % | 98.3 % | 91.9 % |

- One sailor sends every pixel once a round: `(1 - e^(-dT)) / (dT)`. Four
  sailors drawing the ships send at their own times: `r / (r + d)` with r
  copies a second. Both models matched drydock in plan 0002.
- Cannonballs make the ships fade only where the throughput is small;
  more sailors bring them back, as they share the cannonballs and all draw
  the ships.
- **What a sailor can send** (open since part 7): plan 0002 measured 160
  Mpx/s for a sailor alone, so the network or the display limits it, not
  the sailor. Counting all sailors as equal is right while their links
  are alike.

The clock on a LAN needs two hosts; it moved to the field tests of
[plan 0009](0009-phones-in-the-field-planned.md), part 4.

## Decided

- **Velocities, not positions per tick.** The captain says where a sprite
  starts, when, and how fast it moves; sailors work out the positions. Needs
  a common clock (part 3).
- **Sprite model first.** Sailors send single sprites and need no picture
  of the whole field; points of interest and backgrounds wait for the world
  model (part 8).
- **Batches per tick**, applied whole and published once.
- **Display size from the display** (`SIZE`), handed to the game; wakes in
  black.
- **Controllers later**: smartphones in the browser are their own plan,
  [plan 0005](0005-gangway-completed.md).
- **One game at a time** on a display.
- **Development input** as lines of text to a port of the captain, shaped
  like the controls of ADR 15.

## Open questions

Answered:

- Protocol format and framing: postcard in length-prefixed frames
  ([ADR 9](../adr/0009-binary-protocol-with-postcard.md)).
- How the sailor tells the captain what it can take: it does not; all
  sailors count as equal
  ([ADR 17](../adr/0017-spreading-sprites-over-the-crew.md)), and part 9
  found the network or the display, not the sailor, to be the limit.

Left open, until a game needs it:

- Scaling and rotating: sprites draw their images transformed, which
  overturns plan 0002's "no scaling in the sailor". Which part brings it,
  how it appears in the protocol (with `PLACE`, or its own message), and
  whether a rotation can change over time like a position does. Pixel
  Pirates turns its ships by frames (part 6), so rotation is not needed
  yet; scaling would let small images show big.
