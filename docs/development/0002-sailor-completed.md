# Sailor

Status: completed

The sailor writes sprites to a Pixelflut display, as fast as the network
allows. This plan builds it standalone, fed from PNG files instead of a
captain, and measures it against drydock: throughput, and how visible sprites
stay in the fog. The connection to the captain is the next plan.

Background in [concept.md](../concept.md) (Throughput; Pixel order and points
of interest; Distributed architecture); names in
[ADR 3](../adr/0003-names-pixelgischt-and-ship-terminology.md); the sailor
never reads from the display
([ADR 5](../adr/0005-no-back-channel-from-the-display.md)) and runs on wired
LAN ([ADR 6](../adr/0006-wired-lan-for-bulk-traffic.md)). The development
display is drydock, [plan 0001](0001-dev-display-completed.md).

Status values: `open`, `in progress`, `done`.

| # | Part | Status |
| --- | --- | --- |
| 1 | Sprites in the shared library, loaded from PNG files | done |
| 2 | Broadside: the pre-rendered PF bytes of a placed sprite, in random order | done |
| 3 | Output loop: one connection or several, streaming, reconnecting | done |
| 4 | Points of interest: pixels weighted by distance, hard zero beyond a radius | done |
| 5 | Moving sprites: re-rendering without stalling the output | done |
| 6 | Erasing: clearing what a moved or removed sprite leaves behind | done |
| 7 | Measurements against drydock: throughput and visibility in fog | done |
| 8 | Interleaved rounds: every broadside spread over the whole round | done |

## 1. Sprites

Status: done

Goal: the sprite type lives in the shared library `pixelgischt`, so the
captain can use it later. The sailor loads sprites from PNG files, the test
source of this plan.  

- A sprite is a size and its pixels; transparent pixels are not drawn.
- Sprites are drawn exactly as delivered, pixel for pixel. The sailor does
  not scale: only the captain knows how large a sprite has to be.
- `--sprite FILE@X,Y` places a sprite on the display; repeatable.
- Loading PNGs stays in the sailor; the library knows no file formats.

Built: `pixelgischt` has its first modules, `color` (`Color`, `0x00RRGGBB`)
and `sprite` (`Sprite`); `sailor` is now a library (`config`, `load`) plus the
binary, like drydock.

- A `Sprite` is width, height and one `Option<Color>` per pixel, `None` for
  transparent. `Sprite::from_rgba` applies the 50 % threshold
  (`ALPHA_THRESHOLD = 128`); `drawn()` lists the pixels to draw.
- `load::load_png` reads every PNG colour type and bit depth (palette with
  transparency, grey, grey with alpha, RGB, RGBA, 16 bit), normalised to
  8-bit RGBA by the `png` crate.
- `--sprite FILE@X,Y`, repeatable and required. X and Y may be negative; the
  last `@` separates, so file names may contain `@`.
- For now the sailor loads the sprites, prints their sizes and exits.
- drydock keeps its own `Color`, identical to the library's. Whether drydock
  should depend on `pixelgischt` is left until it needs more from it.

## 2. Broadside

Status: done

Goal: for a sprite at a position, the bytes to send (`PX <x> <y> <rrggbb>\n`
per drawn pixel) lie ready in memory, in random order: a **broadside**, fired
all at once. Output is then only writing those bytes
([concept.md](../concept.md), Throughput).

- Rendering allocates once per sprite and position, not per pixel or per
  write.
- Pixels outside the display are left out.
- Random order is fixed at render time; output repeats the buffer.

Built: `pixelgischt::Broadside` in the shared library, which now uses `rand`.

- `render(sprite, x, y, display size, rng)` collects the drawn pixels inside
  the display, shuffles them and writes `PX <x> <y> <rrggbb>\n` lines into one
  byte buffer: numbers and hex digits by hand, without `fmt`.
- Re-rendering reuses the buffers, so a sprite of the same size or smaller
  allocates nothing.
- The order depends only on the random generator passed in, so a seed makes it
  reproducible.
- Coordinates are turned into digits once per sprite column and row, colours
  through a table of hex digit pairs, so each line is a few copies.
- Measured in a release build: 15 us for 32x32, 0.29 ms for 128x128, 5.1 ms
  for 512x512, 28 ms for 1080x1080 (15-24 ns per pixel). Formatting takes
  most of it; the random generator 3-7 %, so a faster one would not help.
  Before the digit tables it was 20 us, 0.38 ms, 7.1 ms and 44 ms. Assembling
  each line on the stack and appending it in one go was slower and is not
  used.
