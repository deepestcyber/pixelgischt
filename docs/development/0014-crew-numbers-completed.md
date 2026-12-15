# The crew's numbers

Status: completed

The players and harbour see three numbers side by side: how many pixels
the scene asks for, how many pixels a second the crew sends, and the
reach of the last sounding
([ADR 37](../adr/0037-players-and-harbour-see-the-crews-numbers.md)).
Games stay blind ([ADR 5](../adr/0005-no-back-channel-from-the-display.md),
[ADR 36](../adr/0036-the-captain-takes-soundings-of-the-display.md)).
Background: the sailors' statistics
([ADR 21](../adr/0021-sailor-statistics-self-reported-summed-by-the-captain.md)),
lanterns ([ADR 26](../adr/0026-a-map-of-tiles-lit-by-lanterns.md)), the
[protocol](../protocol.md) between gangway and phones, and
[plan 0013](0013-soundings-completed.md).

Status values: `open`, `in progress`, `done`.

| # | Part | Status |
| --- | --- | --- |
| 1 | The scene's pixels | done |
| 2 | The crew's numbers in the captain | done |
| 3 | The phone's line | done |
| 4 | harbour: statistics page and office | done |
| 5 | Docs | done |

## 1. The scene's pixels

Status: done

Goal: the captain knows how many pixels a round of the scene sends.

- From the chart, at a time: the opaque pixels of every light sprite
  (drawn whole), once each, clipped to the display, plus the lit world:
  over the display, the light of all lanterns at each pixel where there
  is world (a map tile or a dark sprite), summed. The light falls off as
  the sailors compute it; the sum may go over a coarse grid if a full
  pass is too slow for once a second on 1920 × 1080.
- Tests: sprites alone, overlapping, partly off the display; a lantern
  over the map, two lanterns adding up, a lantern where there is no
  world; the time it takes on a large display.

Built: `Chart::scene(now, size)`.

- The chart keeps each image's frames decoded beside its order, to count
  by. Sprites drawn whole count their opaque pixels on the display, once
  each, with the frame they show at `now` (animation, `Frame`) and gone
  once expired or animated away; overlapping sprites count each, as each
  is sent.
- The lit world goes as the sailors light it: each lantern's area with
  the lanterns that meet it, a pixel in the first area it lies in, light
  at or above `DIM`, where there is a dark sprite or a map tile and no
  sprite drawn whole. Its light is added, the expected copies a round.
- Shared with the sailor rather than copied: `Animation` (the frame at a
  time) moved to `pixelgischt::motion`, the map's colour at a pixel to
  `pixelgischt::protocol::tile_at`.
- Time: 20 ms in a release build on 1920 × 1080 with a full map, 20
  lanterns of spread 40 and strength 3 and 200 sprites (about 600 000
  pixels); 0.6 s unoptimised. A full pass, no coarse grid.
- Tests: sprites alone, half transparent, overlapping, partly and wholly
  off the display, moving off; the frame shown, animated away, expired;
  dark sprites without light; one lantern against `strength · 2π ·
  spread²`, two apart and in one place, in a corner, covered by a
  sprite, following a sprite and gone with it; no world, an empty map,
  a dark sprite lit.

## 2. The crew's numbers in the captain

Status: done

Goal: the numbers in one place, about once a second, on their way out.

