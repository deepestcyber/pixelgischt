# Tidying harbour, and defaults that make joining easy

Status: completed

A set of small changes collected after the join codes
([plan 0026](0026-join-codes-completed.md)) went live: harbour's office and
pages get easier to keep, a game left by its last player ends at once, and
taking part needs less configuration, with `https://pg.deepcyber.de` as the
default harbour and a default installation on it.

The defaults change how captains and sailors find their installation
([ADR 29](../adr/0029-sailors-find-the-captain-through-harbour.md) and the
captain's key, [ADR 31](../adr/0031-gangway-in-the-captain-known-to-harbour-by-its-key.md));
they get their own ADR before parts 7 and 8 start. The rest follows the
existing ADRs. Nothing is released yet, so no transition is needed for
URLs, pages or the database beyond the usual migration.

| Part | What | Status |
| --- | --- | --- |
| 1 | Small fixes: login focus, "1 player", 24-hour times and ISO dates | done |
| 2 | A name for the captain's key | done |
| 3 | Hidden displays | done |
| 4 | Games on offer: compact list, edit, order | done |
| 5 | The last player leaving ends the game at once | done |
| 6 | ADR: the default harbour and the default installation | done |
| 7 | harbour: a default installation | done |
| 8 | Captain and sailor: `https://pg.deepcyber.de` by default | done |
| 9 | Removing installations | done |
| 10 | Remove the WebRTC prototype | done |
| 11 | Docs, changelog, a check | done |

## 1. Small fixes: login focus, "1 player", 24-hour times and ISO dates

Status: done

- The office's login form focuses the name field (`autofocus`).
- Seats read "1 player", not "1 players", wherever a game's seats are
  shown: the phones' web app (`range` in `web/index.html`), the office's
  games (`players_text`) and harbour's public pages. A range stays
  plural ("1–4 players").
- Every time harbour shows is in 24 hours and every date in ISO form
  (`2026-12-20`, `14:05`): office, public pages, statistics, charts.
  Times rendered on the server already can be formatted there; those
  formatted in the browser use a fixed format, not the browser's locale.
- Entering times: `datetime-local` shows the browser's locale (AM/PM in
  some), which the page cannot change. The expedition's start and end
  become a text field each in the form `YYYY-MM-DD HH:MM`, with a
  pattern and the same check on the server; the error says the form
  expected.
- Tests: the singular and the range; a time and a date as shown; the
  form accepts `2026-12-20 14:05` and refuses `12/20/2026 2:05 PM`
  with a message.

Done. What harbour renders itself was already ISO and 24 hours, in UTC
(the chart's clock, the voyages, the expeditions' stretches); no time
is formatted in the browser. Only the expeditions' four `datetime-local`
fields showed the browser's locale: they are text fields now, with a
placeholder, a pattern (checked with the `v` flag browsers use) and the
same check on the server, which also takes a `T`, an hour of one digit
and seconds. The office's `players_text` said "1 player" already; the
phones' web app did not, and does now. Its script runs in no test, so a
test holds the page's source to the rule; the rule was tried in Node by
hand.

## 2. A name for the captain's key

Status: done

- An installation's captain key gets a name an admin gives with it, such
  as `laptop of the hall`, shown wherever the key is (installation page,
  list of installations, the sailings list).
- Migration: a column, empty for keys entered before; the page shows the
  key's fingerprint where the name is empty.
- The name may be changed without entering the key anew.
- Tests: entering a key with a name, changing the name, an empty name,
  the length limit, HTML in the name is escaped.

Done. Migration 15 adds `key_name`; the key is entered with a name, and
renamed on its own form (`POST /admin/installations/NAME/key/name`). The
name shows above the key on the installation's page and on the front
page; a new key takes the name entered with it, empty if none. The key
itself was shown whole already, so no fingerprint stands in for a
missing name. The sailings list leaves the name out: an installation has
one key, shown at the top of the same page. At most 40 characters, no
control characters, trimmed.

## 3. Hidden displays

Status: done

- A display gets a flag `hidden`, set on its page in the office.
- A hidden display is left out of harbour's front page and the public
  lists. Everything else stays: its page `/d/NAME` and its join code
  work, the captain plays on it, it takes its turn
  ([plan 0026](0026-join-codes-completed.md), part 5), its statistics
  count. To be decided while building: whether the statistics page lists
  it (proposed: yes, as it shows what was sent).
