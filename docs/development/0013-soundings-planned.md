# Soundings

Status: planned

The captain measures how much of the display its crew holds: it has the
sailors draw a rectangle of one colour, has one sailor read a sample of
its pixels back, and from the shares over growing rectangles finds the
reach, the most pixels the crew can draw that stay recognisable
([ADR 36](../adr/0036-the-captain-takes-soundings-of-the-display.md)).
Games stay blind ([ADR 5](../adr/0005-no-back-channel-from-the-display.md)).
Background: the [protocol](../protocol.md) between captain and sailors,
[ADR 11](../adr/0011-several-sailors-draw-a-sprite.md) (several sailors
draw a sprite), [ADR 34](../adr/0034-input-telemetry-along-the-whole-path.md)
(telemetry), drydock's fog ([plan 0001](0001-dev-display-completed.md)).

Status values: `open`, `in progress`, `done`.

| # | Part | Status |
| --- | --- | --- |
| 1 | Test images for the perception test | open |
| 2 | The threshold, from the user's test | open |
| 3 | Sailors read: order and report | open |
| 4 | The captain sounds | open |
| 5 | Reported: log, telemetry, harbour's office | open |
| 6 | Docs: concept, protocol | open |

## 1. Test images for the perception test

Status: open

Goal: the user can find out from how many of a sprite's pixels on it
people recognise it.

- A script that makes the test images: sprites of several kinds (a
  filled block, an outline, digits or a word, pixel art such as a ship of
  pixel pirates, a lit corner of irrpixel's maze), each with a share of
  its pixels kept, from 5 % to 90 %, and the rest replaced by fog.
- Fog of several kinds, as other clients make it: random colours, flat
  areas of other colours, stripes and patterns, half-drawn images.
- Shown at display size, scaled up by whole multiples without smoothing,
  in a shuffled order with a key kept apart, so that who judges does not
  know the share.
- A sheet to note per image whether it was recognised, and a short way
  to evaluate it: per kind, the share at which most recognised it.
- Perhaps also a way to show them on drydock, for a look at a real
  screen from a distance.

## 2. The threshold

Status: open

Goal: the captain's default threshold comes from people looking.

- The user runs the test with the images of part 1.
- The result goes here: the share per kind of sprite and fog, and the
  one default the captain uses; if the kinds differ too much for one
  number, an amendment to ADR 36.

## 3. Sailors read

Status: open

Goal: a sailor reads pixels back from the display on the captain's order.

- An order: read a sample of pixels in a rectangle (where, how many, a
  seed for which, the colour to count).
- A report: how many pixels were read, how many had the colour, how
  many did not answer.
- The sailor sends `PX x y` on its connection to the display and reads
  the answers, without holding up its writing longer than needed; a
  display that does not answer within a time counts as not answering.
- Tests against drydock, which answers reads: all ours, none ours, with
  fog; a display that does not answer.

## 4. The captain sounds

Status: open

Goal: the captain finds the reach of its crew on the display.

- A sounding: the rectangle as a sprite drawn by the whole crew,
  growing in steps, its colour changing between two from step to step,
  a time to settle, then one sailor's sample; it ends at the whole
  display or once the share falls under the threshold.
- The reach from the shares over the sizes, between two steps by
  interpolation.
- When: once at start and every so often while only the figurehead
  runs, which pauses meanwhile; a lobby opened during a sounding ends
  it. Configuration: the threshold and the interval (none to turn it
  off).
- Tests against drydock with fog of known density: the shares fall as
  the rectangle grows, the reach lies where expected; a lobby ends the
  sounding; without readers no sounding.

## 5. Reported

Status: open

Goal: admins and the log tell the reach.

- A log line per sounding: shares by size, the reach, the threshold.
- The latest sounding with the telemetry to harbour (ADR 34); the
  office's telemetry page of the installation shows it.

## 6. Docs

Status: open

Goal: the docs say what is read, by whom, and that games stay blind.

- [concept.md](../concept.md), "No back channel": blind games, the
  captain's soundings.
- [protocol.md](../protocol.md): the order and the report, and the
  telemetry's field; the captain's configuration.
