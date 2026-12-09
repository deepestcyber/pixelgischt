# Phones in the field

Status: planned

What is left of [plan 0005](0005-gangway-completed.md) and
[plan 0003](0003-captain-completed.md) once players play on their phones:
trying it on real phones and event networks, images the game paints for
the phones, the figurehead, and the clock between two hosts. Decisions:
[ADR 18](../adr/0018-controllers-over-webrtc-through-harbour-and-gangway.md)
(phones over WebRTC), [ADR 23](../adr/0023-images-made-by-the-game.md)
(images made by the game),
[ADR 31](../adr/0031-gangway-in-the-captain-known-to-harbour-by-its-key.md)
(gangway in the captain). Background: the
[game interface](../games/interface.md), the [protocol](../protocol.md).

Status values: `open`, `in progress`, `done`.

| # | Part | Status |
| --- | --- | --- |
| 1 | Field tests: Android, several phones, event networks | open |
| 2 | Images made by the game | open |
| 3 | Figurehead: the display shows itself and how to join | open |
| 4 | The clock on a LAN, between two hosts | open |

## 1. Field tests

Status: open

Goal: what the prototype did not cover.

- Android Chrome and iPhone Safari: connection, the wheel (its direction,
  the iOS sign, the sensor permission and the fallback without a sensor).
- What pictures (part 2) cost the input with many phones; the default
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

## 2. Images made by the game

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
- Part 1 measures what pictures cost the input in a full WLAN and sets the
  budget.

## 3. Figurehead

Status: open

Goal: when no game runs, the active display shows the figurehead, a game
that shows the display and how to join. Comes after the field tests
(part 1); until then the tracer is the figurehead.
Details to be worked out; perhaps a QR code drawn from sprites, readable
when the fog allows.

## 4. The clock on a LAN

Status: open

Goal: the measurement plan 0003 (part 9) could not make on loopback.

- Round trips between captain and a sailor on another host, and the
  estimates of the offset they allow. The true offset is not known there;
  the round trip bounds the error.
- Record the numbers in this part, next to those of plan 0003.

## Open questions

- What the figurehead shows (part 3).
