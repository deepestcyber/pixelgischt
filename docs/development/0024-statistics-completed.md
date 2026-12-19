# Statistics

Status: completed

harbour keeps the installation's statistics over time: each sailor's
pixels by the minute, sailors in gangs, a highscore, the installation's
throughput and the sailors active over time, every sounding of the
display, and the games played as voyages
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
| 1 | Gangs: the sailor's option, `Hello`, counted by the captain | done |
| 2 | yeoman in harbour: sailings, minutes, the captain's counts | done |
| 3 | Voyages: the games played, reported and kept | done |
| 4 | Soundings: each one reported and kept | done |
| 5 | The public page: throughput, sailors active, reach, highscore, voyages | done |
| 6 | Expeditions and strikes in the office | done |
| 7 | Docs, changelog, a check with many sailors on drydock | done |

## 1. Gangs: the sailor's option, `Hello`, counted by the captain

Status: done

Goal: a sailor sails in a gang, and the captain counts per sailor name
and gang.

- sailor: `--gang NAME`, checked by the rules of a sailor's name; `Hello` gains `gang`, empty for none;
  protocol version 1 in place, its fixed bytes in the test move.
- The captain: counts per display, sailor name and gang since its start,
  with the sessions logged in; the live values show the gang. `--stats`
  and the totals file go.
- Tests: the option and its checks; `Hello`'s bytes; counting for two
  sailors of one name, of one gang, without one; the option `--stats`
  refused.

