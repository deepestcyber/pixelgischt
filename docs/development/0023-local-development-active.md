# Local development

Status: active

One command starts a game in development on the author's own machine,
Linux, macOS or Windows, and prints a URL and a QR code to play it from a
phone in the same network, over a dev route on our harbour
([ADR 42](../adr/0042-local-development-through-a-dev-route-on-harbour.md)).

Background: `docs/games/interface.md` ("Running a game"),
`docs/protocol.md` (harbour's routes, gangway and phones),
`docs/harbour.md`, ADRs 18, 28, 31, 32, 38; `crates/harbour` (routes,
office, `web/index.html`), `crates/gangway/src/dock.rs`,
`crates/captain/src/main.rs` and `config.rs`, `crates/drydock`,
`crates/sailor`, `flake.nix`, the release workflow and `tools/release/`.

Status values: `open`, `in progress`, `done`.

| # | Part | Status |
| --- | --- | --- |
| 1 | ADR 42 accepted | done |
| 2 | Dev routes in harbour, allowed in the office | done |
| 3 | The captain's dev mode | done |
| 4 | shipyard, the launcher, with a QR code | done |
| 5 | The page on a dev route: notice and restart button | done |
| 6 | The QR code on the display while no phone is there | done |
| 7 | Running on macOS and Windows | open |
| 8 | Releases for macOS and Windows | open |
| 9 | Docs, changelog, a check with real phones | open |

## 1. ADR 42 accepted

Status: done

Goal: the user accepts ADR 42, or it is changed until they do.

Done: accepted on 2026-12-18 as written; the launcher's name stays
`shipyard`.

## 2. Dev routes in harbour, allowed in the office

Status: done

Goal: harbour opens, serves and closes dev routes, while an admin allows
them.

- Office: a switch "Dev routes" for the whole harbour, off by default,
  kept in the database; switching it off closes the routes open.
- `POST /api/dev`: opens a route, 403 while not allowed, 429 over the
  limits; answers with the token for the phones and a secret for the
  captain. In memory only.
- `GET /dev/TOKEN`: the phones' page, as `/d/DISPLAY`, told that it is
  on a dev route. Offers to `/api/offer/dev/TOKEN` (or similar), the
  captain's long poll and answers with its secret, as `/api/dock` and
  `/api/answer` do for installations.
- Gone a minute after the captain's last poll; limits: routes per
  address and in all, waiting offers and offers a minute per route,
  sizes as for displays.
- Tests: allowed and not, opening, serving, offer and answer through,
  the secret checked, the lifetime, each limit, switching off closes.
  `protocol.md` and `harbour.md` say it.

Done in `crates/harbour/src/dev.rs`. The switch is a row of a new table
`options` (migration 9), on the office's front page. The routes are
`POST /api/dev`, `GET /dev/TOKEN`, `GET /api/dev/TOKEN` (the page's
description of the route), `POST /api/dev/TOKEN/offer`,
`GET /api/dev/TOKEN/dock`, `POST /api/dev/TOKEN/answer/ID` and
`DELETE /api/dev/TOKEN`, the last three with the secret as bearer. Limits
(in `Limits`): 64 routes, 4 per address, 8 offers waiting and 60 offers a
minute per route, besides the 128 a minute per address of the displays;
`Timing::dev_idle` is the minute. The page posts to the route and asks
the route for its description when its path starts with `/dev/`, and asks
for no operator ticket there; its notice and restart button are part 5.

## 3. The captain's dev mode

Status: done

Goal: a captain runs local games with phones through a dev route.

- `--dev HARBOUR_URL` (name to be settled): opens a route there, keeps
  polling it, takes `--game`, `--figurehead` and `--display` as without
  harbour, sailors over the loopback address without TLS, phones'
  address from `--announce-phones` or found.
- A game's directory read anew each time a lobby opens (check what is
  read only at start today: name, players, settings) and when the
  restart comes from the page.
- The restart: a request from a phone on a dev route ends the game
  running and starts it anew from its files, with the same players and
  settings.
