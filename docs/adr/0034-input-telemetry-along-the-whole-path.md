# 34. Input telemetry along the whole path

Date: 2026-12-12

## Status

Accepted

Amended on 2026-12-12, with the user's consent: the sailor reports how
late its batches are and how long its round takes, not bytes waiting.

Builds on [ADR 18](0018-controllers-over-webrtc-through-harbour-and-gangway.md)
(phones over WebRTC), [ADR 19](0019-controller-input-as-state-at-a-fixed-rate.md)
(input as state at a fixed rate), [ADR 21](0021-sailor-statistics-self-reported-summed-by-the-captain.md)
(sailor statistics) and [ADR 31](0031-gangway-in-the-captain-known-to-harbour-by-its-key.md)
(gangway in the captain).

## Context

At the last games the players' input stopped working after a while, and
then arrived much too late. Nobody could tell where it got stuck. An
input passes many places, each of which can hold it back:

1. The page sends the state of its controls on every frame, on the
   unreliable, unordered `input` channel. The browser still buffers what
   the network does not take yet (`bufferedAmount`); the page never looks
   at it and keeps sending. A browser throttles a page in the background
   and may let the phone sleep.
2. The WLAN and the network to the captain: loss, delay, jitter.
3. gangway turns the newest state into input at the board's rate and
   hands it to the captain's game loop with `try_send`, into a queue of
   4096 calls; what does not fit is dropped.
4. The captain's game loop runs the game's tick in helm, over standard
   I/O. A slow tick lets the queue grow, and its input grows old.
5. The sailors draw the result on a contested display. A crew that falls
   behind looks like late input, even when the input was on time.

What a player sees is only the sum. To fix the right thing, each part
has to be measured, during a real game, and read afterwards too.

The phone's clock and the captain's are not the same, and are not set
against each other.

## Decision

- **Every part measures itself and counts per second**, nothing per
  message is kept: a message's numbers go into counters, and once a
  second the counters become one sample per phone, one for the game
  loop and one per sailor.
- **The phone** puts its own time (`performance.now()`, in milliseconds)
  into each state on `input`, beside `seq`. Every 2 seconds it sends a
  report on `ctl`: frames and states sent per second, the largest
  `bufferedAmount` of `input`, the round-trip time of its connection from
  `getStats()`, whether the page was hidden. Its `#debug` overlay shows
  the same.
- **gangway** counts per phone: states received, gaps in `seq` (lost),
  states older than the newest (stale), and how late they come. Late is
  measured without a common clock: the smallest difference between
  arrival and the phone's time over the last 10 seconds is the baseline,
  and a state's delay is how far it lies above it. That shows growing
  delay and jitter, not the one-way delay itself. It counts the input it
  could not hand to the captain.
- **The captain** counts per second: ticks done and missed, the tick's
  duration and the time spent in helm (median and largest), and the
  largest number of calls waiting in the queue.
- **The sailor** reports, with its tally, how late it carried out the
  captain's batches, by the captain's clock, which it knows from its
  pings (median and largest), and how long a round of its broadsides
  takes at the rate it writes: how long until a pixel comes again. A
  sailor has no queue of bytes waiting to be written: it streams its
  broadsides round after round and takes up what is new at its next
  write, and what the kernel holds in the socket cannot be read in safe
  Rust.
- **Two ways to read it:**
  - The captain writes the samples to a **trace file** as JSON lines, one
    line per sample, when given a path (`--trace PATH`); off by default.
    It is for reading a game night afterwards and stays on the captain's
    host.
  - The captain sends the **latest samples** to harbour, the way it
    sends the sailors' statistics, and harbour shows them on the
    installation's page in the office, for admins only. harbour keeps
    only the latest, in memory.
- The protocol stays at version 1: nothing has been released. The new
  fields are optional, so an old page still plays.

## Consequences

- One trace file shows where input waited: in the phone, on the way, in
  gangway, in the game loop, or in the drawing.
- Every part does a little more work per message and per second; the
  counters are small and fixed in size.
- The delay gangway shows is relative: a phone whose delay is high from
  the start shows none. The round-trip time from the phone adds what the
  connection costs.
- The trace file holds player names and timings; it stays local and is
  written only when asked for. harbour shows telemetry to admins only.
- Fixing what the numbers show (such as the page waiting for
  `bufferedAmount`, or a smaller queue) is separate work, decided once
  the numbers are in.
