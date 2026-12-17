# Reading a trace

With `--trace FILE`, the captain writes what it measures to `FILE`, one
line of JSON per sample ([ADR 34](adr/0034-input-telemetry-along-the-whole-path.md)).
The file is appended to, so a restart adds to it; it holds player numbers,
sailor names and timings, and stays on the captain's host.

Every line has `time`, milliseconds since the Unix epoch, and `kind`:

| `kind` | How often | Fields |
| --- | --- | --- |
| `phone` | Every second, per phone | `player`; `received`, `lost`, `stale` states; `dropped`: input the captain's queue had no room for; `delay`: `median` and `max` ms above the phone's baseline (relative: growth and jitter, not the one-way delay), `null` without times from the phone; `report`: the phone's own, every 2 seconds, else `null`: `frames` and `sent` per second, `buffered` (largest `bufferedAmount`, bytes), `rtt` (ms), `hidden` |
| `loop` | Every second, while a game runs | `ticks` done, `missed` (left out while behind); `tick` and `helm`: `median` and `max` ms; `calls`: the most calls waiting |
| `sailor` | Every 2 seconds, per sailor | `name`; `batches` carried out; `late_median`, `late_max`: how late, in ms by the captain's clock; `round`: ms until a pixel comes again, `null` when it wrote nothing |
| `sounding` | Each sounding of the display (ADR 36): at start, then every `--sound-every` minutes and 10 s after sailors last came or went, while nothing is played | `display`; `threshold` and each step's `share`, 0 to 1; `steps`: `pixels` and `share`, growing; `pixels`: the display's; `reach`: `{"less": n}`, `{"about": n}` or `{"all": n}` pixels, `"empty"` without sailors (no steps), `null` without steps otherwise; `age` is 0 |

## With jq

The game loop falling behind:

```sh
jq -c 'select(.kind == "loop" and .missed > 0) | {time, missed, tick, calls}' trace.jsonl
```

A phone's delay and losses over time:

```sh
jq -r 'select(.kind == "phone" and .player == 3)
  | [.time, .received, .lost, .dropped, .delay.max // "-", .report.rtt // "-"] | @tsv' trace.jsonl
```

Input the captain dropped, summed per player:

```sh
jq -s 'map(select(.kind == "phone")) | group_by(.player)
  | map({player: .[0].player, dropped: (map(.dropped) | add)})' trace.jsonl
```

Sailors that carry out batches late, or take long for a round:

```sh
jq -c 'select(.kind == "sailor" and (.late_max > 100 or .round > 1000))' trace.jsonl
```

Times as dates: `.time / 1000 | todate`.