- The sailor binary does not use broadsides yet; that comes with the output
  loop (part 3), which knows the display size.

## 3. Output loop

Status: done

Goal: stream the broadsides to the display, round after round, as fast as
the network allows.

- A display may allow only one connection per host. One connection is the
  normal case and has to reach full speed on its own; more connections are an
  option where the display allows them.
- `--display HOST:PORT`, `--connections N` (default 1).
- With several connections, broadsides are split so that no connection idles.
  Connections the display refuses or closes right away do not stop the
  others; the sailor goes on with those that work.
- drydock gets `--max-connections-per-host N`, so this can be tested.
- A lost connection is reconnected with a backoff; the others keep writing.
  Nothing ends the sailor except being stopped
  ([ADR 7](../adr/0007-error-handling.md)).
- The sailor asks the display for `SIZE` and never sends a read (`PX x y`).

Built: sailor modules `display` (connecting, `SIZE`) and `output` (the
loop); drydock's `--max-connections-per-host`.

- The first connection asks for `SIZE` (retrying until the display answers),
  then streams too. Broadsides are rendered once the size is known.
- Every connection fires all broadsides, round after round, each starting at
  a different line (connection i of n at i/n of the bytes; since part 8 at
  i/n of every broadside, interleaved). A refused connection costs
  throughput but loses no pixel; with several connections
  each pixel is simply sent more often.
- Writes go out in pieces of at most 64 KiB, each ending on a whole line
  (since part 6). After a failed write, a line cut by the failure is lost
  with the connection; the reconnected stream goes on at the next line.
- Reconnecting waits 0.1 s, doubling up to 5 s; the wait starts over after a
  connection that lasted at least a second. Having written is no proof: a
  refused connection still takes the first writes into its socket buffer.
- New options: `--display HOST:PORT` (required, names are resolved),
  `--connections N` (default 1, at most 64), `--seed` for the order in the
  broadsides (default random, printed at start).
- drydock: `--max-connections-per-host N` closes connections beyond N open
  ones per IP address right away; `STATS` counts them as
  `connections_refused`.
- The sailor's integration tests run drydock's server in process: one
  connection, several sprites and connections, refused connections, and a
  display that drops the first connection.

Measured on loopback, release builds, two 320x200 sprites (128 000 pixels):
19.5 Mpx/s on one connection, 59 Mpx/s on four. With drydock limited to one
connection per host and the sailor asking for four, 23 Mpx/s from the one
that works; the three others retry every 5 s.

## 4. Points of interest

Status: done

Goal: pixels near a point of interest are sent more often than pixels far
from it, so a sprite is most visible there and fades with distance
([concept.md](../concept.md), Pixel order and points of interest).

- Weight falls off with distance as a normal distribution or a cheaper
  approximation; beyond a radius it is zero.
- Weights are built into the broadside (a pixel with twice the
  weight appears twice as often), so output stays plain streaming.
- `--poi X,Y,SIGMA,RADIUS`; repeatable. Without a POI, every pixel has the
  same weight.

Built: `Poi` in the shared library (module `poi`), `Broadside::render_weighted`,
sailor options `--poi` and `--poi-peak`.

- Weight is `exp(-d²/(2σ²))`, zero beyond the radius. It splits into a
  factor per column and one per row, so `poi::Weights` computes those once
  per point, column and row, and a pixel's weight is one multiplication per
  point. Exact, so no cheaper approximation is needed. Measured in a release
  build at peak 8, before and after the split: 512x512 with one POI 10.0 ms
  to 8.1 ms, with four 14.8 ms to 9.5 ms; 128x128 0.66 to 0.45 ms and 0.93
  to 0.57 ms. Without the split, `exp` took 20 % (one POI) to 40 % (four) of
  a render.
- With several POIs a pixel takes the highest weight, not the sum: two
  overlapping POIs do not make the overlap brighter than either centre.
- A pixel appears `weight × peak` times per round, rounded at random (2.3
  becomes 2 or 3, 3 in 30 % of renders), so the average is exact and small
  weights still show up now and then. A pixel right at a POI appears `peak`
  times.
- With POIs given, pixels beyond every radius are never sent. Without POIs,
  `render` sends every visible pixel once, as before.
