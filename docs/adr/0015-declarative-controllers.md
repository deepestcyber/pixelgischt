# 15. Declarative controllers

Date: 2026-12-06

## Status

Superseded by [0018](0018-controllers-over-webrtc-through-harbour-and-gangway.md)

## Context

Players play on their smartphones, in the browser, without installing
anything ([concept](../concept.md#players-and-controllers)). Games differ in
what they need: a ship wants a rudder and two broadsides, a maze a direction
pad. So the game's author has to shape the controller.

Letting authors ship their own HTML and JavaScript gives full freedom, but
runs code of strangers on the phones of other strangers. A sandboxed iframe
can contain it, at the cost of a design of its own.

## Decision

- A game describes its controller in its manifest
  ([ADR 14](0014-games-loaded-from-github-by-anyone.md)) from a fixed set of
  controls, such as buttons, a direction pad, a joystick, a slider and
  text, with their layout, labels and colours.
- A web app of pixelgischt draws the controller from that description and
  sends what the player does to the captain, over HTTP and WebSocket. No
  code of the author runs on the phones.
- The game can send state to a player's controller: text such as a score,
  controls shown, hidden, enabled or disabled, a vibration.
- Controllers of the author's own making, in a sandboxed iframe, may follow
  in an ADR of their own.

## Consequences

- A phone needs nothing but the browser, and runs only our code.
- Authors can only build controllers from the controls offered; new games
  will ask for new controls, which are added to the web app.
- The captain, or a part next to it, serves the web app and keeps a
  connection to each player's phone. That traffic is light and may come
  over WLAN ([ADR 6](0006-wired-lan-for-bulk-traffic.md)).
