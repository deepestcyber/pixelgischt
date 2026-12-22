# Changelog

What changed in each release of pixelgischt, for those who run it, play
it or write games for it. The form follows
[Keep a Changelog](https://keepachangelog.com/en/1.1.0/); versions follow
[Semantic Versioning](https://semver.org/) as
[ADR 38](docs/adr/0038-releases-versions-binaries-changelog-and-nixos.md)
says. [docs/AGENTS.md](docs/AGENTS.md) says when a change gets its line.

## [Unreleased]

The first release. pixelgischt plays games on a contested Pixelflut
display, where the other clients' pixels are the fog the game is played
in.

### Added

- captain: runs the game and spreads its sprites over the sailors; keeps
  the crew's numbers and takes soundings of how much of the display the
  crew holds.
- sailors: draw their share of the sprites on the display over a wired
  LAN, find their captain through harbour and log in over TLS, pinning
  its key.
- harbour: admins remove an installation, with its displays, its
  captain's key and its statistics, by typing its name.
- Captains and sailors use `https://pg.deepcyber.de` unless told
  otherwise: `sailor --name NAME` follows the installation its admins
  chose as the default, `--harbour URL` without a path that harbour's
  default; `captain --no-harbour`, or `--display`, `--game` or
  `--figurehead`, runs a captain without harbour.
- helm: runs one game, written in Luau, in a sandbox with limits on time
  and memory; each game says in its manifest what it is, how many it
  seats, its settings, its controller and its tick rate.
- Phones as controllers over WebRTC, through harbour and the captain's
  gangway: lobbies, settings chosen in the lobby, waiting for a seat,
  the state of play and the crew's numbers. A game its last player
  leaves ends at once, and the next game may be opened right away.
- harbour: serves the phones' web app, the installations' public pages
  and statistics, and the office where admins keep installations,
  displays and the games on offer, which the captain loads from GitHub;
  admins give each captain's key a name, to tell them apart, and hide
  displays from the front page, which still work as any other. The
  office lists the games in compact rows that open for the rest; admins
  change a game's reference in place and set the order the phones list
  the games in. Admins choose a default installation, which sailors
  that name none follow.
- Games: Tracer, Pixel Pirates and Irrpixel. Pixel Pirates comes in
  three sizes, with edges that wrap around or walls, ramming and crates
  with power-ups, all chosen in the lobby.
- Players bring their own games from GitHub on the phone, where an
  admin allows it for the installation; admins block owners or single
  repositories in the office. Every game from GitHub shows where it
  comes from, on the phones and on harbour's public page.
- The captain keeps the games it loads from GitHub within
  `--cache-limit` MiB, 1024 by default (`cacheLimit` in the NixOS
  module): past it, the games used longest ago go, never those on offer,
  in a lobby or played.
- A game's manifest may give its version and name a changelog; the
  phones show the version and, behind "What's new", the changelog, and
  harbour's office shows the version. The shipped games have both.
- Games read the crew's numbers with `pg.crew()`: the pixels their
  scene asks for, the pixels a second the crew sends, how many sailors
  there are and the reach of the last sounding, so they can fit what
  they draw to the crew.
- Games drop sprites: `s:expire(seconds, "drop")`, `s:animate(fps,
  "drop")` and `pg.stamp{ ... }` leave a sprite on the display, drawn
  once and never wiped, until the fog or another sprite takes it.
- harbour: dev routes, through which game authors play their games in
  development from their phones, with no account; off until an admin
  allows them in the office, for the whole harbour.
- captain: dev mode, `--dev URL`, for writing games with phones: it
  opens a dev route on that harbour and says where the phones play, reads
  a game's directory anew each time a lobby opens, and lets a player
  restart the game running from its files (`restart PLAYER` on the input
  port). While no phone is connected, the dev route's QR code shows in
  the middle of the display.
- The phones' page on a dev route says that the game is in development,
  and has a Restart button, on the controller and beside it, that plays
  the game anew from its files.
- shipyard: one command for writing games with phones, `shipyard
  GAME_DIR...`: starts drydock with fog, the captain in dev mode and
  sailors, prints a QR code for the phones and stops them all on Ctrl+C.
- Sailors sail in gangs: `sailor --gang NAME`, or `gang` in the NixOS
  module, adds a sailor's pixels to its gang as well as to its name;
  anyone naming a gang sails in it.
- The displays show their join codes: while nothing is played, the
  figurehead draws the QR code that leads a phone to its display, from
  a generator whose template an admin sets for the installation in the
  office (WYLTKM, for one), or a plain code without one; the captain
  keeps the last image across restarts. With several displays, each
  shows its code in turn, every 60 seconds unless the admin sets
  another time.
- Games: the figurehead gets its display's join code as `pg.join` and
  the image `join`; Tracer draws it, wandering, with the display's name
  under the plain code. A manifest may not name an image `join`.
- harbour keeps the statistics over time: each sailor's pixels by the
  minute, per display, name and gang, the scene the games asked for,
  every sounding of a display with the pixels the crew sent a second and
  the sailors logged in, and each game played, where, when, how long,
  with how many players and how it ended. Nothing counts twice when the
  captain or harbour start again. The office lists each start of an
  installation's captain with its version.
- harbour's statistics page shows, beside the sailors logged in now, the
  last hour, the day or an expedition: charts of the pixels a second,
  the sailors active and the reach beside the scene, the highscores of
  sailors and gangs for the last hour, today, each expedition and all
  time, and the games played today. The same comes as JSON at
  `/api/stats/history`, and the minutes as CSV at
  `/api/stats/minutes.csv`.
- In the office, admins set an installation's expeditions, stretches of
  time with a highscore of their own, and strike sailor names or gangs
  from the highscore, and lift them again. harbour shows and takes
  times as ISO dates and 24 hours, in UTC, whatever the browser's
  language.
- drydock, a simulated contested display for development, and spyglass,
  which shows what sailors and captain say to each other.
- A Nix flake with a package of each binary and harbour's NixOS module, whose Caddy host reads
  request bodies whole before harbour sees them.
- A NixOS module for the captain, which keeps its key in its state
  directory; `pixelgischt-captain key` prints it for harbour's office.
- A NixOS module for sailors: any number on one machine, each a service
  with its name.
- Archives for Linux on x86_64 and aarch64 with static binaries, the
  games and a README on trying it out on one machine and on keeping a
  sailor running.
- Sailors keep going once started: they survive a panic of their own,
  a captain restarted or updated, a harbour gone for hours and a
  terminal closed under them, and the NixOS modules restart sailors and
  captain after any end. A captain speaks the protocol versions of
  older sailors, and harbour shows each sailor's software and protocol
  version, and the sailors refused for theirs.
