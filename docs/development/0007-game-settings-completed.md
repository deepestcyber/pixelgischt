# Game settings

Status: completed

Games declare settings in their manifest; the opener of a lobby chooses
them on the phone, and the game reads them with `pg.settings`
([ADR 27](../adr/0027-game-settings-chosen-in-the-lobby.md)). The first is
Pixel Pirates' scale. Background: the lobby and its phases
([ADR 20](../adr/0020-games-started-by-players-at-the-display.md)), the
[game interface](../games/interface.md), the [protocol](../protocol.md).

Status values: `open`, `in progress`, `done`.

| # | Part | Status |
| --- | --- | --- |
| 1 | Manifest and helm: settings declared, checked, `pg.settings` | done |
| 2 | Captain: settings in the lobby, set by the opener, given at the start | done |
| 3 | Phones: settings shown in the lobby, chosen by the opener | done |
| 4 | Pixel Pirates: the scale as a setting | done |

## 1. Manifest and helm

Status: done

Goal: a game declares settings, and the helm starts it with chosen values
or the defaults.

- `[settings.NAME]` in the manifest: `label`, `choices` (each `value`, an
  integer or a string, and `label`), `default` (one of the values, the
  first when left out). At most 8 settings of at most 8 choices; names and
  labels checked like those of controls.
- `Command::Start` carries the chosen values; the helm checks them against
  the manifest and fills in defaults for those not given.
- `pg.settings`: the values by name, read-only, from the start of the
  script on.

Built:

- `pixelgischt::settings`: `Setting` and `Choice` as the captain and the
  phones see them (a choice's value as text), `Chosen` (by name, the index
  of the choice); `defaults`, `find`, `has`, `complete`. Choices travel as
  indices; only the helm knows the values behind them.
- The manifest reads `[settings.NAME]` in the order of the file
  (`GameSetting`, values `SettingValue::Integer` or `Text`), checks them and
  gives `offered_settings()` and `values(chosen)`.
- `Command::Start` has `settings`; `Game::load` takes them, refuses a
  setting or choice the game lacks, and sets `pg.settings` read-only.

## 2. Captain

Status: done

Goal: the lobby holds the settings, the opener changes them, the game
starts with them.

- `Offering` carries the game's settings; `Phase::Lobby` and `Waiting`
  the chosen values, the defaults when opened.
- A new request sets a value: only the opener, only in their lobby or
  waiting lobby, only a setting and a choice the game has.
- A rematch or the same game again keeps the last game's values.
- The development port: `set PLAYER NAME VALUE`.

Built:

- `Request::Set { setting, value }`, the value as the manifest writes it,
  so the phones and the development port send what they show.
- The captain's lobby, waiting lobby, running and over states carry the
  chosen settings; the defaults when opened; a queued lobby takes its own
  along; a rematch keeps the last game's. `Wanted::Game` carries them, and
  the bridge gives them to the helm; the figurehead starts at the
  defaults. The captain reads each game's settings from its manifest for
  the offering.

## 3. Phones

Status: done

Goal: everyone in the lobby sees the settings; the opener chooses.

- Gangway passes the new request; the web app shows each setting with its
  choices, as buttons for the opener and as text for the others.

Built:

- Gangway passes requests as JSON already; nothing changed there.
- The web app shows "Settings" in the lobby: for the opener a row of
  buttons per setting, the chosen one lit; for the others the chosen
  label. The same under each waiting lobby in "Next".
- Checked with harbour, gangway and a headless Chromium: the opener sees
  Small and Large, chooses Large, the captain logs the request, and the
  game starts with ships of 48 pixels.

## 4. Pixel Pirates

Status: done

Goal: the players choose the size of Pixel Pirates when they open it.

- `[settings.scale]`, "Size": "Small" (1) or "Large" (2); `rules.scale`
  goes.

Built: as planned; Small is the default. The tests choose Large through
the settings instead of changing the rules.
