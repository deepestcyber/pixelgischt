# Perception test

How many of a sprite's pixels must be ours on a contested display for
people to still recognise it? The captain's soundings need that share as
their threshold ([ADR 36](../../docs/adr/0036-the-captain-takes-soundings-of-the-display.md),
[plan 0013](../../docs/development/0013-soundings-completed.md), part 1).

`index.html` is the whole test, made in the browser from a seed: no
images to keep, nothing to install. Open it in a browser and follow the
page.

## The test

- Each trial shows a display covered in fog, as other clients leave it,
  with one small sprite near the middle, of which only a share of the
  pixels is ours; the rest shows the fog.
- Sprites: a filled shape (`block`), the same shapes outlined
  (`outline`), a `digit` in irrpixel's font, pixel pirates' `ship`
  heading one of eight ways.
- Fog: `black` (nobody else), `noise` (random colours), `blocks` (flat
  rectangles of other colours), `pattern` (gradients, stripes and checks,
  half drawn).
- In `live` mode, the default, ours and the fog change several times a
  second, as on a real display; `still` shows one frame.
- After a few seconds the viewer says what it was, out of the kind's
  choices, or "don't know". Every kind, fog and share comes once, in a
  shuffled order; the viewer does not know the share.
- At the end the page shows the results and saves them as a file.

Show it full-screen on a screen like the real display, or on it, and have
the viewers look from where the players stand.

## Options

In the address, e.g. `index.html?w=1280&h=720&scale=2&shares=5,10,20,40`:

| Option | Default | |
| --- | --- | --- |
| `w`, `h` | 1920, 1080 | the display's size in pixels |
| `scale` | 2 | the sprites' size, as a game draws them |
| `seconds` | 3 | how long each sprite shows |
| `mode` | `live` | `live` or `still` |
| `fps` | 10 | in `live` mode, how often ours and the fog change |
| `shares` | 5,10,15,20,30,40,60,90 | the shares of ours, in percent |
| `kinds` | block,outline,digit,ship | the sprites |
| `fogs` | black,noise,blocks,pattern | the fog |
| `repeat` | 1 | each combination this often |
| `seed` | from the clock | the same seed, the same trials |
| `preview` | | `KIND,FOG,SHARE,CHOICE`: one trial's first frame, no test |

## Evaluating

The page's "Evaluate" takes the saved files of one or more viewers and
shows, by kind of sprite, by kind of fog and both: the right answers per
share, corrected for guessing (0 for chance, 1 for always right), and the
shares at which a sprite is recognised half the time (50 %) and reliably
(80 %). Those two come from a curve fitted to all answers of a row
(a logistic curve above the chance of guessing, by maximum likelihood),
not from single shares, which jump with few answers.