- Tests: the dev route opened and polled against a test harbour, local
  games offered, a changed game seen at the next lobby and at a restart,
  the restart refused outside dev mode.

Done. The option is `--dev URL`; it takes `--announce-phones` as with
harbour, and none of what only an installation's captain has. gangway's
`Dock::dev` opens the route when first needed and anew when harbour lost
it, and tells the captain each page's URL, which it prints as
`captain: phones play at URL` for shipyard to read (part 4); the offers
come at the captain's first display. The captain closes the route on
Ctrl+C. Games from directories are read by `captain::local`; the bridge's
`reread` reads them anew before each `Open` and `Restart`, and keeps them
as read before when they no longer read. `Request::Restart` comes last,
so the requests before keep their numbers on the wire; `restart PLAYER`
on the input port too. A restart starts the game running or over anew,
or the figurehead while nothing is played; any player may, as on a dev
route the phones are the author's. A game offered anew with other
settings than those chosen restarts at their defaults, as a lobby does.
The Luau files were read at every start already; the manifest's name,
players, settings and description now are, in dev mode.

## 4. shipyard, the launcher, with a QR code

Status: done

Goal: one command starts everything.

- New binary `shipyard GAME_DIR...` with options for the harbour
  (ours by default), the fog, the display's size and the number of
  sailors (2).
- Starts drydock (window, or headless), the captain in dev mode and the
  sailors as child processes from beside its own executable, waits for
  each to be up, finds the LAN address, prints the URL and a QR code
  (`qrcodegen`, approved), passes the children's output through with a
  prefix, and stops them all on Ctrl+C or when one ends.
- Tests: the QR code, the LAN address, the arguments each child gets,
  stopping; a run against a test harbour.

Done in `crates/shipyard`. Options: `--harbour` (ours by default),
`--fog` (density 1 by default) or `--clear`, `--width`, `--height`,
`--headless`, `--sailors` (2), `--figurehead` (the first game by
default), `--announce-phones`, `--port` (the first of drydock's,
control's, the captain's sailors' and input's ports, 1337 by default, as
without shipyard) and `--bin`. It waits for drydock's Pixelflut port and
for the captain's line that it takes sailors (knocking at that port
would be a sailor that does not log in). The LAN address for the phones
is the captain's to find (part 3); shipyard prints the page it says, with
a QR code dark on white whatever the terminal's colours, each time it
opens a route. Ctrl+C reaches the children in the terminal too; shipyard
gives them 3 s, then kills them, as it does at once when one ends. In
the Nix packages, shipyard is wrapped with `--bin` pointing at captain,
sailor and drydock, which are not beside it there; the release archive
has it too. The run test needs the workspace built, as `cargo test`
does.

## 5. The page on a dev route: notice and restart button

Status: done

Goal: the phone shows that it plays a game in development and can
restart it.

- `web/index.html`: on `/dev/TOKEN`, a notice and a "Restart" button
  while a game runs; the request goes over gangway to the captain.
- Tests where the page has them; a check in a browser.

Done. On a dev route the page shows a notice where a display's title
stands, and no display heading; "Restart the game" while a game runs or
is over, "Restart the figurehead" otherwise, beside the controller, and
"Restart" in the corner on the controller, between "How to play" and
"Leave". Checked with headless Chromium over the DevTools protocol
against a local harbour and shipyard: lobby, start and restart reached
the captain, which started the game anew. The shipyard run test now
stops shipyard with Ctrl+C when it fails, as a kill left its children
running.

## 6. The QR code on the display while no phone is there

Status: done

Goal: a developer reaches the game by pointing the phone at the display.

- The captain in dev mode knows the page of its dev route. While no
  phone is connected, it has its sailors draw the page's QR code in the
  middle of the display, over the figurehead, dark on light with its
  quiet zone, each module a square of several pixels, so that a phone
  reads it off the screen; as soon as a phone is connected it goes, and
  comes back when the last one is gone. A new route, a new code.
- Drawn as sprites like any other, so the sailors keep it against the
  fog; the figurehead's sprites stay below it, the game's never meet it.
