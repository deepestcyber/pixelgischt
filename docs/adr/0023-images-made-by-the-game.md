# 23. Images made by the game

Date: 2026-12-08

## Status

Accepted

## Context

[ADR 22](0022-controller-layouts-images-and-phone-capabilities.md) lets a
game show its own images on the phones: PNG files of its manifest, sent to
each phone once per game, at most 256 KiB together. A game cannot show what
it makes while it runs: a ship it builds from several sprites, a player's
crest in their colour, a result, a map of the display.

Estimates, not yet measured: pixel art with few colours makes small PNGs,
about 1 KB for 32×32 pixels and 2–5 KB for 128×128; encoding one takes well
under a millisecond. Memory in gangway and in the browser is no concern at
a few MiB. What is scarce is airtime in the event WLAN: every image goes to
every phone, and ADR 19 relies on the phones' small input packets getting
through. A ship replaced once a second costs 50 phones about 1 Mbit/s; a
map of 10 KB five times a second about 20 Mbit/s. How much the input
suffers is to be measured in the field tests.

The PNG files of the manifest come from the game's author, anyone on
GitHub ([ADR 14](0014-games-loaded-from-github-by-anyone.md)), and go to the
phones' image decoders as they are.

## Decision

- **Canvases in Luau.** The script makes images: `pg.canvas(width,
  height)` gives a canvas of transparent pixels that it can paint, pixel by
  pixel, in rectangles, and with frames of the game's images drawn onto it
  at an offset, transparent pixels left out. Canvases live in the helm;
  their pixels count against the script's memory.
- **Pictures by name.** `pg.picture(name, canvas)` shows a copy of a canvas
  to the phones under `name`, as one frame or as several side by side;
  calling it again replaces the picture, `pg.picture(name, nil)` removes it.
  Pictures and the manifest's phone images share one namespace on the
  phones; a picture may not take the name of a manifest image. Controls
  show pictures as they show images (`image`, items of a `list`).
- **The helm encodes.** The helm encodes every image that goes to the
  phones as PNG itself, pictures and the manifest's phone images alike, so
  that the phones decode only files pixelgischt made.
- **Newest first.** Pictures do not go in the rig. The helm answers with
  the pictures a call made or removed; the captain keeps the newest of each
  name and passes changes to gangway; gangway keeps the newest of each name
  and sends a phone only the newest version it has not got. A picture
  replaced before it went out is not sent at all. A phone that comes back
  gets all current pictures.
- **A budget per phone.** gangway sends pictures to each phone at most at
  a rate it is configured with, 64 KiB/s by default; messages of the layout
  and settings go first. A phone that cannot keep up sees fewer versions of
  a picture that changes often, never a backlog.
- **Limits** against abuse, not against use: a picture at most 512×512
  pixels and 64 frames, at most 256 pictures and phone images, together at
  most 4 MiB of PNG. A game that breaks one fails. The 256 KiB limit of
  ADR 22 goes in this one.

## Consequences

- Games can show what they make: ships as the display shows them, crests,
  results, maps of the display.
- Images on the phones cost airtime in proportion to how often they change;
  the budget per phone bounds it, and the field tests (plan 0005 part 9) set
  its default.
- A picture that changes every tick reaches a phone at the rate its budget
  allows, not at the game's.
- The helm spends time painting and encoding within its tick budget; small
  pictures cost little, large ones replaced often are the author's choice.
- The protocols between helm, captain, gangway and phone grow by pictures
  and their removal, outside the rig.
- Canvases could later become images for the display too; that is left to
  its own decision.
