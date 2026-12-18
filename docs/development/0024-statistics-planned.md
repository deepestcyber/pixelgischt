# Statistics

Status: planned

harbour keeps the installation's statistics over time: each sailor's
pixels by the minute, sailors in gangs, a highscore, the installation's
throughput and the sailors active over time, and the games played as
voyages
([ADR 43](../adr/0043-statistics-over-time-in-harbour-gangs-and-voyages.md)). Taken out of plan
[0008](0008-harbour-administration-completed.md), part 8, on
2026-12-18.

Background: [ADR 21](../adr/0021-sailor-statistics-self-reported-summed-by-the-captain.md)
(the sailors' statistics), [ADR 32](../adr/0032-the-installations-settings-kept-in-harbour.md),
[ADR 37](../adr/0037-players-and-harbour-see-the-crews-numbers.md) (the
crew's numbers), [ADR 39](../adr/0039-sailors-stay-across-captains-and-releases.md)
(the protocol's versions); `docs/protocol.md`; `crates/harbour`
(`lib.rs`: `/api/stats`, `/stats`; `db.rs`: migrations),
`crates/captain` (`crew.rs`: the tallies; `gangway.rs`: the report),
`crates/pixelgischt/src/stats.rs`, `crates/sailor`.

There are no installations to keep yet: a part may change harbour's
schema, its API, the protocol and the captain's options without a way
over from the old ones.

Status values: `open`, `in progress`, `done`.

| # | Part | Status |
| --- | --- | --- |
| 1 | Gangs: the sailor's option, `Hello`, counted by the captain | open |
| 2 | yeoman in harbour: sailings, minutes, the captain's counts | open |
| 3 | Voyages: the games played, reported and kept | open |
| 4 | The public page: throughput, sailors active, highscore, voyages | open |
| 5 | Expeditions and strikes in the office | open |
| 6 | Docs, changelog, a check with many sailors on drydock | open |

## 1. Gangs: the sailor's option, `Hello`, counted by the captain

Status: open

Goal: a sailor sails in a gang, and the captain counts per sailor name
and gang.

- sailor: `--gang NAME` and `gang` in the TOML file, checked by the
  rules of a sailor's name; `Hello` gains `gang`, empty for none;
  protocol version 1 in place, its fixed bytes in the test move.
- The captain: counts per display, sailor name and gang since its start,
  with the sessions logged in; the live values show the gang. `--stats`,
  `stats` in the TOML file and the totals file go.
- Tests: the option and its checks; `Hello`'s bytes; counting for two
  sailors of one name, of one gang, without one; the option `--stats`
  refused.

## 2. yeoman in harbour: sailings, minutes, the captain's counts

Status: open

Goal: harbour keeps the pixels by the minute, nothing twice, nothing
lost but the minute it came in.

- The captain: a random sailing id at its start; the counts since its
  start, the sailing id and its version with each statistics report.
- harbour: module `yeoman`; migrations for the sailings (id,
  installation, the captain's version, started, last report) with their
  last counts, and the minutes (installation, display, minute in UTC, sailor, gang;
  pixels, bytes, sessions); `/api/stats` adds what grew since the
  sailing's last report to the minute it came in. The office's page of
  an installation lists its last sailings with the captain's version.
- Tests: a report repeated, a lost one, a new sailing, harbour started
  again between two reports, counts that shrink (taken as a new start of
  that sailor), two displays; a sailing's version and times, a new
  version with a new sailing; sizes: four days of 20 sailors.

## 3. Voyages: the games played, reported and kept

Status: open

Goal: harbour knows each game played: which, where, when, how long, with
how many, and how it ended.

- The captain: reports a voyage as it starts and ends, by sailing id and
  the game's number in the sailing: id, name, source with commit,
  display, start, end, the most players at once, the players over all,
  how it ended (over, closed, restarted, failed); the figurehead is no
  voyage.
- harbour: migration for voyages; a voyage left open by a sailing that
  went silent ends with the sailing's last report.
- Tests: a game played to its end, closed, restarted, failed; a voyage
  reported twice; a sailing gone silent.

## 4. The public page: throughput, sailors active, highscore, voyages

Status: open

Goal: anyone sees on the installation's page what was drawn and played.

- The throughput and the sailors active over the last hour, day and
  expedition, as SVG drawn by harbour; the highscore of sailors and gangs
  for the last hour, today, each expedition, all time; today's voyages
  and per game how often and how long.
- JSON for all of it; the minutes as CSV for a stretch of time.
- Mobile first and in harbour's pixel style.
- Tests: the queries on a known set of minutes and voyages; the page and
  its JSON; a check in a browser.

## 5. Expeditions and strikes in the office

Status: open

Goal: admins set the stretches a highscore is kept for, and keep names
out of the ranking.

- Expeditions per installation: name, start, end; added, changed,
  removed.
- Strikes: a sailor name or a gang left out of the highscore, kept in
  the numbers; lifted again.
- Tests: the forms, the rights, the highscore with a strike.

## 6. Docs, changelog, a check with many sailors on drydock

Status: open

- `docs/protocol.md` (`Hello`, the statistics report), `docs/harbour.md`,
  the sailor's README; CHANGELOG.
- A check: drydock, the captain and 20 sailors in three gangs for an
  hour, the page read.
