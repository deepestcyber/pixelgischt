# 10. Sprites and images

Date: 2026-12-06

## Status

Accepted

## Context

Games put things on the display that move, change and disappear, and many of
them look alike: a hundred projectiles share one picture. The protocol between
captain and sailors ([ADR 9](0009-binary-protocol-with-postcard.md))
sends a picture once and then refers to it, so the two need separate names.
Earlier drafts called the picture "sprite" and the thing on the display
"instance", while the concept and the accepted ADRs already used "sprite" for
the thing on the display. Game engines such as Godot and pygame do the same:
a sprite is an object on the screen, the picture it shows is an image or
texture. These are general terms, not components, so they stay outside the
ship terminology of [ADR 3](0003-names-pixelgischt-and-ship-terminology.md).

## Decision

- An **image** is a picture: pixels that are a colour or transparent, with one
  or more frames of the same size. It goes to the sailors once and is referred
  to by its id. In code it is `pixelgischt::Image`.
- A **sprite** is something on the display, showing a frame of an image: a
  figure, a projectile, an explosion, the background. It has its own id, a
  position and perhaps a velocity, a layer, and it moves, changes or
  disappears as the game says. Any number of sprites can show the same image.
- How a sprite draws its image is the sprite's: it may draw it transformed,
  such as scaled or rotated. An image holds its pixels as they are.
- "Instance" is not used for sprites.

## Consequences

- Code, protocol and docs use "image" for what is sent once and "sprite" for
  what is placed, moved and removed; `IMAGE` and `PLACE` in the protocol
  follow this.
- Where a sailor draws a sprite, it holds a broadside rendered from the image
  as the sprite shows it; the wake belongs to the sprite.
- Transforms are allowed by this decision but not yet designed; they cost a
  re-render whenever they change, like a move.
