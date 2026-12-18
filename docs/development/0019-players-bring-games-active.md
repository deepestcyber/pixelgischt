# Players bring their own games

Status: active

Players give a game's GitHub reference on their phone, where the
installation allows it, and play it
([ADR 40](../adr/0040-players-bring-their-own-games.md), carrying out
[ADR 14](../adr/0014-games-loaded-from-github-by-anyone.md)). Admins
allow it per installation and block sources; every game shows where it
comes from.

Background: the loader `pixelgischt::loader` (`Reference`, `Loader`,
`Loader::with_site` for tests against a fake GitHub), the captain's
`stowage`, which loads harbour's games on a thread of its own, the
quartermaster `captain::quarters` with `Request::Open`, harbour's games
and installation settings (`office.rs`, `games.rs`), the phone page
`crates/harbour/web/index.html`. Replaces the backlog entry "Players load
their own games from GitHub".

Status values: `open`, `in progress`, `done`.

| # | Part | Status |
| --- | --- | --- |
| 1 | harbour: the setting and the blocked sources | done |
| 2 | The captain loads a game brought and opens its lobby | done |
| 3 | Every game shows its source | done |
| 4 | The phone: bring a game, see it load or why not | done |
| 5 | Docs, changelog and a check on the real display | in progress |

## 1. harbour: the setting and the blocked sources

Status: done

Goal: admins decide whether players bring games, and which sources they
may not.

- A migration: a setting per installation, own games allowed, off; a
  table of blocked sources, each an owner or `owner/repo`, with when and
  by whom it was entered.
- The office: the setting on the installation's page; a page or section
  to add and remove blocked sources, checked as GitHub names.
- The list the captain gets (`Games`) gains `own: bool` and
  `blocked: Vec<String>`; the captain takes them in (`Stowage::list`).
- Tests: the migration, the forms with their errors, the list with both,
  a blocked source matching an owner and a repository but not a
  neighbour (`anna` blocks `anna/x`, not `annabel/x`).

Built: migration 7 (`installations.own_games`, table `blocked`);
`games::{set_own, own, block, unblock, blocked}` in harbour, the list's
version hashing both; `pixelgischt::games::{source, Games::blocks}`,
names kept and compared in lower case. The office: "Players' own games"
on the installation's page (`POST /admin/installations/{name}/own`),
"Blocked sources" at the foot of the games page (`POST /admin/blocked`,
`POST /admin/blocked/{id}/remove`), at most 500. The captain gets
`own` and `blocked` in `Games`; it does nothing with them yet (part 2).

## 2. The captain loads a game brought and opens its lobby

Status: done

Goal: a player's reference becomes a lobby, without holding up the game
loop.

- `Request::Bring(String)` from the phone. The quartermaster checks it as
  it checks `Open` (where the player is, whether a game is open, the
  queue), and that the installation allows it, the reference parses and
  its source is not blocked; then it hands the reference to the stowage
  and notes the player as waiting for it. One at a time per player.
- The stowage loads it on its thread and hands it back: on success the
  quartermaster opens a lobby for it, or queues it, as `Open` would, the
  player its opener; on failure it tells the player why. A branch or tag
  plays the commit it loaded.
- The game is a berth of its own, with an id no harbour entry has (such
  as `brought:<commit>/<path>`), kept while its lobby, game or queue
  place lasts, never in the offer.
- Tests, with `Loader::with_site` against a fake GitHub: brought and
  opened; not allowed; improper; blocked by owner and by repository; not
  found; a manifest that does not do; a second while the first loads;
  the player leaving while it loads; gone after its game ends; queued
  behind a running game.

Done: `Request::Bring`; the quartermaster checks it (allowed, parses, not
blocked, not seated, one at a time) and hands the reference on through
`take_loads`; the stowage loads it on its thread (`Stowage::bring`,
`take_brought`) and `Quarters::brought` opens or queues the lobby, or
notes why not. The berth's id is the reference at its commit
(`owner/repo[/path]@<commit>`), the only ids with a `/`; it stays while
its lobby, game or queue place lasts and is forgotten after. harbour's
list carries `own` and `blocked` to the quartermaster (`Quarters::allow`);
a source blocked while its game loads fails it. `Status` gains `others`
(the games played but not on offer, so phones can name them) and
`bringing` (who is bringing what, and why it failed). A failure stays in
`bringing` until the player does something else. `own` and `blocked`
default to none allowed and nothing blocked (`#[serde(default)]`) when a
harbour from before sends a list without them. The tests use stand-ins
for the loader, as the stowage's tests did; `Loader::with_site` stays for
the loader's own tests. A manifest that does not do has no test of its
own: the loader reports it as a reason, which takes the same way as a
game not found.

## 3. Every game shows its source

Status: done

Goal: everyone sees which repository a game comes from.

- `Offering` gains `source`: `owner/repo[/path]` and the commit's first
  seven characters, for brought games and harbour's alike; none for
  games from directories (development).
- The status the phones get carries it with the lobby and the game
  running; harbour's public page shows it beside the game.
- Tests: the source of a pinned, a following and a brought game; the
  status JSON; the page.

Done: `Offering::source`, made by `loader::Game::source` as
`owner/repo[/path]@abcdef0`, none for games from directories. Phones find
it with the game's offering in `games` or `others`. `Stats` gains
`source` (defaulting when a captain does not send it); harbour's public
page shows "from …" beside the game. `stats::game` now also names games
not on offer, such as brought ones, which part 2 had missed.

## 4. The phone: bring a game, see it load or why not

Status: done

Goal: bringing a game is a field and a button.

- Where the installation allows it, beside the games on offer: a field
  for the reference and a button; while it loads, "loading"; then the
  lobby, or the reason it did not load.
- The lobby and the game running show their source.
- Tests: the messages to and from the phone; the page's script checked
  as far as the tests reach it.

Done: `Status` gains `own`, so phones know whether to offer the field.
Below the games on offer, and below those to queue for, a field and
"Bring"; while it loads "Loading …"; a reason in yellow when it did not
load, the reference kept in the field. Refusals the quartermaster makes
at once (not allowed, improper, blocked) land in `bringing` too, so the
phone shows them. Games not on offer (`others`) are found for the lobby,
the game running, the queue and the instructions; every game in a list
and on its page says "from <source>". The tests check the messages, the
status JSON and that the page holds the parts; the script passes
`node --check`. It was not run in a browser yet: that is part 5's check.

## 5. Docs, changelog and a check on the real display

Status: in progress

Goal: authors know how to bring a game, operators how to allow and block.

- `docs/games/interface.md`: bringing a game from the phone.
- `docs/protocol.md`: the request and its answers, the source.
- `docs/harbour.md` or the office's help: the setting and the blocked
  sources.
- CHANGELOG under `Added`.
- Check on pg.deepcyber.de with drydock: bring a game from a repository,
  block it, see the next attempt refused.

Done so far: `interface.md` (bringing a game, trying one's own),
`protocol.md` (`Bring`, `Status` with `others`, `bringing`, `own` and
`source`, `Stats.source`, `/api/games` with `own` and `blocked`), the
CHANGELOG line. The office explains the setting and the blocked sources
on its pages, so `harbour.md`, which is about the reverse proxy, stays as
it is. harbour checks a statistics' `source` (at most 256 bytes, no
control characters). Open: the check on pg.deepcyber.de, which needs
this pushed and deployed.
