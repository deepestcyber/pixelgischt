# 40. Players bring their own games

Date: 2026-12-17

## Status

Accepted

Carries out [ADR 14](0014-games-loaded-from-github-by-anyone.md) (games
loaded from GitHub by anyone at the display) beside the games admins keep
in harbour ([ADR 30](0030-games-on-offer-kept-in-harbour.md),
[ADR 32](0032-the-installations-settings-kept-in-harbour.md)). Builds on
[ADR 20](0020-games-started-by-players-at-the-display.md) (games started
by players at the display) and
[ADR 28](0028-harbour-as-the-administration.md) (operators end a game).

## Context

ADR 14 lets anyone at the display load a game from a public GitHub
repository by `owner/repo[/path][@ref]`. So far only admins can: they
enter games in harbour, and the captain offers those (ADR 30, ADR 32).
Someone who wrote a game at the event has to ask an admin to enter it,
and again for every change they want to try.

ADR 14 also says what has to come with it: anyone can then put anything
on the display, so the operator must be able to end a game and block a
repository, and players must see which repository a game comes from.
Ending a game is there (ADR 28); blocking and showing the source are
not.

Not every installation wants this: at one event the display is open to
everyone's games, at another only the games admins chose are played.

## Decision

- **An installation allows its players' own games or not**, a setting
  kept in harbour with its other settings (ADR 32), off by default. The
  captain gets it with the games on offer.
- **Where it is allowed, a player brings a game from their phone**: in
  place of choosing a game on offer they give its reference,
  `owner/repo[/path][@ref]`. The captain loads it with the loader of
  ADR 14, on the thread that loads harbour's games, never in the game
  loop, and opens a lobby for it, the player its opener, as if they had
  chosen it from the offer. A branch or tag is taken at its commit as
  loaded: the game plays that commit, whatever is pushed after.
- **A game brought is not added to the offer.** It lives as long as its
  lobby, the game, or its place in the queue, and others play it by
  joining. To play it again, someone brings it again; a commit already
  kept is not loaded again (ADR 14).
- **While it loads, the phone says so**, and if it does not load, why:
  an improper reference, a blocked repository, not found, too large, a
  manifest that does not do. A player brings one game at a time.
- **harbour keeps a list of blocked sources**, each an owner or an
  `owner/repo`, entered by admins in the office, for every installation.
  The captain gets the list with the games on offer and refuses to load
  what it names. A game that is already in a lobby or running when its
  source is blocked goes on until it ends or an operator ends it.
- **Every game says where it comes from**: the lobby and the game running
  show the source of their game, `owner/repo[/path]` and the commit's
  first seven characters, to everyone, for the games admins entered too.

## Consequences

- An author tries a game at the event with a push and a reference typed
  into a phone, without an admin, where the installation allows it.
- Anyone at the display can show anything until an operator ends it;
  blocking keeps a source off from then on. That is the price ADR 14
  named, and installations that do not want to pay it leave the setting
  off.
- The phones' messages gain a request to bring a game and its answers;
  the status gains a game's source. The captain's list from harbour
  gains the setting and the blocked sources.
- The captain needs GitHub when a game is brought whose commit it has not
  kept; at an event without internet only games already kept load.
- GitHub throttles unauthenticated downloads by limits it does not
  publish; many players bringing games behind one address may meet them.
  One game at a time per player keeps that within bounds, not more.
