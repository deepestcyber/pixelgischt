# Development display (drydock)

Status: completed

`drydock` is a simulated Pixelflut display for development: a PF server that
pixelgischt can draw on, which produces heavy contention itself, without other
clients. Captain and sailors need it before they can be built and tested
against anything. Background in [concept.md](../concept.md) (Development display);
Rust platform rules in [ADR 2](../adr/0002-rust-as-platform.md).

The development display is a tool, not part of the engine. It may be inspected
directly: [ADR 5](../adr/0005-no-back-channel-from-the-display.md) forbids
reading back from the real display only.

Status values: `open`, `in progress`, `done`.

| # | Part | Status |
| --- | --- | --- |
| 1 | Crate `drydock` and canvas: in-memory canvas of configurable size | done |
| 2 | PF server: TCP, `PX` (write and read), `SIZE`, `HELP`, many connections | done |
| 3 | Native window showing the canvas live | done |
| 4 | Screenshots as PNG, also without a window (headless) | done |
| 5 | Simulated contention: noise with areas of different density | done |
| 6 | Statistics: accepted pixels per second, in total and per connection | done |

## 1. Crate and canvas

Status: done

Goal: the binary crate `crates/drydock` (a dry dock is where ships are built
and tried out; [ADR 3](../adr/0003-names-pixelgischt-and-ship-terminology.md)).
It holds the canvas in memory, with width and height set at start.

Built: `crates/drydock` is a library (`canvas`, `config`) plus the binary,
so that later parts and tests use the same modules.

- `Canvas` stores one `AtomicU32` per pixel as `0x00RRGGBB`, the pixel format
  `minifb` expects. All methods take `&self`, so client connections and noise
  writers can share one canvas through an `Arc` without a lock. Each pixel is
  written on its own, with no ordering between pixels, as on a real display.
- `set` and `get` ignore coordinates outside the canvas (`set` returns
  `false`), as a PF server ignores them.
- `snapshot_into` copies the canvas into a reused buffer, for the window and
  for screenshots.
- Width and height must each be 1 to 8192 (`MAX_SIDE`), which bounds memory to
  256 MiB.
- Options `--width` and `--height`, default 1920 x 1080, parsed with `clap`
  ([ADR 7](../adr/0007-error-handling.md)). Bad arguments end with exit code
  2 and the usage; a refused size ends with exit code 1 and the reason.

## 2. PF server

Status: done

Goal: the plain-text PF protocol over TCP, as the real display speaks it:

- `PX <x> <y> <rrggbb>` sets a pixel; `PX <x> <y> <rrggbbaa>` blends with
  alpha, if the target display supports it.
- `PX <x> <y>` answers with the current colour.
- `SIZE` answers with `SIZE <w> <h>`.
- `HELP` answers with a short description.
- Many parallel connections; out-of-range coordinates and malformed lines are
  ignored without closing the connection.

The server must not be the bottleneck: it has to accept more pixels per second
than the sailors on one machine can send, so that measurements show the
sailors' limits, not the server's.

Built: modules `protocol` (parser, line splitter) and `server` (connections),
no new external crates.

- One thread per connection with blocking `std::net`, all sharing the canvas
  through an `Arc`. Enough for hundreds of connections; an async runtime would
  be a new dependency for no gain here.
- Parsing allocates nothing per line. Only a line spanning two reads is
  copied. Commands are case-sensitive; fields may be separated by any run of
  spaces or tabs; a trailing `\r` is ignored; hex colours in either case.
- `rrggbbaa` (alpha) is not supported yet and is dropped like any invalid
  line, until the target display's extensions are known (open question).
- Lines longer than 256 bytes (`MAX_LINE`) are dropped up to their line break,
  which bounds memory per connection. Invalid lines are dropped silently
  and counted (part 6).
- Reading a pixel outside the canvas gets no answer. Answers are flushed after
  every read from the socket, so pipelined requests are answered in batches.
- A client going away is not logged; other connection errors go to stderr and
  end only that connection.
- New option `--listen`, default `127.0.0.1:1337`; `0.0.0.0:1337` makes it
  reachable from other machines.

Measured over loopback, release build, on a 16-core machine with a Python
client sending 2 million random `PX` lines per connection: 11 Mpx/s (1.7
Gbit/s) on one connection, 38 Mpx/s with 4, 51 Mpx/s (7.5 Gbit/s) with 8. That
is well above what Gigabit Ethernet carries, so the server is not the
bottleneck for sailors on the LAN. Part of the time is the client's.

## 3. Native window

Status: done

Goal: a native window for humans that shows the canvas live, at a usable frame
rate, while it is being drawn on. Built with `minifb`.

Built: module `window`. The window runs on the main thread, the PF server on a
thread of its own.

- Redraws at 60 fps from a snapshot of the canvas into a reused buffer.
- Resizable; starts scaled to fit the screen and keeps the aspect ratio.
- Closing the window or pressing Escape ends drydock.
- `minifb` is built with the X11 backend only. Its Wayland backend gets no
  window decorations under GNOME (no title bar, no border); X11 runs there
  through XWayland. Pure Wayland without XWayland is not supported.
- `--headless` runs without a window, so drydock still starts where there is
  no display. The rest of headless operation comes with part 4.
- The window itself has no automated tests; checked by hand with a gradient
  drawn over PF.

## 4. Screenshots

Status: done

