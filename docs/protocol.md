# Protocols between captain, sailors and gangway

Version 1. Format and reasoning:
[ADR 9](adr/0009-binary-protocol-with-postcard.md). The requirements come
from the [pioneer games](games/pioneers.md); this version serves sprites and
a world of a map and dark sprites, seen by lanterns
([ADR 26](adr/0026-a-map-of-tiles-lit-by-lanterns.md)).

Messages are the Rust enums `Order` (captain to sailor) and `Report` (sailor
to captain) in `pixelgischt`, each sent as a frame: a 4-byte little-endian
length, then the message in postcard, at most 64 MiB; what a sailor sends
at most 4 KiB, and the captain refuses a larger frame by its length, before
it takes its bytes. The variants and their
fields below are in wire order; new ones go at the end.

The frames go over TLS 1.3
([ADR 31](adr/0031-gangway-in-the-captain-known-to-harbour-by-its-key.md)):
the captain makes a certificate at each start, self-signed with its
Ed25519 key, and a sailor takes it only when the SHA-256 of its
SubjectPublicKeyInfo is the captain's pin, written `sha256:` and 64 hex
digits. Name and dates in the certificate do not count. The sailor gets the
pin from harbour (`sailor --harbour URL`, below) or on the command line
(`--pin`); the captain logs it at its start. A sailor may connect without
TLS when chosen explicitly (`--plain`); the captain takes both on one port
and tells them apart by the first two bytes, `16 03` for TLS, which a plain
`Hello` of less than 256 bytes never starts with. A captain working with
harbour takes no plain sailor: it answers its `Hello` with `Refused`.

The captain takes at most 64 connections at once that are not yet
welcomed, 16 of them from one address, and closes one over that at once;
each has 10 seconds from being taken to its `Welcome`, handshake
included. A sailor welcomed no longer counts against its address, so a
machine may run as many as it likes; the crew takes at most 512 sailors,
and answers the `Hello` of one more with `Refused`.

## Versions

A sailor speaks one protocol version, its own; a captain speaks every
version from its minimum to its newest
([ADR 39](adr/0039-sailors-stay-across-captains-and-releases.md)), so a
captain updated during an event keeps its older sailors. This document
describes version 1, the newest; the captain's minimum is 1 too.

- `Hello` is the first message in every version, in the form below: a
  captain reads the protocol version from it and speaks that version
  with the sailor from then on, or answers `Refused` when the version
  lies outside what it speaks, with a reason saying whether the sailor is
  too old or too new. The sailor tries again later, as after any
  failure, so a newer sailor logs in once its captain is updated.
- A released version never changes: its messages, variants and fields
  stay as they are. A new version adds variants at the end of `Order`
  and `Report`; a change to a variant is a new one. The captain sends a
  sailor only what its version has, and does without what an older
  sailor cannot do.
- The captain's minimum moves only on purpose, with a line in the
  changelog under `Removed` naming the releases whose sailors it leaves
  behind.
- The bytes of every message of a version are fixed in a test,
  `crates/pixelgischt/tests/protocol_v1.rs` for version 1; they change
  never, and a new version gets a file of its own.

## Terms

- **Image**: a picture with one or more frames of the same size, sent once
  and referred to by its id.
