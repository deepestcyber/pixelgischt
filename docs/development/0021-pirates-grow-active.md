# Pixel Pirates grow

Status: active

Pixel Pirates gets more to choose in the lobby and more to happen at sea:
a third size, edges that wrap or stop, power-ups to pick up, ships that
sink when they ram each other, and a colour by chance for each who comes
aboard. Everything stays in the game; the
engine already has what it needs (settings with defaults,
[ADR 27](../adr/0027-game-settings-chosen-in-the-lobby.md)).

Background: `games/pirates/` (`main.luau`, `rules.luau`, `draw.py`,
`pixelgischt.toml`), `docs/games/interface.md` ("Settings", "Limits"),
the [pioneer games](../games/pioneers.md).

Status values: `open`, `in progress`, `done`.

| # | Part | Status |
| --- | --- | --- |
| 1 | A third size, Medium by default | done |
| 2 | Edges: wrap around or walls | done |
| 3 | Ships that collide sink; protection after setting sail | done |
| 4 | Power-ups | done |
| 5 | A colour by chance | done |
| 6 | Instructions, version, check on drydock | in progress |

## 1. A third size, Medium by default

Status: done

Goal: the ships can be twice as large again.

- `scale`: Small 1, Medium 2, Large 4, `default = 2`.
- `draw.py` draws every image at 4 too (`NAME_4`): a ship 96 x 96, its
  32 directions 3072 x 96. The phones keep scale 2.
- Sizes, distances and speeds follow the scale as now; check that a ship
  at 4 does not cross the display too fast and that 8 ships stay well
  within the sprite and image limits.

Done: `scale` offers Small 1, Medium 2 and Large 4, Medium by default;
`draw.py` draws every image at 4 too (43 images in all, a ship strip at
4 about 14 KB). The helm's tests choose Small where their numbers are
made for it, and check Medium as the default and Large: a ship 96 pixels
square at its berth, 160 pixels a second with the wind across, balls at
560, the phones still at scale 2. On drydock at Large two ships sail as
they should. A ship crosses the display's width in some 12 s at Large;
whether that is too fast is for part 5's playing.

## 2. Edges: wrap around or walls

Status: done

Goal: the sea is a torus or a basin.

- Setting `edges`: `wrap` (as now, the default) or `walls`.
- With walls, a ship stops at the edge and slides along it, keeping its
  heading's share along the wall; a ball that reaches the edge falls in
  as a splash; the chart on the phones shows the walls.
- Tests where the game has them (helm runs of the script), else a check
  on drydock.

Done: setting `edges`, "Wrap around" (`wrap`, the default) or "Walls"
(`walls`). Between walls a ship's centre keeps half a hull from each
edge, and at the top also the height of its bar, which would otherwise
leave the display; heading into a wall it keeps only the share of its
speed along it, without being sent on anew each tick, and sails off when
it turns away. A ball that reaches a wall falls into the sea there; hits
count the straight way, not round the edges. The instructions say what
the lobby may choose. The chart on the phones stays as it is: its border
already reads as an edge. Tests in `crates/helm/tests/pirates.rs`: a ship
sliding along the right wall and turning off it, the bar at the top
wall, balls splashing at the wall and none coming round, the setting
offered. On drydock at Large with walls, the ships stop at the top and
bottom walls.

## 3. Ships that collide sink; protection after setting sail

Status: done

Goal: ramming is a choice with a price.

- Two ships whose hulls touch (distance below a collision radius in
  `rules.luau`) both sink, each counting as sunk by the other.
- A ship that is invulnerable does not sink; the other does, and the
  invulnerable one gets the kill. Two invulnerable ships pass.
- After setting sail a ship is invulnerable for 3 s, against balls and
  ramming, shown by blinking, so that nobody is rammed at the berth.

