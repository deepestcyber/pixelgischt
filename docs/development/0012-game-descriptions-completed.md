# Game descriptions

Status: completed

Games describe themselves: a description, their authors, instructions
and an icon in the manifest, shown to the players on their phones and to
admins in harbour's office
([ADR 35](../adr/0035-games-describe-themselves-in-their-manifest.md)).
Background: the [game interface](../games/interface.md), the
[protocol](../protocol.md) between gangway and the phones,
[ADR 22](../adr/0022-controller-layouts-images-and-phone-capabilities.md)
(images for the phones), [ADR 30](../adr/0030-games-on-offer-kept-in-harbour.md)
(games on offer kept in harbour).

Status values: `open`, `in progress`, `done`.

| # | Part | Status |
| --- | --- | --- |
| 1 | The manifest: fields, bounds, interface | done |
| 2 | The captain and gangway: to the phones | done |
| 3 | The phones: list, lobby, instructions on the controller | done |
| 4 | harbour's office: kept and shown | done |
| 5 | The shipped games described | done |

## 1. The manifest

Status: done

Goal: a game can say what it is, who made it, how to play it, and show an
icon; a manifest that breaks a bound is refused.

- `pixelgischt::manifest`: `description` (at most 280 characters, one
  paragraph), `authors` (at most 8, each 1 to 64 characters), `instructions`
  (at most 2000 characters, line breaks kept), all optional and empty by
  default; `icon`, a path within the game to a PNG, square, 8 to 64 pixels
  a side, at most 16 KiB, read and checked with the manifest. Control
  characters other than line breaks in `instructions` are refused; text is
  trimmed at its ends.
- Errors that name the field and the bound broken.
- Tests: each field at its bounds and past them, an icon not square, too
  small, too large, too many bytes, not a PNG, outside the game.
- Docs: [interface](../games/interface.md), section Files and Limits.

Built: `Manifest` gained `description`, `authors`, `instructions` and
`icon`, checked in `Manifest::read` (`ManifestError::About`), the icon's
path too. The icon's file is checked by `Manifest::icon`, which returns
its bytes: harbour and the captain read the manifest before the game's
files are all there, so the loader checks it once it took the files, and
the captain checks it for `--game` at start. The loader takes the icon
with the images. Line breaks `\r\n` in the instructions become `\n`;
tabs are refused like other control characters.

## 2. The captain and gangway

Status: done

Goal: the phones get each game's description, authors, instructions and
icon, from the game the captain loaded.

- `Offering` and the status stay as they are: the status is sent on every
  change, the descriptions need not be.
- The captain posts the games' descriptions, authors, instructions and
  icons on gangway's board
  as a whole, whenever the games on offer change (harbour's list, a
  following entry loaded anew, `--game` at start), keeping those of a game
  that runs but is no longer offered (plan 0008 part 10c).
- gangway sends them to each phone after the welcome and when they
  change: a `ctl` message
  `{"about":[{"game":"7","description":"...","authors":["..."],"instructions":"...","icon":{"size":1234}}]}`,
  the icons following as binary messages like the controller's pictures,
  named so that they cannot be taken for those (to settle while building,
  in the protocol).
- Tests: the board, a phone that gets them after its welcome and again
  after a change, and not with each status.
- Docs: [protocol](../protocol.md).

Built: `pixelgischt::quarters::About` (description, authors,
instructions, the icon's bytes), made by `Manifest::about`. Each `Berth`
carries it; `Quarters::about` lists it by id for the games on offer and
the one that runs but is no longer offered. The bridge posts it on the
notice at start and after each new offer, the mirror on gangway's board,
where it outlasts games like the state of play. gangway's phone thread
sends `about` when it changes and the icons in binary messages named
`icon:ID`; its outbox tells pictures from icons, so that a new game drops
only the pictures waiting and a new `about` only the icons. The page
ignores both until part 3.

## 3. The phones

Status: done

Goal: players see what a game is before they open it, and how to play it
while they play.

- The list of games: icon, name, description, players. A game without an
  icon gets a plain square of the page's style.
- The lobby and the queue: also the authors and the instructions.
- The controller: a small button, the same on every layout, that shows the
  instructions of the game running over the controls; the game goes on,
  input pauses for that player while they read. Closing it returns to the
  controls.
- Icons drawn with `image-rendering: pixelated`, scaled by whole
  multiples.
- Looked at at phone width, with long and missing texts and icons of 8,
  16 and 64 pixels.

Built: the page keeps what the games say of themselves by id and puts the
icons together from their pieces. The list of games, to open and to
queue, shows icon (in a box of 64 pixels: 8, 16, 32 and 64 all fill it),
name, description and players; the lobby and the game others play show
icon, name, description and authors, and the instructions under "How to
play"; the queue a small icon. While playing, "How to play" beside
"Leave" covers the controller with the instructions until "Back to the
game"; held buttons are let go, and it closes when the game ends. Looked
at at phone width with a page fed by hand (no browser test exists for
the page); harbour's test checks that the page has the pieces.

## 4. harbour's office

Status: done

Goal: admins see what they offer.

- A migration: description, authors, instructions and icon for each entry
  of `games`, set when it is entered or checked.
- The games page: icon, description and authors on each card, the
  instructions behind a fold.
- Tests: entering and checking keep them; the page shows them.

Built: migration 6 adds `description`, `authors` (one per line),
`instructions` and `icon` (the PNG file) to `games`; entries from before
say nothing until loaded again. `games::check` reads them with the
manifest before the game's directory goes, `add` and `update` keep them.
The games page shows on each card the icon, from `/admin/games/{id}/icon`
(admins only, sized to the largest whole multiple of its side up to 64
pixels, its side read from the PNG's header), description and authors,
and the instructions under "How to play". Looked at at phone width.

## 5. The shipped games described

Status: done

Goal: tracer, pirates and irrpixel show how it is meant.

- Descriptions, authors and instructions for each, written with the user
  and agreed by them.
- An icon for each: drawn by the user, or a first one made here for them
  to replace.

Built: the three manifests carry the texts the user agreed, with
kratenko as author. Tracer's icon is its test pattern (16 pixels);
pirates and irrpixel draw a first icon of 32 pixels in their `draw.py`
(a red ship on the sea; a corner of the maze lit round the player and a
torch, the green door at its edge). A test reads all four from each
shipped game.