- Scene from part 1, rate as the sum of the sailors' pixels a second
  (the stats' rates), the reach of the last sounding with its age.
- They go with the stats (harbour's public page), with the telemetry
  (office) and through gangway to the phones.
- Tests: the numbers from a crew and a chart made in the test; none for
  the reach before the first sounding; the age growing.

Built:

- `pixelgischt::stats::Numbers { scene, rate, reach, sounded }`, in JSON
  `{"scene":…,"rate":…,"reach":{"about":…},"sounded":120}`; `reach` and
  `sounded` `null` before the first sounding. `Stats` and `Telemetry`
  each carry it, so harbour's public page and the office have it, and
  gangway has it with the stats for the phones (part 3).
- `Crew::scene()` counts on the crew's display with the chart, under the
  crew's lock: up to some 20 ms on a full scene, once per round of the
  stats thread, which may hold back a tick that long.
- `Logbook::sounded()` gives the last reach and its age.
- The stats thread makes the numbers each `TALLY_INTERVAL`, 2 s, not
  each second as first planned: the rates come with the sailors'
  tallies at that pace.
- Tests: the JSON; the scene on the crew's display, after a move, after
  `Clear`; the reach and age from the logbook; the rate summed, with and
  without a sounding, a sounding without steps.

## 3. The phone's line

Status: done

Goal: every phone shows the numbers in one line.

- gangway sends them to each phone after the welcome and when they
  change, at most once a second: a new message, e.g.
  `{"crew":{"scene":12345,"rate":800000,"reach":{"about":30000},"sounded":120}}`.
- The controller shows one small line, for players and everyone else:
  e.g. `scene 12 k px · crew 800 k px/s · reach ≈30 k px (2 min)`; the
  scene marked when over the reach. Mobile first, in the page's pixel
  style.
- Tests: gangway sends it on welcome and on change, not more often; the
  page renders the line (checked in a headless browser, screenshot).

Built:

- The board keeps the numbers from the statistics as part of the game
  state the phones follow; they outlast games. gangway sends
  `{"crew":{"scene":12000,"rate":800000,"reach":{"about":30000},"sounded":120}}`
  after the welcome once the captain sent statistics, and whenever they
  change: every 2 s while the sounding's age counts up.
- The page shows one line at the bottom, for everyone, the controls and
  screens above it: `scene 42k · crew 812k/s · reach ≈31k · 2 min`, all
  in pixels; `reach <256`, `≈31k`, `all 2.1M` or `–`. The scene turns
  pink once it is larger than the reach. With units the line did not
  fit 390 pixels; it goes without them.
- Checked in headless Chromium at 390 × 844 and 844 × 390, with a
  controller laid out: the controls end above the line. Found there: a
  missing reach marked the scene; fixed.
- Tests: gangway's message in JSON; a phone gets none before the
  statistics, then the numbers, not again for the same ones or with a
  new game, again when they change; a phone that comes later gets them
  after its welcome.

## 4. harbour: statistics page and office

Status: done

Goal: harbour shows the numbers to anyone and to admins.

- The public statistics page: the card "Now" gets scene, crew rate and
  reach with its age.
- The office's telemetry page of the installation: the same, beside the
  sounding.
- Tests: both pages with the numbers, without a reach, escaped.

Built:

- `harbour::telemetry::crew` makes the numbers ready to show for both
  pages: `42.0 k px`, `812.3 k px/s`, `under 256 px` / `about 30.5 k px`
  / `all 2.06 M px` or `–`, the sounding's age added to that of the
  statistics or telemetry, and whether the scene is over the reach. The
  sounding's reach on the office page now reads the same way.
- The public statistics page: the card "Now" has Scene (marked when
  over the reach), Crew, Reach and Sounded, with a note on what they
  mean. The office's telemetry page: a card Crew in the section Display,
  marked "scene over reach".
- Checked in headless Chromium at 390 pixels wide.
- Tests: the view with and without a reach, a sounding without steps,
  over and not; the statistics page with the numbers and without; the
  JSON and page through harbour's API; the office page with the numbers
  posted.

## 5. Docs

Status: done

- [concept.md](../concept.md): the numbers players see; games stay
  blind.
- [protocol.md](../protocol.md): the phone's message, the stats' and
  telemetry's fields.

Built: concept.md, after the soundings: what people see and the games
do not, the scene, rate and reach, the mark. protocol.md: the phone's
`crew` message, `numbers` in `POST /api/stats` and `POST /api/telemetry`.
