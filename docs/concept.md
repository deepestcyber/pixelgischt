# pixelgischt concept

Status: draft. Decisions settled here move into [ADRs](adr/) as they become firm; this document
then links to them.

## Pixelflut

Pixelflut (PF, see <https://c3pixelflut.de>) is a plain-text TCP protocol for drawing on a shared
canvas: a client sends one command per pixel (`PX <x> <y> <rrggbb>`) and can ask for the canvas
size (`SIZE`).

Pixelflut is a competitive environment and a game in itself: every client tries to get its own
pixels onto the shared canvas as efficiently as possible, while all the others try exactly the
same. Many participants have optimised their clients heavily.

PG speaks only the plain-text protocol and must work with a display that
allows a single connection per host
([ADR 8](adr/0008-plain-text-pixelflut-one-connection-per-host.md)).

## A game on top of the game

pixelgischt (PG) builds a new playing field on top of that playing field. The canvas can never be
drawn on undisturbed, and that is what makes new concepts for simple games possible.

PF displays usually have areas that are contested to different degrees. This creates a **fog**
over the playing field, of different density in different areas. A game running in PG has to
prioritise where it writes its sprites: the more sprites, the less visible each single one is.

**Lack of information is the central feature.** Examples:

- Exploration games where nobody can ever see the whole field.
- PvP games where players exploit that some areas cannot be seen.

### No back channel

A game does not read the display.

This is a design decision. PF can read pixels back (`PX <x> <y>` without a colour returns the
current colour), but no game ever learns what is on the display, and nothing read while a game
plays changes how it is drawn. The fog is part of the game: game design and engine work with it,
not around it ([ADR 5](adr/0005-no-back-channel-from-the-display.md)). A game may ask for the
crew's numbers, though: how many pixels its scene asks for, how many the crew sends, how many
sailors there are, and the reach of the last sounding, from before it started; it may fit its
scene to them ([ADR 41](adr/0041-games-see-the-crews-numbers-and-drop-sprites.md)).

Only the captain reads, and only to measure, never during a game
([ADR 36](adr/0036-the-captain-takes-soundings-of-the-display.md)). While nothing is played it
takes **soundings** of the display: the crew draws a rectangle of one colour, and the captain
reads a random sample of it back on a connection of its own and counts the share of pixels still
ours. A binary search over sizes from one tile of 16 × 16 pixels to the whole display finds where
that share falls under the **threshold**, the share of a sprite people need to recognise it:
35 %, from a perception test with fog of noise and patterns (`tools/perception/`). The size there
is the **reach**: how many pixels the crew keeps recognisable against the fog of the moment. A
sounding takes about 8 seconds, at start and then every 15 minutes in place of the figurehead; a
lobby opened meanwhile ends it. Its result goes to the log, the trace and harbour's office. A
display that does not answer reads gives no sounding. `--sound-every MINUTES` (0 for none) and
`--sound-threshold PERCENT` set them.

People see what the games do not
([ADR 37](adr/0037-players-and-harbour-see-the-crews-numbers.md)). Every phone shows one line
with the crew's numbers, and harbour shows them on its public statistics page and in the office:
the **scene**, the pixels a round of what is shown (sprites drawn whole, and the lit world weighed
by its light); the crew's pixels a second; and the reach with the age of its sounding. A scene
larger than the reach fades into the fog, and the line marks it. Players may bring a sailor or
choose a smaller game; the game interface gets none of these numbers.

## Sprites and images

A **sprite** is something on the display: a figure, a projectile, an explosion, the background.
It shows an **image**, has a position, perhaps a velocity, and moves, changes or disappears as the
game says. An image is the picture itself: pixels that are a colour or transparent, perhaps with
several frames of an animation. Images go to the sailors once; any number of sprites can show the
same image. A sprite may draw its image transformed, such as scaled or rotated, so one image
serves many sizes and directions ([ADR 10](adr/0010-sprites-and-images.md)).

## Throughput

PG competes with heavily optimised PF clients, so it needs very high throughput.

- Sprites are **pre-rendered** wherever possible: the bytes to send over TCP lie ready in memory
  and are written out as fast as the network allows.
- Changes on the playing field are rendered when they happen. Output via PF is only the streaming
  of what is already rendered to the display.

## Pixel order and points of interest

Pixels of a sprite are sent in random order, which makes them more visible on a contested canvas.

**Lanterns** light a world ([ADR 26](adr/0026-a-map-of-tiles-lit-by-lanterns.md)): a map of
tiles and the sprites marked dark (player, torches, pickups). A lantern sits at a point, moves or
follows a sprite; its light falls off as a normal distribution, without a radius, and lanterns add
up. The light at a pixel is how often a sailor sends it per round, so the world is clear around a
lantern and fades into the fog with distance. Sprites drawn whole (signs, counters) are always
sent and lie above the world.

Lanterns replace the earlier points of interest, which weighted all sprites alike and stopped at a
radius.

## Erasing

A sprite that moves or disappears leaves its pixels behind. Fog covers them sooner or later, but
where there is little or no fog they stay. So what a sprite leaves behind has to be cleared: its
**wake** is drawn in the background colour.

A pixel once sent stays until something else draws over it, so a wake is sent once. Each
connection to the display sends it after everything it sent before, so it lands after the last
old pixel. Should a wake hit another sprite, that one is drawn again in its next round anyway.

A game may also **drop** a sprite: it is drawn once more and left without a wake, and stays until
the fog or a wake takes it ([ADR 41](adr/0041-games-see-the-crews-numbers-and-drop-sprites.md)).
See plan [0002](development/0002-sailor-completed.md), part 6.

## Distributed architecture

PG is a distributed system:

- The **captain** is the central process. It gets its displays from harbour, where admins enter
  them; sailors register there, the game is chosen and started there, and players deliver their
  input there. The game runs on the captain: it creates and moves the sprites.
- **Sailors** take sprites from the captain and write them to the display. There can be any
  number of them: anyone can add a computer by starting a sailor process that logs in to the
  captain. The more people support the project, the more powerful the system gets.
- The **crew** is all sailors registered with a captain.
- An **installation** is one captain with its crew and its gangway (see below). A game needs all
  the sailors there are, so an installation plays on one display at a time, the active one, with
  the whole crew. There may be several displays to choose from; the active display changes only
  between games ([ADR 20](adr/0020-games-started-by-players-at-the-display.md)).

Captains and sailors use the harbour at `https://pg.deepcyber.de` unless told otherwise, so that
joining takes little configuration ([ADR 46](adr/0046-pg-deepcyber-de-by-default-and-a-default-installation-for-sailors.md)).
Admins choose one installation as harbour's default: a sailor that names none, `sailor --name
NAME`, sails for it. A captain needs its key entered for an installation by an admin; it shows
the key when harbour turns it away.

A sprite can be drawn by several sailors at once, each sending all its pixels in its own random
order, so they complement each other and some pixels come twice, as the fog would overwrite them
anyway. How many sailors draw a sprite is how the captain weights it
([ADR 11](adr/0011-several-sailors-draw-a-sprite.md)). Which sprites go to which sailors is still
open. What latencies look like with this technique will probably only show in the field.

### Wired LAN only

All bulk traffic runs over wired LAN only, never over wireless: wireless bandwidth is limited,
and PG traffic would ruin the network for everyone else. This covers the pixel output to the
display and the distribution of work from the captain to the sailors (sailors reach the display
over LAN anyway).

Player input is light control traffic and may come over WLAN (see below).
See [ADR 6](adr/0006-wired-lan-for-bulk-traffic.md).

## Games

PG is to run at Chaos events, where people write their own games for it. Their code is not
trusted, so it must not be able to bring the system down:

- Games are written in Luau, a Lua dialect made for running untrusted scripts. A game runs in
  a sandboxed **game host**, a process next to the captain, with limits on computing time,
  memory and output; a game that breaks them ends alone
  ([ADR 13](adr/0013-games-in-luau-in-a-sandboxed-game-host.md)).
- A game is a world of sprites with state. The captain sets the pace: each tick the game gets
  the time and the players' input and changes its sprites; the captain turns that into orders
  for the crew.
- A game is a directory with a manifest in a public GitHub repository, which can hold many
  games. Anyone at the display can load one from their phone; nothing is built, only the
  game's Luau runs ([ADR 14](adr/0014-games-loaded-from-github-by-anyone.md)).
- One game runs at a time per installation, on its active display.

Two [pioneer games](games/pioneers.md), a labyrinth and Pixel Pirates, sketch what games will ask of the
engine and of the protocol between captain and sailors.

## Players and controllers

The system runs on LAN servers, so controllers have to be made available to the players at the
location of the display.

- Players play on their smartphones, in the browser, so nobody has to install an app. Access is
  through a QR code posted next to each display; scanning it chooses that display.
- While nothing is played, the display shows that code itself: the **figurehead**, the game that
  runs then, draws the display's **join code**
  ([ADR 45](adr/0045-the-figurehead-shows-each-displays-join-code.md)). An outside generator
  makes it, from a template an admin sets for the installation in harbour; without one, the
  captain draws a plain code. With several displays, each shows its code in turn, `rotate`
  seconds each (60 unless the admin says otherwise, 0 for never), until someone opens a game.
- The page comes over HTTPS from **harbour**, a server on the internet. Through harbour the phone
  finds **gangway**, which runs inside the captain, and then talks to it directly over the WLAN,
  with WebRTC; game traffic never leaves the venue. Without internet there is no game
  ([ADR 18](adr/0018-controllers-over-webrtc-through-harbour-and-gangway.md)).
- The game's author shapes the controller by describing it from a fixed set of controls; our web
  app draws it, and no code of the author runs on the phones. The game can show values on it,
  such as damage or a reload. Controllers of the author's own making, in a sandboxed frame, may
  come later.
- The phone sends the state of its controls at a fixed rate, which keeps its radio awake
  ([ADR 19](adr/0019-controller-input-as-state-at-a-fixed-rate.md)).
- Players start games themselves from their phones: whoever opens a game chooses it, others
  join, waiting players get the next turn, and inactive players lose their seat
  ([ADR 20](adr/0020-games-started-by-players-at-the-display.md)).
- harbour also shows a public page for the installation with what its sailors sent, as told
  by the sailors and summed by the captain ([ADR 21](adr/0021-sailor-statistics-self-reported-summed-by-the-captain.md)).

## Development display

Development needs a simulated PF display that is heavily contested. The simulator produces the
contention itself; no other clients need to draw on it.