- **Sprite**: something on the display, showing a frame of an image, with
  its own id. Any number of sprites can show the same image. The captain
  picks the ids of images and sprites
  ([concept](concept.md#sprites-and-images)).
- **Time**: microseconds since the captain started, on its monotonic clock
  (`u64`, enough for some 584,000 years). Not wall-clock time: that can jump
  with clock corrections, and no one needs the time of day, only a common
  point in time. Sailors estimate their offset to it with `Ping` and `Pong`.
  A restarted captain starts again at 0; its sailors lose their connection
  anyway, log in again and estimate the offset anew before drawing anything
  that depends on time.
- **Trajectory**: a sprite is at `x`, `y` at time `t` and moves on at `vx`,
  `vy` pixels per second. A sailor works out the position for every frame it
  renders; velocity 0 stands still.
- **Layer**: drawing order; higher layers cover lower ones where a sailor
  draws both. Layer 0 is the lowest; on the same layer, the higher sprite
  id is on top. A sailor sends a pixel only for the topmost of its sprites
  there ([ADR 12](adr/0012-layers-by-leaving-out-covered-pixels.md));
  between sailors there is no order.
- **Batch**: all orders up to a `Tick`. A sailor applies a batch whole and
  then publishes once. It holds batches back until it knows the captain's
  time, as everything drawn depends on it.

Every field is given with its Rust type, as in the enums. `End` is an enum
of its own: `Remove`, `Loop`, `Hold`, `Drop`.

## Reports: sailor to captain

| Variant | Fields | Meaning |
| --- | --- | --- |
| `Hello` | `protocol: u32`, `seed: u64`, `name: String`, `software: String`, `gang: String` | First message, in this form in every version. `protocol` is the version the sailor speaks, 1 here. `seed` is the sailor's random seed, so the captain can notice two sailors with the same one ([ADR 11](adr/0011-several-sailors-draw-a-sprite.md)). `name` is the name its operator gave it, which the captain counts its pixels under and harbour shows in public ([ADR 21](adr/0021-sailor-statistics-self-reported-summed-by-the-captain.md)): ASCII letters, digits, `-`, `_` and `.`, 1 to 24 of them. The captain refuses other names. `software` is the sailor's release, such as `0.1.0`, which harbour shows: printable ASCII without spaces, 1 to 32 characters; the captain refuses others. `gang` is the gang its operator put it in, empty for none ([ADR 43](adr/0043-statistics-over-time-in-harbour-gangs-and-voyages.md)): as `name`; the captain refuses other gangs. |
| `Ping` | `sent: u64` | Asks for the time. `sent` is the sailor's own monotonic clock, in microseconds since the sailor started. First right after `Welcome`, then at least once a second (see [Liveness](#liveness)); the sailor sends a few in quick succession at first, for a good estimate soon. |
| `Tally` | `pixels: u64`, `bytes: u64` | The `PX` lines and bytes the sailor wrote to the display since it logged in, over all its connections; every 2 seconds. The captain adds what is new to the totals of the sailor's name. Nobody checks the numbers. |
| `Watch` | `Watch { batches: u32, late_median: f32, late_max: f32, round: Option<f32> }` | Right after each `Tally`, whether the sailor keeps up ([ADR 34](adr/0034-input-telemetry-along-the-whole-path.md)), over the time since the tally before: the batches it carried out, how late it carried them out by the captain's clock (from its pings), median and largest in milliseconds (0 without batches), and how long a round of its broadsides takes at the rate it wrote, in milliseconds (none when it wrote nothing). Last of the reports, so a sailor without it still logs in. |

## Orders: captain to sailor

### Logging in

| Variant | Fields | Meaning |
| --- | --- | --- |
| `Welcome` | `display: String`, `width: u32`, `height: u32` | Answer to `Hello`: where the display is (`HOST:PORT`) and its size. Then the captain sends the images and sprites the sailor draws, ended by a `Tick`. |
| `Refused` | `reason: String` | The captain does not take this sailor, such as for its version, and closes. The sailor shows the reason and tries again later. |
| `Moved` | `display: String`, `width: u32`, `height: u32` | The crew moves to another display, between games ([ADR 20](adr/0020-games-started-by-players-at-the-display.md)): where it is (`HOST:PORT`) and its size. Comes alone, outside a batch, and is the last order on the connection. The sailor takes its sprites off the old display, closes the connection and logs in again at once; the `Welcome` names the new display. |

### Clock

| Variant | Fields | Meaning |
| --- | --- | --- |
| `Pong` | `sent: u64`, `time: u64` | Answer to `Ping`: `sent` echoed unchanged, `time` the captain's clock when answering. The sailor, receiving it at `received` on its own clock, estimates the captain's clock as its own plus `time − (sent + received) / 2`, wrong by at most half the round trip; of its recent samples it trusts the one with the shortest round trip. May come in the middle of a batch and does not belong to it. |

### Images

| Variant | Fields | Meaning |
| --- | --- | --- |
| `Image` | `id: u32`, `width: u32`, `height: u32`, `frames: u32`, `pixels: Vec<u8>` | `frames` frames, each row by row, 4 bytes per pixel (RGBA); `pixels` holds `width × height × frames × 4` bytes. Alpha below 128 is transparent. A known id is replaced, and sprites showing it show the new one; it must have the frames they show. |
| `Fill` | `id: u32`, `width: u32`, `height: u32`, `colour: u32` | As an `Image` of one frame whose every pixel is `colour` (`0xRRGGBB`), opaque: a large plain area in a few bytes, as a sounding's rectangle. At most as many pixels as an `Image` of one frame may carry. |
| `Forget` | `id: u32` | The image is no longer needed. Sprites showing it must be removed first, and a map must not use it. |

### Map

A game may lay a map ([ADR 26](adr/0026-a-map-of-tiles-lit-by-lanterns.md)):
a grid of tiles from the display's top left, below every sprite. Every
sailor holds it, whatever the weights of the sprites; a sailor that logs in
gets it after the images.

| Variant | Fields | Meaning |
| --- | --- | --- |
| `Map` | `image: u32`, `columns: u32`, `rows: u32`, `cells: Vec<u16>` | Lays the map: `columns × rows` cells, each the size of a frame of image `image`, the tile set. `cells` row by row, each a frame of the tile set or 65535 for no tile. At most 2²⁰ cells. Replaces a map laid before; `Clear` takes it away. A cell count that does not fit, an unknown image or frame is an error, as is replacing the tile set with one that lacks a frame the map uses. |
| `Tile` | `column: u32`, `row: u32`, `tile: u16` | Sets one cell to a frame of the tile set, or 65535 for no tile. Before a map, or outside it, an error. |

### Sprites

| Variant | Fields | Meaning |
| --- | --- | --- |
| `Place` | `sprite: u32`, `image: u32`, `frame: u32`, `layer: u16`, `x: i32`, `y: i32`, `vx: f32`, `vy: f32`, `t: u64`, `dark: bool` | Creates the sprite, or replaces it whole if it exists. `dark` makes it part of the world, seen only where lanterns light it; otherwise it is drawn whole. |
| `Move` | `sprite: u32`, `x: i32`, `y: i32`, `vx: f32`, `vy: f32`, `t: u64` | A new trajectory. |
| `Frame` | `sprite: u32`, `frame: u32` | Shows another frame; ends an animation. |
| `Animate` | `sprite: u32`, `t: u64`, `fps: f32`, `end: End` | Steps through the frames from frame 0 at time `t`, `fps` frames per second; until `t` it shows frame 0. Then `end`: `Remove` (the sprite goes), `Loop` (starts over), `Hold` (stays on the last frame) or `Drop` (dropped on the last frame, as with `Drop` at the time the last frame ends). `fps` 0 stops on the frame shown; a negative `fps` is an error. A later `Animate` replaces it; `Place` clears it. |
| `Expire` | `sprite: u32`, `t: u64` | The sprite goes by itself at time `t`, as with `Remove` then. A later `Expire` or `Drop` replaces it; `Place` clears it. |
| `Remove` | `sprite: u32` | The sprite goes; its wake is cleared. |
| `Drop` | `sprite: u32`, `t: u64` | The sprite is dropped at time `t` ([ADR 41](adr/0041-games-see-the-crews-numbers-and-drop-sprites.md)): drawn once more, whole, where it is at `t` with the frame it shows then, after everything sent before, and left on the display without a wake; it is gone then, as after `Remove`. Its pixels stay until something else draws over them; where a sprite drawn whole covers them, that sprite sends them. A dark sprite goes as with `Remove`. A sprite placed and dropped in one batch is still drawn once. Whichever comes first of `t` and the end of an animation counts. A later `Expire` or `Drop` replaces it; `Place` clears it. Comes after `Fill` in the enum. |
| `Clear` | | Every sprite goes, every image is forgotten, the map taken away and every lantern doused, as when a game ends. Comes after `Tick` in the enum. |

A position may lie partly or wholly off the display. Velocities and frame
rates that are not finite numbers are errors. Wakes of sprites drawn whole
are drawn in the world's colours beneath them, the topmost dark sprite's,
else the map's, and in black where the world has none; a dark sprite leaves
no wake, as the light shows the world beneath it.
Changing or removing an unknown sprite is an error, as the captain knows what
it sent. A sprite that has expired, was dropped, or ended its animation with `Remove` or `Drop` is
gone, and the captain counts it gone as well; as the sailor's clock and the
captain's differ a little, and orders take time on the way, orders for such
a sprite are ignored for 3 seconds after it went, and are errors only after
that. `Place` brings it back at any time.

### Lanterns

A lantern lights the world, the map and the dark sprites
([ADR 26](adr/0026-a-map-of-tiles-lit-by-lanterns.md)). Its light at a pixel
at distance `d` is `strength · exp(−d² / (2 · spread²))`, the copies of that
pixel a sailor sends per round, rounded at random; lanterns add up. There is
no radius: a sailor leaves out pixels where the light is below 1/1000. At a
lit pixel a sailor sends the topmost dark sprite's colour, else the tile's,
and nothing where neither is or where a sprite drawn whole covers it.

| Variant | Fields | Meaning |
| --- | --- | --- |
| `Lantern` | `lantern: u32`, `x: i32`, `y: i32`, `vx: f32`, `vy: f32`, `t: u64`, `spread: f32`, `strength: f32`, `follow: Option<u32>` | Creates the lantern, or replaces it whole. It moves on its trajectory as a sprite does; with `follow`, the trajectory is an offset to that sprite's position, and while the sprite is gone the lantern gives no light. `spread` in pixels, above 0; `strength` 0 or above; numbers that are not finite are errors. |
| `Douse` | `lantern: u32` | The lantern goes. An unknown lantern is an error. |

Dark sprites, the map and lanterns go to every sailor, whatever their weight.

### Batches

| Variant | Fields | Meaning |
| --- | --- | --- |
| `Tick` | `n: u64`, `t: u64` | Ends batch `n`, the captain's tick counter, made at time `t`. |

The captain sends a `Tick` only for ticks that changed something; a tick
without orders sends nothing, so `n` may skip. Whether the captain is still
there, the sailor learns from `Ping` and `Pong`.

A sailor gets only the orders for the sprites it draws, and images, the map,
dark sprites and lanterns all of them
([ADR 17](adr/0017-spreading-sprites-over-the-crew.md),
[ADR 26](adr/0026-a-map-of-tiles-lit-by-lanterns.md)); a batch with
nothing for it does not come at all. When a sailor logs in or goes, the
captain hands sprites to sailors that did not draw them: it sends them a
batch with the sprites' state, ended by a `Tick` with the number of the last
tick sent, so `n` may also repeat.

## Liveness

A peer that ends its process closes the connection, which the other side
sees at once. A host that fails or loses its cable sends nothing, so both
sides watch for silence:

- The sailor sends `Ping` at least once a second: it needs the samples for
  its clock anyway.
- The captain counts a sailor gone when no `Report` came for 3 seconds, and
  closes the connection.
- The sailor counts the captain gone when no `Pong` came for 3 seconds,
  closes the connection and logs in again.

Both values are constants, to be adjusted once latency and clock have been
measured in practice.

## Errors

A frame over 64 MiB (from a sailor, over 4 KiB), a frame that does not decode, an `Image` whose pixels
do not fit its size, an order before `Welcome` or a `Welcome` again, or a
reference to an unknown image or sprite ends the connection with a logged
error. The sailor logs in again and gets everything anew.

## Reading the display

The captain and a sailor without a captain ask the display `SIZE`, and
soundings read pixels with `PX x y`. Of each line the display sends, at
most 64 bytes are kept; the rest is read and dropped. The answer to
`SIZE` is waited for at most 5 seconds in all, a sounding's reads at most
its timeout, however slowly the bytes come. A long line before the
answer to `SIZE` is skipped; a cut answer counts as malformed.

## Gangway and captain

gangway holds the players' phones and passes on what they do
([ADR 18](adr/0018-controllers-over-webrtc-through-harbour-and-gangway.md)).
It runs inside the captain
([ADR 31](adr/0031-gangway-in-the-captain-known-to-harbour-by-its-key.md)):
nothing between them goes over a network. Each phone has a thread of its
own; it hands the captain a `Hail` (`gangway::Hail`) for what the player
does, and reads what the captain posts on gangway's board.

| Hail | Fields | Meaning |
| --- | --- | --- |
| `Input` | `Input { player: u32, control: String, value: f32 }` | A player did something; the captain hands it to the game with the next tick. |
| `Aboard` | `player: u32`, `display: String`, `name: String` | A player's phone was greeted; it was opened at this display, and the player gave this name, made fit to show (no control characters, no spaces at the ends, at most 16 characters, `Player N` for none). Again when the player gives another name. |
| `Request` | `player: u32`, `request: Request` | A player asks for something: `Open(id)` a lobby for the game of this id at their display, or a waiting lobby in the queue while another game is open; `Join` the lobby or the game running, at its display, or wait for a seat in a full running game that takes late players ([ADR 25](adr/0025-waiting-for-a-seat-in-a-running-game.md)); `Queue(opener)` a seat in the waiting lobby of that player; `Start` the lobby's game (its opener only); `Leave` their seat or their place among those waiting; `End` the lobby or the game running, as an operator: gangway sends it only once harbour redeemed the phone's operator ticket ([ADR 28](adr/0028-harbour-as-the-administration.md)); `Set { setting, value }` a value, as the manifest writes it, for a setting of their lobby or waiting lobby (its opener only, [ADR 27](adr/0027-game-settings-chosen-in-the-lobby.md)); `Bring(reference)` a game of their own from GitHub, `owner/repo[/path][@ref]`, where the installation allows it and the source is not blocked ([ADR 40](adr/0040-players-bring-their-own-games.md)): the captain loads it apart from the game loop, one at a time per player, and then opens its lobby with the player as opener, or a waiting lobby, as `Open` would; `Restart` the game running or over anew from its files, with the same players and settings, or the figurehead while nothing is played, only on a captain in dev mode ([ADR 42](adr/0042-local-development-through-a-dev-route-on-harbour.md)), which reads the games anew for it and for each `Open`. The captain grants what it can and tells the outcome in the next `Status`. |

The hails go to the game loop through a channel of at most 4096 calls,
shared with the input port for development. Input that finds it full is
dropped, as it would be stale; `Aboard` and `Request` wait for room.

What the captain posts for the phones: at start the names of its
displays, which gangway tells harbour, and the game's ticks a second, at
which gangway turns the phones' state into input; then

| Posted | Fields | Meaning |
| --- | --- | --- |
| `Controller` | `controller: Controller`, `pictures: Vec<Picture>` | The controller of the game running ([game interface](games/interface.md#the-controller)), with the images the phones may show (`name`, `frames`, the PNG file's bytes): at start, and again whenever a game starts. |
| `Rig` | `Rig` | What the game set on the controllers, all of it: the layout for everyone and for single players, the settings for everyone and for single players. After each `Controller`, and whenever it changes. |
| `Status` | `Status { display, games, phase, queue, others, bringing, own }` | The state of play (plan 0005 part 4): the display the crew draws on, the games on offer (`id`, `name`, `players: [fewest, most]`, `late`, `settings`: each `{ name, label, choices: [{ value, label }], default }`, the default an index into the choices, `source`: `owner/repo[/path]@` and the first seven characters of the commit loaded, or none for a game from a directory), the phase: `Free`; `Lobby { game, display, opener, seats, invited, settings }`, `invited` the last game's players for whom seats are kept, `settings` the index of the choice of each setting by its name; `Running { game, display, seats, waiting }`, `waiting` those waiting for a seat, first first; `Over { game, display, seats, outcome }`; and the lobbies waiting for the next game, `Waiting { game, display, opener, seats, settings }`. `others`: the games not on offer that the lobby, the game or the queue plays, as the games on offer are written: those players brought, whose id is their reference at its commit (the only ids with a `/`), and those gone from the offer. `bringing`: the games players are bringing, `{ player, reference, failed }`, `failed` none while it loads, else why it was refused or did not load, kept until the player does something else. `own`: whether players may bring games. Seats as `{ number, name }` in the order they came. At start, and whenever it changes. |
| `About` | `Vec<(String, About)>` | What each game says of itself ([ADR 35](adr/0035-games-describe-themselves-in-their-manifest.md)), by its id: `description`, `authors`, `instructions`, the icon's PNG file, the `version` and the `changelog`, each if any, from the manifest of the game the captain loaded. The games on offer and one that runs but is no longer offered. At start, and whenever the games on offer change. |
| `Stats` | `Stats { sailing, version, display, game, source, sailors, totals, voyages, soundings }` | The sailors' statistics ([ADR 21](adr/0021-sailor-statistics-self-reported-summed-by-the-captain.md), [ADR 43](adr/0043-statistics-over-time-in-harbour-gangs-and-voyages.md)), which gangway passes to harbour: the captain's sailing, 16 lowercase hex digits drawn at random as it starts, and its release, the display's name, the name of the game running (none while nothing runs) and its source, as in `Status`, per sailor logged in `{ name, gang, since, pixels_per_second, bytes_per_second, sprites }`, `since` in seconds since the Unix epoch, `gang` empty for none and the rates over the last 10 seconds, and the totals per display, name and gang since the captain started `{ display, name, gang, pixels, bytes, sessions, first, last }`, `sessions` its sailors logged in now, those counted last first. At most 100 sailors and 200 totals: the 200 counted last, as only those may have grown. And the sailing's latest 20 games played, the latest last, `{ n, game, name, source, display, started, ended, ending, most, players }`: `n` the game's run in the sailing, the game's id, name and source as in `Offering`, the display, start and end in seconds since the Unix epoch, the end and `ending` (`over`, `closed` by its players, idle or an operator, `restarted`, `failed`) `null` while it runs, the most players seated at once and the players seated over all; the figurehead is none. And the sailing's latest 20 soundings, the latest last, `{ n, at, display, threshold, steps, reach, pixels, rate, sailors }`: `n` its number in the sailing, `at` when it was taken in seconds since the Unix epoch, the display, threshold, steps, reach and pixels as in the telemetry's sounding, `rate` the pixels the crew sent a second while it was taken and `sailors` those logged in then; without sailors no steps, reach or rate ([ADR 36](adr/0036-the-captain-takes-soundings-of-the-display.md)). Once there are any, and every 2 seconds while they change. |

gangway holds at most 64 phones; further offers get no answer. A phone
not welcomed within 10 seconds of gangway's answer is let go, whether
its connection never came about, it never said hello or it was refused,
so that it holds no place. A phone
that sends a message over 8 KiB, or more than 500 messages in a second on
its two channels, is let go, and so is one that falls 2 MiB behind in
what it is sent. A fault in one phone's thread ends only that phone.

### Phone and gangway

Between the page on a phone and gangway run two WebRTC data channels,
opened by the page, with JSON messages
([ADRs 19](adr/0019-controller-input-as-state-at-a-fixed-rate.md) and
[22](adr/0022-controller-layouts-images-and-phone-capabilities.md)):

- `ctl`, reliable and ordered. The page sends
  `{"hello":{"version":1,"ticket":"...","motion":false,"name":"Anna"}}`
  when it opens. The ticket is a random token of 16 to 64 letters and
  digits the page keeps in the browser, so that a phone that comes back
  (page reloaded, WLAN dropped) is the same player; `motion` says whether
  the phone has a motion sensor the player allowed, and `{"motion":true}`
  follows when that changes; `name` is the name the player gave, and
  `{"name":"Bo"}` follows when they give another. gangway answers
  `{"welcome":{"player":N}}` or `{"refused":{"reason":"..."}}`. A
  connection takes one ticket: a later hello with the same ticket is
  welcomed again, one with another refused, and one of an out-of-date
  page takes none. When gangway keeps 10 000 tickets, the one used
  longest ago goes. The first
  welcome of a connection brings the player aboard (`Aboard` to the
  captain). What the player asks for goes as `{"request":{"open":"tracer"}}`,
  `{"request":"join"}`, `{"request":{"queue":7}}`, `{"request":"start"}`,
  `{"request":"leave"}`, `{"request":{"set":{"setting":"scale","value":"2"}}}`
  `{"request":{"bring":"anna/games/race@main"}}` or `{"request":"restart"}`
  (`Request` to the captain); names and requests before the welcome are
  ignored. An admin logged in to harbour ends the lobby or the game with
  `{"end":"TICKET"}`, a ticket the page got from harbour
  (`POST /admin/ticket?display=NAME`); gangway has harbour redeem it
  (`POST /api/operator`) and only then sends `End` to the captain; only a
  ticket of harbour's form, 64 lower-case hex digits, goes there, and at
  most 5 a connection. A plain
  `{"request":"end"}` is ignored. The page asks for a game's changelog
  with `{"changelog":"7"}`, when the player wants to read it; gangway
  answers `{"changelog":{"game":"7","text":"..."}}`, or nothing for a game
  without one. Once welcomed, the page reports what it
  measured about itself every 2 seconds
  ([ADR 34](adr/0034-input-telemetry-along-the-whole-path.md)):
  `{"report":{"frames":59.8,"sent":58.5,"buffered":0,"rtt":12.5,"hidden":false}}`,
  frames drawn and states sent on `input` per second, the most bytes the
  browser held back on `input` (`bufferedAmount`), the connection's round
  trip in milliseconds from `getStats()` (`null` where the browser does
  not tell), and whether the page was hidden in that time. Fields left out
  count as 0, `null` or `false`. Then, once per tick, gangway brings the phone up to date:
  - `{"game":{"controller":{"layouts":[...]},"pictures":[{"name":"ship","frames":4,"size":1234}]}}`
    after the welcome and when a game starts; the controller as the
    manifest has it. Each picture follows in binary messages of up to
    16 KiB: the length of its name (one byte), the name, the offset and the
    whole size (four bytes each, big-endian), then the bytes of the PNG.
  - `{"status":{"display":"hall","games":[...],"phase":"free"}}`: the
    state of play as the captain's `Status` has it, in JSON: a phase is
    `"free"`, `{"lobby":{"game":"tracer","display":"hall","opener":1,"seats":[{"number":1,"name":"Anna"}],"invited":[],"settings":{"scale":0}}}`,
    `{"running":{"game":...,"display":...,"seats":[...],"waiting":[...]}}` or
    `{"over":{"game":...,"display":...,"seats":[...],"outcome":{"text":"...","items":[item, ...]}}}`
    (`outcome` `null` for none); `queue` is a list of
    `{"game":...,"display":...,"opener":7,"seats":[...],"settings":{...}}`. After each `game` and when it changes. The
    page shows the controller only to a player seated in the game running;
    everyone else sees the games, the lobby, the game being played or its
    end.
  - `{"about":[{"game":"7","description":"...","authors":["Anna"],"instructions":"...","icon":{"size":1234},"version":"1.2.0","changelog":true}]}`:
    what each game says of itself, from the captain's `About`, after the
    welcome and when it changes, not with each `status` or `game`;
    `icon` and `version` are `null` for a game without one; `changelog`
    says only whether it has one, which comes when asked for. Each icon follows in binary
    messages like a picture's, named `icon:` and the game's id; no
    picture's name has a colon. Icons still waiting when it changes are
    not sent.
  - `{"crew":{"scene":42000,"rate":812345,"reach":{"about":30500},"sounded":130}}`:
    the crew's numbers
    ([ADR 37](adr/0037-players-and-harbour-see-the-crews-numbers.md)),
    from the captain's statistics, after the welcome once they came and
    whenever they change, at most every 2 s: the scene's pixels a round,
    the crew's pixels a second, the reach of the last sounding
    (`{"less":n}`, `{"about":n}`, `{"all":n}`, `"empty"` without
    sailors, `null` before the first or without steps), the seconds
    since it (`null` before the first), the sailors logged in
    (`"sailors"`) and the display's pixels (`"pixels"`), of which the
    page shows the reach as a share.
    The page shows them in one line for everyone, not only players.
  - `{"layout":"battle"}` (`null` for none): the layout to show, after
    each `game` and when it changes; for a phone without a motion sensor
    the fallback of a layout with a wheel.
  - `{"set":{"hull":{"value":{"number":0.7},"shown":null,"enabled":false,"cooldown":{"seconds":2.5,"n":3}}}}`:
    what changed on controls, each in full; `null` is not set. A value is
    `{"number":...}`, `{"text":"..."}`, `{"image":{item}}` or
    `{"list":[item, ...]}`, an item
    `{"image":"ship","frame":1,"text":"Anna","colour":"#c33"}`. A cooldown
    comes with the seconds left of it; `n` tells a new one from one sent
    again.
  The game learns of the motion sensor as input `motion` (1 or 0), on the
  welcome, when it changes and when a game starts.
- `input`, unreliable and unordered. Once welcomed, the page sends the state
  of the controls of its layout on every frame, at most every 16 ms:
  `{"seq":N,"t":1234.5,"buttons":{"fire":[3,true]},"axes":{"sail":0.5}}`.
  `seq` counts up; gangway drops a message not newer than the newest it
  took. `t` is the phone's time when it sent the state, in milliseconds of
  its own clock (`performance.now()`), for measuring delay
  ([ADR 34](adr/0034-input-telemetry-along-the-whole-path.md)); it may be
  left out. A button
  is `[presses, held]`, its presses counted from the connection's welcome;
  an axis is a slider's, wheel's or rocker's value. Once per tick gangway
  turns the newest state into `Input`s, as the
  [game interface](games/interface.md#the-controller) says, and ignores
  controls not in the player's layout, hidden or disabled. At most 16
  controls, names of at most 32 bytes.

A phone more than 2 MiB behind on `ctl` is let go.

harbour keeps the installations in its database
([ADR 28](adr/0028-harbour-as-the-administration.md)) and passes the offer
and answer that set the channels up: the page, opened at `/d/DISPLAY` from
the display's QR code, posts `{"sdp":...}` to `/api/offer/DISPLAY` and gets
the answer back; the gangway of the installation the display belongs to
fetches offers from `/api/dock` and posts answers to `/api/answer/ID`, both
with
`Authorization: Bearer SESSION`, the session its captain got by logging in
with its key ([ADR 31](adr/0031-gangway-in-the-captain-known-to-harbour-by-its-key.md)).
The captain signs, with Ed25519, the bytes `pixelgischt captain login 1`
and a zero byte, the length of harbour's host as two bytes, big-endian, the
host, and the challenge. The host is the one in the captain's URL for
harbour, lower-case, without a default port (`harbour.example.org`,
`127.0.0.1:8787`); harbour checks it against the `Host` header it got, so
a signature made for one harbour counts for no other. A key is written
`ed25519:` and its 32 bytes in hex. A captain whose session harbour no
longer takes logs in again. An installation keeps at most 8 sessions; a
new one ends its oldest.

Admins enter the displays in harbour's office, per installation
([ADR 32](adr/0032-the-installations-settings-kept-in-harbour.md)): a name
(lower-case letters, digits and `-`, at most 32), unique across
installations, as in the QR code; an address `HOST:PORT` in the captain's
network, the host an IPv4 address, an IPv6 address in brackets but not a
link-local one, or a name, which harbour does not resolve; a title of at
most 64 characters, such as `Foyer im 1. OG`; and a description of at most
1000, plain text with line breaks, which may be empty. Title and
description are public. The captain gets the list of its installation's
displays, `{"version":...,"displays":[{"name":...,"address":...,"title":...,"description":...}]}`,
oldest first: the first that answers is where the crew starts. Each answer
to `/api/dock` carries the list's version in the header
`Displays-Version`; gangway sends the version it has as
`/api/dock?displays=VERSION`, and fetches the list when they differ. A
change ends the waiting requests at once. The captain resolves a display's
host each time it connects to it and hands the sailors the address that
answered. A game plays to its end on its display; then, or while only the
figurehead runs, the crew moves when its display's address changed, or,
when its display is gone, to the first that answers.

The games work the same way: each answer to `/api/dock` carries the
version of `GET /api/games` in the header `Games-Version`; gangway sends
the version it has as `/api/dock?games=VERSION` and fetches the games when
they differ. The captain loads each game with the loader and offers it by
harbour's number for its entry; a following entry is loaded again each
time a lobby opens for it ([ADR 30](adr/0030-games-on-offer-kept-in-harbour.md)).

| Request | Answers |
| --- | --- |
| `GET /d/DISPLAY` | the page; 404 for a display no admin entered |
| `GET /api/display/DISPLAY` | `{"name":...,"title":...,"description":...}`, for the page; 404 for a display no admin entered |
| `POST /api/challenge` | 200 with `{"challenge":HEX}`, 64 bytes that count for 60 s and for one login; harbour keeps nothing until they are used |
| `POST /api/login` | the captain posts `{"key":"ed25519:HEX","challenge":HEX,"signature":HEX}`: 200 with `{"session":TOKEN}`, which counts for 24 h, until the installation's key changes or harbour starts again; 403 for a key no installation has, a wrong signature, or a challenge that is not harbour's, ran out or was used; 400 when it does not parse |
| `POST /api/offer/DISPLAY` | 200 with the answer; 504 when gangway did not answer in 15 s; 503 when 32 offers already wait; 429 after 128 offers from the address within a minute, as many as the phones of an event behind one NAT make; 413 over 64 KiB; 400 when it is not `{"sdp":...}`; 404 for a display no admin entered |
| `GET /api/dock?displays=VERSION&games=VERSION` | 200 with `{"id":...,"sdp":...,"display":...}`; 204 when none came in 25 s, when a newer request of the same installation's gangway took over, when the displays or the games changed while it waited, or at once when a `VERSION` given is not that of its list; either with the headers `Displays-Version` and `Games-Version`; 403 without a session |
| `GET /api/displays` | the installation's list of displays with its version, as above; 403 without a session |
| `GET /api/games` | the games the installation offers ([ADR 30](adr/0030-games-on-offer-kept-in-harbour.md)) and its figurehead ([ADR 32](adr/0032-the-installations-settings-kept-in-harbour.md)), as JSON: `{"version": "…", "games": [{"id": 7, "reference": "owner/repo/path@commit", "name": "Race", "players": [2, 4]}], "figurehead": {…} or null, "own": false, "blocked": ["owner", "owner/repo"]}`, `own` whether players may bring their own games and `blocked` the sources they may not bring them from, in lower case ([ADR 40](adr/0040-players-bring-their-own-games.md)); a captain takes a list without them as allowing none. `id` is harbour's number for the entry, which stays when the entry moves on; the captain offers the game by it. `reference` is what to load with the loader of [ADR 14](adr/0014-games-loaded-from-github-by-anyone.md): the commit for a pinned entry, the branch or tag as entered for one that follows. Hidden entries are left out of `games`; the figurehead may be one. `version` changes with any change to the list; a change also ends a waiting `GET /api/dock`. 403 without a session |
| `POST /api/answer/ID` | 200; 404 when the phone no longer waits, or its offer went to another installation; 403 without a session |
| `POST /api/crew` | the captain posts `{"address":"HOST:PORT"}`, where sailors reach it, written as a display's address: 200; 400 for a bad address; 403 without a session. harbour keeps it while it runs, so the captain posts it every minute, and at once when it changed |
| `GET /api/crew/INSTALLATION` | for anyone, as sailors run by anyone ask: 200 with `{"address":...,"pin":"sha256:..."}`, the address `null` while the captain has not posted it, the pin that of the installation's key; 404 for an installation that is not there or has no key |
| `POST /api/stats` | gangway posts the `Stats` it got from the captain, as JSON, at most every 5 s, with the crew's `numbers` as the phones get them (`{"scene":…,"rate":…,"reach":…,"sounded":…,"sailors":…,"pixels":…}`, [ADR 37](adr/0037-players-and-harbour-see-the-crews-numbers.md)). harbour keeps the sailing, and adds what each total grew since the sailing's last report to the minute the report came in, per display, sailor name and gang, with the most sessions at once; and the scene, its mean and highest per display and minute, and each voyage as last reported, one left open by a sailing silent for a minute ending with its last report, and each sounding once, as it came first ([ADR 43](adr/0043-statistics-over-time-in-harbour-gangs-and-voyages.md)): 200; 409 for a sailing another installation reported first; 500 when the database fails, the report then counted with the next; 400 for what does not fit (an improper sailing or version, improper sailor names or gangs, more than 100 sailors or 200 totals, a display or game name over 64 bytes, a source over 256 bytes or with control characters); 403 without a session |
| `GET /api/stats` | the `Stats` posted last, with `age` in seconds; `null` before any came |
| `POST /api/telemetry` | gangway posts the `Telemetry` it got from the captain ([ADR 34](adr/0034-input-telemetry-along-the-whole-path.md)), as JSON, at most every 5 s: the game loop's last second, each connected phone's last second with its name and last report, each sailor's last watch, the crew's `numbers` as with the statistics, and the last sounding of the display ([ADR 36](adr/0036-the-captain-takes-soundings-of-the-display.md)) or `null`: `{"display":"hall","age":120,"threshold":0.35,"steps":[{"pixels":768,"share":0.97},{"pixels":2048,"share":0.2}],"reach":{"about":1500},"pixels":2073600}`, `age` in seconds as it left the captain, `pixels` the display's, shares from 0 to 1, the steps by size, `reach` `{"less":n}`, `{"about":n}`, `{"all":n}`, `"empty"` (no sailors: none taken, no steps) or `null`. 200; 400 for what does not fit (more than 64 phones or 100 sailors, improper sailor names, player names over 16 characters or with control characters, a sounding with an improper display name, more than 40 steps or a share outside 0 to 1); 403 without a session. harbour keeps only the latest per installation, in memory, and shows it to admins on `/admin/installations/{name}/telemetry`; there is no public read |
| `GET /stats` | the public page with the statistics; it reloads every 10 s and says so when they are a minute old. With `?over=hour` (the default), `?over=day` or `?expedition=ID` (404 for none of the installation shown), the history of the installation shown ([ADR 43](adr/0043-statistics-over-time-in-harbour-gangs-and-voyages.md)): the pixels a second and the sailors active, the reach of each sounding beside the scene, as SVG, the highscores of sailors and gangs of the last hour, today, each expedition that started (the latest 10) and all time, without the names its admins struck, and today's voyages and games, in UTC |
| `GET /api/stats/history` | the same history as JSON, `?over=hour`, `?over=day` or `?expedition=ID`: `{ over, now, from, to, bucket, sent, soundings, scenes, hour, today, all, voyages, games, expedition, expeditions }`, `over` then `expedition` and `expedition` the one looked back over `{ id, name, start, end }` from its start to its end in about 96 stretches, `expeditions` the latest 10 that started `{ expedition, board }`, `sent` per `bucket` seconds `{ start, pixels, bytes, sailors }`, `scenes` per bucket `{ start, mean, highest }`, the boards `{ sailors, gangs }` of `{ name, gang, pixels }`, 10 places each; `null` before any captain reported; 400 for another `over`, 404 for an expedition the installation shown does not have |
| `GET /api/stats/minutes.csv` | the minutes of the installation shown, `?from=&to=` in seconds since the Unix epoch, the last hour unless asked, a week at most (400 else): `minute,display,sailor,gang,pixels,bytes,sessions` |

A captain in dev mode, on a game author's own machine, opens a dev route
instead of logging in ([ADR 42](adr/0042-local-development-through-a-dev-route-on-harbour.md)):
harbour keeps it in memory only, with no installation, display or key
behind it. The phones open the page at `/dev/TOKEN`; it posts its offers
to the route, and the captain fetches them and answers with
`Authorization: Bearer SECRET`, the secret it got when it opened the
route. A route is gone once its captain has not asked for offers for a
minute, when the captain closes it, when harbour starts again, or when an
admin forbids dev routes in the office; they are forbidden until an admin
allows them, for the whole harbour.

| Request | Answers |
| --- | --- |
| `POST /api/dev` | opens a route: 200 with `{"token":...,"secret":...,"idle":60}`, the token 16 hex digits for the phones, the secret 64 for the captain, `idle` the seconds after which the route is gone without a request for offers; 403 while dev routes are not allowed; 429 when 4 routes from the address or 64 in all are open |
| `GET /dev/TOKEN` | the page, which finds the route by its path; 404 for a route not open |
| `GET /api/dev/TOKEN` | `{"name":TOKEN,"title":...,"description":"","dev":true}`, for the page, in the shape of a display's; 404 for a route not open |
| `POST /api/dev/TOKEN/offer` | as `POST /api/offer/DISPLAY`, but 503 when 8 offers already wait for the route; 429 also after 60 offers to the route within a minute, from all addresses; 404 when the route is not open or closes while the phone waits |
| `GET /api/dev/TOKEN/dock` | 200 with `{"id":...,"sdp":...,"display":TOKEN}`; 204 when none came in 25 s, or when a newer request for the route took over; 404 for a wrong secret or a route not open. Each request keeps the route open |
| `POST /api/dev/TOKEN/answer/ID` | 200; 404 for a wrong secret, or when the phone no longer waits or its offer went to another route |
| `DELETE /api/dev/TOKEN` | closes the route: 200; 404 for a wrong secret or a route not open |

The captain in dev mode opens its route at start, asks for offers as
gangway does at `/api/dock`, and answers each at the captain's first
display; it fetches no lists and posts no statistics, telemetry or
address for sailors, and redeems no operator tickets. When harbour no
longer has the route, it opens another and says the new page's URL; it
closes the route as it ends on Ctrl+C.

Admins work in harbour's office, the HTML pages under `/admin`, logged in
with a session cookie; see plan
[0008](development/0008-harbour-administration-completed.md), part 3. For the
phones' page and gangway:

| Request | Answers |
| --- | --- |
| `GET /admin/me` | 200 with `{"admin":NAME}` with a session; 403 without |
| `POST /admin/ticket?display=NAME` | 200 with `{"ticket":...}`, an operator ticket for the installation of the display, counting once for a minute; 403 without a session; 404 for a display no installation has; 503 while 1024 are open |
| `POST /api/operator` | gangway redeems `{"ticket":...}`: 200 with `{"admin":NAME}` when it counts for gangway's installation; 404 when not, or no longer; a ticket counts once either way; 403 without a session |

Any request gets 503 while 256 others are being served. Behind a reverse
proxy (`forwarded = true`), the address for the limit is the last entry of
`X-Forwarded-For`. The proxy reads each body whole before it passes the
request on, so that slow bodies cannot hold those 256
([harbour.md](harbour.md)).
