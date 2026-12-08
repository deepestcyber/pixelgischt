# 26. A map of tiles, lit by lanterns

Date: 2026-12-08

## Status

Accepted

## Context

The Labyrinth of the [pioneer games](../games/pioneers.md#labyrinth), now
called Irrpixel, waits for a world model: a maze covers the whole display,
and what is sent is the area around the player, fading with distance. Two
ways within the sprite model fail:

- The maze as one large background image, with a point of interest on the
  player. A point of interest weights every sprite a sailor draws, and the
  player's wake would be drawn in the background colour across the maze.
- The maze as a sprite per tile. A display of 1920×1080 at 16 pixels a
  tile takes about 8000 sprites, far over the budget of about 1000 per
  sailor, and wakes would still erase to the background colour.

A maze is built from few kinds of pieces repeated on a grid. Points of
interest ([concept](../concept.md#pixel-order-and-points-of-interest)) are
the right idea for what to send, but they act on all sprites alike and stop
at a radius; with something to draw everywhere, they need neither. In the
dark, the player, torches and other things in the maze are to be seen only
where there is light; what tells the player how the game stands is to be
seen always.

## Decision

- **Map.** A game can lay a map: a grid of tiles over the display,
  `columns` × `rows` cells from the display's top left. A tile is a frame
  of one image from the manifest, the map's tile set; all cells are its
  frame's size. A cell holds a frame or nothing. The game sets the cells
  when it lays the map and changes single cells later. One map per game,
  below every sprite.
- **Dark sprites.** A sprite is either drawn whole, as sprites are now, or
  dark: part of the world, seen only where lanterns light it, like the
  map. A game chooses per sprite; dark is for things in the world (the
  player, torches, pickups), whole for what must always be seen, such as
  signs and counters.
- **Every sailor holds the world**: the map and all dark sprites, whatever
  their weight, as it holds every image. The captain sends the map whole
  to a sailor that logs in, and each change to all.
- **Lanterns.** A lantern is a point that lights the world: at a place,
  moving at a velocity like a sprite, or following a sprite. It has a
  spread (in pixels) and a strength. Its light falls off as a normal
  distribution with distance, without a radius: lanterns add up, and the
  light at a pixel says how often a sailor sends it, a pixel at full light
  several times a round, a dim one now and then, a dark one practically
  never. Lanterns can change their strength and go away by themselves, as
  sprites do.
- **What lanterns light is the world, composed by layers**: at a lit pixel,
  the sailor sends the topmost dark sprite's colour there, else the tile's,
  and nothing where neither is. Pixels covered by a sprite drawn whole are
  left out ([ADR 12](0012-layers-by-leaving-out-covered-pixels.md)); whole
  sprites are above the world.
- **Wakes.** A dark sprite leaves no wake: where it was, the world shows
  what is beneath it, and that is sent as far as there is light. A sprite
  drawn whole keeps its wake, drawn in the world's colours beneath it (dark
  sprites, else tiles), and in the background colour only where the world
  has nothing.
- What the display shows outside the light is whatever was sent there
  last, until the fog takes it.
- Points of interest go. Lanterns replace them.

## Consequences

- Irrpixel can be built: a maze of tiles, the player a dark sprite with a
  lantern following it, torches dark sprites with lanterns the player sets
  down, which dim and go out, the time taken a sprite drawn whole.
- The protocol gains orders for the map and for lanterns, and a sprite
  says whether it is dark; the captain keeps all of it in its chart, so late
  sailors get it; the game interface gains `pg.map`, `pg.lantern` and
  `dark` for sprites. The protocol stays at version 1 while nothing has
  been released.
- Dark sprites go to every sailor, so their weight does not spread them
  over the crew; a game with many of them pays for it on every sailor.
- A sailor renders the lit pixels anew as lanterns and dark sprites move or
  the map changes; how often, and how far out a dim pixel is still worth
  computing, are tuning, not part of this decision.
- Every sailor sends the light of every lantern, so more sailors make the
  lit area brighter against the fog, as with sprites of full weight.
  Spreading lanterns over the crew can come later.
- The sailor's `--poi` options for standing alone, and the radius of
  points of interest, go.
- The open question of the pioneer games, whether everything becomes a
  world with views, is answered for now: a game has sprites drawn whole
  and may have a world of a map and dark sprites, seen by lanterns.
