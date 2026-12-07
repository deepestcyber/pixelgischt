# The game interface

How a game for pixelgischt is written: its files, and what its Luau script
sees. The reasons are in
[ADR 13](../adr/0013-games-in-luau-in-a-sandboxed-game-host.md) and
[ADR 14](../adr/0014-games-loaded-from-github-by-anyone.md). The example is
[games/tracer](../../games/tracer/).

## Files

A game is a directory with `pixelgischt.toml` at its root:

```toml
name = "Tracer"
entry = "main.luau"

[images.pattern]
file = "pattern.png"

[images.ship]
file = "ship.png"
frames = 4
```

- `name`: shown when the game starts.
- `entry`: the script that is run, relative to the directory.
- `images`: each by the name the script uses. `file` is a PNG; with
  `frames` greater than 1 the PNG holds the frames side by side, all of the
  same width. Fully transparent pixels are not drawn.
- `controller`: what the players get on their phones (see
  [The controller](#the-controller)); none when left out.

Only the files the manifest names, and the scripts loaded with `require`,
are read. Paths stay inside the directory.

## The controller

The players' phones show the controls the manifest describes; no code of
the game runs on them. The tracer's:

```toml
[controller]
orientation = "portrait"

[[controller.controls]]
name = "turn"
kind = "button"
label = "Turn"
area = [0, 0, 100, 100]
```

- `orientation`: how the phone is held, `"landscape"` (the default) or
  `"portrait"`. The page asks the player to turn the phone when it is held
  the other way.
- `controls`: at most 16, each with
  - `name`: what the game sees in its input; letters, digits, `_` and `-`,
    at most 32, each name once.
  - `kind`: `"button"`, `"slider"` or `"wheel"`.
  - `area`: where it is on the screen, `[x, y, width, height]` in percent
    of the screen, within it.
  - `label`: shown on it, at most 32 characters; none when left out.
  - `colour`: `"#rgb"` or `"#rrggbb"`; the page's own when left out.
  - `range`: a slider's `[low, high]`, `[-1, 1]` when left out.

What each kind brings to `tick`, at most once a tick for each control:

| Kind | Input |
| --- | --- |
| `button` | Value 1 for each press, 0 when it is let go. A press and release within one tick bring both. At most 10 presses a tick. |
| `slider` | Its value within `range`, when it changed. Stays where the player leaves it; starts at 0, or at `low` when 0 is not in the range. |
| `wheel` | The phone turned like a steering wheel, from -1 (45° left) to 1 (45° right), when it changed. Where the phone has no motion sensor it is a slider that springs back to 0. |

The controller changes when another game starts; the phones get the new one.

## The script

The entry script returns a table:

```lua
return {
	start = function() ... end,   -- optional, once, before the first tick
	tick = function(input) ... end,
}
```

The captain calls `tick` at a fixed rate (30 a second by default). `input`
is a list of the players' inputs since the last tick, each a table
`{ player = 1, control = "turn", value = 1 }`, for the controls of the
[controller](#the-controller). Input comes from players' phones through gangway
([protocol](../protocol.md#gangway-and-captain)), or from the captain's
development port (see below).

A game changes sprites; the sailors draw them. Changes made in one call reach
the display together.

### `pg`

| Name | What |
| --- | --- |
| `pg.width`, `pg.height` | The display's size in pixels. |
| `pg.images.NAME` | `{ width, height, frames }` of each image of the manifest; `width` is one frame's. |
| `pg.time()` | Seconds since the game started. Stays the same within one call. |
| `pg.sprite{ ... }` | Puts a sprite on the display and returns it. |

`pg.sprite` takes `image` (a name from the manifest; required), `frame`
(from 0), `layer` (0 to 65535, higher is drawn over lower), `x`, `y` (top
left corner, in pixels, may lie beyond the display), `vx`, `vy` (pixels a
second) and `weight`. All but `image` and `weight` are 0 when left out.

`weight` is the share of the sailors that draw the sprite, greater than 0
and at most 1, which is the default: every sailor draws it. A sprite drawn by
more sailors is renewed more often against the fog. Many short-lived
sprites, such as cannonballs, can take a smaller share, so that each sailor
has fewer sprites to draw; at least one sailor draws every sprite.

### Sprites

A sprite moves on by its velocity without the game doing anything: set a
velocity once, not a position every tick.

| Method | What |
| --- | --- |
| `s:move(x, y, vx, vy)` | From `x`, `y` now, at `vx`, `vy` (0 when left out). |
| `s:position()` | Where it is now, `x, y` in whole pixels, as the sailors draw it; `nil, nil` once it is gone. |
| `s:frame(n)` | Shows frame `n`; ends an animation. |
| `s:animate(fps, end)` | Plays the frames from the first, `fps` a second. `end` is `"remove"` (the default: the sprite goes after the last frame), `"loop"` or `"hold"` (stays on the last frame). An `fps` of 0 stops on the frame shown. |
| `s:expire(seconds)` | The sprite goes by itself `seconds` from now. |
| `s:remove()` | The sprite goes now. |
| `s:alive()` | Whether it is still there. |
| `s:id()` | A number for the sprite, unique within the game. |

Calls on a sprite that is gone do nothing.

### Lua

The script has Luau's `math`, `string`, `table`, `utf8` and `bit32`, and
nothing that reaches files, the network or the operating system.
`require("./name")` loads `name.luau` (or `name.lua`) of the game, once.
`print` writes to the helm's error output, prefixed `game:`.

## Limits

A game that breaks one of these fails: it ends, its sprites are cleared, and
after two seconds it starts anew.

| What | Limit |
| --- | --- |
| Loading the script and `start` | 2 seconds |
| One `tick` | 100 ms; the captain also waits no longer than 1 second for the answer |
| Memory of the script | 64 MiB |
| Sprites at a time | 10,000 |
| Changes in one call | 20,000 |
| Manifest, each script | 256 KiB |
| Each image file | 4 MiB |
| Images | 256 |

An error raised in the script fails the game too.

## Running a game

```sh
cargo build --release
cargo run --release -p drydock -- --headless   # the display
target/release/captain --game games/tracer     # runs target/release/helm
target/release/sailor --captain 127.0.0.1:1339
```

Players' input without phones: lines of `PLAYER CONTROL VALUE` to the
captain's port 1341, such as `echo "1 turn 1" | nc -q1 127.0.0.1 1341`.

The captain may have several displays, `--display NAME=HOST:PORT` each, the
first `drydock=127.0.0.1:1337` by default; the crew draws on one at a time,
the first at start. `display NAME` on port 1341 moves it, which ends the
game and starts it anew there. The displays can come from a file instead,
`--config captain.toml`:

```toml
[[displays]]
name = "hall"
address = "10.0.0.5:1337"

[[displays]]
name = "foyer"
address = "10.0.0.6:1337"
```

With phones, harbour and gangway join in. The phone has to reach this host in the LAN, and
`--ip` is that address; Chromium on the same host works too, through the
LAN address:

```sh
echo 'token = "0123456789abcdef"' > harbour.toml
target/release/harbour --config harbour.toml          # http://127.0.0.1:8787/d/drydock
GANGWAY_TOKEN=0123456789abcdef target/release/gangway \
    --harbour http://127.0.0.1:8787 --ip 192.168.1.20
```

A phone needs harbour over HTTPS, so for phones harbour runs on a server
behind a reverse proxy (`nixosModules.harbour` in `flake.nix`).
