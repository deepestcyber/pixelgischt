# 44. The captain's game cache is bounded

Date: 2026-12-19

## Status

Accepted

Amends [ADR 14](0014-games-loaded-from-github-by-anyone.md) (games
loaded from GitHub by anyone), whose archive "is kept by that commit":
kept while there is room. Builds on
[ADR 40](0040-players-bring-their-own-games.md) (players bring their own
games). Planned in plan
[0025](../development/0025-bounded-game-cache-completed.md).

## Context

The captain's loader keeps every archive it downloads and every game it
takes from one, by commit, and removes none. Three things make the cache
grow while the captain runs:

- an entry that follows its branch is loaded again for each lobby, at
  most once a minute, and each new commit stays;
- players bring games of their own from any public repository, each one
  more commit;
- each commit may take up to 32 MiB of archive and 32 MiB of game.

An event runs for days with the same captain. Nothing bounds the cache
but the disk.

Not everything in the cache may go at any time. A game that runs reads
its scripts while it runs (`require`), so its directory has to stay; the
games on offer, the figurehead and the games in open or waiting lobbies
start from theirs later.

harbour is not affected: it loads into a directory of its own for each
check and removes it. Dev mode and shipyard play from local directories.

## Decision

- The captain's game cache has a size limit, `--cache-limit MIB`, 1024
  by default, 0 for none.
- When the cache is over its limit, the captain removes commits, least
  recently used first, until it is within. A commit of a repository goes
  as a whole: its archive and every game taken from it.
- Use is marked by the loader on each load of a commit, from the cache
  or from GitHub, in a file of its own, not by the file system's access
  times.
- What is in use is never removed: the commits of the games on offer,
  the figurehead, open and waiting lobbies and the game running. The
  cache may stay over its limit by what is in use.
- The captain trims at its start and after each load that wrote to the
  cache, in the thread that loads, apart from the game loop.
- Archives stay kept and count towards the limit: games on offer often
  share a repository and a commit, and the archive saves their
  downloads.
- A cache belongs to one captain. Captains on one host each have their
  own `--cache`.

Rejected:

- The last N commits per repository: brought games come from many
  repositories, one commit each, which N per repository does not bound.
- Not keeping archives: each game of a repository would download it
  again.
- Cleaning only at start: the cache grows over an event without a
  restart.

## Consequences

- The cache's size is known and set by the operator; a disk does not
  fill over an event.
- A game not used for long is downloaded again when it is wanted, as a
  branch is anyway; a pinned commit costs one download more.
- The bridge has to tell the loading thread which commits are in use,
  which ties the two closer together than before.
- Two captains sharing one cache could remove each other's games; the
  docs say to give each its own.
