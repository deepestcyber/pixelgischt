# 41. Games see the crew's numbers and drop sprites

Date: 2026-12-18

## Status

Accepted

Amends [ADR 5](0005-no-back-channel-from-the-display.md) (no back channel
from the display), [ADR 36](0036-the-captain-takes-soundings-of-the-display.md)
(soundings) and [ADR 37](0037-players-and-harbour-see-the-crews-numbers.md)
(the crew's numbers), where they keep games blind. Builds on
[ADR 10](0010-sprites-and-images.md) (sprites),
[ADR 17](0017-spreading-sprites-over-the-crew.md) (spreading sprites) and
[ADR 39](0039-sailors-stay-across-captains-and-releases.md) (protocol
versions).

## Context

ADR 37 put the crew's numbers in front of players and harbour: how many
pixels the scene asks for, how many a second the crew sends, how much of
the display it keeps recognisable, and how many sailors there are. It
kept games blind on purpose, as ADR 5 and ADR 36 did: players may act on
the numbers, a game may not.

Playing shows that a game cannot fit itself to the crew it has. With
three sailors on a busy display, a game with many sprites flickers and
fades; with thirty, it shows far less than it could. The players see it,
but only the game can change how much it draws: fewer balls, larger
ships, a smaller scale, more weight on what matters. The numbers are
there, once a second, in the captain.

Second, every sprite that goes takes its pixels with it: `Remove`
clears its wake, and a sprite that stays costs the crew every round.
Some things should simply be left on the display: a splash, a wreck, a
trail, a mark. Once drawn they stay until something else draws over them
or the fog takes them, at no further cost. Today a game can only keep
them as sprites, paying for them each round, or remove them, wiping
them away.

## Decision

- **Games read the crew's numbers.** `pg.crew()` gives the numbers of
  ADR 37 as the captain last counted them: `scene`, `rate`, `reach`,
  `sounded` and `sailors`. The captain passes them to the helm with each
  tick; they change about once a second and stay the same within one
  call. The reach comes with how sure it is (about, less than, all of the
  display) and is none before the first sounding.
- **Games may react to the fog.** The reach is measured, not reported, so
  a game sees what the crew keeps on this display. ADR 5 still holds for
  the engine: nothing reads from the display while a game plays; the
  soundings stay the captain's, taken only while nothing is played, as
  ADR 36 says, so a game sees the reach from before it started. ADR
  36 and ADR 37 no longer keep games blind.
- **Sprites can be dropped.** A dropped sprite is drawn once more, whole,
  by the sailors that hold it, and then forgotten: it leaves no wake and
  costs nothing after. Its pixels stay until something draws over them,
  a wake or the fog. To the game and the captain it is gone, as a removed
  sprite is: it no longer counts in the scene nor towards the limit of
  sprites at a time.
  - `s:animate(fps, "drop")` drops the sprite after its last frame;
  - `s:expire(seconds, "drop")` drops it at that time;
  - `pg.stamp{ ... }` takes what `pg.sprite` takes and drops the sprite
    right away: drawn once, returns nothing.
  - A dark sprite is part of the world and shown by the light, not drawn
    whole; dropping it removes it.
- **The protocol gains a drop.** Version 1 is not released yet, so it
  grows in place (ADR 39): `End` gets `Drop` at its end, and `Order` gets
  `Drop { sprite, t }` at its end, the sprite dropped at time `t`, as
  `Expire` removes it. The bytes of the messages fixed so far stay.

## Consequences

- A game can fit its scene to the crew: draw less when the crew is thin
  or the fog thick, more when it holds the display. Games that ignore
  the numbers play as before.
- The blindness is no longer the whole game; a game author decides how
  much to see. Games that react to the reach play differently on
  different displays and at different times of an event.
- The reach is as old as the last sounding, up to its interval, and
  `sounded` says how old; a game that reacts too quickly reacts to noise.
- Dropped sprites make cheap marks and trails. A game that drops too
  much litters the display with pixels no wake clears; that is the
  game's design, as the fog is.
- A drop given right after the sprite is placed must still reach the
  display once: the sailor draws a dropped sprite in full before it lets
  it go.
- The helm's `Tick` carries the numbers; captain and helm come from one
  release, so this needs no version.
