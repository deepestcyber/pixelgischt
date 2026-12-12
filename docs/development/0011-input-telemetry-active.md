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
| 2 | gangway: counters per phone, relative delay | open |
| 3 | The captain: the game loop's counters | open |
| 4 | The sailor: what waits to be written | open |
| 5 | The trace file | open |
| 6 | Live in harbour's office | open |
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

Status: open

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

## 3. The captain

Status: open

Goal: whether the game loop keeps up.

- Per second: ticks done and missed, the tick's duration and the time in
  helm (median and largest), the largest number of calls waiting.
- Tests with a slow game.

## 4. The sailor

Status: open

Goal: whether the crew keeps up with drawing.

- The sailor's report gains the largest number of bytes waiting to be
  written to the display since the last report; optional, so an older
  sailor still logs in.
- The captain takes it into the sailor's sample.

## 5. The trace file

Status: open

Goal: a game night to read afterwards.

- `--trace PATH` for the captain; off by default.
- One JSON line per sample: phone, game loop, sailor, each with its time
  and kind. Appended, so a restart adds to the file.
- A short note in the docs on reading it (such as with `jq`).

## 6. Live in harbour's office

Status: open

Goal: the admin sees it during the game, on the phone.

- The captain sends the latest samples with the sailors' statistics;
  harbour keeps only the latest, in memory.
- The installation's page in the office shows them: per player delay,
  loss, buffer and round trip; the game loop; the sailors' backlog.
  Admins only.

## 7. A game night, read

Status: open

Goal: the numbers of a real game, and what they say.

- Play with several phones on the event network, with `--trace`.
- Write down here where the input waited, and what to fix; the fixes get
  their own plan or parts.
