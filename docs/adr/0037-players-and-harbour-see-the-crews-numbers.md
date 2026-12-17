# 37. Players and harbour see the crew's numbers

Date: 2026-12-15

## Status

Accepted

Amends [ADR 36](0036-the-captain-takes-soundings-of-the-display.md) (the
reach went to admins only). Builds on
[ADR 21](0021-sailor-statistics-self-reported-summed-by-the-captain.md) (the sailors'
statistics), [ADR 26](0026-a-map-of-tiles-lit-by-lanterns.md) (lanterns)
and [ADR 34](0034-input-telemetry-along-the-whole-path.md) (telemetry).

## Context

Three numbers tell how well a game can be seen while it is played:

- how many pixels the scene asks for: what the crew has to send in a
  round to draw everything the game shows;
- how many pixels a second the crew sends;
- the reach from the last sounding: how many pixels the crew keeps
  recognisable on this display.

A scene larger than the reach fades into the fog; a crew too slow for its
scene flickers. Today the scene's size is counted per sailor only, to
spread sprites, and shown nowhere; the rates are on harbour's public page
per sailor, without a sum; the reach is in the log and in the office for
admins. Nobody sees the three side by side, least of all the people
playing, who could bring a sailor or keep a game small.

## Decision

- **The captain keeps the crew's numbers**, about once a second:
  - **scene**: the pixels a round of the scene sends: the opaque pixels of
    every sprite drawn whole, once each, as far as they lie on the
    display, plus the lit world, each pixel of the display weighted by the
    light at it (ADR 26: the light says how often a pixel is sent), where
    there is world to light;
  - **rate**: the pixels a second of all sailors together, from what they
    say they sent (ADR 21);
  - **reach**: the last sounding's reach and how long ago it was taken,
    none before the first; 0 while no sailor is logged in;
  - **sailors**: how many are logged in (2026-12-17).
- **Every phone shows them** in one line on the controller, players and
  everyone else alike, as gangway passes them on with the state of play.
- **harbour shows them** on its public statistics page with the sailors,
  and in the office's telemetry of the installation.
- **Games stay blind**: the game interface gets none of these numbers,
  ADR 5 and ADR 36 hold for games as before. Players may act on what they
  see; a game cannot.

## Consequences

- Players see at a glance whether the crew keeps up with the game and
  holds the display, and the public page shows it to anyone.
- The reach leaves the admins' office: anyone sees how much of the display
  the installation holds. It tells nothing a look at the display does not.
- The captain counts the scene from what it already keeps of it; the
  world's part is an estimate from the lanterns, not what sailors send.
- One more message from gangway to the phones, small and once a second;
  the protocol between captain and sailors stays as it is.
- The reach is as old as the last sounding, up to its interval; the line
  says how old.
