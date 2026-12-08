# Gangway

Status: active

Players play on their smartphones. This plan builds the way there: harbour,
a server on the internet that serves the web app and brings phones and
the installation together; gangway, a process next to the captain that holds the
phones' connections; the controllers drawn from the game's manifest; how
games are started and ended by the players; and a public page with the
sailors' statistics.

Decisions: [ADR 18](../adr/0018-controllers-over-webrtc-through-harbour-and-gangway.md)
(harbour, gangway, WebRTC; supersedes
[ADR 15](../adr/0015-declarative-controllers.md)),
[ADR 19](../adr/0019-controller-input-as-state-at-a-fixed-rate.md) (input at
a fixed rate), [ADR 20](../adr/0020-games-started-by-players-at-the-display.md)
(game lifecycle), [ADR 21](../adr/0021-sailor-statistics-self-reported-summed-by-the-captain.md)
(sailor statistics), [ADR 22](../adr/0022-controller-layouts-images-and-phone-capabilities.md)
(layouts, output, phone capabilities), [ADR 23](../adr/0023-images-made-by-the-game.md)
(images made by the game), [ADR 24](../adr/0024-player-names-and-the-operators-token.md)
(player names, the operator's token), [ADR 25](../adr/0025-waiting-for-a-seat-in-a-running-game.md)
(waiting for a seat in a running game). Background: [concept](../concept.md#players-and-controllers),
the [game interface](../games/interface.md), the [protocol](../protocol.md),
and the WebRTC prototype with its measurements in `prototypes/webrtc/`.
The captain is [plan 0003](0003-captain-active.md).

Status values: `open`, `in progress`, `done`.

| # | Part | Status |
| --- | --- | --- |
| 1 | Tracer: a tap on a phone reaches a game on drydock | done |
| 2 | harbour: displays, tokens, versions, limits, NixOS module | done |
| 3 | Controller from the manifest, input at a fixed rate | done |
| 4a | Game lifecycle: free, lobby, running, over, names | done |
| 4b | Queue, rematch, display change by QR, operator's token | done |
| 5 | Layouts, output and the phone's capabilities | done |
| 6 | Pixel Pirates for up to 8, with its controller | done |
| 7 | Sailor statistics, live and summed | done |
| 8 | Figurehead: the display shows itself and how to join (after 9) | open |
| 9 | Field tests: Android, several phones, event networks | open |
| 10 | One installation, several displays | done |
| 11 | Images made by the game | open |

## 1. Tracer

Status: done

Goal: the thinnest path through every new part. A phone opens the page on
harbour, connects to gangway over WebRTC, taps one button, and the press
arrives as input in a game running on drydock.

Built:

- Crates `str0m` (exactly 0.26.0, `rust-crypto`), `tiny_http`, `ureq` and
  `serde_json` in the workspace.
- `pixelgischt::gangway`: `Hail` (gangway to captain: `Hello`, `Input`) and
  `Signal` (`Welcome`, `Refused`), frames as between captain and sailors.
  Specified in [protocol.md](../protocol.md#gangway-and-captain), with the
  JSON messages between page and gangway.
- captain: `--gangway` (port 1342) takes gangways; their input joins the
  development input on its way to the tick. The development port stays,
  for playing and testing without phones. The captain's thread for sailors
  is now called `muster`, so that "harbour" means one thing.
- harbour (library plus binary): one display (`--display`), its gangway's
  token from `HARBOUR_TOKEN`. Serves the tracer's page at `/d/DISPLAY`,
  queues offers (at most 32 waiting), lets the phone wait 15 s for the
  answer and the gangway 25 s for an offer. A thread per request.
- gangway (library plus binary): `link` drives one str0m connection on a
  UDP socket of its own; `phone` greets a page, checks its version and turns
  its button counters into presses; `dock` fetches offers from harbour and
  serves each phone in a thread; `captain` keeps the link to the captain
  and reconnects. Players are numbered as they come; tickets came with
  part 3.
- The page: connects on load, one button "Turn" for the tracer game, sends
  the state on `requestAnimationFrame`.

Tests: harbour over HTTP (page, offer and answer, token, time-outs, limits);
gangway's controls (presses, stale messages, limits) and a phone made of
str0m that connects to gangway, is greeted, refused or ignored as it
should; and the whole chain in one test: a str0m phone posts its offer to
harbour, gangway answers, the press arrives at the captain's end.

By hand: drydock, captain with the tracer game, sailor, harbour, gangway
and headless Chromium on one host. A tap on the page's button turned the
pattern mid-field (both directions reversed).

Notes:

- A long poll of a gangway that was stopped stays waiting in harbour, and
  took the next offer into a closed connection. Now each new request for
  offers ends the older ones waiting; only the newest takes an offer.
- gangway still handed presses on as they came, not once per tick as ADR 19
  says; part 3 changed that.
- Two str0m peers on 127.0.0.1 connect without trouble. Chromium on the
  same host needs gangway on the LAN address (`--ip`), as in the prototype.

## 2. harbour

Status: done

Goal: harbour as it will run on the internet.

Built:

- Several displays, each with its own queue and token, from a TOML file
  (`--config`): `[displays.NAME]` with `token_file` or `token`, and
  `forwarded` for a reverse proxy in front. Names are checked (lower-case
  letters, digits, `-`, at most 32), tokens too (at least 16 printable
  characters). `/` lists the displays.
- Limits: 32 offers waiting per display (503), 10 offers per address and
  minute (429), 256 requests at once (503), 64 KiB per body (413). Behind a
  proxy the last entry of `X-Forwarded-For` is the address; without
  `forwarded` the header is ignored, so it cannot be used to get around
  the limit.
- `flake.nix` at the root: the package `harbour` (only its crate built and
  tested), the NixOS module `nixosModules.harbour`
  (`services.pixelgischt-harbour`: `displays.NAME.tokenFile`, `listen`,
  `forwarded`, `virtualHost` for Caddy), tokens through systemd
  credentials, the service hardened and with a dynamic user; and a VM test
  in `checks`.
- The version check between page and gangway came with part 1 (`hello`).

Tests: two displays with their own queues and tokens; the limits per
address with and without a proxy; requests at once; the configuration
file, good and bad.

Notes:

- `ureq`'s TLS now comes only where it is needed (gangway). Through it,
  harbour's tests had pulled in aws-lc-sys, which does not build in Nix
  without more setup.
- The Nix build (rustc 1.99 from nixos-unstable) and its tests pass. The VM
  test needs KVM and was not run here; its system and driver build.
- A test with 32 phones at once was flaky while other tests ran: the
  phones were not all queued after a second. It now queues 3.

## 3. Controller from the manifest

Status: done

Goal: the web app draws a game's controller from its manifest and sends
its state as ADR 19 says.

- `[controller]` in the manifest: controls with layout, labels, colours;
  orientation of the phone. Documented in the
  [game interface](../games/interface.md#the-controller).
- The phone sends the state of all controls on `requestAnimationFrame`,
  with a sequence number; buttons as counters.
- gangway drops stale messages, holds the last state through gaps, and
  turns the state into `{ player, control, value }` events once per tick.
- Wake lock while a controller is shown; the sensor permission on iOS is
  asked with the first tap.
- A phone that reconnects (page reloaded, WLAN dropped) is the same
  player: its ticket, a random token kept in the browser.

Built:

- `pixelgischt::controller`: `Controller` (orientation, up to 16 controls)
  and `Control` (name, kind, label, colour, area in percent, range), with
  `check`. Kinds for now: button, slider, wheel; layouts, the output
  kinds (text, bar, direction, list, image), `rocker` and springing
  sliders come with part 5.
- helm: `[controller]` in the manifest, checked when it is read; sent to
  the captain with `Answer::Ready`.
- captain: posts each game's controller on a `Notice`; the gangway link
  sends it as `Signal::Controller` after `Welcome` and whenever it changes.
  `Welcome` carries the tick rate. Input sent right at a game's start is
  no longer dropped: the bridge hears it before the first orders go out.
- gangway: a `Board` with what the captain said (displays, rate,
  controller) and `Tickets`, players by ticket token, remembered for
  10,000 tickets. A phone's hello names its ticket; the welcome is
  followed by the
  controller. Once per tick the newest state becomes input: value 1 per
  press (at most 10 a tick), 0 on release, axes clamped to their range when
  they change; controls the controller lacks are ignored.
- Web app: draws the controls in their areas, asks to turn the phone when
  it is held the wrong way, buttons with multi-touch, sliders, the wheel
  from the motion sensor (45° for full turn) with a slider in its place
  where there is none, wake lock and the iOS sensor permission with the
  first tap, reconnects after two seconds when the connection drops.
- Tracer: one button over the whole screen, portrait.

Tests: the controller's checks and its postcard and JSON forms, the
manifest's controller, the helm sending it, the captain posting it and the
gangway link passing each new one, the board and tickets, the per-tick
conversion (presses, releases, held, stale and lost messages, counters
going back, axes, limits, unknown controls), and over WebRTC: a phone
welcomed by ticket, getting each new controller, its presses and release as
input, the same player on coming back, refusals of an old page or a bad
ticket; the whole chain from harbour to the captain with the tracer's
controller.

By hand: drydock, captain, sailor, harbour and gangway, the page in
headless Chromium driven over the DevTools protocol. The tracer's button
filled the screen; held portrait it showed, landscape it asked to turn the
phone. After a reload the page was player 1 again. A captain restarted
with a game of a button and a slider sent the new controller to the open
page; presses, two presses within one tick, releases and a slider drag
reached the game's `tick` as expected. The wheel was not tried: headless
Chromium has no motion sensor.

Notes:

- The wheel's angle comes from gravity in the screen's frame; its sign
  and the iOS axis flip are as the specifications say, not yet tried on
  real phones (part 9).
- A tick with no new state message keeps the last state, so a held
  button stays held through gaps of the unreliable channel.

## 4. Game lifecycle

Goal: players start, join, leave and end games themselves, as ADR 20 says.
The state belongs to the installation; which display a game is played on
comes with part 10. Built in two steps.

### 4a. Free, lobby, running, over

Status: done

- The captain's configuration lists the games on offer and the figurehead.
- States free, lobby, running, over; seats in the lobby for the players,
  who are told apart by the ticket of part 3 and shown by the name they
  give (ADR 24).
- Manifest: number of players (minimum, maximum), late joining.
- Game interface: join and leave events, `pg.over{...}` with a result that
  the phones show.
- Ends: all players gone, 60 seconds without input.
- The phone's screens for each state; requests also from the development
  port.

Built:

- `pixelgischt::quarters`: `Request` (open, join, start, leave), `Status`
  with the games on offer (`Offering`) and the `Phase`, and `name`, which
  makes a given name fit to show. `pixelgischt::game`: `Player`,
  `Event` (join, leave), `Outcome`; `Command::Start` with the players,
  `Command::Tick` with the events, `Answer::Orders` with `over`.
  `Hail::Aboard` with the name, `Hail::Request`, `Signal::Status`.
- helm: `players = [min, max]` (default `[1, 8]`, at most 64) and `late` in
  the manifest; `join` and `leave` of the script before the tick,
  `pg.players()`, `pg.player(n).name`, `pg.over(text | { text, list })`,
  taken once and dropped with a failed tick.
- captain: `--game DIR` (repeatable) and `--figurehead DIR`, or `games`
  and `figurehead` in the configuration file; `games/tracer` for both by
  default, the id is the directory's name. Manifests are read at start.
  The quartermaster (`captain::quarters`) keeps the state: free and lobby
  run the figurehead, which takes anyone's input; the opener takes seat
  1, a full lobby starts by itself, the opener starts once the minimum is
  seated; a lobby without anyone joining or leaving for 2 minutes lapses;
  running takes only the seated players' input, a seated player's input
  other than `motion` keeps it alive for 60 seconds; over shows the
  outcome for 10 seconds while the game keeps running without input, then
  the figurehead anew. A game that fails is over without an outcome and
  cleared at once. The bridge runs what the quartermaster wants, a helm
  per game directory, and posts the state on the `Notice`; the gangway
  link sends it as `Status`. The development port takes `open P GAME`,
  `join P`, `start P`, `leave P`.
- gangway: names from the hello and `{"name":...}`, made fit and sent as
  `Aboard`; `{"request":...}` passed on as `Request`; the state of play
  sent to each phone as `{"status":...}` after the game and when it
  changes.
- Page: a name, suggested at random the first time and kept; screens for
  the games on offer (open), the lobby (join, start, leave), a game others
  play (join when it takes late players) and its end with the outcome.
  The controller shows only to a player seated in the game running, with
  a corner button to leave.
- Tracer: 1 to 8 players, late joining.

Tests: the quartermaster's states and their times with injected clocks;
the new messages in postcard and JSON; the manifest's players; the
script's join, leave, players, names and outcome, and outcomes that fail;
the captain's configuration of games; the development port's requests;
the gangway link telling the state of play; the bridge switching from the
figurehead to an opened game, dropping unseated input, telling the game
who joined and left, and back to the figurehead after the outcome; over
WebRTC a phone's name, requests and the state of play, and names and
requests before the greeting ignored.

By hand: drydock, captain with the tracer and a test game for one to
three players, sailor, harbour and gangway, the page in headless Chromium
driven over the DevTools protocol, a second and third player from the
development port. The page offered both games with a suggested name; the
name changed to Anna and stayed after a reload. Anna opened the test game,
player 2 joined, Anna started it: the figurehead went, the game came, the
controller showed with the players' list; player 3 joined late and left,
which the list showed; player 3's input, unseated, did not reach the game.
Anna's tap on the game's end button showed the outcome with the comings
and goings on the page, ten seconds later the games on offer again and the
figurehead on the display. As a spectator of a game others play, the page
offered to join; joined, it showed the controller, and the corner button
left it again. When the last player left, the game was over without an
outcome.

Notes:

- A player joined a running game from any display; 4b allows it only at
  the game's display, as ADR 20 says.
- A phone that goes keeps its seat; the game ends when its players give no
  input for 60 seconds.
- The figurehead is the tracer until part 8.

### 4b. Queue, rematch, display, operator

Status: done

- Queue with priority for the next game; rematch for the last players on
  the same display.
- With several displays (part 10): opening a game from another display
  makes it active; the queue is shared, the next lobby is on the display
  of the first lobby queued; rematch only on the same display. The captain
  knows each player's display from `Aboard`. Joining only at the game's
  display.
- The operator's token (ADR 24): `#operator=TOKEN` on the page, passed to
  the captain, which lets that phone end the lobby or the game running.

Decided with the user:

- The queue is a line of waiting lobbies: while a game is open, a player
  opens the next one at their display, and others at that display take
  its seats. After the game, the first becomes the lobby, at its display;
  when that is the last game's display, the seats left are kept for the
  last players for 30 seconds.
- Without a waiting lobby, the last players are offered the same game
  again at the same display for 30 seconds, the opener still the opener;
  nobody taking it, the installation is free; ADR 20 says so now too.
- The operator ends the lobby or the game running, nothing more.

Built:

- `pixelgischt::quarters`: `Request::Queue(opener)` and `End(token)`, a
  `Debug` that leaves the token out of logs; phases with their display,
  the lobby with the players `invited` to a rematch; `Status::queue` of
  `Waiting` lobbies.
- captain: the quartermaster knows each player's display from `Aboard`
  (the active one for players of the development port) and the active
  display; opening a game at another display while free makes it active,
  and the bridge moves the crew there; a display that does not answer
  leaves the crew where it is. Joining a lobby, a game or a waiting lobby
  only at its display; a player has one seat at most, in the lobby, the
  game or the queue; at most 8 waiting lobbies. A lapsed or ended lobby
  lets the queue come too. The operator's token from
  `CAPTAIN_OPERATOR_TOKEN`, compared in constant time. The development
  port takes `queue P OPENER` and `end P TOKEN`.
- Page: games for the next round and the waiting lobbies (join, leave),
  "Play again" for a rematch, where each game is, and an operator's
  button to end, with the token from the address's fragment.

Tests: the quartermaster's queue, rematch with and without a queue, at the
same and another display, its lapse, leaving the queue, the queue's limit,
displays for opening and joining, the operator's token right, wrong and
missing; the request's log without the token; the bridge moving the crew
to the display a game was opened at, and a rematch after an outcome; the
development port's new lines; the operator's token from the environment.

By hand: two drydocks, hall and foyer, captain with both and an
operator's token, sailor, harbour and gangway; two pages in separate
browser contexts of headless Chromium, Anna at the hall and Bo at the
foyer. Anna opened the race at the hall; Bo saw it gathering at the hall,
without a seat to take, and queued a race at the foyer. Anna started and
ended her race; after its outcome Bo's waiting lobby became the lobby, the
crew moved to the foyer, and Anna, at the hall, saw it gathering there
without a rematch. Bo started it. A page at the hall opened with
`#operator=TOKEN` showed a button to end; it ended a lobby and a running
game; a wrong token from the development port was refused, and the
captain's log shows `End(…)` without the token.

## 5. Layouts, output and the phone's capabilities

Status: done

Goal: a game switches its players' layouts, shows values and pictures on
their phones, and gives players without a motion sensor another way to
steer, as [ADR 22](../adr/0022-controller-layouts-images-and-phone-capabilities.md)
says.

- Manifest: named layouts (`[controller.layouts.NAME]`), the first where
  players start; the present form stays as the layout `main`. A layout may
  name a `fallback` for phones without a motion sensor. Output kinds
  `text`, `bar`, `direction`, `list`, `image`; input kind `rocker` and
  sliders with `spring = true`. Images marked `phone = true`, at most
  256 KiB together.
- Luau: `pg.player(n):layout(name)`, `pg.layout(name)`,
  `pg.player(n):set{ ... }`, `pg.set{ ... }` (values, shown or hidden,
  enabled or disabled, cooldowns sent as a duration once),
  `pg.player(n).motion`, and the input control `motion` on changes.
- Carried from helm to captain in the answers, from captain to gangway,
  and to the phone on the reliable channel, only on change. gangway keeps
  each player's layout, capabilities and values, for a phone that comes
  back.
- Page: all layouts and phone images with the game; switches, values,
  lists with pictures; reports its capabilities in hello and when they
  change (iOS after the first tap).

Built:

- `pixelgischt::controller`: a `Controller` is now its `Layout`s, each with
  orientation, fallback and controls; kinds `rocker`, `text`, `bar`,
  `direction`, `list`, `image`, sliders with `spring`. Checks: at most 8
  layouts, fallbacks that exist and have no wheel, a name of the same sort
  in every layout, `motion` reserved. `Setting` (value, shown, enabled,
  cooldown), `Change` (layout or setting, for one player or everyone),
  `Rig`, what the game set: everyone's over single players' set before.
  `Picture`, an image for the phones.
- helm: `[controller.layouts.NAME]` in the order of the file (by
  `toml::Spanned`, as toml hands tables out by name), the old form as
  `main`; `phone = true` on images, at most 256 KiB together. Luau
  `pg.layout`, `pg.set`, `pg.player(n)` with `:layout`, `:set`, `.motion`,
  `.number`, every value checked against its control; changes of a call in
  `Answer::Ready` and `Answer::Orders`, at most 1000, none from a failed
  call.
- captain: the `Notice` holds the controller, the pictures and the rig;
  the gangway link sends `Signal::Controller` (with the pictures) when a
  game starts and `Signal::Rig`, the whole rig, whenever it changes.
- gangway: the `Board` keeps the game, the rig and when each cooldown
  came, and gives each player their `View`: layout, fallback taken, and
  settings with the seconds left of cooldowns. A phone gets `game` with
  the images in binary chunks of 16 KiB, `layout`, and `set` with what
  changed; all of it through an outbox that hands the channel only what it
  takes (str0m buffers 128 KiB). Hidden, disabled or absent controls bring
  no input; a button held when its layout goes is let go. The hello and
  `{"motion":...}` say whether the phone has a motion sensor; gangway
  passes it on as input `motion`.
- Web app: layouts, the output kinds, pictures drawn pixel by pixel,
  rocker, springing slider, cooldowns as a shrinking cover, hidden and
  disabled controls; reports the motion sensor once it moves; draws anew
  when the phone turns.

Tests: the controller's and rig's rules and forms; the manifest's layouts
in order, its errors and pictures; the Luau interface with every kind and
its errors; the captain posting and passing controller, pictures and rig;
the board's views, fallbacks and cooldowns; per tick, hidden and disabled
controls and a button let go by a new layout; over WebRTC a phone getting
game, layouts, fallback and back on `motion`, settings and pictures; the
whole chain from harbour to the captain with a game setting a text.

By hand: drydock, captain with a test game of three layouts (a lobby with
a list of players with their ships, a note and a button; a wheel layout;
its fallback with buttons, rocker, springing slider, bar, direction and
image), sailor, harbour, gangway, and the page in headless Chromium. The
lobby showed the ships from the game's PNG; `ready` switched the player
to the fallback, the game saw `motion 0`, `ready 1` and `ready 0`; the
rocker gave -1 and 0, the sail 0.875 and back to 0.5, `port` started its
cooldown and a second press during it brought nothing. A reloaded page kept
its layout. The wheel itself was not tried: no sensor in headless Chromium.

Notes:

- A layout or setting for a player number no phone has yet waits for
  that player.
- The captain sends the whole rig on every change, at most once a tick;
  gangway sends phones only what changed.

## 6. Pixel Pirates for up to 8

Status: done

Goal: Pixel Pirates as a game people walk up to and play together, with a
ship steered like a wheel; the slice from phone to display for a real
game.

- 1 to 8 players, one ship and colour each; one can sail alone. Players
  join and leave at any time. There is no winner: the game goes on as
  long as anyone sails.
- Kills count for each ship, for each life: a ship that sinks starts again
  from none. Every phone lists the ships, most kills first.
- A sunk ship's player is asked on the phone whether to sail again, for
  10 seconds; nothing pressed goes ashore. While someone waits for a seat,
  a sunk ship goes ashore at once and its player can wait again; someone
  starting to wait while a sunk player decides greys out sailing again.
  This needs the engine to let players wait for a seat and the game to let
  players go ([ADR 25](../adr/0025-waiting-for-a-seat-in-a-running-game.md)).
- The phone held across in both hands. Turning it like a steering wheel
  steers; without a sensor a rocker at the bottom in the middle, between
  the broadside buttons (part 5). Port on the left, starboard on the
  right; while a broadside reloads its button fills up. A bar for the
  hull; the wind as an arrow pointing as on the display, next to the
  player's own ship, turned as on the display. (First built relative to
  the heading; changed after trying it.) A tiny map under the ship shows
  where it is, and only it, to find one's ship at the start.

Built:

- Engine (ADR 25): a running game that takes late players and is full
  lets players at its display wait for a seat (`Join`), at most 16,
  shown in `Phase::Running { waiting }`; `Leave` leaves the line. A seat
  that frees goes to the first one waiting, with `Leave` and `Join`
  events for the game. `Command::Tick` carries `waiting`, `Answer::Orders`
  `leaving`; in Luau `pg.waiting()` and `pg.player(n):leave()`. When the
  game ends, those waiting are invited to the rematch with its players.
  The page shows the line, "Wait for a seat", and the player's place in
  it.
- Pixel Pirates: `players = [1, 8]`, `late = true`; 8 ship images, also on
  the phones (`draw.py`); berths from `rules.luau`, a new ship takes the
  one farthest from the ships afloat. Layouts `wheel` (fallback `touch`)
  with hull, ships, the player's ship (`boat`), the tiny map (`chart`,
  an image of 16 x 9 cells, a frame for each), wind, port, rudder,
  starboard, and `sunk` with a note, "Sail again", "Go ashore" and the
  ships. The list changes at most twice a second, and only when it
  differs; the ship when its frame does, the wind with the display's. Balls fired
  before a ship sets sail pass it, so that no ship sinks where it starts.
  Balls, like ships, come back on the other side when they leave the
  display: they hit and splash there.
  `play.sh` opens and starts the game for player 1 and joins player 2.
- captain: Pixel Pirates on offer by default, next to the tracer; the
  tracer stays the figurehead.

Tests: the captain's waiting line (order, display, limit, leaving it, the
game letting players go, the rematch); `pg.waiting` and `p:leave` in the
helm and across its wire; Pixel Pirates in the helm: the eight colours,
berths, the wind, the own ship and the map on the phone, reload on the phone, hull, sailing again,
going ashore by choice and by time, making room for someone waiting,
greying out, players coming and going, the list by kills.

By hand: drydock at 120x80, captain, sailor, harbour, gangway and headless
Chromium with three players at once (one browser context each), Pixel
Pirates copied with 2 seats, ships lying still a third of the display
apart and sunk by one hit. Cy waited for the full game ("You get the next
seat."); Anna's broadside sank Bo, who went ashore at once while Cy took
the seat; Bo waited again and took Anna's seat when Cy sank her. With
nobody waiting, Bo, sunk, saw "Sunk by Cy. Sail again? 9 s left."; Anna
began to wait and "Sail again" greyed out with "Someone waits for your
seat"; "Go ashore" gave her the seat. Sunk again with nobody waiting, Anna
sailed again with "Sail again". The first run found ships sinking where
they set sail, to the rest of a broadside: fixed and tested. The wheel
itself was not tried: no sensor in headless Chromium.

Notes:

- `idle` (60 s without input) still ends the game: a ship sailing
  straight with nobody touching the phone counts as nobody playing.
- A sunk player deciding holds a seat for up to 10 seconds while someone
  waits; the game, not the captain, decides that.

## 7. Sailor statistics

Status: done

Goal: sailor operators see what their sailors sent, as ADR 21 says.

- `--name` for the sailor, in `Hello`; limits on length and characters.
- A report with the sailor's pixel and byte totals, every few seconds.
- The captain sums per name and stores the totals in a file from its
  configuration; a restart carries on.
- The captain sends live values and totals through gangway to harbour; a
  public page for the installation shows them, with the game being played
  and the active display.

Built:

- sailor: `--name` (default `anonymous`; ASCII letters, digits, `-`, `_`,
  `.`, at most 24, checked by `pixelgischt::protocol::check_sailor_name`),
  sent in `Hello`. Every connection counts the `PX` lines and bytes of each
  write that went through whole, in one `Tally` for the process; the ping
  thread sends what was counted since the login as `Report::Tally` every
  2 s. The captain refuses improper names.
- captain: the crew keeps, per sailor, its name, when it logged in and its
  last tally; what is new goes to the totals of its name (pixels, bytes,
  first and last seen). A count that goes back starts anew from there.
  `--stats FILE` (or `stats` in the config file) keeps the totals in a
  text file, a line per name, read at start (a broken file stops the
  start rather than being overwritten) and written through `FILE.tmp` and a
  rename every 2 s while they change. A thread posts `Stats` on the notice
  every 2 s: display, game running by its name, per sailor the rates over
  the last 10 s and its sprites, the 200 totals with the most pixels;
  gangway gets them as `Signal::Stats`.
- gangway posts them to harbour's `POST /api/stats` at most every 5 s; an
  older harbour without it answers 404, which gangway says once.
- harbour keeps the last ones and shows them at `/stats` (server-rendered,
  reloads every 10 s, flags them after a minute without news) and as JSON
  at `/api/stats`; the index links to the page.

- On SIGINT, SIGTERM or SIGHUP the captain stores the totals once more
  and ends (`ctrlc` with `termination`); before, it ended without a word.
- harbour on pg.rangur.com shows the page once it is updated there; an
  older harbour only costs gangway one line in its log.

## 8. Figurehead

Status: open

Goal: when no game runs, the active display shows the figurehead, a game
that shows the display and how to join. Comes after the field tests
(part 9); until then the tracer is the figurehead.
Details to be worked out; perhaps a QR code drawn from sprites, readable
when the fog allows.

## 9. Field tests

Status: open

Goal: what the prototype did not cover.

- Android Chrome and iPhone Safari: connection, the wheel (its direction,
  the iOS sign, the sensor permission and the fallback without a sensor).
- What pictures (part 11) cost the input with many phones; the default
  budget per phone.
- Several phones on one display at once.
- A checklist for event networks: WLAN clients reach the wired LAN over
  UDP, no client isolation in the way.

First findings, with an iPhone through harbour over HTTPS:

- The page asked for the motion sensor on the first `pointerdown`, which
  is no user activation for a touch: Safari refused without asking, and
  the page never asked again. It now asks on `pointerup`, `touchend` and
  `click`, again on every tap until the browser answers.
- A global `function orientation()` of the page hid `window.orientation`:
  where `screen.orientation.angle` was 0 or missing, the wheel's angle
  was `NaN` and the wheel stood still. Renamed; 0 counts as an angle now.
- iOS was told by `DeviceMotionEvent.requestPermission`, which Chrome has
  too, so Android would have steered the wrong way round. Now by the user
  agent (and iPadOS by its touch points).
- `#debug` in the page's address shows what the sensor says: permission,
  events, raw gravity, the screen's angle, the wheel's degrees and value.

## 10. One installation, several displays

Status: done

Goal: one captain, gangway and crew play on one display at a time, chosen
by the QR code a player scans, as ADRs 18 and 20 say.

Built:

- captain: `--display NAME=HOST:PORT`, repeatable, the first active at
  start (default `drydock=127.0.0.1:1337`). The crew holds the active
  display (`Station`); a sailor gets it in `Welcome`. The bridge takes
  `Call`s: input, `Aboard` (logged for now), and `Shift`, which asks the new
  display for its size, ends the game, clears it, moves the crew and starts
  the game anew there. Unknown, silent or the same display: nothing moves.
  The development port takes `display NAME` for it, until part 4b lets
  players do it.
- Protocol: `Order::Moved` (captain to sailor), `Signal::Welcome` with the
  display names, `Hail::Aboard` with a player's display. Still version 1.
- sailor: `Moved` ends its stay; it takes its sprites off, logs in again
  at once and draws on the display the `Welcome` names. The crew lets all
  sailors go with `Moved`, so a sailor logging in again is not taken for a
  twin of its old self.
- gangway: no `--display`; it learns the names from the captain and docks
  with them, `/api/dock?display=A&display=B`; it does not dock before. Each
  offer carries its display; a phone's first welcome sends `Aboard`.
- harbour: one token (`token` or `token_file` at the top of the file);
  display names from gangway's last request for offers, any proper name
  before that. One queue. `/api/answer/ID`. `check_name` now lives in
  `pixelgischt::display`, which harbour uses.
- NixOS module: `tokenFile` instead of `displays.NAME.tokenFile`.
- captain: `--config FILE`, a TOML file with the displays in order
  (`[[displays]]` with `name` and `address`), in place of `--display`. The
  games on offer and the figurehead joined it with part 4a, the
  operator's token comes with 4b.

Tests: the crew's move, the sailor told and let go, the bridge's shift
(and what does not shift), the development port's `display`, captain and
gangway passing displays and `Aboard`, the sailor ending its stay on
`Moved`; in process end to end, a crew moving from one drydock to another
with the game starting there, and the whole chain from a phone's offer for
a display through harbour and gangway to the captain; harbour's queue,
names and token over HTTP.

By hand: two drydocks (320x180 and 200x120), captain with both, a sailor
binary. `display foyer` moved the pattern to the second drydock and
cleared the first; `display hall` moved it back. The Nix package and the
VM test's system build; the VM test itself needs KVM and was not run.

Notes:

- What gangway hears while the captain is away is dropped, `Aboard`
  included; after a reconnect the captain does not know the players'
  displays until they come aboard again. Part 4b, with the displays of
  players, has to handle it.
- Wakes on the old display may be cut short: the sailor stops its
  connections right after taking its sprites off. The game is cleared
  before the move, so there is little left to take off.

## 11. Images made by the game

Status: open

Goal: a game paints images while it runs and shows them on the phones, as
[ADR 23](../adr/0023-images-made-by-the-game.md) says.

- Luau: `pg.canvas(width, height)` with pixels, rectangles and frames of
  the game's images drawn on it; `pg.picture(name, canvas)`, replacing and
  removing by name; canvas pixels counted against the script's memory.
- helm: encodes pictures and the manifest's phone images as PNG; answers
  with pictures made and removed. Limits: 512×512 pixels and 64 frames a
  picture, 256 pictures and phone images, 4 MiB of PNG together, in place
  of the 256 KiB of part 5.
- captain and gangway: the newest picture of each name, outside the rig;
  a phone gets only versions it has not got, within a budget per phone
  (64 KiB/s by default, configurable), after layout and settings.
- Page: pictures replaced and removed; controls showing them redrawn.
- Part 9 measures what pictures cost the input in a full WLAN and sets the
  budget.

## Decided

- harbour on the internet, gangway in the LAN next to the captain, WebRTC
  between phones and gangway (ADR 18). Without internet no game.
- harbour runs on `tiny_http`, a thread per request; gangway long-polls it
  for offers.
- Input as state at a fixed rate on the unreliable channel (ADR 19).
- Players start games through their phones; the opener chooses the game;
  the queue has priority over the last players (ADR 20).
- One installation (captain, gangway, crew) plays on one display at a
  time with all its sailors; each display has its own QR code, and
  scanning it chooses the display; the queue is shared (ADRs 18, 20).
  harbour serves one installation.
- Statistics public, with names the operators choose; totals kept by the
  captain (ADR 21). The protocol stays at version 1.
- The captain keeps its development input port next to gangway, for
  playing and testing without phones.
- Controllers have named layouts the game switches, output controls with
  the game's images, and fallbacks for phones without a motion sensor
  (ADR 22). Protocol versions stay at 1 until the first release.
- Games paint pictures in Luau for the phones; gangway sends each phone
  the newest version within a budget (ADR 23).
- A full running game that takes late players lets players wait for a
  seat; the game knows how many wait and can let players go (ADR 25).

## Open questions

- str0m's DTLS pulls in aws-lc-rs (C code) even with `rust-crypto`; check
  whether a pure Rust build is possible, or accept it.
- What the figurehead shows (part 8).
