# 35. Games describe themselves in their manifest

Date: 2026-12-14

## Status

Accepted

Builds on [ADR 14](0014-games-loaded-from-github-by-anyone.md) (the
manifest), [ADR 22](0022-controller-layouts-images-and-phone-capabilities.md)
(images for the phones), [ADR 30](0030-games-on-offer-kept-in-harbour.md)
(games on offer kept in harbour) and
[ADR 31](0031-gangway-in-the-captain-known-to-harbour-by-its-key.md)
(gangway in the captain).

## Context

A game's manifest says its name, its number of players, its images, its
controller and its settings; nothing about what the game is, who made it
or how to play it. Players at the display choose among games by name
alone and learn the rules by trying. Since games come from GitHub, made by
anyone (ADR 14, ADR 30), neither the players nor the admins entering them
know them beforehand.

harbour reads the manifest when an admin enters or checks an entry; the
captain loads the game itself, for a following entry anew for each lobby
(ADR 30), and holds the phones (ADR 31). What harbour read can be older
than what the captain plays.

## Decision

- **The manifest gains four optional fields**:
  - `description`: what the game is, in one short paragraph of plain
    text, at most 280 characters;
  - `authors`: who made it, a list of at most 8 names of at most 64
    characters each;
  - `instructions`: how to play, plain text with line breaks, at most
    2000 characters;
  - `icon`: a PNG in the game's directory, square, from 8 to 64 pixels a
    side, at most 16 KiB. It is shown scaled up by whole multiples
    without smoothing, so that pixel art stays sharp.

  A manifest that breaks a bound is refused, as any broken manifest is:
  harbour refuses the entry, the captain leaves the game out.
- **And two more, so that authors can show their progress**
  (2026-12-18):
  - `version`: the game's version as its author counts, such as
    `1.2.0`, at most 32 characters of letters, digits, `.`, `-` and `+`;
    no scheme is enforced;
  - `changelog`: a text file in the game's directory, such as
    `CHANGELOG.md`, at most 16 KiB of plain text with line breaks. Only
    a file the manifest names is read, as with every other file.
- **The captain tells the phones**, as it tells them the controller: it
  reads the fields from the game it loaded, so that what the players read
  belongs to the commit they play. All of them go to each phone once when it
  is welcomed and again when the games on offer change, apart from the
  state of play, which is sent on every change and stays as it is. The
  changelog is the exception (2026-12-18): the phones learn only whether
  a game has one, and get it when the player asks, as all changelogs of
  a large offer would be megabytes for each phone and few are read.
- **The phones show them**: the icon, name, description and players in
  the list of games; also the authors and the instructions in the lobby,
  and the version and, behind a button, the changelog (2026-12-18);
  and, while a player plays, the instructions of the game running behind
  a button on the controller, over the controls and without ending the
  game.
- **harbour keeps them too**, as it read them when the entry was entered
  or checked, and shows them on the office's games page, so that admins
  see what they offer.
- Text is plain: no markup, no links. Pages show it as text, with its line
  breaks. A changelog written in Markdown shows as it is written.

## Consequences

- Players see what a game is and how to play it before they open a lobby,
  and can look the rules up while they play.
- Authors are named at the display, which is part of the fun of making a
  game for it.
- An author who changes a following entry's instructions or icon reaches
  the players with the next lobby; the office shows the change after the
  next check.
- The messages to the phones grow by the texts and icons, the icons at
  most 16 KiB each, once per phone and change of the offer; a changelog,
  at most 16 KiB, only when a player asks for it; the state of play sent
  on each change does not grow.
- Players and admins see which version of a game they play, and what
  changed in it, without leaving the display.
- The game interface, the protocol between gangway and the phones and
  harbour's database change; the shipped games get descriptions,
  instructions and icons.
