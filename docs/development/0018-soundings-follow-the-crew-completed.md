# Soundings follow the crew

Status: completed

The large sizes of a sounding read 0 %: the rectangle was thousands of
sprites, and the sailors took longer to draw it than the captain waited
to read it. A sounding that ran before any sailor had come said nothing,
and the next came only after the interval
([ADR 36](../adr/0036-the-captain-takes-soundings-of-the-display.md), as
amended on 2026-12-17). Now a change of crew calls for a sounding, an
empty crew has a reach of 0, and the phones show how many sailors there
are ([ADR 37](../adr/0037-players-and-harbour-see-the-crews-numbers.md)),
and the reach says what share of the display it is.
Background: `crates/captain/src/bridge.rs` (when soundings run),
`crates/captain/src/crew.rs`, `pixelgischt::stats::Numbers`, the
controller in `crates/harbour/web/index.html`.

Status values: `open`, `in progress`, `done`.

| # | Part | Status |
| --- | --- | --- |
| 1 | The rectangle as one sprite, by `Fill` | done |
| 2 | A change of crew calls for a sounding | done |
| 3 | No sailors, reach 0 | done |
| 4 | The phones show the sailors | done |
| 5 | The reach as a share of the display | done |

## 1. The rectangle as one sprite, by `Fill`

Status: done

Goal: the sailors draw a sounding's rectangle at once, whatever its size.

- Measured on drydock with two sailors: a step of 8040 tiles reached the
  sailors 17 s late, a step's settling time being 2 s; 1 044 480 px read
  79 %, 2 058 240 px 0 %, and in another sounding 522 240 px 2 %.
- A new order `Fill { id, width, height, colour }`, an image of one
  frame of one colour, given by its size; no more pixels than an
  `Image` of one frame may carry. Sailors take it as such an image;
  the captain's chart and crew count and replay it as one.
- A step is `Clear`, a `Fill` of the rectangle's size, and one `Place`.
  The sizes stay in whole tiles of 16 pixels.
- Tests: the bytes of `Fill` in version 1; `fill` and its limits; the
  sailor draws it, replaces an image with it and refuses one without a
  frame shown or empty; the chart replays it and counts it, the crew
  counts it; a step is three orders.
- Check: on drydock as above, every size read again. Done: two
  soundings read 100 % at every size up to the whole display (drydock
  has no other clients), the sailors at most 0.5 s late.

## 2. A change of crew calls for a sounding

Status: done

Goal: the reach is measured again soon after sailors come or go.

- The crew counts its changes (a sailor logs in, a sailor leaves); the
  bridge sees the count.
- When it has changed and then stayed the same for 10 s, the next
  sounding is due at once; it runs as soon as nothing is played, and the
  interval counts from it. A change during a sounding calls for another
  after it, once the crew has settled.
- Tests, with a short settling time: a sailor joining brings a sounding
  before the interval; several joining one after another bring one;
  none during a game, one after it; a sailor leaving brings one too.

Built: `Crew::changes` counts joins and leaves and says when the last
was; `sounding::Rules::calm` (10 s); the bridge's `Due` holds when the
next sounding is due and the count at the last, and `sounding_due` asks
both. Tests in `bridge`: joining and leaving each bring one, five
joining 100 ms apart one after the calm, a sailor joining during a
lobby none until the lobby ends; in `crew`, the count.

## 3. No sailors, reach 0

Status: done

Goal: an empty crew is not measured and says so.

- Due without sailors, the captain takes no sounding: the reach is 0,
  as `Reach::About(0)` or a variant of its own, shown as `0 px`, with
  the time it was found.
- The figurehead is not paused for it.
- Tests: due without sailors gives reach 0 and draws nothing; the first
  sailor then brings a real sounding (part 2).

Built: `Reach::Empty` (`"empty"` in JSON), `Sounding::empty`; the
bridge's `sound` takes it without drawing or reading when the crew has
no sailors. harbour shows it as `0 px, no sailors`, the phone as
`reach 0`; any scene is over it. The figurehead still makes way for it
and starts anew: without sailors nobody sees that, and keeping it
running would need a second path through the bridge. The end-to-end
test in `captain/tests/sounding.rs` now waits for the sounding its
sailor brings, as the one at start comes before the sailor.

## 4. The phones show the sailors

Status: done

Goal: players see how many sailors draw.

- `Numbers` gains `sailors`, how many are logged in; the captain fills
  it, gangway passes it to the phones as the other numbers.
- The controller's line of numbers shows it, as `3 sailors`; harbour's
  public page and the office's live page too.
- Tests: the numbers carry it, the phone message and the pages show it.

Built: `Numbers::sailors`, from the sailors the captain's statistics
list. The phone's line reads `crew 1.2k/s, 3 sailors`; harbour's `/stats`
and the office's live page `1.2 k px/s, 3 sailors` under Crew. The page's
script is checked for syntax only; no test runs it.

## 5. The reach as a share of the display

Status: done

Goal: the reach says how much of the display the crew holds.

- Beside the reach in pixels, its share of the display's pixels, as
  `1 607 680 px (78 %)`: on the phones, in the telemetry, on harbour's
  public page and the office's live page, and in the captain's log.
- Tests: the share for a reach, 0 and the whole display; the pages and
  the phone show it.

Built: `telemetry::percent` (whole percent, `<1` for some under half a
percent, half rounded up) and `Reach::pixels`; the display's pixels go
with each sounding (`Sounding::pixels`, in the telemetry and the trace)
and with the numbers (`Numbers::pixels`, the crew's display now). The
captain logs `reach about 1607680 px (78%) at 35%`; harbour shows
`about 1.6 M px (78 %)`, the phone `reach ≈1.6M (78%)`. An empty reach
stays `0 px, no sailors`, without a share.
