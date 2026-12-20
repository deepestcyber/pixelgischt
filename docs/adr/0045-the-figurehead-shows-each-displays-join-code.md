# 45. The figurehead shows each display's join code

Date: 2026-12-20

## Status

Accepted

Builds on [ADR 20](0020-games-started-by-players-at-the-display.md)
(games started by players at the display), whose figurehead "shows the
display and how to join (its details come later)": these are the
details. Amends ADR 20 in one point: while nothing is played, the active
display changes by itself. Builds on
[ADR 32](0032-the-installations-settings-kept-in-harbour.md) (the
installation's settings kept in harbour) and
[ADR 36](0036-the-captain-takes-soundings-of-the-display.md) (soundings).
Planned in plan [0026](../development/0026-join-codes-completed.md).

## Context

A phone finds its display through a QR code posted next to it, which
opens `HARBOUR/d/NAME`. While nothing is played, the display itself is
the best place for that code: people look at it, and a printed code may
be missing, small or far away. shipyard prints the code in the terminal
for development; the captain draws nothing of the kind.

The code on the display should not be a plain one. Styled codes come from
an external generator, not part of pixelgischt: WYLTKM
(`github.com/deepestcyber/wyltkm`), hosted at `https://qr.deepcyber.de`.
It renders a PNG for a GET request: `/render.png?content=…&text=…&design=…&width=…`,
with text above and below the code and a design's colours and shapes.
The content is the display's address, so the image differs per display.

Games run in a sandbox without network and know only the images of their
manifest (ADR 13, ADR 35). An installation plays on one display at a
time, the active one, with the whole crew (ADR 20); displays without a
game get nothing. With several displays, only the active one would ever
show its code.

## Decision

- **harbour keeps the generator's address** per installation, as a
  template the admin enters in the office: an `https` URL with the
  placeholders `{url}`, the display's address on harbour (`HARBOUR/d/NAME`),
  `{display}`, its name, both filled in percent-encoded, and `{width}`,
  the width in pixels the captain wants for that display. Empty means no
  join code. The office shows each display's image from the template,
  with the width the captain would ask for, so the admin sees what the
  display will show. The captain
  gets the template with the displays after it logs in, and when it
  changes (ADR 32).
- **The image is a PNG, scaled by the generator to the display.** The
  captain asks for a third of the display's shorter side as `{width}`,
  at least 64 pixels; the generator draws from its vectors at that size.
  An image may come narrower than asked, never wider or higher than the
  display. SVG, rasterised by the captain, was weighed: it would need new
  crates (resvg) and parsing foreign SVG, for scaling the generator does
  as well.
- **Sharp modules are the generator's work.** A module a whole number of
  pixels wide needs the image's width in modules, which only the
  generator knows (text and side text are part of the layout). WYLTKM is
  to get a parameter that rounds the width down to a whole number of
  pixels per module; the template sets it. pixelgischt stays with any
  generator that answers a PNG for a URL.
- **The captain fetches the images**, one per display, when it gets the
  displays or the template, when a display's size changes, and again
  every hour; it keeps the last one
  that came, so a generator that is down later changes nothing. An image
  is a PNG of at most 1 MiB and at most 1024 × 1024 pixels; anything else
  counts as none. Without an image, the captain makes a plain code itself
  (qrcodegen, which it has), one pixel per module, black on white with
  its quiet zone, so a display always shows how to join.
- **The figurehead gets the code as an image**, `pg.images.join` (one
  frame, like an image of its manifest), and the display's name and
  address as `pg.join`, `{ display, url }`. Only the figurehead gets them;
  other games see neither. The figurehead decides how to show the code:
  `games/tracer` lets it wander over the display, so that the fog never
  covers it in the same place for long.
- **While nothing is played, the active display changes in turn** every
  `rotate` seconds, an installation setting in harbour (60 by default, 0
  for never), through the displays in their order. The crew moves as it
  does between games, and the figurehead starts anew there with that
  display's code. A lobby opened on a display makes that one active, as
  before, and stops the turns until the installation is free again. A
  sounding counts for the display it was taken on, and is taken on the
  display active at its time.

## Consequences

- Every display shows its own code while nothing is played, one after
  the other, with the whole crew; a display waits `rotate` seconds times
  the number of the others for its turn.
- The generator stays outside: its look, designs and versions are not
  pixelgischt's. pixelgischt depends on it only for the look; without it
  the plain code shows.
- harbour's office loads the images from the generator in the admin's
  browser, the captain from its computer: the generator learns the
  displays' addresses, which are public anyway.
- helm learns images that come from the captain rather than from the
  game's directory, and the game interface gets `pg.join` and the image
  `join` for the figurehead.
- The images are scaled by the generator, not by pixelgischt: until
  WYLTKM rounds to whole modules, edges may be blurred at small sizes.
  The office shows the result.
- The size follows the display; following the reach of the soundings
  instead (smaller in little fog) is a later step that changes only the
  number put into `{width}`.
- Splitting the crew over several displays at once, each showing its
  code, stays open: it would break "one installation, one display" and
  needs an ADR of its own.
