# Input telemetry

Status: active

Measure where the players' input waits, along its whole way from the
phone to the display, and read it live and afterwards
([ADR 34](../adr/0034-input-telemetry-along-the-whole-path.md)). Reason:
at the last games, input stopped working after a while and then came much
too late. Background: [ADR 18](../adr/0018-controllers-over-webrtc-through-harbour-and-gangway.md)
(phones over WebRTC), [ADR 19](../adr/0019-controller-input-as-state-at-a-fixed-rate.md)
(input as state), [ADR 21](../adr/0021-sailor-statistics-self-reported-summed-by-the-captain.md)
(sailor statistics), the [protocol](../protocol.md).

Fixing what the numbers show is not part of this plan; it follows once
they are in.

Status values: `open`, `in progress`, `done`.

| # | Part | Status |
| --- | --- | --- |
| 1 | The phone: its time in each state, a report, `#debug` | done |
| 2 | gangway: counters per phone, relative delay | done |
| 3 | The captain: the game loop's counters | done |
| 4 | The sailor: late batches, the length of a round | done |
| 5 | The trace file | done |
| 6 | Live in harbour's office | done |
| 7 | A game night, read | open |

## 1. The phone

Status: done

Goal: the phone says what it sends and what holds it back.

- Each state on `input` carries the phone's time, `performance.now()` in
  milliseconds, beside `seq`. Optional, so gangway takes states without.
- Every 2 seconds a report on `ctl`: frames and states sent per second,
  the largest `bufferedAmount` of `input`, the round-trip time of the
  selected candidate pair from `getStats()`, whether the page was hidden
  in that time.
- `#debug` shows the same, live.
- The protocol gets the new field and message.

Built:

- Each state carries `t`, `performance.now()` rounded to 0.1 ms. gangway
  reads it into `State::t` (none from an older page) and the report into
  `FromPhone::Report`; it does nothing with them yet (part 2).
- The page counts frames, states sent and the largest `bufferedAmount`
  after each send, and notes `visibilitychange` to hidden. Every 2 seconds
  after the welcome it sends `{"report":{...}}` with the rates per second
  and the round trip of the selected candidate pair
  (`transport.selectedCandidatePairId`, else the nominated pair that
  succeeded; `currentRoundTripTime` in milliseconds, `null` where missing).
  The timer stops with the connection.
- `#debug` shows a line with the last report.
- Checked in headless Chromium with a made-up connection: report and
  states as specified. Headless Chromium runs no animation frames under
  virtual time, so frames were driven by a timer there. Not yet on a real
  phone.

## 2. gangway

Status: done

Goal: per phone, what came, what was lost, and how late.

- Counted per phone, as one sample per second: states received, gaps in
  `seq`, stale states, the input not taken by the captain's queue.
- Delay without a common clock: the smallest difference between arrival
  and the phone's time over the last 10 seconds is the baseline; a
  state's delay is how far it lies above it. Median and largest per
  second.
- The phone's last report goes into the sample.
- Tests with states of made-up times: steady, growing delay, gaps,
  reordering, a phone without times.

Built:

- `gangway::meter`: a `Meter` per phone, from its welcome. Each second it
  gives a `Sample { player, received, lost, stale, dropped, delay, report }`,
  `delay` the median and largest milliseconds above the baseline (none
  without states that carry `t`). The baseline is the smallest offset
  (arrival less `t`) of the seconds that ended less than 10 s ago and of
  the current one. A jump in `seq` counts at most 1000 lost (a page that
  counts anew); the delays of a second are bounded by the phone's rate
  limit.
- The deck now says what became of a hail: `Handed::Taken`, `Dropped`
  (the captain's queue was full) or `Gone`. gangway counts dropped input
  from that; the captain's deck answers `Dropped` where it used to drop
  input silently.
- The samples go to the captain as `Hail::Telemetry`, once a second per
  phone; the captain takes them and does nothing with them yet (part 5).
- Tests: the meter with made-up times (steady with a clock far off,
  growing delay, a forgotten baseline, gaps and stale states, the report
  once, times that are no numbers, a flood); a phone through gangway whose
  samples show its states, the gap, the dropped press, the delay and its
  report; the captain's deck answering `Dropped`.

## 3. The captain

Status: done

Goal: whether the game loop keeps up.

- Per second: ticks done and missed, the tick's duration and the time in
  helm (median and largest), the largest number of calls waiting.
- Tests with a slow game.

Built:

- `captain::watch`: a `Watch` over the game loop while a game runs. Each
  second a `LoopSample { ticks, missed, tick, helm, calls }`: ticks done,
  ticks left out while behind, the tick's duration (from taking the calls
  to handing on the orders) and the helm's answer time as median and
  largest in milliseconds, and the most calls taken at once, which is how
  many waited (the queue has no length to read).
- `watch::next_tick` holds the loop's rule, no catching up, and counts
  what it leaves out.
- `captain::logbook`: a `Logbook` the bridge writes to; it keeps the
  latest sample of the game loop for parts 5 and 6. `Bridge` has a
  `logbook`.
