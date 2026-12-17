# Backlog

Things to do that are not planned yet: noted so that they are not lost.
Each entry is short, with where it came from. When one is taken up, it
moves into a plan and leaves this list.

## The GitHub loader's cache grows without end

From plan [0008](0008-harbour-administration-active.md), part 10a
(2026-12-14). The loader keeps every archive and every game it loads, by
commit, and never removes any. (harbour loads into a directory of its own
for each check and removes it, since part 10b.)

- **The captain** (part 10c) loads a following entry anew each time a
  lobby opens for it; every new commit of its author stays, archive and game, up to
  32 MiB each. It needs a rule to clean up, never touching the game that
  runs: the last N commits per repository, or a size limit for the whole
  cache, least recently used first.
- Whether to keep archives at all: they only save a download for another
  game of the same repository at the same commit.

## Players load their own games from GitHub

From [ADR 14](../adr/0014-games-loaded-from-github-by-anyone.md), which
lets anyone at the display load a game by `owner/repo[/path][@ref]`
(2026-12-14). Plan 0008 builds the loader only for the games admins enter
in harbour ([ADR 30](../adr/0030-games-on-offer-kept-in-harbour.md));
plan [0003](0003-captain-completed.md) left loading from GitHub to a plan
of its own, which does not exist yet.

- A field in the lobby on the phone to give a reference; the captain
  loads it with the loader and offers or starts it.
- What ADR 14 asks for beside it: the operator ends a game and blocks a
  repository; everyone sees which repository the running game comes
  from.

## The last release's sailor against the current captain

From plan [0017](0017-sailors-stay-completed.md), part 7 (2026-12-17),
waiting for the first release. The bytes of protocol version 1 are fixed
in a test; an old sailor binary is not tried yet.

- A flake check fetches the sailor from the last release's archive,
  pinned by its hash, and runs it in a VM with the current harbour,
  captain and drydock, like the crew test.
- `docs/release.md`: after each release, the pin moves to it.