- Tests: a hidden display is not on the front page but its page answers;
  the captain's list still has it; unhiding brings it back.

Done. Migration 16 adds `hidden` to the displays; the display's page in
the office hides it or shows it again with one button
(`POST /admin/displays/NAME/hidden`, as games are hidden), and the
installation's page marks it. Only the front page leaves it out: it is
the one public list of displays. The statistics show it as any display,
as proposed; the captain's list, and its version, do not change.

## 4. Games on offer: compact list, edit, order

Status: done

- The office's list of games shows each game as one compact row: icon,
  title, author (owner of the repository) and description. The rest of
  what the page shows today (reference, version, players, settings,
  changelog, errors) opens below the row (`<details>`), as now.
- A game is edited in place: its reference (branch, path) and what an
  admin may set beside it, instead of deleting and adding it. A change
  of the reference loads the game anew, as adding does; an installation
  playing it plays the old one to its end.
- The order of the games is the admin's: an order per installation,
  changed with up and down buttons (no script needed), and the phones
  list the games in that order. Migration: a position column, filled in
  today's order.
- To be decided while building: whether the figurehead is in the same
  list or apart (proposed: apart, as now).
- Tests: the compact row and its details; editing the reference loads
  anew and keeps the position; a failed load keeps the old game;
  moving up and down, at the ends; the captain's list comes in that
  order; the phones show it.

Done. The games are harbour's, offered by every installation, so their
order is one for all, not one per installation as planned. Migration 17
adds `position`, at first the order of entry; a new game comes last.
Up and Down (`POST /admin/games/ID/up`, `/down`) swap a game with its
neighbour, in a transaction; the first has no Up, the last no Down. The
captain's list comes in that order and changes its version with it; the
captain keeps the order into the phones' list (stowage and quartermaster
keep the list's order, unchanged).

Each game is one row: its icon at up to 32 pixels, its name, who made it
(its authors, else the owner of its repository) and its description;
the row opens (`<details>`) to what the page showed before, with Change
and Remove. Change (`POST /admin/games/ID`) takes a reference and the
mode, loads the game first and keeps the entry, its place and whether
it is hidden; what does not load, or another entry's reference, leaves
it as it was and shows the form open with what was entered. The page
was looked at in a headless browser at phone width; the boxes inside an
open row needed their own rule to stay plain while closed.

The figurehead stays as it was: each installation picks it on its own
page from the same list.

## 5. The last player leaving ends the game at once

Status: done

Today: when the last seated player leaves the running game with the
Leave button, the quartermaster ends it (`unseat`, then `end`), but the
game then stays `Over` for the rules' `over` (10 seconds) with its
outcome, and the seats are kept for the last players for `rematch`
(30 seconds). Seen from the phone, the game goes on and the player has
to wait before opening a new one.

- First a test that shows it, then the change: a game left by its last
  player, by choice, goes straight to free (or the next lobby of the
  queue), without the time over and without kept seats. A game that
  ends by itself, or by idleness, stays as now.
- The display is cleared and the figurehead comes at once, as after a
  game.
- To check on the way: what the phone shows in between, and that a
  player leaving can open a game right away.
- Tests: last player leaves, the state is free in the same tick and the
  same player opens a new lobby; one of two players leaves, the game
  goes on; the waiting player takes the seat, as now; the voyage is
  logged as ended by leaving.

Done. `unseat` knows whether the player left by choice: the last one
leaving lands the voyage as `Closed`, drops the comings and goings not
told, and frees the installation at once (or the queue's next lobby
comes), with a new run, so the bridge clears the display and starts the
figurehead. A game that lets its last players go itself (`release`,
ADR 25), ends idle or says it is over still shows its end. Tests: the
quartermaster's (free at once, input then the figurehead's, the same
player opens again, the queue's lobby comes at its display, a release
still shows the end; the waiting player taking the seat was tested
already), and the bridge's: with an end that would show 60 seconds, the
figurehead is back right after the Leave; it fails with the change
taken out.

## 6. ADR: the default harbour and the default installation

Status: done

Written as [ADR 46](../adr/0046-pg-deepcyber-de-by-default-and-a-default-installation-for-sailors.md),
accepted by the user on 2026-12-21. It settles the route: `GET /api/crew`
beside the captain's `POST /api/crew`. And it adds what the plan left
open: `--game` and `--figurehead` also run a captain without harbour,
and tests never reach the default harbour.

