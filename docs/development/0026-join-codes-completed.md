# Join codes on the displays

Status: completed

While nothing is played, the display shows the figurehead
([ADR 20](../adr/0020-games-started-by-players-at-the-display.md)), which
was meant to show "the display and how to join". This plan makes it do
that: each display shows its own QR code, a styled one from the external
generator WYLTKM (`https://qr.deepcyber.de`, sources at
`github.com/deepestcyber/wyltkm`), wandering over the display, and with
several displays the active one changes in turn while the installation is
free. Asked for by the user on 2026-12-20.

The way is [ADR 45](../adr/0045-the-figurehead-shows-each-displays-join-code.md):
a URL template per installation in harbour (`{url}`, `{display}`,
`{width}`), the captain fetches one PNG per display, scaled by the
generator to a third of the display's shorter side, and keeps the last, a plain code
from qrcodegen without one, the figurehead gets it as `pg.images.join`
with `pg.join = { display, url }`, and the active display turns every
`rotate` seconds while nothing is played.

Background: `crates/harbour/src/db.rs` (installations, migrations),
`crates/harbour/src/installations.rs` and `office.rs` (the installation's form),
the dock API that gives the captain its displays (ADR 32),
`crates/captain/src/bridge.rs` (figurehead, crew moves, soundings),
`crates/captain/src/quarters.rs` (Free, lobbies, the active display),
`crates/helm/src/game.rs` (images, `pg`), `games/tracer` (the
figurehead), `docs/games/interface.md`. WYLTKM's HTTP interface:
`docs/web.md` in its repository.

Status values: `open`, `in progress`, `done`.

| # | Part | Status |
| --- | --- | --- |
| 1 | harbour: the template and `rotate`, in the office and to the captain | done |
| 2 | The captain: fetching the images, keeping them, the plain code | done |
| 3 | helm and the game interface: `pg.images.join` and `pg.join` | done |
| 4 | The figurehead: tracer shows the wandering code | done |
| 5 | The captain: displays in turn while nothing is played | done |
| 6 | Docs, changelog, a check on drydock and on the generator | done |

## 1. harbour: the template and `rotate`, in the office and to the captain

Status: done

Goal: an admin enters the generator's template and the turn time; the
captain gets both.

- A migration: `join_template TEXT` (empty for none) and
  `rotate INTEGER NOT NULL DEFAULT 60` on installations.
- The installation's form in the office: the template, checked as an
  `https` URL whose placeholders are only `{url}`, `{display}` and
  `{width}`, at most 2048 characters; `rotate` from 0 to 3600 seconds.
- The office shows each display's image from the template (an `<img>`
  with the filled URL), with its address; `{width}` as the captain would
  fill it, from the display's size where harbour knows it, else 128.
- The dock's answer to the captain carries the template and `rotate`
  with the displays; a change reaches it as a change of the displays does.
- Tests: the migration on a database from before; the form's checks
  (http, other placeholders, too long, `rotate` out of range); filling in
  with percent-encoding; the dock's answer.

Done. The shared module `pixelgischt::join` holds what harbour and the
captain both need: `JoinCodes { template, rotate }` (no template and 60
seconds by default), `check_template` (empty, or `https://` with a host,
at most `MAX_TEMPLATE` bytes, no spaces or control characters, braces
only around `{url}`, `{display}` and `{width}`) and `fill`, which
percent-encodes `{url}` and `{display}` (all but letters, digits and
`-._~`). Migration 14 adds `join_template` and `rotate` to installations;
`installations::join_codes` and `set_join_codes` read and check them
(`rotate` at most `MAX_ROTATE`, 3600). The captain's `Listing` carries
them as `join` (`#[serde(default)]`), and the list's version hashes
displays and join codes together, so a change reaches a waiting captain
as a change of the displays does (`displays_changed`).

The office has a card "Join codes" on the installation's page: the
template and the seconds per display, posted to
`/admin/installations/NAME/join`; what does not pass is shown with what
was entered and status 400. With a template, each display's code shows
as an `<img>` from the generator, filled in with harbour's origin as the
browser reached it. harbour does not know the displays' sizes, so the
office always asks for 128 pixels (`JOIN_PREVIEW_WIDTH`); the captain
asks for each display's own (part 2). harbour sets no
Content-Security-Policy, so the browser loads the images.

## 2. The captain: fetching the images, keeping them, the plain code

Status: done

Goal: the captain has an image for each display at all times.

