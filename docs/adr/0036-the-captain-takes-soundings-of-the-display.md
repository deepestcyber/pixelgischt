# 36. The captain takes soundings of the display

Date: 2026-12-14

## Status

Accepted

Amended by [ADR 37](0037-players-and-harbour-see-the-crews-numbers.md):
the reach goes to every phone and to harbour's public page too, not to
admins only.

Amends [ADR 5](0005-no-back-channel-from-the-display.md) (no back channel
from the display). Builds on
[ADR 11](0011-several-sailors-draw-a-sprite.md) (several sailors draw a
sprite), [ADR 32](0032-the-installations-settings-kept-in-harbour.md)
(the figurehead) and
[ADR 34](0034-input-telemetry-along-the-whole-path.md) (telemetry).

## Context

ADR 5 keeps pixelgischt blind: nothing reads from the display, and
neither engine nor games measure the fog. The blindness is the game.

Yet nobody knows how much a crew can show on a given display. The answer
depends on the sailors' connections, on how hard the other clients flood
the display, and on the display's size, and it changes during an event.
Game authors need a number to design for ("about N pixels stay
visible"), and the people running an installation need it to judge
whether their crew suffices. Pixelflut can read pixels back
(`PX <x> <y>` answers with the colour there), so the crew can measure it.

How much of a sprite must survive for people to still recognise it is not
known either. It is a question of perception, not of the network, and
has to be found out by looking.

## Decision

- **Only the captain measures, and only for itself.** Games stay blind:
  the game interface gets nothing of it, and no game can ask for it.
  ADR 5 holds for games and for the engine while a game plays.
- **A sounding** is the captain's measurement of the display:
  - The crew draws a rectangle of one plain colour as a sprite, spread
    over the sailors as any sprite is, so that it shows what the crew as
    a whole holds. It is one sprite of an image of that colour, sent as a
    `Fill` order, which names the image's size and colour in place of
    its pixels (2026-12-17).
  - After the rectangle has had time to settle, the captain reads a
    random sample of its pixels back from the display, on a connection of
    its own, as it connects to learn the display's size, and counts how
    many of them have the rectangle's colour: the **share** the crew
    holds at that size. The sailors only draw; they read nothing.
  - The rectangle grows step by step, from small to the whole display,
    its colour changing between two from step to step, so that what
    is left of the step before does not count.
  - From the shares over the sizes the captain finds the **reach**: the
    largest number of pixels the crew can draw that still keeps the
    share at or above the **threshold**.
- **The threshold** is the share of a sprite's pixels that must be ours
  for people to recognise it. It is found with a perception test on test
  images, made for this, and set in the captain's configuration with a
  default from that test.
- **Soundings run only while nothing is played**: once at start, then
  again at a set interval in place of the figurehead, which pauses for
  the few seconds a sounding takes. Never during a lobby or a game; a
  lobby opened during a sounding ends it at once.
- **A change of crew calls for a sounding** (2026-12-17): when a sailor
  logs in or leaves, the wait for the next sounding ends once the crew
  has stayed the same for 10 seconds, so that sailors coming one after
  another give one sounding. It runs as soon as nothing is played, and
  the interval counts from it.
- **Without sailors there is no sounding**: nothing is drawn, so the
  reach is 0, said as such, without measuring.
- **The captain reports it**: each sounding, its shares by size and the
  reach go to the log and with the telemetry to harbour (ADR 34), whose
  office shows the latest to admins.
- A display that does not answer reads gives no sounding; the captain
  says so in the log and carries on.

## Consequences

- Game authors and operators get a number for what a crew can show on a
  display, measured on the display itself.
- The blindness stays part of the games: no game can react to the fog.
  The concept's "No back channel" holds for the games only, and says so.
- Reading takes a connection of the captain's to the display for a few
  seconds, a few hundred pixels per step, beside the sailors' writing;
  while a sounding runs, the figurehead does not show.
- The protocol between captain and sailors gains one order, `Fill`, an
  image of one colour given by its size (2026-12-17). The rectangle was
  first drawn as sprites of a tile of 16 pixels showing one small image,
  to keep the bytes few; but the sailors' work grows with the square of
  their sprites, and a rectangle of thousands of tiles kept them busy for
  many seconds, so that the display was read before it was drawn and the
  large sizes read as 0 %. Otherwise the rectangle is a sprite like any
  other. The captain already reaches each display to ask its size; it now
  also reads from it.
- A sounding is a snapshot: the other clients change, and so does the
  reach. It describes the display at that time, not for good. A change
  of crew, the largest change the captain knows of, renews it.
- The threshold depends on what is drawn (a filled block, an outline,
  text, pixel art) and on the kind of fog; one number is a simplification
  that the perception test should show to be good enough, or not.
