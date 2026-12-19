# A bounded game cache

Status: completed

The captain keeps every game it loads from GitHub in its cache, archive
and game, by commit, and never removes any
([ADR 14](../adr/0014-games-loaded-from-github-by-anyone.md)). An entry
that follows its branch is loaded again for each lobby, at most once in
`REFRESH`, and players bring games of their own
([ADR 40](../adr/0040-players-bring-their-own-games.md)): over the days
of an event, every new commit stays, up to 32 MiB of archive
(`MAX_ARCHIVE`) and 32 MiB of game (`MAX_GAME`) each. This plan bounds
the cache. Taken from the [backlog](backlog.md) on 2026-12-19, where it
came from plan [0008](0008-harbour-administration-completed.md), part
10a.

Background: `crates/pixelgischt/src/loader.rs` (the cache's layout,
`load`, `take`, the staging directories), `crates/captain/src/stowage.rs`
(what is loaded and when), `crates/captain/src/main.rs` (the stowage
thread), `crates/captain/src/config.rs` (`--cache`),
`crates/helm/src/game.rs` (`require` reads the game's scripts while it
runs, so a running game's directory has to stay). harbour loads into a
directory of its own for each check and removes it (plan 0008, part
10b); dev mode and shipyard use local directories: neither is touched.

What stays as it is: a game is its commit and its path; a game asked for
by a commit kept is not loaded again; a running game stays on its commit.

The way is [ADR 44](../adr/0044-the-captains-game-cache-is-bounded.md):
a size limit for the whole cache, 1024 MiB by default, least recently
used first, a commit of a repository with its archive and its games as
the unit removed, use marked by the loader in a file per commit, what is
in use never removed, archives kept, one captain per cache.

Status values: `open`, `in progress`, `done`.

| # | Part | Status |
| --- | --- | --- |
| 1 | The loader: marks, sizes and trimming | done |
| 2 | The captain: the limit, what is in use, trimming after each load | done |
| 3 | Docs, changelog, a check on drydock | done |

## 1. The loader: marks, sizes and trimming

Status: done

Goal: the loader can bring its cache under a size without touching what
it is told to keep.

- A mark per commit of a repository, touched on each load, from the
  cache or not; a commit without a mark (a cache from before) counts as
  used longest ago.
- `Loader::trim(limit, keep)`: sums the bytes of the cache, then removes
  commits, least recently used first, archive and games together, until
  the cache is within `limit`; `keep` names commits (owner, repository,
  commit) it never removes. Empty directories of owners and repositories
  go too. It says what it removed and what is left.
- Staging directories (`*.taking-PID-N`) and partial archives
  (`*.part-PID-N`) left by a captain that ended during a load are
  removed once they are older than an hour.
- Errors: a file that cannot be removed is told and skipped; trimming
  goes on with the next commit.
- Tests: trimming to a limit in the order of use; a kept commit over the
  limit stays, and the rest goes; a load marks its commit as used, from
  the cache and from GitHub; an archive and its games go together; a
  cache without marks; stale staging removed, the current one not.

Done. The loader's module `trim` (`crates/pixelgischt/src/loader/trim.rs`)
marks each commit in `CACHE/used/OWNER/REPO/COMMIT`, its modification
time set on every load that succeeds, from GitHub or from the cache; a
mark that cannot be written is let go, and the commit then counts as
used longest ago. `Loader::trim(limit, keep)` sums archives and games
per commit (`Stowed`: owner, repository, commit), removes the commits
not kept, those without a mark first, then by their mark, archive, games
and mark together, until the cache is within the limit, and removes the
directories of owners and repositories left empty and the marks of
commits no longer held. It returns `Trimmed`: what went, the bytes left
and what could not be removed, which is skipped. Leftovers of loads
older than `STALE` (an hour) go first; whether their process still runs
is not asked, as no load takes that long and asking needs more than the
standard library.

## 2. The captain: the limit, what is in use, trimming after each load

Status: done

Goal: the captain's cache stays within a limit the operator sets, and
never loses a game it offers or plays.

- `--cache-limit MIB`, by default 1024 (some 16 games at their bounds,
  hundreds as games usually are); 0 for no limit. In the NixOS module
  too.
- The bridge tells the stowage thread the commits in use, whenever they
  change: the games on offer as loaded (a following entry's newest
  load, and the one before while a game started from it runs), the
  figurehead, open and waiting lobbies, brought games on offer and the
  game running.
- The stowage thread trims at start, before the first load, and after
  each load that wrote to the cache, apart from the game loop; it logs
  what it removed.
- Tests: trimming after a load keeps what is in use; a following entry
  whose game runs keeps the commit it started with while a newer one
  is loaded; a brought game's commit goes once its lobby closed and the
  cache is over the limit; `--cache-limit 0` trims nothing.

Done. `--cache-limit MIB` (`DEFAULT_CACHE_LIMIT`, 1024; 0 for none, only
with harbour) and `cacheLimit` in the NixOS module. The bridge tells the
stowage at each hearing the directories of every game it may run
(`Quarters::dirs`: the figurehead and all its berths, offered, brought
or kept for the game running or over), and the game it runs now, around
each voyage. `stowage::run` takes a `trim` beside `load` and calls it at
its start and after each round that loaded anything, with what to keep:
those directories, the games loaded for harbour's list, what was loaded
and not yet taken, and games brought that the bridge took since it last
said what it uses. `stowage::trim` turns the directories into commits
(`Loader::stowed_at`), trims and logs what went and what could not be
removed. The trimming runs in the stowage thread, apart from the game
loop; a round that only offers what it kept, as a lobby of a pinned
game, does not trim. A test in the bridge plays a brought game from a
cache trimmed to 1 byte with the real trimming, while another load trims
again during the game and the game requires a script only then; it fails
without what the bridge says it uses.

## 3. Docs, changelog, a check on drydock

Status: done

- The captain's `--help` and the NixOS module's option; CHANGELOG.
- A check: the captain with a small limit, a following entry pushed to
  several times in a scratch repository (or a local site in place of
  GitHub, as the loader's tests have), lobbies opened between pushes,
  a game kept running across a trim; the cache's size read.

Done. `docs/games/interface.md` says what the cache keeps and that each
captain on a host needs its own `--cache`; the option's text is in
`--help`, `cacheLimit` in the NixOS module, the changelog's line came
with part 2.

The check, on 2026-12-19: harbour, drydock and three sailors on this
host, the captain with `--cache-limit 1` and its own cache. The captain
loads from GitHub only and the plan's scratch repository would need a
push, so entries pinned to commits of this repository already pushed
stood in for a branch that moves. Tracer and Pixel Pirates following
`main` (dd5b888) made 1.4 MB, over the limit, and nothing went: all of
it was offered. Irrpixel pinned to d679050 came with its own archive,
2.7 MB, kept as offered. Irrpixel was started; while it ran, its entry
was removed and Tracer pinned to 0fad3b1 added: the trim after that load
kept d679050, the game running. After the game ended and another entry
loaded, d679050 was still there: the trim came right after the load,
before the bridge had taken the new list and said what it uses, and the
ended game's berth still counted. It went at the next load ("removed
deepestcyber/pixelgischt@d679050; 3 MiB left"), leaving the two commits
in use, 2.9 MB. A commit no longer used thus goes at the latest at the
second load after; the cache trims only when something loads.