Goal: agents see the canvas through screenshots, as PNG files they can open.

- drydock runs with or without the window; agents usually have no display, so
  headless mode is a first-class mode, not a fallback.
- A screenshot shows exactly what the window would show.
- Screenshots can be taken on demand and at a fixed interval.
- Written with the `png` crate.
- On demand through a control connection: a TCP port of its own, separate from
  the PF port. A client sends a screenshot command and gets back the path of
  the written file, so an agent can trigger it from a script.

Built: modules `screenshot`, `control` and `net` (the accept loop, now shared
with the PF server). No new external crates.

- Control protocol, one line per command: `SCREENSHOT` is answered with
  `OK <absolute path>`, `HELP` with a short text, anything else with
  `ERR <reason>`. A failed screenshot answers `ERR` and keeps the connection.
- Options: `--control` (default `127.0.0.1:1338`), `--screenshot-dir`
  (default `drydock` in the system's temporary directory),
  `--screenshot-interval <seconds>` (fractions allowed, at least 0.01).
- On demand, every screenshot gets a new file,
  `screenshot-<unix millis>-<sequence>.png`. The interval always overwrites
  `latest.png`, so it cannot fill the disk.
- Files are written under a temporary name and renamed into place: a reader
  sees a complete PNG or none.
- PNG is 8-bit RGB at canvas resolution, unscaled.
- The control port is open with and without the window. In headless mode
  drydock runs until it is killed.
- The start line prints the bound addresses, so `--listen 127.0.0.1:0` and
  `--control 127.0.0.1:0` (free ports) work; the headless tests use that.
- Tested end to end: the tests start the binary headless, draw over PF and
  check the pixels in the screenshots, on demand and by interval.

## 5. Simulated contention

Status: done

Goal: the fog. Internal noise writers draw on the canvas alongside the
clients, without going through TCP.

- Density is configurable per area, so that the canvas has heavily and lightly
  contested areas, as a real PF display does.
- At least random pixels; other patterns (moving shapes, images) as needed.
- Reproducible with a seed.

Built: module `fog`, with the external crate `rand`.

- `--fog DENSITY` fogs the whole canvas, `--fog X,Y,WIDTH,HEIGHT,DENSITY` an
  area; repeatable, overlapping densities add up. DENSITY is how often each
  pixel is overwritten per second on average, so it does not depend on the
  size of the area. Areas must lie inside the canvas. No fog without the
  option.
- One thread per area draws random pixels in random colours straight onto the
  canvas, every 5 ms what is due at its rate. A thread that falls behind
  catches up on at most 100 ms, so it builds no backlog.
- `--seed` fixes the sequence of pixels and colours (`Xoshiro256PlusPlus`, a
  fixed algorithm, seeded with seed + area index). Default is a random seed,
  printed at start. When the pixels land is not reproducible; that depends on
  timing, as do the clients drawing in between.
- Moving shapes and images as fog patterns are left out until needed.
- Measured in a release build: a fog thread drawing 7.2 Mpx/s takes about 8 %
  of one core, so one area can reach roughly 90 Mpx/s.
- Random colours saturate quickly: an area at density 3 and one at density 20
  look the same in a screenshot. Density shows in how fast a drawn sprite is
  eroded, not in how the fog looks.
- Later (2026-12-08): random colours tired the eyes in long sessions. A
  fogged pixel now takes the colour of a dim two-dimensional gradient over
  the whole canvas (red across, green down, blue against both) through
  which two slow waves roll (`fog::shade`). Which pixels are hit stays
  random, and so does the erosion of sprites.

## 6. Statistics

Status: done

Goal: numbers for tuning sailors. Accepted pixels per second, in total and per
connection, shown alongside the canvas or logged periodically.

Built: module `stats`, no new external crates.

- Per connection: pixels written inside the canvas, writes outside it, reads,
  invalid lines and overlong lines. Totals cover open and closed connections;
  per fog area the pixels drawn.
- Counting stays off the hot path: a connection counts in local variables and
  publishes its running totals once per read from the socket; a fog thread
  once per tick. Throughput measured as before (14 Mpx/s on one connection,
  53 Mpx/s on eight).
- A sampler turns totals into rates once per second, so rates are averages
  over the last second.
- `STATS` on the control connection answers with one line for the total, one
  per open connection and one per fog area, as `key=value` pairs, then `END`.
- The window title shows a summary (Mpx/s, open connections, invalid and
  overlong lines), refreshed every second.
- `--stats-interval <seconds>` prints the summary to stdout; off by default.

## Decided

- Name `drydock`, binary crate in `crates/drydock`.
- **Native window** with `minifb`: a simple window for a `u32` pixel buffer,
  few dependencies, X11 and Wayland. A web page is out: too clunky and too
  slow. If `minifb` ever falls short, `softbuffer` + `winit` or `pixels` +
  `winit` can replace it behind the same boundary.
- **Screenshots as PNG** with the `png` crate: agents can open PNG files
  directly; `image` would be far more than needed.
- Screenshots on demand through a **control connection** on its own port, not
  through PF commands.

## Open questions

Left open when the plan was completed; to be settled in later work.

- Which PF extensions the target display supports (alpha, `OFFSET`, binary
  protocol). The development display supports what the target does, no more.
- Whether the development display also measures how much of a client's output
  survives the noise, for tuning pixel order and points of interest.