Done. `Hello` ends with `gang`, empty for none, checked by
`check_gang`: a sailor's name or empty; the captain refuses another
with `Refused`. The sailor has no TOML file, so only `--gang NAME`,
which refuses an empty name; the NixOS module for sailors gained
`gang`, and the captain's lost `--stats`. The gang travels in the
captain's `Papers` with protocol and software. `Crew` counts per
display (the station's name), sailor name and gang since the captain
started, no longer restored from a file; `Total` gained `display`,
`gang` and `sessions`, the sailors of that name and gang logged in on
the display drawn on now, and `Sailor` gained `gang`. harbour's page
shows both, its totals under "Since the captain started", until part 4
makes it anew. For part 2: the captain still sends at most 200 totals,
those with the most pixels; harbour counting what grows needs all of
them, or a sailor dropping out of the 200 stops counting.

## 2. yeoman in harbour: sailings, minutes, the captain's counts

Status: done

Goal: harbour keeps the pixels by the minute, nothing twice, nothing
lost but the minute it came in.

- The captain: a random sailing id at its start; the counts since its
  start, the sailing id and its version with each statistics report.
- harbour: module `yeoman`; migrations for the sailings (id,
  installation, the captain's version, started, last report) with their
  last counts, and the minutes (installation, display, minute in UTC, sailor, gang;
  pixels, bytes, sessions); `/api/stats` adds what grew since the
  sailing's last report to the minute it came in.
- The scene: the captain reports the scene of what is shown with its
  counts; harbour keeps per installation, display and minute its mean
  and its highest over the reports of that minute. The office's page of
  an installation lists its last sailings with the captain's version.
- Tests: a report repeated, a lost one, a new sailing, harbour started
  again between two reports, counts that shrink (taken as a new start of
  that sailor), two displays; the scene's mean and highest in a minute;
  a sailing's version and times, a new
  version with a new sailing; sizes: four days of 20 sailors.

Done. `Stats` carries `sailing`, 16 lowercase hex digits from
`stats::sailing()` at the captain's start, which it prints, and
`version`, the captain's release; both are checked. The captain sends
the 200 totals counted last instead of the 200 largest, as only those
may have grown, so none that grows drops out. harbour's module
`yeoman` keeps, in migration 10, `sailings` (id, installation, version,
started, last), `sailing_counts` (the sailing's last totals per
display, sailor and gang), `minutes` (what grew, added to the minute the
report came in, with the most sessions at once; a sailor that reports
is there without pixels) and `scenes` (sum, reports and highest per
display and minute, the mean read as sum by reports), all in seconds
since the Unix epoch. A sailing another installation reported first is
refused with 409 and kept nowhere; a database error answers 500 and the
growth counts with the next report. The office's installation page
lists the last 10 sailings with version, start and last report; the
public page sorts the totals by pixels. Four days of 20 sailors, as
115 200 minutes, are written and read in the tests.

## 3. Voyages: the games played, reported and kept

Status: done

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

Done. The captain's quarters keep the latest 20 voyages
(`pixelgischt::stats::Voyage`, at most `MAX_VOYAGES`): one begins when
a game starts or restarts, numbered by its run, takes note of who sits
as players join, leave or are let go, and ends once, as `Over` when the
game tells its outcome, `Closed` when its players left, it lay idle or
an operator ended it, `Restarted`, or `Failed`. The bridge posts them on
the notice without waking the phones, and they go with each `Stats`,
every 5 s, instead of a message of their own at start and end: a lost
report is made good by the next. harbour keeps them in migration 11 as
`voyages`, one row per sailing and number, as last reported;
`yeoman::voyages` reads them by when they started and ends one left
open by a sailing silent for `SILENT` (60 s) with its last report, its
ending none.

## 4. Soundings: each one reported and kept

Status: done

Goal: harbour keeps every sounding of the display (ADR 36), so that the
reach can be drawn over time beside what the crew sent; added on
2026-12-19.

- The captain: reports each sounding once, by sailing id and its number
  in the sailing: the display, when it was taken, the threshold, the
  steps, the reach and the display's pixels, and the crew's rate and the
  sailors logged in while it was taken; not the scene, as the display
  shows only the rectangle measured then. Today the telemetry carries
  only the last sounding, and only to the office.
- harbour: migration for soundings; one row each, a sounding reported
  twice kept once.
- Tests: a sounding kept with its steps, rate and sailors; reported
  twice; one without steps (no sailors); two displays.

Done. The logbook numbers each sounding in the sailing and keeps the
latest 20 as `pixelgischt::stats::Sounded` (at most `MAX_SOUNDINGS`),
with the time it was taken; they go with each `Stats`, as the voyages
do, rather than once each: harbour keeps the first it gets and ignores
it sent again. The bridge measures the crew's rate as the pixels its
sailors counted from the sounding's start to its end, over the time it
took, and the sailors logged in at its start; a sounding without sailors
has neither. The check of a sounding is shared with the telemetry's
(`telemetry::check_sounding`). harbour keeps them in migration 12 as
`soundings`, the steps and the reach as JSON, and `yeoman::soundings`
reads them by when they were taken.

## 5. The public page: throughput, sailors active, reach, highscore, voyages

Status: done

Goal: anyone sees on the installation's page what was drawn and played.

- The throughput and the sailors active over the last hour, day and
  expedition, as SVG drawn by harbour; the reach of the soundings over
  the same stretch, with the scene per minute beside it, so that one
  sees how much of the display the crew held against the fog and how
  much the games asked for; the highscore of sailors and gangs
  for the last hour, today, each expedition, all time; today's voyages
  and per game how often and how long.
- JSON for all of it; the minutes as CSV for a stretch of time.
- Mobile first and in harbour's pixel style.
- Tests: the queries on a known set of minutes, soundings and voyages;
  the page and its JSON; a check in a browser.

Done, but for the expeditions, which come with part 6. `/stats` shows,
below what came last, the history of the installation shown: the one
whose statistics came last, else the one whose captain reported last
(`yeoman::latest_installation`), as harbour has one public page for
all. `?over=hour` (by the minute) or `?over=day` (by the quarter hour)
choose the stretch through two links, no script. harbour's module
`chart` draws the charts as SVG: one axis each, the top a round
number, bars for the pixels a second and the sailors active, squares
for the reach of each sounding and a line in steps for the scene's
mean, teal and orange (apart for colour-blind eyes, checked with the
dataviz validator; they differ in shape as well), a legend for two
series, a `<title>` on each mark to tell its value. `yeoman::history`
gathers them with the highscores (`yeoman::highscore`, 10 places,
sailors in their gangs and gangs; who sent nothing has no place) of the
last hour, today (UTC) and all time, today's voyages and per game how
often and how long. `/api/stats/history` gives the same as JSON, and
`/api/stats/minutes.csv` the minutes for a stretch of a week at most.
Checked in Chromium at a phone's width, with a day of six sailors
seeded in a scratch database: the top values first ran off the left
edge and the scene's steps broke apart; both fixed.

## 6. Expeditions and strikes in the office

Status: done

Goal: admins set the stretches a highscore is kept for, and keep names
out of the ranking.

- Expeditions per installation: name, start, end; added, changed,
  removed.
- Strikes: a sailor name or a gang left out of the highscore, kept in
  the numbers; lifted again.
- Tests: the forms, the rights, the highscore with a strike.

Done. harbour's module `expeditions` keeps, in migration 13,
`expeditions` (name, start, end, unique by name in each installation,
100 at most) and `strikes` (a sailor name or a gang per installation).
The office's installation page lists, adds, changes and removes the
expeditions, the times entered as UTC in `datetime-local` fields,
converted without a date crate, and strikes and lifts names. A struck
sailor name has no place in any gang; a struck gang has none in the
gangs' highscore, nor have its sailors in the sailors'; the numbers stay.
The public page shows the highscore of each of the latest 10 expeditions
that started, and links each as a stretch, `?expedition=ID`, whose charts
run from its start to its end in about 96 bars of whole minutes.

## 7. Docs, changelog, a check with many sailors on drydock

Status: done

- `docs/protocol.md` (`Hello`, the statistics report), `docs/harbour.md`,
  the sailor's README; CHANGELOG.
- A check: drydock, the captain and 20 sailors in three gangs for an
  hour, the page read.

Done. `docs/protocol.md` had `Hello` and the statistics with the parts
that changed them; `docs/harbour.md` gained a section on the statistics:
what harbour keeps, its size, a backup, what is public. The sailor has
no README; `--gang` is in its `--help`. The changelog's lines of the
statistics became three: gangs, what harbour keeps, the page, and the
office's.

The check, on 2026-12-19: harbour on this host, drydock with fog, the
captain with Tracer as figurehead and Pixel Pirates from GitHub, and 20
sailors, 7 in each of two gangs, 5 in a third and one in none, for an
hour; six games of Pixel Pirates were played through the input port,
two expeditions entered and a sailor and a gang struck in the office.
harbour kept 1 140 minutes, 21 soundings and 6 voyages, nothing went
wrong in any log, and the database was 192 KB. The page at a phone's
width read as meant: 20 sailors active throughout, the struck name and
gang out of every highscore, each expedition with its board and its
link. Found:

- Four sailors starting at once with the others were turned away by the
  captain's limit of 16 logging in at once from one address
  (plan [0015](0015-hardening-completed.md)) and saw only "unexpected
  end of file"; they came in at the next try. A connection closed during
  the TLS handshake is now `LinkError::Closed`, and the sailor says why
  and that it tries again; seen so again with 20 more at once.
- An expedition that has not begun is not among the stretches and its
  charts are empty, though its link answers.
- The top of a chart read "100.00 M px/s", and rose from 2.06 M to
  5 M, the next of 1, 2, 5. Fixed after the check: the top is the next
  of 1, 1.5, 2, 2.5, 3, 4, 5, 6 and 8 times a power of ten, written
  without zeros after the point ("2.5 M px", "80 M px/s"). The scene of
  these games, some hundred pixels, lies flat beside a reach of two
  million; that is what they asked for.
