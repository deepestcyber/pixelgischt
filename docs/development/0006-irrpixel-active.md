# Irrpixel

Status: active

Irrpixel is the Labyrinth of the [pioneer games](../games/pioneers.md#labyrinth):
a maze over the whole display, generated for every game, and one player
who finds the way out in the dark. The player carries a light; torches
the player sets down light the maze for a while. What was lit
stays on the display until the fog takes it.

The engine gains what it needs:
[ADR 26](../adr/0026-a-map-of-tiles-lit-by-lanterns.md) (a map of tiles
and lit sprites, seen by lanterns; sprites drawn whole above). It answers
the world model of [plan 0003](0003-captain-active.md), part 8. Background: the
[game interface](../games/interface.md), the [protocol](../protocol.md),
[ADR 12](../adr/0012-layers-by-leaving-out-covered-pixels.md) (layers).

Status values: `open`, `in progress`, `done`.

| # | Part | Status |
| --- | --- | --- |
| 1 | Map: orders, chart, sailors hold it | done |
| 2 | Lanterns and lit sprites: the sailor sends what is lit | open |
| 3 | Wakes of whole sprites in the world's colours | open |
| 4 | Game interface: `pg.map`, `pg.lantern`, `lit` sprites | open |
| 5 | Irrpixel, the game | open |
| 6 | On drydock with fog: what reads well | open |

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

## 2. Lanterns and lit sprites

Status: open

Goal: the sailors send the world where lanterns light it.

- A sprite says whether it is lit; lit sprites go to every sailor,
  whatever their weight.
- Orders to place a lantern (position, velocity, time, spread, strength,
  or following a sprite), move it, change its strength, let it expire,
  remove it.
- The sailor renders the lit pixels into broadsides: per pixel, the light
  of all lanterns added, sent that often a round on average, in the colour
  of the topmost lit sprite there, else the tile; pixels covered by sprites
  drawn whole left out. Rendered anew as lanterns and lit sprites move.
- Tuning: how far out a pixel is worth computing, how often the light is
  rendered anew, how strength maps to copies. Measured, not guessed.
- Points of interest and the sailor's `--poi` options go.

## 3. Wakes of whole sprites

Status: open

Goal: a sprite drawn whole, moving over the world, leaves the world
behind, not black.

- A wake pixel takes the world's colour there (lit sprites, else tiles);
  the background colour only where the world has nothing.
- Lit sprites leave no wake.

## 4. Game interface

Status: open

Goal: games lay maps, light them and choose which sprites are lit.

- `pg.map{ image, columns, rows, cells }` and a way to change cells.
- `lit = true` for `pg.sprite`.
- `pg.lantern{ x, y, vx, vy, spread, strength, follow }` with `move`,
  `strength`, `expire`, `remove`, like sprites.
- Limits: cells, lanterns at a time. The helm checks them.
- `docs/games/interface.md` and the protocol updated.

## 5. Irrpixel

Status: open

Goal: the game, for one player.

- A maze generated at random for every game, as tiles; the exit on the
  edge.
- The player, a lit sprite, moves freely, pixel by pixel, and cannot pass
  walls; a lantern follows it.
- Torches, lit sprites with a lantern: the player sets one down; it dims
  and goes out after a while. How many and how long is play testing.
- What must always be seen, such as the time, as sprites drawn whole.
- A controller to steer and set torches; the game ends at the exit with
  the time taken.
- Sizes of corridors and walls follow from what reads well (part 6).

## 6. On drydock with fog

Status: open

Goal: numbers and pictures for the tuning of parts 2 and 5.

- Tile size, lantern spread and strength that read well in fog.
- Throughput per sailor with one and with several lanterns.