- Tests: the watch with made-up durations and a made-up slow game, the
  next tick, a flood of ticks; a bridge whose helm answers slowly (each
  read 15 ms against ticks of 10 ms) and whose sample shows it.

## 4. The sailor

Status: done

Goal: whether the crew keeps up with drawing.

- With each tally, a new report `Watch`: how late the sailor carried out
  the captain's batches (each ends with `Tick { n, t }`), by the
  captain's clock, median and largest; and how long a round of its
  broadsides takes at the rate it writes. A new message, last of the
  reports, so an older sailor still logs in.
- The captain takes it into the sailor's sample.

Built:

- The first idea, bytes waiting to be written, does not fit the sailor:
  it has no such queue, and the kernel's socket buffer cannot be read in
  safe Rust. ADR 34 was amended with the user's consent.
- `Report::Watch(Watch { batches, late_median, late_max, round })`, sent
  by the ping thread right after each `Tally`. `sailor::watch::Lateness`
  notes, as each batch is carried out, the captain's time then less the
  time of its `Tick`; the round is the bytes of the fleet's broadsides at
  the rate the tally counted since the last report.
- The captain keeps each sailor's last watch in the crew
  (`Crew::watch`, `Crew::watches`); it goes with the sailor.
- Tests: the lateness and the round with made-up numbers, a flood; the
  watch right after its tally; the captain taking it and losing it with
  the sailor; a sailor end to end whose watch reaches the captain.

## 5. The trace file

Status: done

Goal: a game night to read afterwards.

- `--trace PATH` for the captain; off by default.
- One JSON line per sample: phone, game loop, sailor, each with its time
  and kind. Appended, so a restart adds to the file.
- A short note in the docs on reading it (such as with `jq`).

Built:

- `--trace FILE` on the captain, appended to and made if missing; the
  captain says so at its start and does not start when the file cannot
  be opened.
- The logbook writes each sample as one line, written whole, so that the
  threads' lines do not mix: `time` (Unix ms), `kind` (`phone`, `loop`,
  `sailor`) and the sample's fields, a sailor's with its `name`. A failing
  write is told once, and again when writing works again; the captain
  goes on.
- The phones' samples come in through the deck, the game loop's from the
  bridge, the sailors' watches from serving each sailor.
- `serde_json` became a dependency of the captain; it was in the
  workspace already, through gangway.
- [trace.md](../trace.md) says what the lines hold and how to read them
  with `jq`.
- Tests: every kind as a line, a restart adding to the file, threads
  writing at once, a file that cannot be made; the deck and a served
  sailor writing to the trace; the option. Tried with drydock, the
  captain and a sailor: lines of the game loop and the sailor.

## 6. Live in harbour's office

Status: done

Goal: the admin sees it during the game, on the phone.

- The captain sends the latest samples with the sailors' statistics;
  harbour keeps only the latest, in memory.
- The installation's page in the office shows them: per player delay,
  loss, buffer and round trip; the game loop; the sailors' backlog.
  Admins only.

Built:

- `pixelgischt::telemetry`: `Telemetry { game_loop, phones, sailors }`
  with `check()`, the shape that goes to harbour; the game loop's
  `LoopSample` and `Spread` moved here from the captain.
- The captain's logbook keeps the latest of each phone, with the name it
  came aboard with (from the deck) and its last report, and forgets a
  phone not heard of for 5 s. The stats thread builds the `Telemetry`
  with the sailors' watches every 2 s and posts it on the notice; the
  mirror puts it on gangway's board, and `dock::report` posts it to
  harbour's `POST /api/telemetry` beside the statistics, each time it
  changed, at most every 5 s. A separate message, not part of the
  public statistics.
- harbour keeps the latest per installation, in memory. The
  installation's page shows a short line (phones, sailors, a game loop
  behind) and links to `/admin/installations/{name}/telemetry`, a page
  of its own that renews every 2 s: the game loop, a card per phone
  (delay, round trip, states, lost, stale, dropped, sent, buffered,
  hidden), a card per sailor (batches, late, round). A phone with
  dropped input, a delay of 100 ms or more, bytes buffered or a hidden
  page is marked as trouble; numbers older than 10 s as stale. Its own
  page, so that the installation's forms are not reloaded under the
  admin's fingers.
- Tests: the check and JSON of `Telemetry`; the logbook's phones (names,
  the last report kept, forgetting, a bound); the mirror; gangway posting
  it each time it came and an older harbour; harbour's view of it;
  admins watching a captain's numbers, escaped, on its installation
  only, nobody else. Tried with harbour, a captain, a sailor and drydock
  on this machine: the game loop and the sailor show up; a screenshot at
  phone width with a made-up phone added.

## 7. A game night, read

Status: open

Goal: the numbers of a real game, and what they say.

- Play with several phones on the event network, with `--trace`.
- Write down here where the input waited, and what to fix; the fixes get
  their own plan or parts.
