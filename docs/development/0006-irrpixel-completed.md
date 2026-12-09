# Irrpixel

Status: completed

Irrpixel is the Labyrinth of the [pioneer games](../games/pioneers.md#labyrinth):
a maze over the whole display, generated for every game, and one player
who finds the way out in the dark. The player carries a light; torches
the player sets down light the maze for a while. What was lit
stays on the display until the fog takes it.

The engine gains what it needs:
[ADR 26](../adr/0026-a-map-of-tiles-lit-by-lanterns.md) (a map of tiles
and dark sprites, seen by lanterns; sprites drawn whole above). It answers
the world model of [plan 0003](0003-captain-completed.md), part 8. Background: the
[game interface](../games/interface.md), the [protocol](../protocol.md),
[ADR 12](../adr/0012-layers-by-leaving-out-covered-pixels.md) (layers).

Status values: `open`, `in progress`, `done`.

| # | Part | Status |
| --- | --- | --- |
| 1 | Map: orders, chart, sailors hold it | done |
| 2 | Lanterns and dark sprites: the sailor sends what is lit | done |
| 3 | Wakes of whole sprites in the world's colours | done |
| 4 | Game interface: `pg.map`, `pg.lantern`, `dark` sprites | done |
| 5 | Irrpixel, the game | done |
| 6 | On drydock with fog: what reads well | done |

## 1. Map

Status: done

Goal: a game's map reaches every sailor, also those that log in late.

- Orders for laying a map (tile set image, columns, rows, the cells) and
  for changing cells; `Clear` takes the map away.
- The captain's chart keeps the map and replays it to a sailor that logs
  in.
- The sailor keeps the map next to its images.

Built:

- `Order::Map { image, columns, rows, cells }` and `Order::Tile { column,
  row, tile }`; a cell is a frame of the tile set or `NO_TILE` (65535); at
  most `MAX_CELLS` (2²⁰) cells.
- The captain's chart keeps the map with its tile changes; `shared()`
  gives the images and the map, what every sailor holds, and a sailor that
  logs in gets them first. The crew sends map orders to every sailor.
- The sailor's `Orders` checks and keeps the map: size, tile set and frames
  known, tiles inside; the tile set can be neither forgotten nor replaced
  by one without the frames used. `tile_at(x, y)` gives the map's colour at
  a display pixel, for parts 2 and 3. `abandon` (on `Clear` and when the
  captain goes) takes the map away.
- Nothing draws the map yet: that is the lanterns' part.

## 2. Lanterns and dark sprites

Status: done

Goal: the sailors send the world where lanterns light it.

- A sprite says whether it is dark; dark sprites go to every sailor,
  whatever their weight.
- Orders to place a lantern (position, velocity, time, spread, strength,
  or following a sprite), move it, change its strength, let it expire,
  remove it.
- The sailor renders the lit pixels into broadsides: per pixel, the light
  of all lanterns added, sent that often a round on average, in the colour
  of the topmost dark sprite there, else the tile; pixels covered by sprites
  drawn whole left out. Rendered anew as lanterns and dark sprites move.
- Tuning: how far out a pixel is worth computing, how often the light is
  rendered anew, how strength maps to copies. Measured, not guessed.
- Points of interest and the sailor's `--poi` options go.

Built:

- `Place` carries `dark`. The captain's chart keeps dark sprites and
  lanterns; the crew sends dark sprites, the map and lanterns to every
  sailor and counts dark sprites as no cost when spreading the rest.
- `Lantern` places a lantern or replaces it whole, which also moves it and
  changes its strength; `Douse` removes it. A lantern going out by itself
  is not in the protocol yet: for now the helm sends `Douse` at the time.
- Points of interest are gone: `pixelgischt::poi`, the weighted render of
  broadsides and the sailor's `--poi` and `--poi-peak`.
- `pixelgischt::light`: lanterns, their reach (out to a light of 1/1000)
  and a buffer filled per lantern area, the normal distribution separated
  into rows and columns.
- `sailor::world` renders a scene: per lantern area the light of all
  lanterns, copies per pixel rounded at random, the colour of the topmost
  dark sprite, else the tile, pixels under whole sprites left out. A pixel
  in the area of several lanterns is counted once.
- The battery holds the light as one more broadside. The sailor renders it
  anew when a batch changed something, when dark sprites, lanterns or whole
  sprites moved, and at least once a second, so the random rounding varies.
- End-to-end test `crates/captain/tests/world.rs`: a lantern lights a map
  on drydock, then a dark sprite with a lantern following it.
- Tuning left for part 6: the test for pixels under whole sprites walks
  all whole sprites per lit pixel, and the light is rendered anew every
  frame while dark sprites or lanterns move.

## 3. Wakes of whole sprites

Status: done

Goal: a sprite drawn whole, moving over the world, leaves the world
behind, not black.

- A wake pixel takes the world's colour there (dark sprites, else tiles);
  the background colour only where the world has nothing.
- Dark sprites leave no wake.

Built:

- `Battery::publish_over` takes the world's colour per wake pixel;
  `publish` stays for sailors without a captain, in the background colour.
- `Orders::world_at`: the topmost dark sprite's colour at a pixel, else
  the tile's. The sailor publishes over it after each step, so a wake
  takes the world as it is then; after `Clear` the world is gone and wakes
  are black again.
- End-to-end test `a_whole_sprite_leaves_the_map_behind`: a sprite removed
  from an unlit map leaves red tiles on drydock.
- Found on the way, not changed: sprites removed from the same place in
  one publish send the shared pixels once per sprite.

## 4. Game interface

Status: done

Goal: games lay maps, light them and choose which sprites are dark.

- `pg.map{ image, columns, rows, cells }` and a way to change cells.
- `dark = true` for `pg.sprite`.
- `pg.lantern{ x, y, vx, vy, spread, strength, follow }` with `move`,
  `strength`, `expire`, `remove`, like sprites.
- Limits: cells, lanterns at a time. The helm checks them.
- `docs/games/interface.md` and the protocol updated.

Built:

- `pg.map{ image, columns, rows, cells }` returns the map with `m:set` and
  `m:get`; columns and rows cover the display when left out, cells are
  frame numbers or -1. The deck keeps the cells, so `get` needs no
  sailor.
- `dark = true` for `pg.sprite`.
- `pg.lantern{ x, y, vx, vy, spread, strength, follow }` with `move`,
  `strength`, `expire`, `remove` and `alive`. Each change sends the
  lantern whole again. A lantern going out by itself is the deck's work:
  it sends `Douse` with the first tick at or after the time, so the
  protocol stays as it is.
- A lantern follows only a sprite every sailor draws (dark or of weight
  1); otherwise sailors without the sprite would give no light.
- Limits: 256 lanterns at a time, spread up to 1000 pixels, strength up
  to 16 copies a round, 2²⁰ cells. First guesses, to be checked in part
  6.
- The protocol needed no change.

## 5. Irrpixel

Status: done

Goal: the game, for one player.

- A maze generated at random for every game, as tiles; the exit on the
  edge.
- The player, a dark sprite, moves freely, pixel by pixel, and cannot pass
  walls; a lantern follows it.
- Torches, dark sprites with a lantern: the player sets one down; it dims
  and goes out after a while. How many and how long is play testing.
- What must always be seen, such as the time, as sprites drawn whole.
- A controller to steer and set torches; the game ends at the exit with
  the time taken.
- Sizes of corridors and walls follow from what reads well (part 6).

Built, in `games/irrpixel`:

- The maze is a random tree of rooms on a grid of 8-pixel tiles, as large
  as fits the display below three rows for the clock (`maze.luau`). The
  exit is a green door in the outer wall; the player starts in a room at
  least half as far from it as the farthest.
- The player, a dark sprite of 5 × 5 with a lantern following it, walks
  with eight arrows on the phone, held, at 30 pixels a second.
  Walking into a corner a few pixels off, the player slips round it.
- Five torches a game: dark, flickering sprites with a lantern that dims
  to nothing over 40 seconds and then goes out.
- The time runs above the maze as sprites drawn whole, and on the phone,
  with the torches left. Reaching the exit ends the game with the time.
- The numbers are in `rules.luau`; `seed` makes the same maze every time,
  for tests. `play.sh` plays it from the keyboard.
- Tests in `crates/helm/tests/irrpixel.rs`: the maze has one way out, the
  walls hold, a player walking the way out ends the game with the time,
  slipping round a corner, torches, the clock.
- On drydock with fog, two sailors: the light around the player and the
  torches shows the maze, which fades back into the fog behind.
- The captain offers it by default, next to the tracer and the pirates.

## 6. On drydock with fog

Status: done

Goal: numbers and pictures for the tuning of parts 2 and 5.

- Tile size, lantern spread and strength that read well in fog.
- Throughput per sailor with one and with several lanterns.

Measured:

- What the light costs a sailor, in a release build
  (`cargo test --release -p sailor --test load -- --ignored --nocapture`,
  `frame_cost_of_the_light`): a map of 8-pixel tiles over 1920 × 1080, a
  moving lantern with the light rendered anew every frame. At first, the
  light at each pixel summed every lantern and each pixel was checked
  against every earlier lantern's area and every whole sprite, which grew
  with the square of the lanterns. Now each lantern's area takes only the
  lanterns, earlier areas and sprites that meet it, and the tile set is
  looked up once a rendering:

  | Spread | Strength | Torches | Whole sprites | ms a rendering, before | after | Lines a round |
  | --- | --- | --- | --- | --- | --- | --- |
  | 20 | 3 | 0 | 0 | 0.27 | 0.24 | 7,498 |
  | 40 | 3 | 0 | 0 | 1.09 | 0.96 | 30,024 |
  | 80 | 3 | 0 | 0 | 4.11 | 3.76 | 120,502 |
  | 20 | 8 | 0 | 0 | 0.50 | 0.51 | 20,190 |
  | 20 | 3 | 5 | 0 | 2.09 | 1.64 | 44,857 |
  | 20 | 3 | 20 | 0 | 13.8 | 5.4 | 153,013 |
  | 20 | 3 | 5 | 100 | 3.72 | 1.39 | 44,802 |
  | 40 | 3 | 20 | 100 | 64.4 | 22.3 | 597,314 |

  The cost follows the lit area, about 9 ns a pixel of it. A lantern's
  area reaches to a light of 1/1000, about four spreads out.
- What one sailor sends on localhost: about 18 Mpx/s. Against the 7,500
  lines of the player's light that is some 2,400 rounds a second, so a lit
  pixel is sent thousands of times a second.
- drydock's fog draws at most about 13 to 15 Mpx/s: on 1920 × 1080 that is
  at most about 7 overwrites a pixel a second, whatever `--fog` says. For
  denser fog the measurements ran on 640 × 360, where it reaches about 60.
- How much of the maze shows around a player standing still (share of
  pixels in rings around the player that show the maze's colours, 640 ×
  360, one sailor, spread 20 and strength 3; a script in the session, not
  kept):

  | Fog | Renderings | 0–32 px | 32–48 | 48–64 | 64–96 |
  | --- | --- | --- | --- | --- | --- |
  | 3 | 1 a second | 0.98–1.00 | 0.49 | 0.09 | 0.00 |
  | 50 | 1 a second | 0.97–1.00 | 0.40 | 0.05 | 0.00 |
  | 3 | 10 a second | 0.99–1.00 | 0.73 | 0.22 | 0.01 |
  | 10 | 10 a second | 0.98–1.00 | 0.59 | 0.12 | 0.01 |
  | 30 | 10 a second | 0.98–1.00 | 0.52 | 0.10 | 0.00 |
  | 50 | 10 a second | 0.97–1.00 | 0.45 | 0.08 | 0.00 |

  With spread 30 the maze shows out to about 64 pixels in any fog. With
  the light rendered anew once a second, the fog hardly mattered: a dim
  pixel was in a rendering or not for a whole second, and where it was, it
  came far more often than the fog took it. Rendered ten times a second,
  the fog decides how far the dim light shows, as it should. Three sailors
  show more of the dim light than one, each rounding at random on its own.
- Chosen: the light rendered anew at least ten times a second (`REDRAW`
  100 ms); spread 20 and strength 3 for the player, which shows two or
  three corridors around, enough to see where to go and not the way out.

- The size of the maze: with 8-pixel tiles, a 1920 × 1080 display held a
  maze of 119 × 65 rooms, far too large to find the way out. `draw.py`
  now draws tiles, player, torch and digits at the scales 1 to 4 (tiles of
  8 to 32 pixels), and the game takes the scale at which the maze is
  closest to 30 rooms across (`rules.rooms`), with speed, corner slip and
  light growing with it: scale 1 on 640 × 360 (39 × 21 rooms), 3 on
  1280 × 720 (26 × 14), 4 on 1920 × 1080 (29 × 16).
- At scale 4 on 1920 × 1080 with the strongest fog drydock draws there
  (about 4 a second over the whole display): the maze shows fully to about
  128 pixels around the player, two thirds of it at 128 to 192, with one
  sailor; with three, nine tenths. The player's light then sends some
  120,000 lines a round, which a sailor on localhost sends about 150 times
  a second, and costs about 4 ms a rendering.