Done: `rules.collide` (14 pixels between centres at scale 1) and
`rules.protect` (3 s). Two ships that ram each other both sink, each
"sunk by" the other and neither with a kill; a ship that cannot be hurt
sinks the one it rams and gets the kill; two that cannot be hurt pass.
Balls pass a ship that cannot be hurt. The blinking is a ring round the
ship (`shield`, drawn by `draw.py` at every scale, two frames looped at
4 a second), moved with the ship and gone with the protection, the ship
or its player; part 4's invulnerability takes it up (`protect`). The
instructions say so. The helm's tests run without protection unless
they test it (`protected`): ramming, the protected rammer, two
protected ships passing each other and balls, the ring coming and
going.

## 4. Power-ups

Status: done

Goal: something to sail for besides the others.

- Setting `powerups`: Off, Few, Many (the default to be chosen when
  playing it).
- Crates drift up at random places away from the ships, at most a few at
  a time, and go after a while; a ship that sails over one takes it.
- Four kinds, numbers in `rules.luau`:
  - repair: hit points back at once;
  - speed: about 1.5 times as fast for 10 s;
  - fire power: double damage or half the reload time for 10 s;
  - invulnerable: 8 s, the ship blinks, it survives ramming (part 3).
- Each kind has its own crate image, drawn by `draw.py` at every scale.
  The phone shows what is active and for how long (text or bar); the
  display shows it on the ship.
- More kinds later, such as range, a broadside to all sides or a fog
  bank that hides the ship on the chart.

Done: setting `powerups`, "Off", "Few" (the default) and "Many". As many
crates as `rules.crates` allows drift at once, a new one about every
`rules.crate_every` seconds (between half and one and a half times),
the farthest from the ships of 8 places by chance, within reach between
walls; each drifts `rules.crate_life` (25 s). A ship whose centre comes
within `rules.take` of a crate takes it. Repair gives 5 hit points back;
speed is 1.5 times as fast for 10 s; fire power is double damage for
10 s, for the balls fired while it holds; invulnerable is part 3's
protection for 8 s, ring included. One image `crate`, a frame for each
kind (green cross, blue arrow, orange ball, gold ring), at every scale.
A ship wears speed and fire power as small crates beside its bar. The
phone's new text control "Power-ups", under the list of ships, says what
holds and for how long, hidden when nothing does. A sunk ship loses its
power-ups. The helm's older tests play without power-ups; new tests:
crates coming and going and none when off, repair, speed, fire power,
invulnerable against ramming, losing them when sunk, the setting.

## 5. A colour by chance

Status: done

Goal: players do not always get the same colour in the order they come.

- A player who comes aboard gets a colour picked at random among those
  no ship has, not the first free one as now (`join` in `main.luau`).
- A player who sinks and sails again keeps their colour.
- Tests: the colours of eight players are all different, whatever the
  chance; with a fixed seed or a stand-in for `math.random`, the colour
  is not simply the first free one.

Done: `join` picks among the free colours with `math.random`; a ship
keeps its colour when it sails again, as before. For tests,
`rules.seed` seeds the chance (as in Irrpixel) and `rules.first_free`
brings back the first free colour, which the helm's older tests use, so
that the first player is still red. Tests: eight players in eight
colours for twelve seeds, the first player's colour differing between
them; a ship keeping its colour when it sails again; and without a seed,
twelve games not all alike, so the helm's Luau does not seed alike.

## 6. Instructions, version, check on drydock

Status: in progress

Goal: players know the new rules, and it plays well.

- The instructions name the settings, ramming, the protection and the
  power-ups.
- A `version` and `CHANGELOG.md` entry, if plan 0020 is done by then.
- Play it on drydock with fog at every size and setting; tune the
  numbers in `rules.luau`.

So far: the instructions name the lobby's choices, the colour by
chance, the edges, the power-ups, ramming and the protection. Version
0.2.0 with its entry in `games/pirates/CHANGELOG.md`, and the root
changelog's line on the games says what Pixel Pirates offers. Played on
drydock with fog 3 and four sailors, four players steering and firing
at random through the input port, a minute each: Small with wrap and
few, Medium with walls and many, Large with wrap and many. Everything
showed and nothing failed; at Large ships sank, took crates and rammed.
At Small on 1920x1080 random steering met nobody in a minute, which
says little about real players.

Open: playing it with people on phones, and tuning `rules.luau` from
that (crate numbers, repair, the radius for ramming, the protection).
