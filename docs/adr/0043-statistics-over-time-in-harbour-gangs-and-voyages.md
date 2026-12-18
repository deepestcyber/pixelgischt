# 43. Statistics over time in harbour: gangs and voyages

Date: 2026-12-18

## Status

Accepted

Replaces the captain's totals file of
[ADR 21](0021-sailor-statistics-self-reported-summed-by-the-captain.md)
(the sailors' statistics, self-reported, summed by the captain), whose
rest holds. Builds on [ADR 28](0028-harbour-as-the-administration.md)
(harbour as the administration, with its database),
[ADR 32](0032-the-installations-settings-kept-in-harbour.md) (the
statistics kept in harbour), [ADR 37](0037-players-and-harbour-see-the-crews-numbers.md)
(the crew's numbers) and [ADR 39](0039-sailors-stay-across-captains-and-releases.md)
(the protocol's versions). Takes up part 8 of plan
[0008](../development/0008-harbour-administration-completed.md).

## Context

Today the sailors say every 2 seconds how many pixels and bytes they
wrote since they logged in. The captain sums them per sailor name, keeps
the totals in a file of its own and sends them, with the live values,
every 5 seconds to harbour, which holds only the latest report in memory
and shows it on its public statistics page. Nothing is kept over time,
and nothing outlasts harbour's restart.

The user wants, for an installation:

- each sailor's pixels over time;
- sailors competing, with a highscore;
- sailors in groups, optional, so that a group of supporters brings more
  sailors and collects more pixels together;
- the installation's whole throughput over time, and the sailors active
  over time: a sailor that reports is there;
- the games played: which, when, for how long, and the like.

All of it gathered in harbour. Sizes: 20 sailors, counted per minute,
make 115 200 rows in 4 days, some 10 MB in SQLite; a year of it, some
10 million rows.

The numbers are what the sailors say (ADR 21). A highscore makes it
worth lying: a changed sailor can claim any count.

## Decision

### Words

- **Gang**: a group of sailors, named by their operators; a sailor
  belongs to one or none. Aboard, a gang is a group of sailors set to a
  task together; the crew is every sailor of a captain. Not to be mixed
  up with gangway, the crate that holds the phones.
- **Voyage**: one game played, from its start to its end.
- **Expedition**: a named stretch of time an admin sets, such as an
  event's four days, for which a highscore is kept; an expedition is
  made of many voyages.
- **Sailing**: one start of a captain, until it ends; it draws a random
  id at its start, by which harbour tells its counts from those of the
  captain's next start. Not a run, which the quartermaster already
  counts for the restarts of a game.
- **Strike**: an admin leaves a sailor name or a gang out of the
  highscore, as one struck off a roll; its numbers stay.
- **yeoman**: harbour's module for all of it
  (`crates/harbour/src/yeoman`), after the petty officer who keeps a
  ship's records and lists. Not `log`, which says too little in a
  program, nor `logbook`, which harbour's and the captain's state
  already use.

### Sailors and gangs

- A sailor is given a gang with `--gang NAME`, or `gang` in
  its TOML file; the rules of a sailor's name hold for it. It goes to the
  captain in `Hello`, empty for none. Protocol version 1 takes the field
  in place, as nothing is released yet (ADR 39's fixed bytes move with
  it).
- Gangs are not registered: whoever names one sails in it, as with
  the sailors' names (ADR 21). A sailor's pixels count for its name and
  its gang alike.

### The captain counts, harbour keeps

- The captain counts, per display, sailor name and gang, the pixels
  and bytes since it started, and the sessions logged in; it draws a
  random **sailing id** at its start. It keeps no file: `--stats` and its
  totals go.
- harbour keeps each sailing: its id, the captain's version, when it
  started and when it last reported; the office lists an installation's
  sailings, so that an update of its captain shows, and when it went
  down and came back.
- With each statistics report, every 5 seconds, the captain sends those
  counts, its sailing id and its version. harbour adds what grew since
  the sailing's last report to the **minute**, in UTC, in which the
  report came, per installation, display, sailor name and gang. The
  sailing's last counts are kept in the database: a report repeated
  counts nothing, a lost one counts with the next, a harbour started
  again counts nothing twice; a new sailing starts from nothing.
- A row per minute in which a sailor sent pixels: pixels, bytes and the
  sessions logged in. The installation's throughput is their sum per
  minute; the sailors active, their number per minute. Displays are kept
  by name, so that their numbers outlast their removal.
- **Voyages**: the captain reports each game as it starts and as it
  ends, by its sailing id and the game's number in the sailing: the game's id,
  name and source with its commit (ADR 40), the display, when it started
  and ended, the most players at once, the players over all, and how it
  ended: over, closed by its players, restarted, or failed. harbour keeps
  one row per voyage; a voyage without an end whose sailing reports no more
  ends with the sailing's last report.
- **Soundings** (ADR 36, added 2026-12-19): the captain reports each
  sounding once, by its sailing id and the sounding's number in the
  sailing: the display, when it was taken, the threshold, the steps, the
  reach, the display's pixels, and the crew's rate and the sailors logged
  in while it was taken. harbour keeps one row per sounding. The game's
  scene is not part of it: during a sounding the display shows only the
  rectangle measured.
- **The scene** (added 2026-12-19): with its counts the captain reports
  the scene of what is shown; harbour keeps per display and minute its
  mean and its highest, so that what the games asked for can be laid
  over the reach.

### What harbour shows

- The **public statistics page** of an installation keeps today's live
  values and gains: the throughput and the sailors active over the last
  hour, day and expedition, drawn by harbour as SVG, no script needed;
  the reach of the soundings over the same stretch, with the scene
  beside it; the
  highscore of sailors and of gangs, for the last hour, today, each
  expedition and all time; the voyages of today, and per game how often and
  how long it was played.
- The same as **JSON**, and the minutes as CSV for a stretch of time,
  for anyone who wants to make more of them.
- In the **office**, admins set expeditions (name, start, end), and
  **strike** a sailor name or a gang from the highscore: kept in the
  numbers, left out of the ranking.

### Trust

- The numbers stay what the sailors say, without a cap: a sailor on
  fibre may send more than any bound set beforehand would allow. What is
  not believed, admins strike.

## Consequences

- harbour's database grows with the minutes: about 10 MB for an event's
  four days, about 600 MB for a year with 20 sailors. Whether old
  minutes are folded into hours is decided once one runs that long.
- harbour writes to its database every 5 seconds per installation; with
  SQLite's write-ahead log that is little.
- The captain loses its totals file and its option; an installation's
  totals before this change are gone, which is fine as there are none.
- `Hello` changes; sailors and captains of before do not talk to those of
  after, which no one runs.
- A highscore on self-reported numbers is a game of trust; a lie shows
  in the ranking until an admin strikes it.
- The public page shows sailor and gang names on the internet, as it
  does sailor names today.
