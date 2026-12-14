# Backlog

Things to do that are not planned yet: noted so that they are not lost.
Each entry is short, with where it came from. When one is taken up, it
moves into a plan and leaves this list.

## The GitHub loader's cache grows without end

From plan [0008](0008-harbour-administration-active.md), part 10a
(2026-12-14). The loader keeps every archive and every game it loads, by
commit, and never removes any.

- **harbour** (part 10b) only checks entries, it serves no games: it
  should check in a temporary directory and keep nothing.
- **The captain** (part 10c) loads a following entry anew at each game
  start; every new commit of its author stays, archive and game, up to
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