- New options: `--poi X,Y,SIGMA,RADIUS` (repeatable; X and Y may be negative,
  SIGMA and RADIUS must be positive) and `--poi-peak N` (default 8, 1 to 64).
- `render_weighted` takes eight arguments, all of which make up one
  rendering; clippy's `too_many_arguments` is allowed there with that reason.

Seen in drydock with heavy fog: a 320x200 sprite with one POI (sigma 60,
radius 160) shows as a sharp centre fading into the fog, next to the same
sprite without POI. With peak 8 the round grew from 64 000 to 161 658 lines.

## 5. Moving sprites

Status: done

Goal: a sprite that moves gets re-rendered while output goes on: the old
broadside is fired until the new one is ready, then swapped in. In the
finished product the captain says where a sprite goes; the sailor only
places and re-renders it. Until the captain exists, a test movement drives
this.

- A test option moves a sprite at a fixed velocity, bouncing at the edges,
  to exercise this.
- Measure how long a re-render takes, for sprite sizes that games are likely
  to use.

Built: sailor modules `fleet` (the swappable broadsides), `battery` (the
sprites, their positions and broadsides) and `mover` (the test movement);
the output loop follows the fleet.

- What stays: `Battery::place(i, x, y)` re-renders sprite i at a position,
  `publish` hands the broadsides to the fleet. The captain's commands will
  call these. `mover` and `--velocity` are scaffolding for testing until
  then.

- The fleet holds one broadside per sprite behind a mutex, with a
  generation counter beside it. A connection checks the counter before every
  write (one atomic load per 64 KiB) and only on a change takes the lock and
  the new broadsides. Output never waits for a render.
- On a swap a connection goes on in the same broadside at the same share of
  its bytes, at the next line start. The order is random anyway, so no pixel
  is favoured.
- The battery keeps the broadside fired before the current one per sprite and
  renders into it again once no connection holds it, so moving allocates
  nothing in the steady state. A broadside still held is left alone and a new
  one is made.
- Only sprites that moved by at least a pixel are re-rendered.
- New options: `--velocity VX,VY` in pixels per second (every sprite moves at
  it, bouncing at the display's edges; a sprite bigger than the display moves
  so that it covers it) and `--frame-rate N` (default 60, 1 to 1000). The
  mover reports re-render times every 5 s.
