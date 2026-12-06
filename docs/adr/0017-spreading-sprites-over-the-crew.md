# 17. Spreading sprites over the crew by weight and load

Date: 2026-12-06

## Status

Accepted

## Context

[ADR 11](0011-several-sailors-draw-a-sprite.md) lets several sailors draw a
sprite, each sending all of its pixels in its own order, and leaves to the
captain how many sailors draw which sprite. That number is also how sprites
are weighted: one drawn by more sailors is renewed more often against the
fog.

Every sailor sends as fast as it can, all the time. So which sailors draw a
sprite does not change how much reaches the display in all; it changes how
the throughput is shared between sprites. If every sailor drew every sprite,
all sprites would be renewed equally often, but every sailor would get every
order and keep every sprite: with thousands of cannonballs that costs each
sailor's rendering and the captain's network, and adding sailors would not
spread that work.

What the captain does not know yet is how much a sailor can send; part 9 of
plan 0003 measures it. Until then all sailors count as equal.

## Decision

- A game gives each sprite a **weight**: the share of the crew that draws it,
  greater than 0 and at most 1. It is set when the sprite is placed, 1 by
  default. A sprite of weight `w` is drawn by `ceil(w × sailors)` sailors, at
  least one.
- A new sprite goes to the sailors with the least **load**, the opaque
  pixels of the sprites each draws; on a tie the sailor that logged in
  first.
- Every sailor gets every image. A sailor gets the orders for the sprites
  it draws, and a batch only when there is something in it for it.
- When a sailor logs in or goes, every sprite drawn by fewer sailors than
  its weight asks for is handed to more, by the same rule. The sailors it is
  handed to get its state as a batch of their own, between the game's ticks.
  Nothing else moves: a sprite keeps its sailors until it goes.
- A sailor that logs in with the seed of another is served, and the captain
  warns: the two would send their pixels in the same order.

## Consequences

- Games that set no weight behave as before: every sailor draws everything.
- A lost sailor's sprites are drawn by the others again, or still were if
  their weight gave them several sailors.
- Long-lived sprites do not move to a sailor that logs in later unless
  their weight asks for more sailors, so load evens out only as sprites come
  and go. Short-lived sprites, the many, even it out soon.
- Sailors of different power count the same; a measure of what each can
  send would weight the load (an open question of plan 0003).
- The weight travels from helm to captain beside the orders, not in the
  sailors' protocol: sailors never see it.
