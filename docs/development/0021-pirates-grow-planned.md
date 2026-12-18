# Pixel Pirates grow

Status: planned

Pixel Pirates gets more to choose in the lobby and more to happen at sea:
a third size, edges that wrap or stop, power-ups to pick up, and ships
that sink when they ram each other. Everything stays in the game; the
engine already has what it needs (settings with defaults,
[ADR 27](../adr/0027-game-settings-chosen-in-the-lobby.md)).

Background: `games/pirates/` (`main.luau`, `rules.luau`, `draw.py`,
`pixelgischt.toml`), `docs/games/interface.md` ("Settings", "Limits"),
the [pioneer games](../games/pioneers.md).

Status values: `open`, `in progress`, `done`.

| # | Part | Status |
| --- | --- | --- |
| 1 | A third size, Medium by default | open |
| 2 | Edges: wrap around or walls | open |
| 3 | Ships that collide sink; protection after setting sail | open |
| 4 | Power-ups | open |
| 5 | Instructions, version, check on drydock | open |

## 1. A third size, Medium by default

Status: open

Goal: the ships can be twice as large again.

- `scale`: Small 1, Medium 2, Large 4, `default = 2`.
- `draw.py` draws every image at 4 too (`NAME_4`): a ship 96 x 96, its
  32 directions 3072 x 96. The phones keep scale 2.
- Sizes, distances and speeds follow the scale as now; check that a ship
  at 4 does not cross the display too fast and that 8 ships stay well
  within the sprite and image limits.

## 2. Edges: wrap around or walls

Status: open

Goal: the sea is a torus or a basin.

- Setting `edges`: `wrap` (as now, the default) or `walls`.
- With walls, a ship stops at the edge and slides along it, keeping its
  heading's share along the wall; a ball that reaches the edge falls in
  as a splash; the chart on the phones shows the walls.
- Tests where the game has them (helm runs of the script), else a check
  on drydock.

## 3. Ships that collide sink; protection after setting sail

Status: open

Goal: ramming is a choice with a price.

- Two ships whose hulls touch (distance below a collision radius in
  `rules.luau`) both sink, each counting as sunk by the other.
- A ship that is invulnerable does not sink; the other does, and the
  invulnerable one gets the kill. Two invulnerable ships pass.
- After setting sail a ship is invulnerable for 3 s, against balls and
  ramming, shown by blinking, so that nobody is rammed at the berth.

## 4. Power-ups

Status: open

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

## 5. Instructions, version, check on drydock

Status: open

Goal: players know the new rules, and it plays well.

- The instructions name the settings, ramming, the protection and the
  power-ups.
- A `version` and `CHANGELOG.md` entry, if plan 0020 is done by then.
- Play it on drydock with fog at every size and setting; tune the
  numbers in `rules.luau`.