- A connection with nothing to draw (every broadside empty, say a sprite
  beyond every POI's radius) looks for new broadsides every 10 ms.
- Points of interest stay where they are while sprites move; the captain
  will move them later.
- Old positions are not erased: what a sprite leaves behind stays until fog
  or something else covers it. Clearing is up to the game, for example with
  a background sprite.
- The plan's idea of keeping a sprite's shuffled order across moves and only
  re-formatting was not needed: re-renders are short enough (below).

Re-render times, release build, one thread: 15 us for 32x32, 0.27 ms for
128x128, 4.7 ms for 512x512, 28 ms for 1080x1080; with one POI
at peak 8, 0.45 ms for 128x128 and 8.1 ms for 512x512. In drydock with fog,
a 320x200 sprite at 60 frames per second took 1.6 ms per re-render (2.0 ms
with a POI); at 240 frames per second the same. Output stayed at 23 Mpx/s
on one connection, as without moving.

## 6. Erasing

Status: done

Goal: what a sprite leaves behind when it moves or disappears is cleared,
also where there is little or no fog to cover it
([concept.md](../concept.md), Erasing).

- The **wake**: when a sprite moves, the pixels of its old area that the new
  one does not cover are drawn in the background colour; when it disappears,
  its whole area is.
- A pixel once sent stays until something else draws over it, so a wake is
  sent once, not repeatedly ([ADR 5](../adr/0005-no-back-channel-from-the-display.md):
  nothing to read back, nothing to wait for).
- Background colour black for now; later it can come from a background
  sprite the captain delivers.
- Removing a sprite: the battery gets a way to take a sprite off, leaving
  only its wake.

Built: salvos in the sailor's `fleet` and output loop, wakes in `battery`,
`Battery::remove`, `Broadside::render_lines` in the library for pixels that
belong to no sprite.

- A **salvo** goes with a store into the fleet: lines every connection fires
  exactly once when it takes up that store, before going on with the new
  broadsides. Each connection sends its salvo after everything it sent
  before, so the black lands after the last old pixel, however many
  connections there are. With one shared send, a connection still holding
  old bytes could have drawn the trail again after it.
- Salvos pile up: a connection that skipped stores fires all it missed. The
  fleet keeps them for 1024 stores (17 s at 60 frames per second). A salvo
  cut by a failed write is fired again whole after reconnecting.
- The battery gathers the pixels each sprite stopped covering since the last
  publish and sends them as one salvo. A pixel the sprite covers again by
  then is left out; one off the display or never sent (weight 0, beyond
  every POI's radius) does not join.
- A wake may paint over another sprite, of this sailor or another one. It
  happens once, so that sprite misses for one round at most and is drawn
  again with the next; no layers or captain's say needed.
- Removing a sprite empties its broadside and sends all of it as wake;
  placing it again brings it back.
- Found on the way: writes were cut at 64 KiB, mid-line. A swap or salvo
  right after ran into the cut line, losing the first new line, one pixel of
  trail per salvo. Every write now ends on a whole line.
- Two tests guard that only whole, valid lines reach the display: a stress
  test of the output loop (random partial writes, swaps with and without
  salvos, empty broadsides, failures and reconnects, 10 seeds) checks every
  line sent; the integration tests against drydock check its `invalid` and
  `overlong` counts stay 0, one of them with broadsides of several hundred
  KiB moved 20 times. Both fail with the old cut writes.

Seen in drydock without fog: a 320x200 sprite moving at 300,170 px/s leaves a
full trail without wakes and none with them, on one connection and on four.
Re-renders at 60 frames per second took 1.3 ms on average (1.9 ms on four
connections); output stayed at 22 Mpx/s on one connection and 56 Mpx/s on
four.

Still open, for the captain plan: whether the game wants a background sprite,
which could also give wakes their colour.

## 7. Measurements

Status: done

Goal: numbers and screenshots that show what the sailor can do, recorded in
this plan.

- Throughput per connection and in total, from drydock's `STATS`, for several
  connection counts.
- Screenshots of sprites in fog of several densities, with and without
  points of interest.
- Where the sailor is the bottleneck and where the network or drydock is.

Measured on loopback (16 cores), release builds. Lines are 17 to 19 bytes
(`PX xxxx yyy rrggbb` and the line break).

Throughput, four 320x200 sprites (256 000 lines per round), no fog:

| Connections | Total | Per connection |
| --- | --- | --- |
| 1 | 21.4 Mpx/s | 21.4 Mpx/s |
| 2 | 36.4 Mpx/s | 18.2 Mpx/s |
| 4 | 56.2 Mpx/s | 14.0 Mpx/s |
| 8 | 79.8 Mpx/s | 10.0 Mpx/s |
| 12 | 80.7 Mpx/s | 5.9 to 8.9 Mpx/s |

- **drydock is the bottleneck**: each of its connection threads runs at
  100 % CPU, the sailor's at 7 to 12 %. Beyond eight connections drydock's
  total stops growing (shared canvas, all connections on the same pixels).
- **The sailor alone**, against a sink that only reads and discards: one
  connection, 2.9 GB/s, about 160 Mpx/s, the connection thread at 99 % CPU.
- **On a real network** the link is the limit long before the sailor: 1 GbE
  carries about 6.5 Mpx/s, 10 GbE about 65 Mpx/s, which takes less than half
  a core of the sailor.
- drydock got slower (15.5 instead of 21 Mpx/s) when the same pixels came as
  one 1280x800 sprite instead of 16 sprites of 320x200: random writes spread
  over a larger area hit its caches less. A real display may behave alike.

Visibility in fog, 16 sprites of 320x200 as a 1280x800 grid (1 024 000 lines
per round, about 20 rounds per second), one connection, the share of sprite
pixels showing their own colour in a screenshot after 4 s. Fog density d is
overwrites per pixel and second:

| Fog d | Visible | Model |
| --- | --- | --- |
| 2/s | 95.7 % | 95.1 % |
| 10/s | 79.9 % | 79.8 % |
| 40/s | 28.9 to 39.9 % | 43.5 % |

- The model: a pixel written once every round (period T) against fog
  arriving at random shows `(1 - e^(-dT)) / (dT)` of the time. It fits up
  to 10/s; at 40/s drydock's fog thread competes with its connection for
  CPU, throughput swings between 12 and 21 Mpx/s and measurements scatter.
- **Points of interest do not work across several sprites.** A round fires
  the broadsides one after the other, so the `peak` copies of a pixel all
  land within its own sprite's slot, 1/16 of the round here: to the fog they
  are one write per round. The round only gets longer (1.83 million lines
  with a POI of sigma 200, radius 450, peak 8), so with 16 sprites the
  centre of the POI was *less* visible than without POI: 66 % against 79 %
  at d 10, matching the model for one burst per round.
- With the same pixels as **one** sprite, the copies spread over the whole
  round and POIs work as meant: at d 40 the centre showed 68 %, the edge of
  the radius 30 %, against 26 % without POI; this matches the model for
  copies at random times, `r / (r + d)` with r copies per second.
- With several sprites, how visible each is also depends on how long ago
  its slot in the round came: in a screenshot one sprite is sharp and the
  others fade in turn.

Screenshots of these runs are 3.5 to 5 MB each (fog does not compress) and
are not kept in the repository.

Follow-up: part 8, interleaved rounds, which fixed both.

## 8. Interleaved rounds

Status: done

Goal: every broadside is spread over the whole round, so that the copies a
point of interest adds reach the fog at different times, also with several
sprites, and no sprite waits a whole round for its turn (part 7).

- A round fires the broadsides interleaved: a piece of each in turn, in
  proportion to its size, so that all of them start and end the round
  together.
- Pieces stay whole lines, and a piece is big enough that system calls do not
  dominate; how big, and whether the pieces are cut at render time or while
  firing, to be measured.
- Several connections still start at different points of the round; swaps
  and salvos go on as before.
- Measured against part 7: POIs with 16 sprites as visible as with one, and
  the visibility of the sprites even in a screenshot.

Built: the output loop gathers each write from pieces of the broadsides.

- Per broadside a connection keeps where its next piece starts and how far
  it is: rounds done plus the share of the current one. The next piece comes
  from the broadside furthest behind, so all of them advance at the same
  pace through the round and a small one takes its turns as often as a big
  one does.
- A piece is at most 1 KiB of whole lines; pieces are gathered into writes of
  about 64 KiB, so system calls stay as few as before and every write still
  ends on a whole line. The cost is one copy of every byte into the write
  buffer.
- Connection i of n starts every broadside at i/n of its round. On a swap
  each broadside goes on at the share of its round it had reached; a new one
  starts at the average of the others.
- Pieces are cut while firing, not at render time: rendering stays per
  sprite, and the piece size can change without re-rendering.

Measured like part 7:

- Piece size against a sink that only reads (one connection, four sprites):
  256 B 143 Mpx/s, 1 KiB 174 Mpx/s, 4 KiB 175 Mpx/s; with 16 sprites 92,
  104 and 114 Mpx/s. Far above any display, so 1 KiB, which spreads even a
  20 KiB sprite over 20 pieces a round.
- drydock got 5 to 10 % slower: 20 Mpx/s for four sprites (21.4 before),
  18.6 Mpx/s for 16 (about 21 before). Writes spread over all sprites at
  once hit its caches less, as with one big sprite in part 7.
- 16 sprites with a POI (sigma 200, radius 450, peak 8) now behave like one
  sprite: the centre showed 81 % at fog 10 (66 % before) and 63 % at fog 40
  (36.5 % before), close to the model for copies at random times.
- The sprites are evenly visible: in one screenshot the 16 sprites showed
  78.6 to 81.0 % at fog 10 (65 to 100 % before) and 38.0 to 42.9 % at fog 40
  (12.7 to 98.1 % before).

## Decided

- **Plain-text PF only.** The sailor speaks the plain-text protocol. A binary
  protocol cannot be expected: the game Pixelflut is that protocol
  ([ADR 8](../adr/0008-plain-text-pixelflut-one-connection-per-host.md)).
- **One connection per host** may be all a display allows; the sailor is
  built for that case first (ADR 8).
- **No scaling** in the sailor; sprites arrive at their final size.
- **Broadside** is the name of the pre-rendered bytes of a placed sprite.
- **No LAN check** in the sailor: enforcing wired LAN
  ([ADR 6](../adr/0006-wired-lan-for-bulk-traffic.md)) is the display's job.
- **Partly transparent pixels** are drawn from 50 % opacity up (alpha 128 and
  more) and dropped below; no blending, as PF has no alpha
  ([ADR 8](../adr/0008-plain-text-pixelflut-one-connection-per-host.md)).
