# Soundings

Status: completed

The captain measures how much of the display its crew holds: it has the
sailors draw a rectangle of one colour, reads a sample of its pixels
back itself, and from the shares over growing rectangles finds the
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
| 1 | Test images for the perception test | done |
| 2 | The threshold, from the user's test | done |
| 3 | The captain reads | done |
| 4 | The captain sounds | done |
| 5 | Reported: log, telemetry, harbour's office | done |
| 6 | Docs: concept, protocol | done |

## 1. Test images for the perception test

Status: done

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

Built: [tools/perception](../../tools/perception/README.md), one page
that makes the images in the browser from a seed, shows them and keeps
the answers, instead of image files and a sheet. Sprites: filled shapes,
outlined shapes, irrpixel's digits, pixel pirates' ship heading one of
eight ways; fog: black, random colours, flat rectangles, half-drawn
patterns. Each trial shows the sprite near the middle of a display of
the size given, for a few seconds, ours and the fog changing ten times
a second (or one still frame), then asks what it was out of the kind's
choices: forced choice, so that right answers above chance tell
recognition and the viewer need not judge it. The page saves the
answers as a file and evaluates the files of several viewers together:
right answers corrected for guessing, per share, and the share at which
they reach one half, by kind of sprite and of fog. The lit corner of
irrpixel's maze was left out: it has no clear choices to ask for. For a
real screen from a distance the page runs full-screen on any screen or
on the display itself, so drydock is not needed. Checked: the trials,
shares, sprites, fogs and evaluation with node outside the repository,
the frames by screenshots.

## 2. The threshold

Status: done

Goal: the captain's default threshold comes from people looking.

- The user runs the test with the images of part 1.
- The result goes here: the share per kind of sprite and fog, and the
  one default the captain uses; if the kinds differ too much for one
  number, an amendment to ADR 36.

Built: the user ran the test twice on 2026-12-14 and 2026-12-15 on a
screen of 1920 × 1080 pixels, live, sprites at scale 2, 3 seconds each:
first all kinds and fogs once at 5 to 90 % (128 answers), then noise and
patterns three times at 15 to 60 % (192 answers).

- Black and flat blocks of colour hide nothing: even 5 % was seen almost
  always. A calm background lets each of our pixels stand out, and the
  eye gathers them over the changing frames. The threshold comes from
  noise and patterns.
- Both rounds together, noise and patterns, 256 answers; the shares at
  which a sprite is recognised half the time and reliably (50 % and 80 %
  of the fitted curve):

  | | 50 % | 80 % |
  | --- | --- | --- |
  | all | 25 % | 37 % |
  | noise | 29 % | 36 % |
  | patterns | 20 % | 34 % |
  | filled shape | 16 % | 17 % |
  | digit | 23 % | 28 % |
  | ship | 25 % | 29 % |
  | outline | 48 % | 50 % |

- **The captain's default threshold: 35 %**, at which digits and ships
  are recognised reliably in noise. One number will do; the kinds differ,
  which game authors should know: filled shapes hold with far fewer of
  their pixels than thin outlines, which need about half.
- One viewer, at one screen: others, the real display and its distance
  may give other numbers. The test page evaluates the files of several
  viewers together, to check it.
- The page's evaluation now fits the curve itself (50 % and 80 %),
  instead of the share at which single shares first reach one half,
  which jumped with few answers.

## 3. The captain reads

Status: done

Goal: the captain reads a sample of pixels back from the display and
counts those of a colour.

- Beside `display::survey`, which connects and asks the display's size:
  a connection kept for a sounding, and a function that reads a sample
  of pixels in a rectangle (how many, a seed for which) with `PX x y`
  and counts those with the colour asked for.
- The reads sent at once and their answers read after, with a time
  limit; a display that does not answer in time, or answers what does
  not parse, counts as not answering.
- Tests against drydock, which answers reads: all ours, none ours, with
  fog; a display that does not answer.

Built: `pixelgischt::sounding`, apart from `display`. `pick` chooses
different pixels of a rectangle at random from a seed (all of a small
one). `sample` reads them over a connection from `display::connect`,
256 reads sent at once and their answers read before the next, and
counts those of the colour (`PX x y rrggbb`, an alpha the display adds
left out): `Sample { read, ours }` and its share. Answers are matched to
the pixels asked for, lines that are none skipped up to 100; it gives up
after `SAMPLE_TIMEOUT` (5 s) as `Silent` with what was answered, and an
answer that does not parse is `Garbled`. Tested against a display made
in the test (several chunks, greeting, silence, garbled, closed) and
against drydock: a red rectangle all ours, beside it none, and after as
many fog pixels as it has about 1/e of it left. pixelgischt's tests now
use drydock, as the captain's do.

## 4. The captain sounds

Status: done

Goal: the captain finds the reach of its crew on the display.

