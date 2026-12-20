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
players = [1, 8]
late = true
description = "A test pattern crosses the display; every press sends it back."
authors = ["Anna", "Bo"]
version = "1.2.0"
changelog = "CHANGELOG.md"
instructions = """
Press anywhere to turn the pattern round.

Everyone may join at any time."""
icon = "icon.png"

[images.pattern]
file = "pattern.png"

[images.ship]
file = "ship.png"
frames = 4
```

- `name`: shown when the game starts.
- `entry`: the script that is run, relative to the directory.
- `players`: the fewest and the most players the game seats, from 1 to at
  most 64; `[1, 8]` when left out. A lobby starts by itself once the most
  are seated; its opener can start it once the fewest are.
- `late`: whether players may join while the game runs; `false` when left
  out.
- `tick_rate`: how often a second the captain calls `tick`, from 1 to 60;
  30 when left out. A calm game needs fewer, a game of quick reactions
  more. Sprites move by their velocity between ticks, so a low rate keeps
  them smooth; only turns come coarser. The phones' input reaches the
  game at the same rate.
- `description`: what the game is, in one paragraph of plain text without
  line breaks, at most 280 characters. The phones show it in the list of
  games ([ADR 35](../adr/0035-games-describe-themselves-in-their-manifest.md)).
- `authors`: who made it, at most 8 names of 1 to 64 characters each.
- `instructions`: how to play, plain text with line breaks (a TOML
  string in `"""`), at most 2000 characters. The phones show it in the
  lobby and behind a button on the controller.
- `icon`: a PNG within the game, square, 8 to 64 pixels a side, at most
  16 KiB. It is shown scaled up by whole multiples without smoothing, so
  pixel art stays sharp.
- `version`: the game's version as you count, such as `1.2.0`: 1 to 32
  letters, digits, `.`, `-` and `+`. The phones show it on the game's
  page, harbour's office beside the commit.
- `changelog`: a text file within the game saying what changed, such as
  `CHANGELOG.md`: UTF-8, at most 16 KiB, no control characters but line
  breaks and tabs. The phones show it as it is written, behind "What's
  new" on the game's page, and fetch it only then.

  Text is plain: no markup, no links, no control characters but the line
  breaks of the instructions and the changelog, and the changelog's tabs;
  spaces at the ends are trimmed. Markdown in a changelog shows as
  written. All six may be left out.
- `images`: each by the name the script uses. `file` is a PNG; with
  `frames` greater than 1 the PNG holds the frames side by side, all of the
  same width. Fully transparent pixels are not drawn. With `phone = true`
  the phones may show it too (see [The controller](#the-controller)); such
  images together have at most 256 KiB.
- `controller`: what the players get on their phones (see
  [The controller](#the-controller)); none when left out.
- `settings`: what the opener of a lobby chooses (see
  [Settings](#settings)); none when left out.

Only the files the manifest names, and the scripts loaded with `require`,
are read. Paths stay inside the directory.

## Settings

A game may let the opener of its lobby choose how it is played
([ADR 27](../adr/0027-game-settings-chosen-in-the-lobby.md)). Each setting
has a name, a label and its choices, shown in the order of the manifest:

```toml
[settings.scale]
label = "Size"
choices = [{ value = 1, label = "Small" }, { value = 2, label = "Large" }]
default = 1
```

- `value`: an integer, or a string of letters, digits, `_` and `-`; each
  once in a setting.
- `label`: of the setting and of each choice, 1 to 32 characters.
- `default`: one of the values; the first choice when left out.
- At most 8 settings, each with 1 to 8 choices.

The script reads the values chosen from `pg.settings`. Without a lobby,
as for the figurehead, every setting is at its default.

## The controller

The players' phones show the controls the manifest describes; no code of
the game runs on them
([ADR 22](../adr/0022-controller-layouts-images-and-phone-capabilities.md)).
The tracer's, one layout:

```toml
[controller]
orientation = "portrait"

[[controller.controls]]
name = "turn"
kind = "button"
label = "Turn"
area = [0, 0, 100, 100]
```

A game with phases, or for phones without a motion sensor, has several
layouts, by name, in `[controller.layouts.NAME]`; every player starts in the
first. The form above is one layout called `main`.

```toml
[controller.layouts.battle]
orientation = "landscape"
fallback = "touch"           # for phones without a motion sensor

[[controller.layouts.battle.controls]]
name = "rudder"
kind = "wheel"
area = [25, 30, 50, 70]

[controller.layouts.touch]
orientation = "landscape"

[[controller.layouts.touch.controls]]
name = "rudder"
kind = "rocker"
area = [25, 70, 50, 30]
```

- A layout has `orientation`, `"landscape"` (the default) or
  `"portrait"`: when the phone is held the other way, the page turns the
  layout by a quarter, so it stays as it was in the hand. `fallback` names the layout a phone without a motion
  sensor gets in its place; only a layout with a wheel has one, and the
  fallback has no wheel.
- At most 8 layouts, names of letters, digits, `_` and `-`, at most 32.
- `controls`: at most 16 in a layout, each with
  - `name`: what the game sees in its input and sets by; letters, digits,
    `_` and `-`, at most 32, each name once in a layout; not `motion`. A
    name in several layouts is of the same sort in each: a button, an axis
    (slider, wheel, rocker), or the same kind that shows.
  - `kind`: one of the kinds below.
  - `area`: where it is on the screen, `[x, y, width, height]` in percent
    of the screen, within it.
  - `label`: shown on it, at most 32 characters; none when left out.
  - `colour`: `"#rgb"` or `"#rrggbb"`; the page's own when left out.
  - `range`: a slider's `[low, high]`, `[-1, 1]` when left out.
  - `spring`: a slider that goes back to the middle when let go.

Kinds the player works, and what they bring to `tick`, at most once a tick
for each control:

| Kind | Input |
| --- | --- |
| `button` | Value 1 for each press, 0 when it is let go, or when it leaves the layout while held. A press and release within one tick bring both. At most 10 presses a tick. |
| `slider` | Its value within `range`, when it changed. Stays where the player leaves it, or with `spring` goes back to the middle; starts at the middle with `spring`, else at 0, or at `low` when 0 is not in the range. |
| `wheel` | The phone turned like a steering wheel, from -1 (45° left) to 1 (45° right), when it changed. Needs a motion sensor; without one, and without a fallback, it is a slider that springs back to 0. |
| `rocker` | Two halves: -1 while the left is held, 1 while the right, 0 for neither or both, when it changed. Steers like a wheel by touch. |

Kinds that show what the game sets (see [`pg`](#pg)):

| Kind | Shows | Value |
| --- | --- | --- |
| `text` | A text, with the label above it | A string or a number, at most 256 characters |
| `bar` | A bar filled in `colour` | 0 to 1 |
| `direction` | An arrow | Degrees clockwise from up |
| `list` | Items, one under the other | A list of up to 64 `{ image, frame, text, colour }`, each part may be left out; `text` at most 32 characters |
| `image` | One frame of an image | The image's name, or `{ image, frame }` |

Images on the phones are those with `phone = true`, drawn as they are, a
pixel as a block.

Input from a control that is hidden or disabled, or not in the player's
layout, does not reach the game. The controller changes when another game
starts; the phones get the new one, in its first layout.

## The script

The entry script returns a table:

```lua
return {
	start = function() ... end,   -- optional, once, before the first tick
	join = function(player) ... end,  -- optional, a player joined late
	leave = function(number) ... end, -- optional, a player left
	tick = function(input) ... end,
}
```

Players open a game on their phones, join it in its lobby, and its opener
starts it; the seated players are the game's players, `pg.players()` at
`start`. The game is played at the display where it was opened. Only their
input reaches the game. While the game runs, a player
may leave, and when the manifest says `late = true` others may join:
before the next `tick`, the game's `join` gets `{ number, name }` of each
newcomer and its `leave` the number of each player gone. When the game
is full, players at its display can wait for a seat; the first one
waiting takes the next seat that frees
([ADR 25](../adr/0025-waiting-for-a-seat-in-a-running-game.md)). A game
can free a seat itself with `pg.player(n):leave()`, for instance to let
someone waiting play. The game ends
when it calls `pg.over`, when all its players have left, or after 60
seconds without input from them; the phones then show its outcome for 10
seconds, while the game still runs without input, and the figurehead
follows.

The captain calls `tick` at the game's rate, `tick_rate` in the manifest
(30 a second when unsaid). `input`
is a list of the players' inputs since the last tick, each a table
`{ player = 1, control = "turn", value = 1 }`, for the controls of the
[controller](#the-controller). Input comes from players' phones through gangway
([protocol](../protocol.md#gangway-and-captain)), or from the captain's
development port (see below).

A game changes sprites, and may lay a map lit by lanterns; the sailors draw
them. Changes made in one call reach the display together.

### `pg`

| Name | What |
| --- | --- |
| `pg.width`, `pg.height` | The display's size in pixels. |
| `pg.settings.NAME` | The value chosen for each [setting](#settings), the same for the whole game. |
| `pg.images.NAME` | `{ width, height, frames }` of each image of the manifest; `width` is one frame's. For the figurehead also `join`, its display's join code. |
| `pg.join` | For the figurehead, its display's join code ([ADR 45](../adr/0045-the-figurehead-shows-each-displays-join-code.md)): `{ display, url, plain }`, the display's name, the page the code leads a phone to, and whether it is the captain's plain code (one pixel a module, without the display's name) rather than the generator's image. Draw it with `pg.sprite{ image = "join" }`. `nil` for other games, and on a captain without harbour. A manifest may not name an image `join`. |
| `pg.time()` | Seconds since the game started. Stays the same within one call. |
| `pg.crew()` | The crew's numbers as the captain last counted them, renewed every 2 seconds, the same within one call ([ADR 41](../adr/0041-games-see-the-crews-numbers-and-drop-sprites.md)): `scene`, the pixels a round of the scene sends; `rate`, the pixels a second all sailors send; `sailors`, how many are logged in; `reach`, `{ pixels, kind }`, how many pixels the crew kept recognisable at the last sounding, `kind` `"about"`, `"less"` (fewer than `pixels`) or `"all"` (the whole display), `nil` before the first sounding or when no sailor was there for it; `sounded`, the seconds since that sounding, `nil` with `reach`. Soundings are taken only while nothing is played, so the reach is from before the game started. |
| `pg.sprite{ ... }` | Puts a sprite on the display and returns it. |
| `pg.stamp{ ... }` | Takes what `pg.sprite` takes, draws the sprite once and leaves it on the display, dropped (see [Sprites](#sprites)); returns nothing. |
| `pg.map{ ... }` | Lays the map and returns it (see [The world](#the-world)). |
| `pg.lantern{ ... }` | Lights a lantern and returns it (see [The world](#the-world)). |
| `pg.layout(name)` | Shows layout `name` to every player, also those who come later. |
| `pg.set{ ... }` | Sets controls for every player, also those who come later. |
| `pg.player(n)` | Player `n`: `p:layout(name)` and `p:set{ ... }` for them alone; `p:leave()` lets them go, their seat frees, and `leave` follows before the next tick; `p.motion`, whether their phone has a motion sensor; `p.number`; `p.name`, the name they gave, `nil` when they are not seated. |
| `pg.players()` | The players seated, by number: a list of `{ number, name }`. |
| `pg.waiting()` | How many players wait for a seat: 0 unless the game is full. |
| `pg.over(outcome)` | The game is over; `outcome` is a text, or `{ text = ..., list = { item, ... } }` with items as for a list control, such as the players in their order. The phones show it. Once said, later calls change nothing. |

`pg.sprite` takes `image` (a name from the manifest; required), `frame`
(from 0), `layer` (0 to 65535, higher is drawn over lower), `x`, `y` (top
left corner, in pixels, may lie beyond the display), `vx`, `vy` (pixels a
second), `weight` and `dark`. All but `image`, `weight` and `dark` are 0
when left out.

`dark = true` makes the sprite part of the world: it is seen only where
lanterns light it (see [The world](#the-world)). Without it, the sprite is
drawn whole, always seen, above the world: for what the players must see,
such as signs and counters.

`weight` is the share of the sailors that draw the sprite, greater than 0
and at most 1, which is the default: every sailor draws it. A sprite drawn by
more sailors is renewed more often against the fog. Many short-lived
sprites, such as cannonballs, can take a smaller share, so that each sailor
has fewer sprites to draw; at least one sailor draws every sprite. Every
sailor holds the dark sprites, whatever their weight.

What is set for everyone overrides what was set for single players
before; what is set for one player then overrides it for them. `set` takes
controls by name, each with its value (see
[The controller](#the-controller)), or with a table of `value`, `shown`
(false hides it), `enabled` (false greys it out) and `cooldown` (seconds,
at most 3600, during which the phone shows the control filling up and takes
no presses):

```lua
pg.set{ hull = 0.7, note = "Ready?" }
pg.player(2):set{ port = { cooldown = 2.5 }, players = {
	{ image = "ship", frame = 1, text = "Anna", colour = "#c33" },
} }
pg.player(2):layout("battle")
```

A name, layout or value that does not fit fails the game. At most 1000
such changes in one call.

When a player's phone is welcomed, when that changes and when a game
starts, the game gets the input `motion`: 1 when the phone has a motion
sensor the player allowed, 0 when not. On iOS the phone asks with the
first tap. `pg.player(n).motion` tells it from then on.

### Sprites

A sprite moves on by its velocity without the game doing anything: set a
velocity once, not a position every tick.

| Method | What |
| --- | --- |
| `s:move(x, y, vx, vy)` | From `x`, `y` now, at `vx`, `vy` (0 when left out). |
| `s:position()` | Where it is now, `x, y` in whole pixels, as the sailors draw it; `nil, nil` once it is gone. |
| `s:frame(n)` | Shows frame `n`; ends an animation. |
| `s:animate(fps, end)` | Plays the frames from the first, `fps` a second. `end` is `"remove"` (the default: the sprite goes after the last frame), `"loop"`, `"hold"` (stays on the last frame) or `"drop"` (dropped on the last frame). An `fps` of 0 stops on the frame shown. |
| `s:expire(seconds, end)` | The sprite goes by itself `seconds` from now; `end` is `"remove"` (the default) or `"drop"`. |
| `s:remove()` | The sprite goes now. |
| `s:alive()` | Whether it is still there. |
| `s:id()` | A number for the sprite, unique within the game. |

Calls on a sprite that is gone do nothing.

A sprite that goes is wiped: its pixels are drawn over in the world's
colours, or black. A sprite **dropped** is not
([ADR 41](../adr/0041-games-see-the-crews-numbers-and-drop-sprites.md)):
the sailors draw it once more, where it is then, and leave it there, a
splash, a wreck, a trail. It costs nothing after: it is gone to the game
and to the limit of sprites at a time, and does not count in
`pg.crew().scene`. Its pixels stay until something draws over them: the
fog, or a sprite passing, whose wake wipes them as it moves on. It lies
beneath every sprite there is. A dark sprite dropped goes as removed.
`s:expire(0, "drop")` drops a sprite now; `pg.stamp` places and drops at
once.

### The world

A game may have a world: a map of tiles and the dark sprites, seen where
lanterns light it, and fading into the fog with distance from them
([ADR 26](../adr/0026-a-map-of-tiles-lit-by-lanterns.md)). Sprites drawn
whole lie above it; where they move away, they leave the world behind.

`pg.map` takes `image` (a name from the manifest, its frames the tiles;
required), `columns` and `rows` (as many as cover the display when left
out) and `cells`: a list of `columns × rows` frame numbers, row by row from
the top left, -1 for no tile; all -1 when left out. Cells are the size of
a frame, from the display's top left. A new map replaces the one before.
The map it returns:

| Method | What |
| --- | --- |
| `m:set(column, row, frame)` | Sets a cell, counted from 0; `frame` -1 or left out for no tile. |
| `m:get(column, row)` | The frame in a cell; `nil` for no tile or outside the map. |

Both act on the map laid last.

`pg.lantern` takes `spread` (pixels, greater than 0 and at most 1000;
required), `strength` (0 to 16, 1 when left out), `x`, `y`, `vx`, `vy` as
for sprites, and `follow`, a sprite it follows. Its light falls off with
distance as a normal distribution of `spread`; lanterns add up. The light at
a pixel is how often a sailor sends it each round, so the world is clear
close to a lantern and fades into the fog where the light is low. A lantern that follows a sprite sits at `x`, `y` from the
sprite's top left and moves with it; it can follow only a sprite every
sailor draws, dark or of weight 1, and gives no light once the sprite is
gone.

| Method | What |
| --- | --- |
| `l:move(x, y, vx, vy)` | From `x`, `y` now (from the sprite's top left when it follows one), at `vx`, `vy`. |
| `l:strength(s)` | A new strength, such as for a torch that dims. |
| `l:expire(seconds)` | The lantern goes out by itself `seconds` from now. |
| `l:remove()` | The lantern goes out now. |
| `l:alive()` | Whether it still burns. |

Calls on a lantern that went out do nothing. Every sailor lights every
lantern, so a lantern costs each sailor in proportion to its area.

### Lua

The script has Luau's `math`, `string`, `table`, `utf8` and `bit32`, and
nothing that reaches files, the network or the operating system.
`require("./name")` loads `name.luau` (or `name.lua`) of the game, once.
`print` writes to the helm's error output, prefixed `game:`.

## Limits

A game that breaks one of these fails: it ends, its sprites are cleared,
the phones show it over without an outcome, and after two seconds the
figurehead starts anew.

| What | Limit |
| --- | --- |
| Loading the script and `start` | 2 seconds |
| One `tick` | 100 ms; the captain also waits no longer than 1 second for the answer. A tick longer than the time to the next makes the ticks between missed, not caught up |
| Memory of the script | 64 MiB |
| Sprites at a time | 10,000 |
| Lanterns at a time | 256 |
| Cells of the map | 1,048,576 |
| Changes in one call | 20,000 |
| Manifest, each script | 256 KiB |
| Each image file | 4 MiB |
| Images | 256 |
| Settings, choices of each | 8, 8 |
| Description, instructions | 280, 2000 characters |
| Authors | 8, each 64 characters |
| Icon | 8 to 64 pixels a side, square, 16 KiB |
| Version, changelog | 32 characters, 16 KiB |

An error raised in the script fails the game too.

## Running a game

```sh
cargo build --release
cargo run --release -p drydock -- --headless   # the display
target/release/captain --game games/tracer     # runs target/release/helm
target/release/sailor --captain 127.0.0.1:1339 --plain
```

`--plain` skips TLS, which is fine on one host. Otherwise a sailor gives
the captain's pin, which the captain logs at its start, with
`--pin sha256:...`.

The captain offers the games given with `--game DIR` (repeat for several,
`games/tracer`, `games/pirates` and `games/irrpixel` by default) by the name of their directory, and shows the
figurehead, `--figurehead DIR` (`games/tracer` by default), while nothing
is played. The figurehead takes anyone's input.

Players' input without phones: lines of `PLAYER CONTROL VALUE` to the
captain's port 1341, such as `echo "1 turn 1" | nc -q1 127.0.0.1 1341`.
What phones ask for works there too: `open PLAYER GAME`, `join PLAYER`,
`queue PLAYER OPENER`, `set PLAYER SETTING VALUE`, `start PLAYER`,
`leave PLAYER`, `end PLAYER`, `restart PLAYER` (in dev mode, below), such as `open 1 pirates`,
`set 1 scale 2` and `start 1`; a player there is called `Player N`
and is at the display the crew is at.

An admin logged in to harbour (at `/admin`, in the same browser) gets a
button on the display's page to end the lobby or the game running
([ADR 28](../adr/0028-harbour-as-the-administration.md)).

The captain may have several displays, `--display NAME=HOST:PORT` each, the
first `drydock=127.0.0.1:1337` by default; the host is an IP address, IPv6
in brackets (`[fd00::5]:1337`), or a name. The crew draws on one at a time,
the first at start. `display NAME` on port 1341 moves it, which ends the
game and starts it anew there.

To play with phones while writing a game, `shipyard GAME_DIR...` starts it
all with one command: drydock with fog, the captain in dev mode as below
with the games given (the first is the figurehead) and two sailors, from
the binaries beside it. It prints where the phones play with a QR code,
passes on what each says with its name, and stops them all on Ctrl+C or
when one ends; `shipyard --help` lists its options (harbour, fog, size,
sailors, `--headless`).

Underneath, the captain takes `--dev URL`,
a harbour whose admins allow dev routes, such as `https://pg.deepcyber.de`
([ADR 42](../adr/0042-local-development-through-a-dev-route-on-harbour.md)).
It opens a dev route there and says where the phones play,
`captain: phones play at https://…/dev/TOKEN`, as above with the displays
and games given and sailors with `--plain` on the same host; the phones
reach the captain in the LAN at the address of the route to harbour, or
at `--announce-phones IP`. It reads a game's directory anew each time a
lobby opens for it, and the phones' Restart button, or `restart PLAYER`
on port 1341, starts the game
running anew from its files, with the same players and settings, or the
figurehead while nothing is played. The game's Luau files are read anew
at every start anyway. While no phone is connected, the sailors draw the
page's QR code in the middle of the display, over the game, at up to half
the display's shorter side; it goes with the first phone and comes back
when the last one is gone, which gangway notices some seconds after a
phone's page was closed.

With harbour, the displays, the games and the figurehead come from there
instead ([ADR 30](../adr/0030-games-on-offer-kept-in-harbour.md),
[ADR 32](../adr/0032-the-installations-settings-kept-in-harbour.md)), and
`--display`, `--game` and `--figurehead` are refused: an admin enters the
displays in the office, with a title and a description the phones' page
shows, and the games by their GitHub reference, `owner/repo[/path][@ref]`,
pinned to a commit or following a branch, at `/admin/games`; each
installation picks its figurehead on its page. The captain follows each
change. It loads the games from GitHub into `--cache DIR`
(`$XDG_CACHE_HOME/pixelgischt/games` or `~/.cache/pixelgischt/games` by
default), by commit; a game that follows its branch is loaded again each
time a lobby opens for it. The cache holds `--cache-limit MIB`, 1024 by
default, 0 for no limit: past it, the commits used longest ago go, never
those of the games on offer, in a lobby or played
([ADR 44](../adr/0044-the-captains-game-cache-is-bounded.md)); give each
captain on a host its own `--cache`. Until a game is loaded it is not on offer, and
without a figurehead the display keeps what it shows while nothing is
played.

With phones, harbour joins in, and the captain, started as below in place
of the one above, holds the phones itself (gangway runs inside it). Sailors
and phones reach the captain at the address of its route to harbour; with
harbour on the same host that is the loopback address, and for phones and
sailors elsewhere in the LAN the captain is given its LAN address with
`--announce HOST:PORT` (sailors) and `--announce-phones IP` (phones, by
default the host of `--announce`). With harbour the captain listens for
sailors on all addresses, `[::]:1339`, and takes them only over TLS, with
the pin harbour hands them. Chromium on the same host works too:

```sh
echo 'database = "harbour.sqlite"' > harbour.toml
target/release/harbour --config harbour.toml installation add hall
target/release/harbour --config harbour.toml installation key hall \
    "$(target/release/captain key)"   # the captain's key, made at the first call
echo 'a long password' | target/release/harbour --config harbour.toml admin add me  # http://127.0.0.1:8787/admin
target/release/harbour --config harbour.toml          # http://127.0.0.1:8787/admin
target/release/captain --harbour http://127.0.0.1:8787
target/release/sailor --harbour http://127.0.0.1:8787/api/crew/hall
```

The sailor asks harbour where the captain is and the pin of its key, and
asks again whenever it loses the captain, so it follows the captain to a
new address.

The captain waits for a display: in the office, add `drydock` at
`127.0.0.1:1337` to installation `hall`; its page is then
`http://127.0.0.1:8787/d/drydock`. Games come from GitHub: enter one at
`/admin/games`, such as `deepestcyber/pixelgischt/games/tracer@main`, and
pick a figurehead on the installation's page.

Players may also bring a game of their own, where an admin allows it on
the installation's page in the office
([ADR 40](../adr/0040-players-bring-their-own-games.md)). On the phone,
below the games on offer, they enter its GitHub reference,
`owner/repo[/path][@ref]`, such as `anna/games/race@main`, and tap
"Bring". The captain loads it as it loads harbour's games, with the same
limits, and opens its lobby with them as its opener, or queues it while
another game is open; when it does not load, the phone says why. A game
brought is played at the commit it loaded and is never on offer: once its
lobby, game or place in the queue is over, it is gone. Admins block
owners or single repositories at `/admin/games#blocked`. Every game from
GitHub shows where it comes from, on the phones and on harbour's public
page, as `owner/repo[/path]@` and the first seven characters of its
commit.

To try a game of your own before anyone enters it: push it to a public
repository, allow own games for your installation, and bring it from the
phone.

A phone needs harbour over HTTPS, so for phones harbour runs on a server
behind a reverse proxy (`nixosModules.harbour` in `flake.nix`).