- Fills the template per display (`{url}` = `HARBOUR/d/NAME`,
  `{display}` = the name, percent-encoded; `{width}` = a third of the
  display's shorter side, at least 64) and fetches the PNG with ureq, on
  its own thread: when the displays or the template come, when a
  display's size changes (it learns the size when it connects), and
  every hour. A timeout of 10 seconds.
- Takes an image only if it is a PNG (decoded with `png`) of at most
  1 MiB, no wider than asked and no larger than the display; else it is
  told in the log and the last one stays.
- Keeps the last image of each display in memory, and in the state
  directory so a restart without the generator still has it.
- Without any image for a display (no template, nothing came yet): a
  plain code from qrcodegen, one pixel per module, black on white, with
  the quiet zone of 4 modules.
- Tests: filling in, the width from the display's size; a local HTTP
  server that answers a PNG, a narrower one (taken), too big an image,
  no PNG, an error, nothing; a changed display size fetches anew; the last image staying; the plain
  code's size and modules; a display that goes takes its image with it.

Done. The captain's module `ensign` (the flag that tells who a ship is)
holds the join codes: `Ensign` gets the displays and the template from
harbour's list (`gangway::chart`, now with `Lists { displays, ensign,
stowage }` for what harbour lists), and each display's size from
`Displays::station` as it surveys one (`Displays::sizes_to`). Its thread
(`Ensign::run`, named `ensign`) fetches what `due` says: a listed display
of known size, with a template, whose filled-in address was never fetched,
or last taken an hour ago (`REFRESH`), or last failed five minutes ago
(`RETRY`, not in the plan: a generator down at the start should not leave
the plain code for an hour). `take` checks the PNG (at most `MAX_PNG`, 1
MiB, read with `pixelgischt::load::read_png`, no wider than asked, no
larger than the display) and drops an answer for a display or template
that changed meanwhile. `fetcher` fetches with ureq, 10 seconds, the body
within the limit; ureq is now a dependency of the captain itself, already
in the workspace.

Kept images go to `join/NAME.png` in the captain's state directory
(`places::state`), whole or not at all, and are read at start, so that the
figurehead has them before harbour lists anything; other files there are
left alone. `Ensign::join(display)` gives the image with its page,
`HARBOUR/d/NAME`, or the plain code (`plain`, one pixel a module, black
on white, 4 modules of quiet zone).

In dev mode the captain has an `Ensign` without a directory, so plain
codes only, but its pages are harbour's `/d/NAME`, not the dev route's;
part 3 gives dev mode and shipyard the dev route's address. A captain
without harbour has no `Ensign`; part 3 decides what its figurehead
gets.

## 3. helm and the game interface: `pg.images.join` and `pg.join`

Status: done

Goal: the figurehead sees the code like an image of its own.

- The captain hands the figurehead's helm the image and `{ display, url }`
  at start (the helm's start message or a file next to the game, to be
  chosen with the code in front of us); other games get neither.
- `pg.images.join` is `{ width, height, frames = 1 }`, and
  `pg.sprite { image = "join" }` draws it; `pg.join` is
  `{ display = "hall", url = "https://…/d/hall" }`. A manifest image
  named `join` is refused, so the name cannot clash.
- In dev mode and shipyard: the plain code for the dev route's address,
  so a game author sees the figurehead as it will be.
- Tests: the figurehead sees both, another game neither; a manifest
  with an image `join` refused; a sprite of `join` reaches the sailors.

Done. The helm's start message, `Command::Start`, carries
`join: Option<JoinCode>` (`pixelgischt::game::JoinCode`: display, url,
width, height, RGBA), so no file next to the game is needed. The bridge
fills it from `Bridge::ensign` (`Ensign::code`) for the figurehead only;
a game from a lobby gets `None`. `Game::load` now takes its start values
as `helm::game::Start`, the fields of `Command::Start`, as an eighth
argument would have been too many. The helm makes the code the image
`join`, numbered after the manifest's images, sent with the game's first
orders, and `pg.join`, read-only; pixels that do not add up fail the
start (`GameError::Join`). A manifest image named `join` is refused
(`ManifestError::JoinImage`, `manifest::JOIN_IMAGE`).

In dev mode, and so in shipyard, the captain's `Ensign` has no
generator, and `Ensign::route` makes every display's code lead to the
dev route's page, anew with each route opened. A captain without
harbour and without a dev route has no `Ensign`: no phone could join,
so its figurehead gets no code and runs as with an older captain.

## 4. The figurehead: tracer shows the wandering code

Status: done

Goal: the code is on the display, moving, readable.

- `games/tracer` draws `join` where it fits, moving slowly over the
  display and bouncing at its edges, with the display's name under it if
  there is room; without `pg.images.join` (an older captain) as before.
- A code larger than the display is not drawn; a size from the reach
  (`pg.crew().reach`) is a later idea, not part of this plan.
- Its changelog says so.
- Check: drydock headless with the plain code and with a generator
  image, screenshots; the code scanned from a screenshot.

Done. tracer 0.2.0 draws `join` on layer 1, above the pattern, starting a
quarter of the room from the top left and wandering at 8 pixels a second,
bouncing at the edges with whatever goes with it. Only under the plain
code goes the display's name, in letters of 5 × 7 on black cells of 6 × 9
(`letters.png`, drawn by `draw.py`), so that it reads on any fog: the
generator's image says what it says itself, with `{text}` for one. For
that, `JoinCode` and `pg.join` got `plain`, whether the code is the plain
one (decided with the user on 2026-12-20). A code larger than the display
is left out; a name with no room, or wider than the display, too.
`crates/helm/tests/tracer.rs` plays it.

The check ran the bridge with the tracer on an in-process drydock of 640
× 360 and a sailor, once with the plain code, once with an image from
WYLTKM, and saved what drydock showed. Both are drawn pixel for pixel as
given. The plain code (33 pixels) scans, `zbarimg` reading it once
enlarged. WYLTKM's image did not scan at first: it has no quiet zone, its
finder patterns touch its edges, and on the black display nothing light
surrounds them. WYLTKM has the parameter for it, `border=1`; with it the
image scans from the screenshot (around the code; on the whole
screenshot `zbarimg`'s own search fails, on the same pixels). So the
template needs `&border=1`; part 6 says so in `docs/harbour.md`. A tall
design is as tall as it is: WYLTKM's default gives 120 × 230 for a width
of 120, so on a display of 640 × 360 it takes two thirds of the height.

## 5. The captain: displays in turn while nothing is played

Status: done

Goal: with several displays, each shows its code in turn.

- While the installation is free, the quartermaster makes the next
  display active every `rotate` seconds, in the displays' order; 0 or a
  single display: no turns.
- The crew moves as between games, the figurehead starts anew there.
- A lobby opened from a display makes it active and stops the turns; they
  go on once the installation is free again, from that display.
- A sounding is taken on the display active at its time and told with
  its name, as now; a turn waits for a sounding running to end.
- Phones show which display is active, as now.
- Tests: turns in order with a fake clock; none with 0 or one display;
  a lobby stops them, free goes on; a display removed meanwhile; a
  sounding delays the turn.

Done. The quartermaster keeps the turns (`Quarters::turn_among`, checked
in `tick` with the time from outside): while nothing is played and the
queue is empty, the next display in the list becomes active once the
active one has been so for `rotate` seconds; anything played holds the
turns, and becoming free again gives the display played on a whole turn.
A display gone from the list turns to the first. The bridge hands the
list and `rotate` over in every `hear`, from `Displays::names` and the
ensign, which keeps `rotate` from harbour's list (`Ensign::set_rotate`,
60 seconds until harbour says otherwise); a captain without an ensign has
no turns. The crew moves as between games, and the figurehead starts anew
there with that display's code.

Two cases the plan did not name: a display the crew cannot get to is
passed by (`Quarters::unreached`; the next turn goes on from the display
turned to last, not from where the crew stayed), so one silent display
does not hold the others; and a move by the operator gives the display
moved to a whole turn. A sounding holds the turns while it runs
(`hold_turns`), so the turn comes after it.

## 6. Docs, changelog, a check on drydock and on the generator

Status: done

- `docs/concept.md` (figurehead, active display in turn),
  `docs/games/interface.md` (`pg.join`, `join`), `docs/harbour.md` (the
  template, the generator as an outside dependency of the look).
- CHANGELOG under `Unreleased`, `Added`: the join code on the displays,
  the turns, the template in harbour.
- A check with two drydocks of different sizes as two displays and the
  real generator: both show their code in turn, each at its size, a
  phone scans it and lands on its display.

Done. The docs and the changelog say it; `docs/harbour.md` has a section
on join codes with the WYLTKM template and why it needs `border=1`.

The check, with a throwaway test, not kept: two simulated displays,
hall 640×360 and foyer 320×240, the tracer as the figurehead, the real
generator and turns of 4 seconds. The generator gave 120×230 for hall
and 80×143 for foyer; the crew went hall, foyer, hall, foyer, and each
display showed its own code, with its name, at its size. `zbarimg` read
`https://pg.example/d/foyer` and `.../d/hall` from the screenshots,
some only scaled up three times; the first screenshot of hall, taken
while the first sailor was still drawing, it did not read. No phone
scanned the drydock; the links lead to `pg.example`.

The check found a bug: a display's size that came while the thread was
fetching another image did not wake it, and the second code came up to
30 seconds late, as plain until then. The ensign now counts its changes
and the thread looks again when the count moved
(`a_change_while_fetching_is_not_missed`).

## Outside pixelgischt: whole modules in WYLTKM

Not a part of this plan, as WYLTKM is its own project: a parameter of
`/render.png` (e.g. `snap=1`) that rounds the requested width down so a
module is a whole number of pixels, which the template then sets. Until
it exists the codes work, with softer edges at small sizes.
