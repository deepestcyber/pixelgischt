# Games see the crew and drop sprites

Status: completed

Games get two new things
([ADR 41](../adr/0041-games-see-the-crews-numbers-and-drop-sprites.md)):
the crew's numbers of
[ADR 37](../adr/0037-players-and-harbour-see-the-crews-numbers.md) through
`pg.crew()`, so that a game can fit its scene to the crew and the fog;
and sprites dropped on the display, drawn once more and then left without
a wake, through `"drop"` at the end of `animate` and `expire`, and
`pg.stamp`.

Background: `docs/games/interface.md` ("`pg`", "Sprites", "Limits"),
`docs/protocol.md` (orders, `End`), `crates/pixelgischt/src/game.rs`
(captain and helm), `crates/pixelgischt/src/protocol.rs`,
`crates/pixelgischt/src/stats.rs` (`Numbers`), `crates/captain/src/stats.rs`,
`crates/helm/src/deck.rs`, `crates/sailor/src/orders.rs`,
`crates/pixelgischt/tests/protocol_v1.rs`.

Status values: `open`, `in progress`, `done`.

| # | Part | Status |
| --- | --- | --- |
| 1 | ADR 41 accepted | done |
| 2 | `pg.crew()` | done |
| 3 | `Drop` in the protocol and the sailor | done |
| 4 | Drop in the captain and the helm: `"drop"`, `pg.stamp` | done |
| 5 | Docs, changelog, check on drydock | done |

## 1. ADR 41 accepted

Status: done

Goal: the user accepts ADR 41, or it is changed until they do. Nothing
else starts before.

Done: accepted on 2026-12-18 as written.

## 2. `pg.crew()`

Status: done

Goal: a game reads the crew's numbers.

- The helm's `Command::Tick` gains `crew: Numbers`, the numbers the
  captain last counted (ADR 37); `Start` gains them too, so that `start`
  sees them.
- `pg.crew()` returns `{ scene, rate, reach, sounded, sailors }`:
  - `scene`, `rate`: pixels a round, pixels a second; `sailors` a count;
  - `reach`: `{ pixels = N, kind = "about" | "less" | "all" }`, `nil`
    before the first sounding and when none was taken for want of sailors;
  - `sounded`: seconds since that sounding, `nil` with it.
  - The same numbers within a call; new ones when the captain counted
    anew.
- Tests: the helm gives a game the numbers of `Start` and of each tick;
  `reach` of each kind and `nil`; the captain passes on what it counted
  (a game sees `sailors` rise when a sailor logs in).

Done: `Command::Start` and `Command::Tick` carry `crew: Numbers`; the
captain takes them from the latest telemetry in `Notice`, which the
stats thread renews every `TALLY_INTERVAL`, 2 seconds; ADR 37 and
ADR 41 said about once a second and now say 2 seconds. `Game::load` takes them
for `start`, `Game::set_crew` for the ticks; `pg.crew()` builds a fresh
table from them on each call. `Reach::Empty`, a sounding without
sailors, gives no `reach` and no `sounded`. Tests: the helm's game sees
each kind of reach and none, from its start on; the helm's run passes
the numbers of `Start` and `Tick` to the game; the captain's bridge
hands the game what was counted before its start and while it runs.
`interface.md`, `concept.md` ("No back channel") and the changelog say
it.

## 3. `Drop` in the protocol and the sailor

Status: done

Goal: a sailor draws a dropped sprite once more, whole, and forgets it
without a wake.

- `End::Drop` at the end of `End`, `Order::Drop { sprite, t }` at the end
  of `Order` (protocol version 1, unreleased, grows in place). The bytes
  fixed in `protocol_v1.rs` stay; the new ones are fixed there too.
- The sailor, at `t` or at the end of an animation with `Drop`: draws
  the sprite as it is then, once, in full, after what it sent before, and
  then lets it go: no wake, no further rounds. A sprite dropped in the
  same batch it is placed in still gets drawn once.
- A dark sprite dropped goes as with `Remove`.
- Orders for a dropped sprite are treated as for an expired one: ignored
  for 3 seconds, errors after (`protocol.md`).