An ADR, `Proposed`, for the user to accept, deciding:

- `https://pg.deepcyber.de` is the default harbour of captain and
  sailor. A captain runs without harbour, on the input port only, with
  `--no-harbour` (agreed with the user, 2026-12-20); dev mode and
  shipyard keep working as now.
- harbour has a default installation, chosen by its admins from those
  set up, or none.
- A sailor given only harbour's address (`--harbour
  https://pg.deepcyber.de`, or nothing at all) follows the captain of
  the default installation; with `/api/crew/NAME` it follows that one,
  as now.
- What the default means for a captain. A captain is known by its key,
  which an admin enters for one installation; a captain whose key no
  installation holds is turned away today. Letting such a captain be
  the default installation's would let anyone take it over, so: no
  default for captains, only for sailors; a captain that is turned away
  says to have its key entered, and prints it (agreed with the user,
  2026-12-20).
- What harbour answers when it has no default installation (a clear
  error the sailor prints).

## 7. harbour: a default installation

Status: done

- The office's front page chooses the default installation from those
  set up, or none; kept in the database.
- `GET /api/crew` (no name) answers as `GET /api/crew/NAME` for the
  default installation, or 404 with a reason when there is none.
  `POST /api/crew` is taken already (the captain announces its crew
  there); the two differ by method only, which the ADR of part 6 may
  prefer to avoid with a route of its own, such as `/api/crew/-`.
- Deleting the default installation leaves no default.
- Tests: choosing and clearing the default; the crew route with and
  without default; deleting it.

Done. The choice is kept in harbour's `options`, as whether dev routes
are allowed, by the installation's id; installations are not removed
in harbour, so the point on removing the default fell away. The front
page has a box "Default for sailors" with the installations and None
(`POST /admin/default`), and marks the default one's card. `GET
/api/crew` answers as `/api/crew/NAME` for it, with harbour's reasons
when there is none or it has no captain's key yet. Tests: choosing,
changing, an unknown one changes nothing, clearing; the route without
installations, without a default, for one without a key, and equal to
the named route once the captain told its address; no session, no
change.

## 8. Captain and sailor: `https://pg.deepcyber.de` by default

Status: done

As the ADR of part 6 decides:

- The sailor: without `--harbour`, `--captain` or `--display`, it
  follows the default installation at `https://pg.deepcyber.de`;
  `--harbour URL` without a path follows that harbour's default.
- The captain: without `--harbour`, it docks at
  `https://pg.deepcyber.de`; `--no-harbour` runs it without harbour. Dev mode and shipyard are unchanged.
- The NixOS module's options follow (`harbour` optional, defaulting to
  the same).
- Tests: the defaults in the command line parsing; the sailor's URL
  without a path goes to `/api/crew`; the captain without harbour.

Done. `pixelgischt::login::DEFAULT_HARBOUR` holds the address.

- The sailor: `--display` and `--sprite` need each other instead of
  being needed; `Config::settled` gives a sailor without a course the
  default harbour's `/api/crew`, and a `--harbour` without a path gets
  `/api/crew` added. harbour's 404 with its reason reaches the sailor's
  log as before, and it tries again.
- The captain: `--no-harbour` is new; `--display` lost its default
  value, so that it counts as given only when given, and `settled` puts
  `drydock=127.0.0.1:1337` back without harbour. `--announce`, `--cache`
  and `--cache-limit` conflict with what runs the captain without
  harbour, in place of requiring `--harbour`; `--announce-phones` wants
  harbour or dev mode, checked in `settled`, and refused with clap's
  usage error in `main`. The message when harbour does not know the key
  already said to have an admin register it, with the key.
- The NixOS modules: the captain's and each sailor's `harbour` default
  to `https://pg.deepcyber.de`.
- The installation's page in the office shows the short way for the
  default installation: `sailor --harbour ORIGIN`, or `sailor` alone on
  the default harbour.
- Nothing that starts a captain or sailor in tests or shipyard reaches
  the default: all name `--dev`, `--game`, `--captain` or a harbour.

## 9. Removing installations

Status: done

Admins make installations but cannot remove them; one made by mistake,
or for an event that is over, stays on the front page for good.

- The installation's page gets a Remove box, as displays and games
  have, with a box to tick and its name to type, as it takes more with
  it than those.
