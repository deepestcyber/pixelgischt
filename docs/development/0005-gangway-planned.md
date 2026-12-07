# Gangway

Status: planned

Players play on their smartphones. This plan builds the way there: harbour,
a server on the internet that serves the web app and brings phones and
displays together; gangway, a process next to the captain that holds the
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
| 1 | Tracer: a tap on a phone reaches a game on drydock | open |
| 2 | harbour: displays, tokens, versions, limits, NixOS module | open |
| 3 | Controller from the manifest, input at a fixed rate | open |
| 4 | Game lifecycle: free, lobby, running, over, queue | open |
| 5 | State from the game to the controller | open |
| 6 | Pixel Pirates controller | open |
| 7 | Sailor statistics, live and summed | open |
| 8 | Idle game that advertises the display | open |
| 9 | Field tests: Android, several phones, event networks | open |

## 1. Tracer

Status: open

Goal: the thinnest path through every new part. A phone opens the page on
harbour, connects to gangway over WebRTC, taps one button, and the press
arrives as input in a game running on drydock.

- New crates `harbour` and `gangway` in the workspace. Crates asked for
  first: an HTTP server for harbour, `str0m` for gangway.
- harbour: serves one page, passes offers and answers between phones and
  one gangway (as the prototype does).
- gangway: logs in to harbour, answers offers, holds the DataChannels,
  connects to the captain.
- captain: a link for gangway (TCP, postcard frames), carrying input into
  the tick in place of the development input port. The messages are
  specified in [protocol.md](../protocol.md).
- A test runs harbour, gangway, captain and a headless browser on one host.

## 2. harbour

Status: open

Goal: harbour as it will run on the internet.

- Several displays; each has a name in the URL and a token its gangway logs
  in with. Configuration of displays and tokens.
- Version check between page and gangway (ADR 18).
- Limits: request sizes, offers per address and minute, pending offers per
  display.
- A NixOS module with a VM test, as the prototype's flake has.
- How gangway stays connected to harbour (long poll or WebSocket) is decided
  here.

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
  public page per display shows them, with the game being played.

## 8. Idle game

Status: open

Goal: when no game runs, the display advertises itself and how to join.
Details to be worked out; perhaps a QR code drawn from sprites, readable
when the fog allows.

## 9. Field tests

Status: open

Goal: what the prototype did not cover.

- Android Chrome: connection, tilt, vibration.
- Several phones on one display at once.
- A checklist for event networks: WLAN clients reach the wired LAN over
  UDP, no client isolation in the way.

## Decided

- harbour on the internet, gangway in the LAN next to the captain, WebRTC
  between phones and gangway (ADR 18). Without internet no game.
- Input as state at a fixed rate on the unreliable channel (ADR 19).
- Players start games through their phones; the opener chooses the game;
  the queue has priority over the last players (ADR 20).
- Statistics public, with names the operators choose; totals kept by the
  captain (ADR 21). The protocol stays at version 1.

## Open questions

- HTTP server crate for harbour, and how gangway keeps its link to harbour.
- str0m's DTLS pulls in aws-lc-rs (C code) even with `rust-crypto`; check
  whether a pure Rust build is possible, or accept it.
- Does the captain keep its development input port next to gangway, for
  tests without phones?
- What the idle game shows (part 8).
