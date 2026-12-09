# Pioneer games

Status: draft.

Two games, sketched to find out what the engine has to offer before the captain and the protocol
between captain and sailors are designed. They are not meant to be finished games yet; the
details of play are open where they do not touch the engine.

The two turned out to need different models of what a sailor sends:

- **Sprite model**: the sailors send single sprites, each whole. Pixel Pirates works this way,
  and so does everything built so far: battery, wakes, the protocol. Sailors know only the
  sprites they draw; they need no picture of the whole field.
- **World model**: there is a world, a large picture of layered images and sprites that may
  change, and what is sent is a view of it, such as the area around a figure. The Labyrinth
  needs this. It is not designed yet; see [Labyrinth](#labyrinth).

The engine is built for the sprite model first. The world model is a map of tiles and dark
sprites, seen by lanterns ([ADR 26](../adr/0026-a-map-of-tiles-lit-by-lanterns.md)).

## Labyrinth

A single-player game, built as Irrpixel (see the end of this section).

- A maze covers the whole display. It is generated at random for every game.
- The player steers a figure that moves freely, pixel by pixel, and cannot pass walls.
- The figure starts at a random point; the exit lies at a random place on the edge of the
  display.
- Only the area around the figure is sent, fading with distance; nothing beyond a radius is
  sent.
- What the player has explored stays on the display until the fog covers it. Without fog,
  walking the whole field paints the complete maze; normally the explored part sinks back into
  the fog behind the player.
- Sizes of corridors and walls are open; they will follow from what reads well on a display.

### Why it needs a world

The first sketch put a point of interest on the figure, weighting the pixels of all sprites by
their distance to it, with the maze as one background image. That mixes things that do not
belong together:

- The point of interest acts on every sprite a sailor draws. In a game with several figures it
  would hide everything outside its radius, other players included.
- It mixes where something is seen with how much a sprite is worth sending.
- The figure's wake would have to take the colours of the maze beneath it, so every sailor would
  need the whole maze anyway.

Seen as a world instead: the sailors hold the world (maze and figure, composed by layers) and
send a **view** of it, an area with weights falling off from a centre that follows the figure.
What is sent at each place is the world's pixel there, so:

- The figure moving within the view needs no wake: where it was, the world shows the maze, and
  that is sent anyway.
- The view moving on leaves no wake either: what was seen sinks into the fog, as the game wants.
- Overlaps are settled by the world's layers, not by which sprite was written last.
- A world that changes, such as a maze that rebuilds itself, re-renders the views that touch the
  change.
- Work would be spread over the sailors by views, not by sprites.

Open: whether the world model stays a model of its own that a game chooses, or whether
everything becomes a world with views (a sprite in the sprite model being a view that covers
exactly its outline and clears behind itself). The Labyrinth waits until this is decided.

Decided in [ADR 26](../adr/0026-a-map-of-tiles-lit-by-lanterns.md): a game may have a world of a
map of tiles and dark sprites, seen by lanterns, with sprites drawn whole above it. The Labyrinth
is built as Irrpixel, for one player ([games/irrpixel](../../games/irrpixel/),
[plan 0006](../development/0006-irrpixel-completed.md)).

## Pixel Pirates

A game for two players: sea battles between sailing ships.

Since grown to up to eight players who come and go, with kills counted and no winner
([plan 0005](../development/0005-gangway-completed.md), part 6); the sketch below is where it
started.

- Each player steers a sailing ship. A ship cannot move freely: it has a heading, turns at a
  limited rate, and its speed depends on its heading against the wind.
- Ships fire cannons from their sides, port or starboard, across their heading; the guns need
  time to reload. Cannonballs fly straight and fall into the sea at the end of their range.
- Hits damage the other ship; how much and what sinks a ship is open.
- The sea is empty: islands or coasts would have to be drawn as well.
- Every sprite is sent whole, all pixels alike. The more cannonballs are in the air, the worse
  anything can be seen, as the sailors have to share their throughput among more sprites. That
  is part of the game.
- Hits and splashes are short animations.

What it asks of the engine:

- Many small sprites that appear, move and disappear often: creating, moving and removing one
  has to be cheap, both in the protocol and when rendering.
- Movement given as velocity: the captain says where a sprite starts, when, and how fast it
  moves; the sailor works out its positions itself. Captain and sailors need a common clock for
  that, so that the captain's hit detection sees what the display shows.
- Ships point where they sail: their image turns with the heading. Either one frame per
  direction (for instance 16 or 32), chosen with a frame change, or the sailor rotates the image
  ([ADR 10](../adr/0010-sprites-and-images.md) allows it).
- A turning ship changes heading and velocity every tick, so it gets a new trajectory every
  tick: cheap for two ships.
- Cannonballs fly a known distance: a sprite could be given the time it disappears, so the
  captain need not send a removal for each.
- Animations prepared on the sailors: a hit or a splash is delivered once as an image with
  several frames; the captain says where and when to play it, and the sailor steps through the
  frames by itself and removes it at the end.
- Spreading many sprites over several sailors, by their number of pixels; a sprite may be
  drawn by several sailors at once.
- A weight per sprite, so that ships are sent more often than cannonballs: drawn by more
  sailors ([ADR 11](../adr/0011-several-sailors-draw-a-sprite.md)).

### What Pixel Pirates showed

Written in Luau against the game interface (plan 0003, part 6;
[games/pirates](../../games/pirates/)):

- **Frames per direction are enough for ships.** 32 directions turn
  smoothly; a ship at full rudder sends a `Frame` and a `Move` about five
  times a second, a ship sailing straight nothing at all.
- **Velocities carry the game.** Only turns, wind changes, wrapping at the
  edge, shots, hits and splashes cause orders; a quiet sea sends nothing.
- **Hit detection at tick positions** works for cannonballs at 140 px/s
  (under 5 pixels a tick, hit radius 9). Much faster projectiles would
  need the game to test the path between ticks.
- **Sprites that travel together**, a ship and its bar, need the same
  `move` twice. Attaching one sprite to another could save orders and
  keep them together; not needed yet.
- **No text.** Score and names can only be printed to the log; digits as
  frames of an image would do for a score shown on the display.
- **Randomness** (`math.random`) differs from run to run and cannot be
  seeded from outside, so tests keep away from it. A seed handed in by the
  helm would make games repeatable.
- **Held controls.** The rudder is a value held until changed, which a
  keyboard in a terminal can give only as separate keys; the controllers
  of ADR 15 need a control that holds a value, such as a slider or a
  stick.
- **Small on a large display.** Ships of 24 pixels are small on 1920 x
  1080; scaling in the sailor would let games draw small images big.

## Requirements for captain and sailors

For the sprite model, gathered from Pixel Pirates:

- **Images once, by id.** Images, with all frames of an animation, go to the sailors once and
  are referred to by id afterwards.
- **Sprites.** A command creates a sprite showing an image: image id, frame, layer, position,
  and optionally a velocity from a point in time. Further commands change its velocity or frame,
  play an animation, or remove it.
- **Commands in batches per tick.** A sailor applies a batch whole and then publishes once, so
  every state on the display is consistent and wakes go out once per tick.
- **A common clock** for velocities and animations.
- **Display size** read from the display (`SIZE`) and handed to the game, which adapts to it.
- **Wakes in the world's colours**, black where there is no world
  ([ADR 26](../adr/0026-a-map-of-tiles-lit-by-lanterns.md)).