- Only in dev mode; the scale fits the display's size.
- Tests: the code's image from the page, its place and scale, shown
  while no phone is there and gone with the first, a new code for a new
  route, none outside dev mode.

Done in `captain::signal`: an image and a sprite with the id `u32::MAX`,
which no game reaches, on layer `u16::MAX`; each module a square of
whole pixels, the code with its quiet zone at most half the display's
shorter side, none on a display too small for it. The bridge keeps it in
the loops of the figurehead, a game and a hold, not in a sounding, which
would read it as fog; after a clear it is drawn anew. The phones are
those gangway holds, now counted on its board, which `gangway::start`
hands back. Seen on drydock with fog: it holds against the fog, goes
with a phone, and comes back once gangway notices the phone gone, which
for a page closed without leaving took some 20 s.

## 7. Running on macOS and Windows

Status: in progress

Goal: shipyard, drydock, captain, helm, sailor and spyglass build and
run there.

- The captain's key: `crates/captain/src/key.rs` sets Unix file modes;
  a way for the others.
- drydock's window: `minifb` is limited to X11; the backend of each
  platform there.
- The C parts: Luau (mlua), AWS-LC (rustls, the WebRTC stack): their
  compilers on each platform.
- Paths, the helm beside the captain's executable (`.exe`), signals and
  Ctrl+C, the cache directory.
- CI: build and test on macOS and Windows runners, as noted below.

Done so far (2026-12-19):

- The key's file modes only on Unix; on Windows the place keeps others
  out. harbour's scratch directory likewise, so harbour builds there for
  the tests of the ported crates.
- The default places by system (`crates/captain/src/places.rs`): on
  macOS `~/Library/Application Support/pixelgischt` for the key and
  `~/Library/Caches/pixelgischt/games` for the cache, on Windows
  `%LOCALAPPDATA%\pixelgischt` for both; Linux as before.
- The helm beside the captain with the system's suffix (`helm.exe`).
- minifb needs nothing: its `x11` feature counts only on Linux, macOS
  and Windows take their own backends.
- Checked from Linux with `cargo-zigbuild clippy`: Windows
  (`x86_64-pc-windows-gnu`) builds without warnings, the tests not, as
  socket2 0.6.6 does not build for `windows-gnu` (it takes that target
  for Linux's `gnu`); the runners use `msvc`. macOS builds all but
  drydock, whose window needs Apple's SDK, which zig lacks.
- CI jobs for both in `.github/workflows/ci.yml`.
- On Windows shipyard puts itself in a job object that ends its children
  when it ends, also when killed or crashed (crate `win32job`, approved
  on 2026-12-19); Windows does not do that by itself.
  `crates/shipyard/tests/run.rs` runs there too: as a test cannot send
  Ctrl+C there without `unsafe`, it kills shipyard and checks that
  drydock went with it. The stop by Ctrl+C is the same code on all
  systems and tested on Unix.

- First runs on the runners: Windows tells a peer that closed with data
  unread as a reset or an abort where Linux reads the end, so between
  frames these count as the end of a connection now. The slow runners
  showed tests that slept a fixed time and then checked; those wait for
  what they check now, or have time windows far wider than a busy
  machine's delays, so a busy runner no longer fails the build. Checked
  three times under full load. Full load also showed shipyard telling a
  child's end before its last lines on standard error, which could be
  lost; its end waits for both outputs now.

Left: green runs on both runners; a check by hand on a Mac and a
Windows machine.

Note on the C parts, looked into on 2026-12-19 (versions of then):

- AWS-LC stays in the captain and gangway whatever we change: str0m-rust-crypto 0.7
  turns on dimpl 0.9's feature `rcgen`, which pulls in `aws-lc-rs`, only
  to make the DTLS certificate; dimpl's DTLS itself runs on RustCrypto.
  A way out needs str0m or dimpl to make that certificate without
  AWS-LC, or a fork.
- Keeping AWS-LC is easy: aws-lc-sys 0.47 builds with `cc`, without
  cmake, for `*-apple-darwin` and `*-pc-windows-msvc`; on Windows x86_64
  it needs NASM unless aws-lc-rs's feature `prebuilt-nasm` (or
  `AWS_LC_SYS_PREBUILT_NASM=1`) takes the objects it ships. aarch64
  Windows needs clang-cl. macOS needs the Xcode command line tools,
  which Rust needs as the linker anyway.
