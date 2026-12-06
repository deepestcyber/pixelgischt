# 12. Layers by leaving out covered pixels

Date: 2026-12-06

## Status

Proposed

## Context

Sprites have a layer ([protocol](../protocol.md)): where sprites overlap, the
higher layer is to be seen. Pixel Pirates needs it, for cannonballs and
splashes over ships.

The sailor does not send sprite after sprite. Every connection takes small
pieces from all broadsides in turn, so each sprite is spread over the whole
round ([plan 0002](../development/0002-sailor-completed.md)). Where two sprites
of one sailor overlap, both are sent over and over, and the display shows
whichever came last: the sprites flicker into each other. Writing the higher
layer last does not help: there is no last in a stream that never ends, and
several connections send at once.

Pixelflut has no layers of its own. What is on the display is what was
written last, and nothing reads it back
([ADR 5](0005-no-back-channel-from-the-display.md)).

## Decision

- A sailor renders each sprite without the pixels that a sprite on a higher
  layer covers: only the topmost sprite at a pixel sends it. Between sprites
  on the same layer, the higher sprite id is on top.
- When a sprite moves, changes its frame, comes or goes, the sprites below
  what it covered or covers now are rendered again: they lose or regain
  those pixels.
- A pixel left by a sprite joins the wake only if no other sprite of the
  sailor covers it now; otherwise that sprite sends it.
- Layers order only the sprites one sailor draws. Between sailors there is
  no order: where sprites of different sailors overlap, they flicker into
  each other as before.

## Consequences

- Overlapping sprites of one sailor show as the game means them, without
  flicker and without sending covered pixels at all.
- Moving a sprite costs more: besides itself, each sprite it passes over is
  rendered again, twice for each move that changes what is covered.
- With several sailors drawing a sprite ([ADR 11](0011-several-sailors-draw-a-sprite.md)),
  overlapping sprites are layered right only where the same sailors draw
  both. The captain can keep it so by handing sprites that overlap to the
  same sailors, such as a ship and the cannonballs near it; whether it has
  to is open until there are several sailors (plan 0003, part 7).
- A wake from one sprite no longer blackens another sprite of the sailor.
