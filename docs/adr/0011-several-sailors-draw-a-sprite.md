# 11. Several sailors draw a sprite, each in its own order

Date: 2026-12-06

## Status

Accepted

## Context

pixelgischt hopes for many sailors: the more people start one, the more
powerful the crew. With many sailors and few sprites, most sailors would idle
if each sprite went to exactly one of them. So a sprite has to be drawable by
several sailors at once.

Several sailors could split a sprite's pixels between them, each sending its
share: no pixel twice in a round. That needs the captain to cut images into
shares, to cut them anew whenever a sailor comes or goes, and leaves holes
while a lost sailor's share is not yet handed on.

Or each sailor sends all of the sprite's pixels, in its own random order. The
sailors then cover different pixels at any moment and complement each other;
some pixels arrive twice. On a contested Pixelflut display a pixel is
overwritten by the fog sooner or later anyway, so a second copy is not wasted:
it renews the pixel, as a single client would by sending it again.

## Decision

- A sprite may be drawn by any number of sailors. Each of them gets the whole
  image and the same orders for that sprite, and sends all its pixels.
- Every sailor sends in its own random order: its seed is its own, drawn at
  random, never shared with another sailor. A fixed seed is for tests only.
- Images and sprites are not split between sailors.
- How many sailors draw a sprite is the captain's choice. It is also how the
  captain weights sprites: one drawn by more sailors is sent more often.

## Consequences

- Redundancy comes by itself: a lost sailor leaves the sprite drawn by the
  others, only less often, until the captain hands it to another.
- Captain and sailors stay simple: a sailor treats a sprite the same whether
  it is alone with it or not.
- Each sailor drawing a sprite sends its wake; wakes stay sent once per
  sailor, not once in all.
- Copies of the same pixel within a round are accepted; with few sailors per
  sprite they cost little, with many they renew the sprite faster against
  the fog.