- A sounding: the rectangle as a sprite drawn by the whole crew,
  growing in steps, its colour changing between two from step to step,
  a time to settle, then the captain's sample; it ends at the whole
  display or once the share falls under the threshold.
- The reach from the shares over the sizes, between two steps by
  interpolation.
- When: once at start and every so often while only the figurehead
  runs, which pauses meanwhile; a lobby opened during a sounding ends
  it. Configuration: the threshold and the interval (none to turn it
  off).
- Tests against drydock with fog of known density: the shares fall as
  the rectangle grows, the reach lies where expected; a lobby ends the
  sounding; a display that does not answer reads gives none.

Built: `captain::sounding` and the bridge's `sound`.

- The rectangle is made of sprites of a tile of 16 pixels, one image for
  all, so that even one the size of the display costs the sailors one
  small image; a display smaller than a tile is its own rectangle. The
  sizes double in area from one tile to the whole display in whole
  tiles, in the middle, as near its proportions as tiles allow (on 1920
  × 1080: 256 pixels to 1920 × 1072 in 14 sizes). The two colours are
  `e8247b` and `24e8b0`, changing with each step.
- Each step clears what was drawn, draws the rectangle, waits `settle`
  (2 s) while the bridge hears calls, and reads 400 pixels on a
  connection the captain opens to the display for the sounding
  (`sounding::line`, `Lead`).
- Which sizes: a binary search (`Search`), as the share falls while the
  rectangle grows. It starts in the middle of the sizes and halves the
  range until it has two sizes next to each other, one at or above the
  threshold and one under, or an end of the range: 4 steps of 2 s for
  the 14 sizes of 1920 × 1080, not up to 14 as first built, which would
  take up to half a minute. The steps are kept by size.
- The reach: `Less` than the smallest rectangle, `About` between the
  step before and the first under the threshold by interpolation, or
  `All` of the display. The log says each sounding:
  `sounding of display hall: 256 px 100%, ... reach about 3354 px at 35%`.
- When: while nothing is played (no lobby, game, game over or queue).
  The first at start, then every `--sound-every` minutes (15; 0 for
  none): the figurehead ends for it, as for a game, and starts anew
  after. A lobby or a move ends a sounding at once and nothing is told;
  so does a display that cannot be read, which the log says.
  `--sound-threshold` sets the threshold (35 %).
- `Bridge` gets `soundings: Option<Soundings>`, with the rules, how to
  open the connection and what to do with each sounding (for part 5).
- Tests: the sizes, the steps' orders, the reach and the log line; the
  bridge with a lead made in the test whose share falls as the
  rectangle grows: the first sounding at start before the figurehead,
  its steps and reach, again after its time, none when the display
  cannot be read or falls silent, a lobby ending one. End to end with
  drydock and a sailor: the captain reads back all of what the sailor
  draws, every step, and the figurehead follows. Fog of a known density
  is tested in part 3; against a sailor drawing as fast as it can, its
  share cannot be foretold.
- Found on the way: with the machine fully loaded (tests and builds at
  once), a step's rectangle may reach the display only after 300 ms;
  read before, it shows none of it. The end-to-end test waits 1 s; the
  captain's default is 2 s.

## 5. Reported

Status: done

Goal: admins and the log tell the reach.

- A log line per sounding: shares by size, the reach, the threshold.
- The latest sounding with the telemetry to harbour (ADR 34); the
  office's telemetry page of the installation shows it.

Built:

- The log line came with part 4.
- `pixelgischt::telemetry` gets `sounding: Option<Sounding>`: the
  display, its `age` in seconds as the telemetry leaves the captain, the
  threshold, the steps (pixels and share, at most 40) and the reach;
  `Reach` moved here from the captain, as `{"about": n}` in JSON. The
  check takes a proper display name, at most 40 steps and shares from 0
  to 1.
- The logbook keeps the last sounding with when it was taken, puts it
  in the telemetry with its age, and writes a `sounding` line to the
  trace (`docs/trace.md`).
- The office's telemetry page has a section Display: the reach, the
  threshold, how long ago, and each step's share, those under the
  threshold marked.
- Tests: the check and JSON of the telemetry, the captain's sounding as
  telemetry, the logbook's trace line and age, harbour's view (reach,
  age, marks), and the office page with a sounding posted, one refused
  and none.

## 6. Docs

Status: done

Goal: the docs say what is read, by whom, and that games stay blind.

- [concept.md](../concept.md), "No back channel": blind games, the
  captain's soundings.
- [protocol.md](../protocol.md): the telemetry's field; the captain's
  configuration. The protocol between captain and sailors does not
  change.

Built: concept.md's "No back channel" says that games stay blind and
only the captain reads, to measure, and describes soundings, threshold,
reach, when they run and the two options. protocol.md's
`POST /api/telemetry` has the sounding's JSON and what harbour refuses.
The captain's `--help` tells the options, `docs/trace.md` the trace
line (part 5).