- What goes with it, by the database's `ON DELETE CASCADE` (foreign
  keys are on): its displays, its captain's key and name, its join
  codes, and its statistics: sailings, minutes, scenes, voyages,
  soundings, expeditions and strikes. The box says so. The statistics
  go with it, as the user decided on 2026-12-21; whoever wants them
  takes `/api/stats/minutes.csv` first.
- Its captain is logged out at once, as when its key is replaced: its
  sessions end, its crew's address and its live numbers go; the captain
  is turned away from then on, and says so (ADR 46).
- The default installation (part 7): removing it leaves none, which the
  database's join already holds to; a test shows it.
- Games stay; their figurehead mark was a column of the installation.
- Tests: removing with its displays and statistics gone, the others'
  untouched; its captain turned away and its sessions ended; its
  sailors' route `GET /api/crew/NAME` answers 404; the default cleared;
  the confirmation needed; no session, no removal.

Done. `installations::remove` deletes the row and, in the same
transaction, the default if it pointed there; the database's cascade
takes the rest. A test lists every table with an `installation` column
from the schema, so a statistics table added later is checked too.
`Harbour::installation_removed` ends the captain's sessions and drops
its crew address, its gangway's offers and numbers and its phones'
waiting offers, then reads the displays anew. The office's Remove box
sits closed at the end of the installation's page and opens again when
the name typed is wrong.

## 10. Remove the WebRTC prototype

Status: done

`prototypes/webrtc/` (a str0m host, a Python server and dock, a phone
page and a NixOS module, `pg-proto`) answered its questions before
gangway was built ([plan 0005](0005-gangway-completed.md)); gangway and
harbour replaced it, and nothing in the workspace, the flake or CI uses
it.

- Its measurements stay: the README's results (connection times, round
  trips, stalls with and without a fixed rate, what followed for
  gangway) move to `docs/research/webrtc-prototype.md`, with a line on
  where the code was (the commit before its removal).
- ADR 18 and ADR 19 say "results in its README" with the path
  `prototypes/webrtc/`; both are accepted, so changing their links
  needs the user's yes, asked when this part starts. Plan 0005 is
  completed and keeps its words as history, with a link added to the
  new place.
- The directory goes, and with it its two lines in `.gitignore`. The
  build output under `prototypes/webrtc/rtc/target/` is not tracked; it
  stays on disk until removed by hand.
- Check: no other reference to `prototypes/` remains (`grep`), and
  `nix flake check` passes.

Done. The results, with what the parts were, are in
[research](../research/webrtc-prototype.md), which says how to find the
code in the history (`git log -- prototypes/webrtc`), as a hash would change
when the branch is rebased. The user agreed on 2026-12-22 to point ADR 18
and ADR 19 there. The new `docs/research/` holds what was measured or
tried, for the ADRs to refer to.

## 11. Docs, changelog, a check

Status: done

- `docs/concept.md`, `docs/harbour.md`, the sailor's and captain's
  `--help`, the NixOS module's docs.
- CHANGELOG lines under `Unreleased`.
- A check: a sailor started with nothing but `--name` sails for the
  default installation on a local harbour; the office in a browser with
  an AM/PM locale shows 24 hours and ISO dates.

Done. `docs/concept.md` says what the default harbour and the default
installation are; `docs/harbour.md` has a section on installations: key
names, hidden displays, the default and `GET /api/crew`, removing. The
`--help` texts and the NixOS module's descriptions came with part 8; the
CHANGELOG lines with each part.

The check, on 2026-12-25, with release builds and a scratch database:
harbour on `127.0.0.1:8899` with installation `hall`, its captain's key
and display `wall` on a headless drydock. `GET /api/crew` answered 404
with "no default installation: name one, as /api/crew/NAME" until an
admin chose `hall` in the office, then the captain's address and pin.
`sailor --harbour http://127.0.0.1:8899 --name deck` followed the captain
over TLS, which logged it in and drew. A sailor with `--name` alone was
not run, as it would sail for the real `pg.deepcyber.de`; its URL is
covered by the sailor's tests. A headless Chromium with `en-US`, whose
own clock wrote "3:00:00 PM", showed the office's expedition as
"2026-12-27 09:00 to 2026-12-28 21:30" and its fields as text in
`YYYY-MM-DD HH:MM`.
