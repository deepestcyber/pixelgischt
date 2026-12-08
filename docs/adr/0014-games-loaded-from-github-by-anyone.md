# 14. Games loaded from GitHub, by anyone at the display

Date: 2026-12-06

## Status

Accepted

## Context

Games are Luau scripts ([ADR 13](0013-games-in-luau-in-a-sandboxed-game-host.md))
written by people at an event. They need a way to bring their games to the
display without infrastructure of ours: no upload server, no accounts, no
review queue. Most of them have a GitHub account and know how to push to a
repository.

## Decision

- A game is a directory with a manifest, `pixelgischt.toml`: name, entry
  script, images (PNG) and controller
  ([ADR 15](0015-declarative-controllers.md)), in a public GitHub
  repository: at its root, or in a directory below it, so that one
  repository can hold many games.
- Anyone at the display can load a game from their phone by giving the
  repository, optionally the game's directory in it and a branch, tag or
  commit: `owner/repo[/path][@ref]`, such as `anna/games/race@main`. The
  path is relative and stays inside the repository; the game reads only
  files within its own directory, so games of one repository do not reach
  into each other.
- The loader downloads the repository's archive for that reference in one
  request, from `github.com/{owner}/{repo}/archive/{ref}.tar.gz`, not
  through GitHub's REST API. An archive is one consistent state of the
  repository, and it names its commit: GitHub writes the commit id into
  the archive's pax header. The archive is kept by that commit, and serves
  every game of the repository at that commit; a game is its commit and
  its path. A running game stays on its commit whatever the author pushes.
- The download stops at a size limit. Of the archive, only what the
  manifest names is taken, within limits on file count and size. Nothing
  is built or run from the repository but the game's Luau, in the game
  host's sandbox.

## Consequences

- Writing a game for the display takes a repository and a push; trying a
  change takes another push and a reload.
- The captain needs internet access to load a game; a game loaded once
  stays available by its commit, also without internet.
- Anyone can put anything on the display. The operator must be able to end
  a game and block a repository, and players must be able to see which
  repository a running game comes from.
- Loading a game is one request, and further games of the same repository
  at the same commit take none. A game asked for by a commit already
  kept is not loaded again; a branch or tag is loaded anew, as it may have
  moved, and its commit is learnt only from the archive. Archives do not count against the REST API's limit of 60
  unauthenticated requests an hour, which many phones behind one address
  at an event would soon use up; GitHub throttles unauthenticated
  downloads in general, by limits it does not publish.
- The loader reads gzip and tar, through crates yet to be asked for.