- Tests in the sailor: drawn once more then not again, no wake pixels;
  a moving sprite stays where it was at `t`; drop in the same batch as
  `Place`; `End::Drop` after the last frame; dark sprite; orders after
  the drop. `protocol.md` says it.

Done: `Order::Drop { sprite, t }` and `End::Drop`, their bytes fixed in
`protocol_v1.rs`. `Animation::over` gives when an animation is past its
last frame. The sailor keeps one due end per sprite, `Expire` or `Drop`,
the later order replacing the earlier; of that and an animation's end
the earlier counts. Dropping draws the sprite where it was at the drop
with the frame it showed then: moved there from where it was shown last
(that move leaves its wake, as any move), then `Battery::leave_behind`
sends its pixels once, in its colours, with the next salvo, and frees
its slot. In a salvo a pixel left behind wins over a wake pixel there;
pixels a sprite drawn whole covers stay that sprite's, so what is left
behind lies under every sprite, and those below it send what it
covered. The captain had to know the order to build, so part of part 4
came here: the chart keeps a drop like an expiry, replays it to sailors
that log in, prunes the sprite at the drop or at the end of an
animation ending in `Drop`, and leaves it out of the scene; the crew
sends `Drop` to the sprite's sailors only. Tests: battery (sent once in
its colours, no wake, off the display, covered, the one below),
sailor orders (drawn once more, moved before the drop, placed and
dropped in one batch, `End::Drop`, the earlier end, later orders
replace, dark, orders after), chart (replay, prune, scene), crew
(routing, load), motion (`over`).

## 4. Drop in the captain and the helm: `"drop"`, `pg.stamp`

Status: done

Goal: a game drops sprites.

- Helm: `s:animate(fps, "drop")`, `s:expire(seconds, "drop")` (the
  second argument left out stays `"remove"`), `pg.stamp{ ... }` with the
  fields of `pg.sprite`, giving `Place` and `Drop` at the same time and
  returning nothing. After a drop the sprite is gone to the game:
  `alive()` false, `position()` nil.
- Captain: done with part 3 (chart, crew).
- Tests: helm runs of small scripts for each form, the orders they give,
  the sprite gone after; a stamp of weight below 1; the limit of sprites
  not reached by many stamps; the captain's scene without dropped
  sprites.

Done: `Deck::expire` takes whether to drop and gives `Drop` or
`Expire`; `Deck::animate` counts an animation ending in `Drop` as one
ending in `Remove`, its end now from `Animation::over`, as the sailors
and the chart count it; `Deck::stamp` places the sprite, gives `Drop` at
the same time and forgets it at once, so stamps never count towards the
limit. In Luau `s:expire(seconds, "drop")`, `s:animate(fps, "drop")`
and `pg.stamp{ ... }`, which shares the reading of its table with
`pg.sprite`; other names for an end fail the game. Tests: deck (drop by
expiry and animation, gone then, a stamp's orders and weight, the limit,
an unknown image), game (the three in Luau, the orders, gone after,
wrong ends); the captain's scene came with part 3. `interface.md`
("`pg`", "Sprites"), `concept.md` ("Erasing") and the changelog say it.

## 5. Docs, changelog, check on drydock

Status: done

Goal: game authors can use both.

- `docs/games/interface.md` and `CHANGELOG.md`: came with parts 2
  and 4.
- On drydock with fog: a small test script that stamps a trail and
  prints `pg.crew()`; the trail stays where there is no fog and fades
  where there is; a screenshot.

Done: on drydock (1920 x 1080, fog of density 3 on the right half), one
sailor, a game that stamps an 8 x 8 dot each tick along a sine and every
2 seconds sends a 24 x 24 blob down for a second with
`expire(1, "drop")`, printing `pg.crew()`. The game saw the numbers
from its start on: one sailor, a rate of 10 to 21 Mpx/s, the reach of
the sounding before it (all of the display, its age growing by 2 each
time), and a scene of 576, the one blob alive; the stamps and the blobs
dropped counted nothing. After 22 seconds the trail and the blobs
stood whole on the left; on the right the fog took the trail within
about a second of its drawing, and the blob moving there left its wake
as any sprite does.
