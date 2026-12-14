# 30. Games on offer kept in harbour

Date: 2026-12-09

## Status

Accepted

Superseded in part by
[ADR 32](0032-the-installations-settings-kept-in-harbour.md):
with harbour, the captain offers only harbour's games, and the figurehead is
one of them.

## Context

The games on offer are directories the captain's configuration names
([ADR 20](0020-games-started-by-players-at-the-display.md)). A game
someone else wrote has to be copied onto the captain's computer and the
captain started anew. [ADR 14](0014-games-loaded-from-github-by-anyone.md)
lets anyone at the display load a game from a public GitHub repository,
`owner/repo[/path][@ref]`; that loader is not built yet.

With harbour as the administration
([ADR 28](0028-harbour-as-the-administration.md)), admins can keep a list
of good games there, for every installation, without touching its
computer.

## Decision

- **Admins enter games in harbour** by their GitHub reference,
  `owner/repo[/path][@ref]`, as ADR 14 writes it, and choose for each
  entry how it follows its author:
  - **pinned**: harbour resolves the reference to its commit when the entry
    is made, and the entry stays on that commit until an admin moves it on;
  - **following**: the entry follows a branch, and each game started from
    it plays the branch as it was when its lobby opened: the captain loads
    the branch anew then, so that the download does not hold up the game
    loop. Until it is loaded, the commit loaded before is played.
- harbour reads the manifest of each entry when it is made or moved, and
  shows its name and its number of players; an entry whose manifest does
  not load is refused.
- **The captain gets the list from harbour** and offers those games next to
  the directories of its configuration, which stay for development. The
  captain loads a game from GitHub with the loader of ADR 14: by the commit
  for a pinned entry, by the branch for a following one. Whatever the entry
  says, a game that runs stays on the commit it started with.
- An entry can be hidden without being deleted. Which installations offer
  which entries can come when there are several; until then every entry is
  on offer everywhere.

## Consequences

- An admin adds a game someone made in a browser, and the next lobby offers
  it; no copy to the captain, no restart.
- Pinned entries play what the admin looked at; following entries let an
  author fix and improve a game without an admin, and let them change what
  players get, for better or worse.
- The loader of ADR 14 has to be built: downloading an archive, limits,
  keeping archives by commit. The captain needs GitHub at the start of a
  game it has not kept yet; an archive once loaded stays. A push to a
  following entry's branch reaches the players with the next lobby opened
  for it, not with a lobby already open.
- harbour needs GitHub to resolve and check an entry, not to serve it.
