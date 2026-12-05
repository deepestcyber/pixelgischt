# Pioneer games

Status: draft.

Two games, sketched to find out what the engine has to offer before the captain and the protocol
between captain and sailors are designed. They are not meant to be finished games yet; the
details of play are open where they do not touch the engine.

## Labyrinth

A single-player game.

- A maze covers the whole display. It is generated at random for every game.
- The player steers a figure that moves freely, pixel by pixel, and cannot pass walls.
- The figure starts at a random point; the exit lies at a random place on the edge of the
  display.
- Only the area around the figure is sent: a point of interest sits on the figure, so the figure
  and the maze around it are visible, fading with distance, and nothing beyond its radius is
  sent.
- What the player has explored stays on the display until the fog covers it. Without fog,
  walking the whole field paints the complete maze; normally the explored part sinks back into
  the fog behind the player.
- Sizes of corridors and walls are open; they will follow from what reads well on a display.

What it asks of the engine:

- One background sprite the size of the display, the maze, delivered once.
- One small sprite, the figure, above the background.
- A point of interest that follows the figure every tick.
- The wake of the moving figure takes the colour of the background beneath it, not black;
  otherwise the figure would cut holes into the maze.
- No wake when the point of interest moves on: the background stays where it was drawn.
- Rendering the background only within the reach of the point of interest, not all of its
  pixels, as it is re-rendered whenever the point moves.

## Duel

A game for two players.

- Each player steers a figure that moves freely over the field and fires projectiles in any
  direction around it. Whoever hits the other wins.
- The field is empty: obstacles would have to be drawn as well.
- Moving and aiming are separate controls, perhaps with firing on its own (auto shooter).
- No points of interest: every sprite is sent whole, all pixels alike.
- The more projectiles are on the field, the worse anything can be seen, as the sailors have to
  share their throughput among more sprites. That is part of the game.
- Hits end in explosions.

What it asks of the engine:

- Many small sprites that appear, move and disappear often: creating, moving and removing one
  has to be cheap, both in the protocol and when rendering.
- Movement given as velocity: the captain says where an instance starts, when, and how fast it
  moves; the sailor works out its positions itself. Captain and sailors need a common clock for
  that, so that the captain's hit detection sees what the display shows.
- Animations prepared on the sailors: an explosion is delivered once as a sprite with several
  frames; the captain says where and when to play it, and the sailor steps through the frames by
  itself and removes it at the end.
- Spreading many sprites over several sailors, by their number of pixels.
- Perhaps later: a weight per instance, so that figures are sent more often than projectiles.

## Requirements for captain and sailors

Gathered from both games:

- **Sprites once, by id.** Sprite images, with all frames of an animation, go to the sailors once
  and are referred to by id afterwards.
- **Instances.** A command creates an instance of a sprite: sprite id, frame, layer, position,
  and optionally a velocity from a point in time. Further commands change its velocity or frame,
  play an animation, or remove it.
- **Layers.** A background below the sprites. Every sailor gets the background, so each can give
  the wakes of its own sprites the background's colours. Without a background, wakes are black.
- **Points of interest** as commands too, changing every tick.
- **Commands in batches per tick.** A sailor applies a batch whole and then publishes once, so
  every state on the display is consistent and wakes go out once per tick.
- **A common clock** for velocities and animations.
- **Display size** read from the display (`SIZE`) and handed to the game, which adapts to it.
- **Background colour** black, unless a background sprite says otherwise.
