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
(sailor statistics). Background: [concept](../concept.md#players-and-controllers),
the [game interface](../games/interface.md), the [protocol](../protocol.md),
and the WebRTC prototype with its measurements in `prototypes/webrtc/`.
The captain is [plan 0003](0003-captain-active.md).

Status values: `open`, `in progress`, `done`.

| # | Part | Status |
| --- | --- | --- |
| 1 | Tracer: a tap on a phone reaches a game on drydock | done |
| 2 | harbour: displays, tokens, versions, limits, NixOS module | done |
| 3 | Controller from the manifest, input at a fixed rate | open |
| 4 | Game lifecycle: free, lobby, running, over, queue | open |
| 5 | State from the game to the controller | open |
| 6 | Pixel Pirates controller | open |
| 7 | Sailor statistics, live and summed | open |
| 8 | Idle game that advertises the display | open |
| 9 | Field tests: Android, several phones, event networks | open |
| 10 | One installation, several displays | open |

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
  and reconnects. Players are numbered as they come, until seats arrive
  (part 4).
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
- gangway still hands presses on as they come, not once per tick as ADR 19
  says; that comes with axes in part 3.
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

Status: open

Goal: the web app draws a game's controller from its manifest and sends
its state as ADR 19 says.

- `[controller]` in the manifest: controls (button, slider, tilt, text,
  bar, direction) with layout, labels, colours; orientation of the phone.
  Documented in the [game interface](../games/interface.md).
- The phone sends the state of all controls on `requestAnimationFrame`,
  with a sequence number; buttons as counters.
- gangway drops stale messages, holds the last state through gaps, and
  turns the state into `{ player, control, value }` events once per tick.
- Wake lock while a controller is shown; the sensor permission on iOS is
  asked with the first tap.
- A phone that reconnects (page reloaded, WLAN dropped) gets its seat back:
  a random token kept in the browser.

## 4. Game lifecycle

Status: open

Goal: players start, join, leave and end games themselves, as ADR 20 says.
The state belongs to the installation; which display a game is played on
comes with part 10.

- The captain's configuration lists the games on offer and the idle game.
- States free, lobby, running, over; seats; queue with priority for the
  next game; rematch.
- Manifest: number of players (minimum, maximum), late joining.
- Game interface: join and leave events, `pg.over{...}` with a result that
  the phones show.
- Ends: all players gone, 60 seconds without input, the operator's token.
- The phone's screens for each state.

## 5. State from the game to the controller

Status: open

Goal: a game shows values on its players' controllers.

- Luau API, for instance `pg.player(n):set{ hull = 0.7, port = { reload =
  2.5 } }`: values for controls, controls shown or hidden, enabled or
  disabled. Cooldowns are sent as a duration once; the phone animates them.
- Carried from helm to captain in the answers, from captain to gangway, and
  to the phone on the reliable channel, only on change.

## 6. Pixel Pirates controller

Status: open

Goal: a ship steered like a wheel.

- The phone held across in both hands. Turning it like a steering wheel
  steers: the angle of gravity in the screen's plane (`devicemotion`), so
  tilting the phone towards the player does not matter. ±45° gives the
  rudder −1 to 1, with a small dead zone. A slider where there is no sensor.
- Two buttons under the thumbs: port on the left, starboard on the right.
  While a broadside reloads its button fills up and cannot be pressed.
- A bar for the hull's damage.
- The wind as an arrow relative to the ship's heading; the display keeps
  showing it absolute.
- The game sends hull, reloads and the relative wind (part 5).

## 7. Sailor statistics

Status: open

Goal: sailor operators see what their sailors sent, as ADR 21 says.

- `--name` for the sailor, in `Hello`; limits on length and characters.
- A report with the sailor's pixel and byte totals, every few seconds.
- The captain sums per name and stores the totals in a file from its
  configuration; a restart carries on.
- The captain sends live values and totals through gangway to harbour; a
  public page for the installation shows them, with the game being played
  and the active display.

## 8. Idle game

Status: open

Goal: when no game runs, the active display advertises itself and how to
join.
Details to be worked out; perhaps a QR code drawn from sprites, readable
when the fog allows.

## 9. Field tests

Status: open

Goal: what the prototype did not cover.

- Android Chrome: connection, tilt, vibration.
- Several phones on one display at once.
- A checklist for event networks: WLAN clients reach the wired LAN over
  UDP, no client isolation in the way.

## 10. One installation, several displays

Status: open

Goal: one captain, gangway and crew play on one display at a time, chosen
by the QR code a player scans, as ADRs 18 and 20 say.

- The captain's configuration lists the displays, each with a name and its
  Pixelflut address; one of them is active.
- harbour serves one installation: one token for gangway instead of one per
  display; gangway tells harbour the display names when it docks.
  `/d/NAME` stays; harbour passes the name with the offer, gangway passes
  it to the captain with the player. The NixOS module follows.
- A message from captain to sailors changes the display (address and
  size); sailors leave the old display and draw on the new one. Sailors
  that log in later get the active display in `Welcome`.
- The lifecycle (part 4) with displays: opening a game from another
  display makes it active; the queue is shared, the next lobby is on the
  display of the first player queued; rematch only on the same display.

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

## Open questions

- str0m's DTLS pulls in aws-lc-rs (C code) even with `rust-crypto`; check
  whether a pure Rust build is possible, or accept it.
- What the idle game shows (part 8).
