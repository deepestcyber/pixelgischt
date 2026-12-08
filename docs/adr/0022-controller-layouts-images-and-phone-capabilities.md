# 22. Controller layouts, images and phone capabilities

Date: 2026-12-08

## Status

Accepted

## Context

Since plan 0005 part 3 a game's manifest describes one controller: an
orientation and up to 16 controls (button, slider, wheel), each in an area
of the screen. The controller is fixed for the whole game; it changes only
when another game starts.

Games need more:

- Phases with different controls: a lobby, a battle, a player who sank and
  waits.
- Output that changes while the game runs, also with pictures: Pixel
  Pirates wants a list of all players, each with their ship as the display
  shows it.
- Phones differ. A wheel needs a motion sensor; some phones have none, and
  on iOS the player may refuse the permission. A player without one still
  has to steer.

ADR 18 keeps no code of the game's author on the phones, and ADR 19 sends
input as state at a fixed rate. Both stay.

## Decision

- **Layouts.** The manifest's controller holds named layouts, each with its
  orientation and controls: `[controller.layouts.battle]`. The first is
  where every player starts. A controller written as before, controls
  without layouts, is one layout called `main`. A control name means the
  same in every layout, with the same kind, so the game's input does not
  change meaning when the layout does.
- **Switching.** The game switches a player's layout,
  `pg.player(n):layout("battle")`, or everyone's, also of players who come
  later, `pg.layout("battle")`. The phone gets all layouts when the game
  starts, so a switch carries only the name. gangway turns state into
  input by the player's current layout; controls not in it bring nothing.
- **Output controls.** Next to the input kinds come kinds that only show:
  `text`, `bar`, `direction` and `list`, and `image`. The game sets their
  values per player, `pg.player(n):set{ hull = 0.7 }`, or for everyone,
  `pg.set{ ... }`. A list holds items `{ image, frame, text, colour }`. The
  same call shows, hides, enables and disables controls and starts
  cooldowns, as ADR 18 has it. Values go to the phone on the reliable
  channel, only when they change.
- **Images on the phone.** An image of the manifest marked `phone = true`
  can be shown on the phones, the same PNG and frames the sailors draw. The
  helm hands those files to the captain with the controller, the captain to
  gangway, gangway to each phone once per game. Together at most 256 KiB.
  A ship looks on the phone as on the display as far as it is one image; a
  ship the game builds from several sprites needs an image of its own for
  the phone.
- **Capabilities.** The page tells gangway what the phone can do, first
  with its hello and again when it changes: whether it has a motion sensor
  and the player allowed it. On iOS that is known only after the first tap.
  The game reads it, `pg.player(n).motion`, and learns of changes as input
  of the control `motion`, 1 or 0.
- **Fallbacks.** A layout with a wheel may name a fallback layout,
  `fallback = "battle-touch"`, which a phone without a motion sensor gets
  in its place; the game may also switch layouts itself. For steering by
  touch come two options that give the same values as a wheel, −1 to 1: a
  `rocker`, a control in two halves (left −1, right 1, neither 0), and a
  slider with `spring = true`, which goes back to the middle when let go.
  A wheel without a fallback becomes a springing slider, as now.

## Consequences

- Authors describe every phase and every kind of phone up front; the
  manifest is checked once, when the game loads, and nothing on the phone
  is built from code.
- The protocols grow: helm to captain and captain to gangway carry layout
  switches, values and the phone images; phone and gangway carry layouts,
  values, images and capabilities. Their versions stay at 1 until the
  first release.
- gangway keeps per player its layout, its capabilities and the values the
  game set, so a phone that comes back gets them again.
- Phone images cost bandwidth once per game and phone, up to 256 KiB; the
  limit keeps it small enough for a WLAN with many phones.
- A ship drawn from several sprites does not appear on the phone by itself;
  the game has to supply a picture of it.
- Rich output beyond these kinds (free layout, animation, the author's own
  HTML) is still left to a later ADR about sandboxed controllers.