- Our own uses could move to pure Rust with little work: the captain's
  key and harbour's HMAC to `ed25519-dalek`, `hmac` + `sha2` and
  `getrandom`; `rcgen` without default features and a small `SigningKey`
  over `ed25519-dalek`; ureq with `rustls-no-provider`. The provider of
  rustls is the hard part: `rustls-rustcrypto` is a pre-release, not
  audited and marked as not for production; `rustls-graviola` is very
  new and runs only on x86_64 with AVX2/ADX/BMI2 and on aarch64. With
  both done, sailor and spyglass would be free of C.
- Luau: no pure-Rust Luau is usable (the ones there call themselves
  experimental, none has mlua's sandbox and limits). mlua builds and
  tests `luau,vendored` on macOS and Windows in its own CI; a C++
  compiler, MSVC or Xcode's clang, is the price. Keep it.
- minifb compiles Objective-C on macOS and C on Linux, nothing on
  Windows; `winit` with `softbuffer` would be the pure-Rust way, medium
  work. SQLite is harbour's only, on Linux.

Note on building and testing there, looked into on 2026-12-19 (not tried
on either yet):

- Windows does not build today: `crates/captain/src/key.rs` uses
  `std::os::unix` (the key's file modes) without a `cfg`, and so does
  `scratch()` in `crates/harbour/src/games.rs` (a directory of mode
  0700). harbour is not ported, but gangway, the captain and shipyard
  have it as a dev-dependency, so their tests need it to build there.
- Tests only for Unix: the cache's test of a file that cannot be removed
  (`loader/trim.rs`), the child processes of shipyard (`fleet.rs`) and
  all of `crates/shipyard/tests/run.rs`, which ends the run with `kill`;
  that one, shipyard from end to end, needs a way for Windows.
- What only the target shows is where the code meets the system: the
  build itself, starting and stopping processes (the helm as `.exe`
  beside the captain, shipyard's children), sockets (Windows tells a
  timeout as `TimedOut`, which the code takes beside `WouldBlock`), files
  (Windows removes no file that is open, paths, the key's directory, the
  default cache) and coarse timers (some 15 ms), which would make tests
  with ticks of 10 ms flaky without the code being wrong.
- So the CI: on Windows, build and clippy for the target and only the
  tests that use real processes, sockets and files
  (`drydock/tests/headless.rs`, `sailor/tests/staying.rs`,
  `captain/tests/crew.rs`, `captain/tests/dev.rs`,
  `shipyard/tests/run.rs`); the logic's tests add nothing there. On
  macOS, a Unix, the whole suite, cut down to the same few if timing
  makes it flaky. The NixOS modules' VM tests stay on Linux. GitHub's
  standard runners for macOS (Apple Silicon) and Windows cost a public
  repository nothing; the jobs run without Nix, with the toolchain set
  another way (e.g. `rust-toolchain.toml`).

## 8. Releases for macOS and Windows

Status: open

Goal: the release has an archive for each.

- The release workflow builds macOS (aarch64 only: Intel Macs are not
  supported, decided on 2026-12-19) and Windows (x86_64) on their
  runners, with the games, the changelog and a
  README for unsigned binaries; `tools/release/` and `release.md`
  follow.
- Tests of the release tools where they change.

## 9. Docs, changelog, a check with real phones

Status: open

Goal: game authors find and use it.

- `docs/games/interface.md` ("Running a game") starts with shipyard;
  the README of the archives too.
- `CHANGELOG.md` lines in the parts that bring something noticeable.
- A check with an iPhone and an Android phone: tilt, lobby, restart,
  on Linux and, where at hand, macOS and Windows.
