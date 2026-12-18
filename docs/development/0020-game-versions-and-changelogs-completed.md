# Game versions and changelogs

Status: completed

Authors show their progress: a game's manifest may give its version and
name a changelog, and the phones and harbour's office show both
([ADR 35](../adr/0035-games-describe-themselves-in-their-manifest.md), as
amended on 2026-12-18).

Background: `pixelgischt::manifest` (`Manifest`, `About`,
`Manifest::about`), the `About` message from the captain to the phones
(`docs/protocol.md`, "Gangway and captain"), harbour's games table and
office games page (`crates/harbour/src/games.rs`, `db.rs`,
`templates/office/games.html`), the phone page
`crates/harbour/web/index.html` (`abouts`, `heading`).

Status values: `open`, `in progress`, `done`.

| # | Part | Status |
| --- | --- | --- |
| 1 | The manifest reads `version` and `changelog` | done |
| 2 | The phones show them | done |
| 3 | harbour's office shows them | done |
| 4 | Pirates and Tracer get a version and a changelog; docs | done |

## 1. The manifest reads `version` and `changelog`

Status: done

Goal: a game says its version and what changed, within bounds.

- `version`: optional, at most 32 characters of letters, digits, `.`,
  `-` and `+`.
- `changelog`: optional, a file in the game's directory, at most 16 KiB,
  UTF-8, plain text with line breaks, no other control characters; read
  only when the manifest names it, by the loader too.
- `About` gains `version` and `changelog`, read from the game loaded.
- Tests: both given, both left out, a version too long or with other
  characters, a changelog missing, too large, not UTF-8, with control
  characters, outside the directory; the loader takes the file.

Done: `Manifest::{version, changelog}` with `MAX_VERSION` (32) and
`MAX_CHANGELOG` (16 KiB); the version is trimmed and checked with the
other texts, the changelog read and checked by `Manifest::changelog`
(UTF-8, no control characters but line breaks and tabs, `\r\n` made
`\n`, blank ends trimmed; `ManifestError::Changelog`). Tabs are allowed,
as Markdown lists use them. `About` gains `version` and `changelog`. The
loader takes the changelog with the other files the manifest names,
reports it missing, and checks it at load, as it checks the icon; harbour
checks it the same way, as it loads entries with the loader.

## 2. The phones show them

Status: done

Goal: players see which version they play and what changed.

- The `About` message carries both.
- The game's page (lobby, game running): "v1.2.0" under the name; a
  button "What's new" opens the changelog as text, with its line breaks,
  over the screen, as the instructions do on the controller.
- Tests: the message as JSON; the page holds the parts; the script
  passes `node --check`.

Done: `AboutInfo` gains `version` and `changelog`, the latter only
whether there is one: all changelogs of a large offer would be megabytes
for each phone (harbour allows 200 entries, gangway lets a phone go 2 MiB
behind), so the phone asks with `{"changelog":"ID"}` and gets
`{"changelog":{"game":"ID","text":"…"}}`; nothing for a game without
one. ADR 35 says so (amended again on 2026-12-18). The game's page shows
"version 1.2.0" and a button "What's new", which shows the changelog
over the screen, "Loading…" until it comes, and "Back". The changelogs
asked for are kept until the games change. The same size problem for the
instructions of all games went to the backlog.

## 3. harbour's office shows them

Status: done

Goal: admins see the version they offer.

- A migration: `games.version`; harbour reads it when an entry is
  entered or checked, as it reads the description.
- The office's games page shows the version beside the name; the
  changelog stays with the captain and the phones.
- Tests: the migration, the page.

Done: migration 8, `games.version` (none for entries from before and
games without one); `games::{add, update}` store it, `Entry::version`
reads it, the office's games page shows "Version" beside the commit for
games that give one. The changelog is not kept. The fake repository in
`tests/office.rs` has a version and a changelog, so entering a game
with a changelog is tried too.

## 4. Pirates and Tracer get a version and a changelog; docs

Status: done

Goal: the shipped games show how it is done.

- `version` and `CHANGELOG.md` for the shipped games.
- `docs/games/interface.md` ("Files", "Limits"), `docs/protocol.md`
  (`About`), CHANGELOG under `Added`.

Done: Tracer, Pixel Pirates and Irrpixel are at `0.1.0`, each with a
`CHANGELOG.md` saying what it has; a test checks that each shipped game's
changelog has a section for its version. `interface.md` has both fields
and their limits, `protocol.md` the fields of `About`, the changelog
asked for and its answer. The page was checked by the tests and
`node --check`, not yet in a browser.
