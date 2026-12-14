# 5. No back channel from the display

Date: 2026-12-04

## Status

Accepted

Amended by [ADR 36](0036-the-captain-takes-soundings-of-the-display.md):
the captain reads samples back to measure what its crew holds; games stay
blind.

## Context

Other clients draw on the same Pixelflut canvas, so how visible a sprite is
varies across the field. This fog is the central game mechanic: games are
built around lack of information. Pixelflut can read pixels back:
`PX <x> <y>` without a colour returns the current colour.

## Decision

pixelgischt never reads from the display.

- No component sends pixel read commands to the display.
- Neither engine nor games measure the fog or derive it from what the display
  shows.
- How visible a sprite is, is up to how much effort the game puts into it:
  number of sprites, pixel order and points of interest.

## Consequences

- The blindness is part of the game; game design works with it, not around it.
- All connection capacity to the display goes to writing pixels.
- Games cannot react to how well they can be seen. Their design has to work
  without that knowledge.
- Testing whether output reaches the display needs the development display,
  which can be inspected directly; this ADR covers only the real display.
