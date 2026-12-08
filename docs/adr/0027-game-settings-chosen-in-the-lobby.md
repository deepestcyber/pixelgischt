# 27. Game settings chosen in the lobby

Date: 2026-12-08

## Status

Accepted

## Context

A game learns little about how it is to be played: the display's size and
its players ([ADR 20](0020-games-started-by-players-at-the-display.md)).
Everything else is fixed in its files. Pixel Pirates can now draw
everything at twice the size, at scale 2, but the scale sits in its
`rules.luau`, so choosing it means changing the game's files before the
captain starts. Which scale suits depends on the display and on the
players: how far they stand from it, how many ships sail.

Players open a game in a lobby on their phones, and its opener starts it.
That is the moment someone has chosen this game and knows where it is
played; it is the natural place to choose how.

## Decision

- **A game declares its settings in its manifest.** Each setting has a
  name, a label, a list of choices and a default:

  ```toml
  [settings.scale]
  label = "Size"
  choices = [{ value = 1, label = "Small" }, { value = 2, label = "Large" }]
  default = 1
  ```

  A value is an integer or a string. The default is one of the choices,
  the first when left out. Only choices: no free text and no free numbers,
  so every phone can show a setting as buttons and the game gets only
  values it named. At most 8 settings, each with at most 8 choices.
- **The opener chooses them in the lobby.** The lobby starts with the
  defaults; the opener sets one choice at a time, and every phone in the
  lobby sees the settings as they stand. The opener of a lobby waiting in
  the queue chooses the same way. A rematch, or the same game again,
  starts with the last game's settings.
- **The game reads them, fixed for the whole game.** `pg.settings` holds
  each setting's chosen value by its name, from the start of the script
  on, and does not change while the game runs. The captain gives them to
  the helm with the start of the game.
- **Without a lobby, the defaults.** The figurehead and the helm on its
  own take the defaults. On the captain's development port the opener sets
  them with `set PLAYER NAME VALUE`.
- **Pixel Pirates** gets `scale` as its first setting, in place of
  `rules.scale`.

## Consequences

- Players choose how a game is played without anyone changing its files,
  and every player in the lobby sees what was chosen before it starts.
- The state of play grows: offerings carry their settings, lobbies and
  waiting lobbies the values chosen; phones get a new request to set one.
  The captain checks the request: only the opener, only in a lobby, only a
  setting and a choice the game has.
- The start of a game carries the settings from captain to helm; the
  helm checks them against the manifest again.
- Settings stay small and closed. A game that needs a number from a range
  names a few of them as choices. Settings that change during a game, or
  that the display chooses by itself, such as a scale from its size, are
  not covered.
