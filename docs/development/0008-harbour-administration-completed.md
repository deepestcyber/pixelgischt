# harbour administration

Status: completed

harbour becomes the installation's administration
([ADR 28](../adr/0028-harbour-as-the-administration.md)): a database,
admins with accounts, installations made there and known by their
captain's key, admins as the operators. Sailors find their captain through it and talk to it over
TLS ([ADR 29](../adr/0029-sailors-find-the-captain-through-harbour.md)),
and the games on offer are kept there
([ADR 30](../adr/0030-games-on-offer-kept-in-harbour.md)). gangway moves
into the captain, which harbour knows by its key in place of the token
([ADR 31](../adr/0031-gangway-in-the-captain-known-to-harbour-by-its-key.md)),
and the rest of the installation's settings move to harbour: displays,
statistics, the figurehead
([ADR 32](../adr/0032-the-installations-settings-kept-in-harbour.md)).
Background:
[ADR 18](../adr/0018-controllers-over-webrtc-through-harbour-and-gangway.md)
(harbour and gangway), [ADR 24](../adr/0024-player-names-and-the-operators-token.md)
(the operator's token, which goes),
[ADR 14](../adr/0014-games-loaded-from-github-by-anyone.md) (games from
GitHub), the [protocol](../protocol.md).

There are no installations to keep yet: a part may change harbour's
schema, its API and the captain's options without a way over from the
old ones.

Status values: `open`, `in progress`, `done`.

| # | Part | Status |
| --- | --- | --- |
| 1 | Database: SQLite, schema and its migrations | done |
| 2 | Installations: tokens from the database, display names unique | done |
| 3 | Admins: accounts, login, sessions, the admin pages | done |
| 4 | Admins as operators: tickets in place of the operator's token | done |
| 5 | gangway in the captain, the phones bounded | done |
| 6 | The captain's key: registered in harbour, login by challenge | done |
| 7 | Displays in harbour: entered by admins, fetched by the captain | done |
| 8 | Statistics in harbour: taken out into plan 0024 | done |
| 8b | The tick rate in the game | done |
| 9 | Sailors find the captain: addresses, pinned key, TLS, IPv6 | done |
| 10a | Games on offer: the GitHub loader | done |
| 10b | Games on offer: entries in harbour | done |
| 10c | Games on offer: the captain offers them, the figurehead | done |

## 1. Database

Status: done

Goal: harbour keeps its state in SQLite and brings the schema up to date
itself.

- `database = "PATH"` in harbour's configuration; the NixOS module gives
  it a state directory.
- The schema in numbered migrations, applied in order at start, each once;
  the version in the database. A database newer than harbour is refused.
- Tables for installations and displays first; admins and games come with
  their parts.

Built:

- `harbour::db::Database`: rusqlite with its bundled SQLite (the Nix
  package links nixpkgs' SQLite instead, as nixpkgs wants), foreign keys
  on; `MIGRATIONS` counted in `user_version`, each in a transaction, a
  failing one leaving the version where it was; a database newer than
  harbour refused.
- `database` in harbour's configuration, required. The NixOS module puts
  it in its state directory, `/var/lib/pixelgischt-harbour/harbour.sqlite`;
  its VM test checks the file is there. The VM test needs KVM; it first
  ran on 2026-12-11, after part 9, and passed (see part 9).

## 2. Installations

Status: done

Goal: gangway docks with its installation's token from the database; the
token in the configuration goes.

- An installation: a name, its token's hash, its displays. One for now; the
  requests carry the installation by its token, ready for several.
- On the first start with an empty database, the token of the
  configuration becomes the token of a first installation, so a running
  gangway keeps docking. Afterwards the configuration's token is ignored,
  with a warning.
- `harbour installation add NAME` and `harbour installation token NAME` on
  the command line, until the admin pages can do it; the token is printed
  once.
- Display names unique across installations: a gangway naming a display
  another installation has is refused for that name.

Built:

- `harbour::installations`: tokens of 64 hex digits from 32 random bytes,
  kept as their SHA-256 (`sha2`); `add`, `renew`, `by_token`, `list`,
  `adopt` (the configuration's token becomes installation `main` while
  there is none), `displays`, `name_displays` (all or nothing).
- The requests of gangway carry their installation by its token. Each
  installation has its own offers, docks and statistics; an answer counts
  only from the installation the offer went to. A dock naming a display of
  another installation gets 409. The displays named are kept in the
  database and known again after a restart. Before any display is named, a
  phone's offer goes to the only installation there is.
- `/stats` and `/api/stats` show the statistics posted last, of any
  installation, while there is one.
- `harbour --config FILE installation add NAME | token NAME | list`.
- The token in the configuration is optional; the NixOS module's
  `tokenFile` too. A server updated with a `tokenFile` set keeps its
  gangway docking: the token becomes installation `main`.

## 3. Admins

Status: done

Goal: admins log in to harbour and manage installations there.

- `harbour admin add NAME` (password from standard input); passwords as
  Argon2id hashes.
- Login and logout, a session cookie (`HttpOnly`, `Secure`,
  `SameSite=Strict`) ending after some days; failed logins limited per
  name and per address.
- Pages: installations (make one, make a new token, shown once), admins
  (make one, remove one, change one's own password).

Built:

- `harbour::admins`: names as display names, passwords of 12 to 256
  characters as Argon2id PHC strings (`argon2`, its defaults); a wrong name
  costs as long as a wrong password. Sessions of a week, their tokens kept
  as SHA-256; a new password ends every session of the admin, removing one
  ends theirs; the last admin stays. Migration 2 adds `admins` and
  `sessions`.
- `harbour::office`: the pages under `/admin`, plain forms without script.
  Login sets `harbour_session` (`Path=/admin; HttpOnly; Secure;
  SameSite=Strict`); `SameSite=Strict` is what keeps other sites from
  posting the forms. Failed logins block only their sender (an IPv4
  address, or an IPv6 /64): 5 for one name or 20 for any in 15 minutes.
  Someone who knows an admin's name cannot lock the admin out that way.
  At most 4 logins are checked at once (each an Argon2 hash); more get
  503. The overview lists installations with
  their displays (new token, new installation, the token shown once on its
  own page), admins (add, remove) and changes one's own password.
- `harbour admin add NAME | password NAME | list`, the password as the
  first line of standard input. `token_file` is read only when harbour
  serves, so the commands run outside the service.
- NixOS module: the command `pixelgischt-harbour`, run as root, runs
  harbour's commands through `systemd-run` as the service's dynamic user
  on its state directory. The VM test uses it for installations, keys and
  admins (passed on 2026-12-11).
- `Secure` means a browser keeps the cookie only over HTTPS, or on
  localhost: the office is not usable over plain HTTP in the LAN.
- In dev builds, `argon2` and `blake2` are optimised, else each hash takes
  seconds in tests.

## 4. Admins as operators

Status: done

Goal: a logged-in admin ends or changes the game from the phone; the
operator's token goes.

- The page asks harbour, with the admin's session, for a short-lived
  operator ticket for its installation, and sends it over the data channel
  in place of the token.
- gangway has harbour check the ticket before the captain acts on it.
- The captain's operator's token, `#operator=` in the URL and
  `CAPTAIN_OPERATOR_TOKEN` go.

Built:

- `harbour::tickets`: tickets of 64 hex digits, kept in memory only, each
  for one installation and admin, counting once within a minute; at most
  1024 open.
- harbour: `GET /admin/me` (whether a session is there),
  `POST /admin/ticket?display=NAME` (a ticket for the display's
  installation, with the session cookie), `POST /api/operator` (gangway
  redeems a ticket with its installation's token; a ticket of another
  installation is used up all the same).
- gangway: the phone sends `{"end":"TICKET"}`; `Dock::operator` has
  harbour redeem it, and only then `End` goes to the captain, logged with
  the admin's name. `{"request":"end"}` from a phone is dropped.
- `Request::End` carries nothing: the captain trusts gangway, as with every
  request. `CAPTAIN_OPERATOR_TOKEN`, the captain's check and `#operator=`
  are gone; the dev port takes `end PLAYER`.
- The page asks `/admin/me` once it loads and shows "End (operator)" to an
  admin in a lobby or a running game; each press fetches a new ticket.
- Tried in headless Chromium with harbour, gangway, captain and drydock:
  logged in, a lobby opened, ended by the button; without a login no
  button and 403 from `/admin/me`.

## 5. gangway in the captain

Status: done

Goal: the captain holds the phones itself; port 1342 and the `gangway`
binary go, and no phone can stop the game.

- The captain starts gangway's dock and phone threads and talks to them
  over channels in the process: hails, boards, the phones' state and the
  statistics, as over the TCP connection today. The installation's token
  goes to the captain (environment or file, as gangway's today) until
  part 6.
- Bounds, each with a test: at most 64 phones (further offers get no
  answer), a size limit per message and a rate limit per phone (a phone
  over either is dropped), bounded channels towards the game loop (input
  dropped when full), a panic in a phone's thread ends only that phone,
  no lock held across a call into str0m.
- `captain::gangway` (the TCP side), the `gangway` binary, `--gangway`
  and the postcard frames between them go; the operator ticket is
  redeemed from the captain.
- Docs: protocol, interface, the NixOS module and the README lose the
  separate gangway; gangway's `--ip` becomes the captain's.

Built:

- `gangway` is a library only: `gangway::Hail` (input, aboard, request)
  and `gangway::Deck`, a function the phones hand their hails to. The
  `gangway` binary, `gangway::captain`, `gangway::config`,
  `pixelgischt::gangway` (the frames `Hail` and `Signal`) and the TCP side
  `captain::gangway::listen` are gone, and with them port 1342 and
  `--gangway`.
- `captain::gangway`: the bridge's `Notice` stays; `mirror` posts it on
  gangway's `Board`; `deck` hands hails to the bridge on a channel of
  `CALLS` (4096), shared with the input port: input that finds it full is
  dropped, `Aboard` and `Request` wait for room; `start` runs the mirror,
  the statistics for harbour and the dock.
- The captain: `--harbour URL` with `--announce-phones IP` (each needs the
  other) and the installation's token in `CAPTAIN_TOKEN` until part 6;
  without them, players play through the input port only.
- Bounds: `MAX_PHONES` (64) held at once by `dock::Phones`, a count each
  phone's thread holds until it ends, a panic included; further offers get
  no answer. A message over `MAX_MESSAGE` (8 KiB) or more than `MAX_RATE`
  (500) messages a second lets the phone go, as falling `MAX_WAITING`
  behind did already. The board's locks are taken and given back within
  its own methods, never around a call into str0m, and they survive a
  panic elsewhere.
- Tests: the mirror, the deck with a full channel, the phones' count with
  a panicking thread, the rate window, a phone with too long a message and
  one that floods; the tracer and the statistics now run harbour and
  gangway without the captain's TCP side.
- Tried with harbour, drydock and the captain with `--harbour`: harbour
  learnt the displays from the captain, a headless Chromium came aboard
  and opened a lobby of Pixel Pirates; nothing listens on 1342.
- The NixOS module had no gangway; nothing to change there.

## 6. The captain's key

Status: done

Goal: the captain logs in to harbour with a signed challenge; the
installation's token goes.

- `aws-lc-rs` as a direct dependency of captain and harbour.
- The captain's key file: Ed25519 as PKCS#8, `--key PATH`,
  `$XDG_STATE_HOME/pixelgischt/captain.key` by default;
  made at first start with mode 0600 in a 0700 directory, written under
  another name and renamed; refusing a file others may read.
  `captain key` prints the public key.
- harbour: migration 3, a public key per installation in place of the
  token's hash, which goes with the token; the office and
  `harbour installation` register or replace it, which ends the old key's
  sessions. `POST /api/challenge` (32 random bytes, 60 s, once, kept in
  memory, bounded) and `POST /api/login` (public key and signature over
  context string, harbour's origin and the challenge) give a session
  bearer token kept in memory; every call that took the token takes the
  session.
- The captain logs in at start and again when harbour refuses the
  session.

Built: `pixelgischt::login` holds what both sides need: the signed message
(context `pixelgischt captain login 1` and a zero byte, the host's length
as two bytes and the host, the challenge) and keys written
`ed25519:HEX`. Three things differ from the plan:

- "harbour's origin" is its host as the captain's URL names it, lower-case
  without a default port, and harbour checks it against the `Host` header.
  Behind Caddy that is the public name, since Caddy passes `Host` on.
- A challenge is not kept in memory: it is 64 bytes, the milliseconds since
  harbour started, 24 random bytes and an HMAC-SHA256 over both with a key
  made at start. Only a used one is remembered, for its 60 s, so asking for
  challenges costs harbour nothing.
- Sessions are bounded twice: 1024 in all and 8 per installation, a new one
  ending its oldest, so a captain started again and again takes no room
  from others. A session remembers the key it logged in with, and counts
  only while the installation still has that key, so a key registered on
  the command line, by another process, ends the old sessions too.

The captain's key is in `captain::key`; `captain key` prints it, making it
first. gangway's `Dock` takes a `Signer`, logs in when it first needs to
and once more on a 403; its clones share the session. The captain logs in
at start and says so, or prints its key when harbour does not know it.
The NixOS module lost `tokenFile`; its VM test makes a key with openssl and
logs in with it (passed on 2026-12-11, see part 9).

## 7. Displays in harbour

Status: done

Goal: admins enter the displays in harbour; the captain gets them from
there and no longer from its options or file.

- harbour: migration for displays with their address per installation;
  the office adds, changes and removes them, checks `HOST:PORT` (IPv4,
  `[IPv6]` or a name; link-local refused) and the name's uniqueness, and
  warns before a rename that the display's QR code breaks.
- Each display also has a title, a short line such as `Foyer im 1. OG`
  (1 to 64 characters), and a description, plain text with line breaks
  (at most 1000, may be empty). Both are public: the list of displays at
  `/` and the phones' page show them.
- The dock no longer sends display names; harbour knows them. The answer
  to the long poll carries the list's version; `GET` of the list with
  the captain's session.
- The captain fetches the list after login and when the version changes;
  it resolves the host at each connection to the display (an IP needs no
  resolver), uses the first address that answers, and hands the sailors
  that address. A running game plays to its end on its display.
- `--display` stays for development without harbour; `displays` in the
  TOML file goes.

Built: `harbour::displays` with migration 4, which drops the names
gangways had named (they had no address); the office's display section
and page to change one; `/api/displays` for the captain and
`/api/display/NAME` for the phones' page. The shared checks and the list
type are in `pixelgischt::display` (`check_address`, `Listed`, `Listing`);
`survey` returns the address that answered, which the sailors get. The
captain's `bridge::Displays` holds the list, changeable while it runs.
Beyond the plan:

- The list's version is the first 16 bytes of the SHA-256 of the list, so
  it stays the same when harbour starts again. The dock sends the version
  it has (`/api/dock?displays=VERSION`) and harbour answers at once when it
  differs: a change between fetching the list and the next request would
  otherwise wait for the long poll's end. A change in the office also ends
  the waiting requests at once.
- The crew starts on the first display that answers, not only the first,
  and waits, saying why, while there is none. When its display is gone it
  moves to the first that answers; a renamed display counts as gone. An
  address that changes but resolves to the same address and size moves
  nothing. A failed move is tried again only with the next change.
- The dock fetches the list before its first request for offers.
- There is no `harbour display` command; displays are entered in the
  office. The statistics page still shows the display's name (part 8).

## 8. Statistics in harbour

Status: done

Goal: harbour keeps the sailors' totals.

Taken out on 2026-12-18 into a plan of its own,
[0024](0024-statistics-completed.md), as the statistics grew beyond a
part: pixels over time, groups of sailors, a highscore, the games
played. What follows is the part as it stood then.

- harbour: migration for the totals per installation and sailor name
  (pixels, bytes, first and last seen); `/api/stats` takes the captain's
  totals since its start with a run id and adds what grew since the last
  report of that run; tests for a repeated, a lost and a new run's
  report. The statistics page reads the totals from the database and
  shows the display's title, not its name (part 7).
- Wanted, put back for now (2026-12-09): the totals per sailor, per
  display and per hour. Sketch: the captain counts per sailor name and
  display, as each sailor draws on one display, and reports the totals
  since its start with the run id every few seconds; harbour adds what
  grew since the run's last report to the hour, in UTC, in which the
  report came, per installation, display name and sailor name. The run's
  last report is kept in the database, so that nothing counts twice after
  harbour starts again. The display is kept by name, so its numbers
  outlast its removal; a rename starts new rows. Open: what the page shows
  (a table of the last 24 hours per display, the totals, a CSV or JSON
  download of all hours?) and whether the hours are public like the page
  today or for admins only.
- The captain: a random run id at start; no totals file; `--stats` and
  `stats` in the TOML file go.

## 8b. The tick rate in the game

Status: done

Goal: each game says its tick rate; taken out of part 8 (2026-12-16), as
it does not hang on the statistics.

- The manifest's `tick_rate`, 1 to 60, 30 without it; the captain plays
  each game, the figurehead too, at its rate, and gangway turns the
  phones' state into input at that rate; `--tick-rate` goes. Docs:
  interface.
- Tests: a manifest with a rate, without one, and one out of bounds; the
  bridge plays a game at its rate and tells gangway; the option is gone.

Built: `tick_rate` in the manifest, checked to be 1 to `MAX_TICK_RATE`,
60; `Manifest::tick_rate` gives `TICK_RATE`, 30, when it is unsaid. The
bridge's `Pace::of_each_game` takes each game's rate, the figurehead's
too; `Pace::at` keeps a rate for all, for tests and measurements. The
rate goes with the game's controller through the notice to gangway's
board, at which the phones' state becomes input. `--tick-rate` is gone
from the captain. The game interface says it, and that a tick longer
than the time to the next makes ticks missed. Tests: the manifest with a
rate, without one and out of bounds; a game at 5 ticks a second ticks 3
to 7 times in a second and tells gangway 5; the board takes each game's
rate; the option is refused. The two tests of the bridge and the board
fail with the rate taken out.


## 9. Sailors find the captain

Status: done

Goal: a sailor is given harbour's URL, finds its captain and talks to it
over TLS, pinning the captain's key; IPv6 works everywhere.

- The captain makes a self-signed certificate from its key at each start
  (rcgen, aws-lc-rs) and serves the sailors over rustls.
- `--announce HOST:PORT` for sailors; without it, the address of the
  route to harbour (IPv6 first, then IPv4) with the port of `--listen`.
  `--announce-phones IP` for the phones' host candidate; without it, the
  host of `--announce`. Link-local refused. The captain checks its
  addresses and announces anew when they change.
- harbour answers `/api/crew/INSTALLATION` with the address and the
  SHA-256 of the registered key (SubjectPublicKeyInfo).
- `sailor --harbour URL`: asks, connects over TLS taking only a
  certificate whose key has that hash, asks again when the connection
  goes. `--captain` stays, with the hash given or plain when chosen
  explicitly.
- IPv6 tested end to end: `--listen [::]:1339`, a sailor over IPv6, a
  display at an IPv6 address, and str0m giving an IPv6 host candidate
  that a browser connects to.
- The dev input port stays plain; the captain warns when it listens on
  anything but loopback.

Built: `pixelgischt::link` (feature `link`, so harbour builds without
rustls): a `Link` over TLS 1.3 or plain, one `LinkReader` at a time and
any number of `LinkWriter`s; the TLS state sits behind a lock that is
never held while waiting for the network. The pin is the SHA-256 of the
key's SubjectPublicKeyInfo, written `sha256:HEX` (`pixelgischt::login`).
The captain's `Key::sailors` makes the certificate with rcgen. harbour:
`POST /api/crew` with the session, the address kept in memory; `GET
/api/crew/INSTALLATION` for anyone; a new key drops the old captain's
address. The captain's `position` module finds where it is every 10 s and
posts it at once when it changed and every minute, as harbour forgets it
when it starts again. gangway's dock takes the phones' address from a
function, so it follows; an offer before there is one goes unanswered.
`sailor::bearing` asks harbour. Beyond the plan:

- The captain takes TLS and plain sailors on one port and tells them apart
  by the first two bytes (`16 03` for TLS); it logs a plain one. With
  harbour it takes no plain sailor: harbour hands every sailor the pin, so
  it answers a plain Hello with `Refused`. A sailor given `--captain` needs
  `--pin` or `--plain`; the captain logs its pin at start, so it loads its
  key at every start, with harbour or without.
- TLS 1.3 only, no session tickets, no SNI; name and dates in the
  certificate do not count.
- `sailor --harbour` takes the installation's whole URL,
  `https://harbour.example.org/api/crew/hall`, as ADR 29 has it.
- The phones' address without `--announce-phones` is the host of the
  sailors' address, resolved if a name, IPv6 first, never link-local.
- `--listen` defaults to `[::]:1339` with harbour, which sends sailors
  from the LAN, and stays `127.0.0.1:1339` without. The captain warns when
  a `--listen` given does not take sailors where they are sent.
- IPv6 end to end was tried by hand: harbour at `[::1]:8899`, drydock at
  `[::]:1337` with the display entered at `[::1]:1337`, the captain with
  `--listen [::]:1339` finding `[::1]:1339`, a sailor through harbour over
  TLS, and a phone in headless Chromium served at `[::1]`. The tests cover
  the route to `[::1]`; the links are tested over IPv4.
- The office does not show the sailors' URL yet.
- The VM test asks `/api/crew/hall` for the pin, tells an address as the
  captain and finds it there. It first ran on 2026-12-11 and passed, with
  the whole test: the Nix package of harbour lacked AWS-LC since part 6
  (nixpkgs builds aws-lc-sys against the system's, `AWS_LC_SYS_USE_SYSTEM`),
  now in its `buildInputs`.
- The refusal of plain sailors with harbour is covered by unit tests only,
  not tried by hand.

## 10. Games on offer

Goal: admins enter games from GitHub in harbour; the captain offers them,
and one of them is the figurehead. Split in three parts on 2026-12-14,
with the user's consent, each with its own tests and commit.

### 10a. The GitHub loader

Status: done

- The loader of ADR 14: a reference `owner/repo[/path][@ref]`, the
  repository's archive for it in one request, the commit from the
  archive's pax header, limits on the download, the files and their
  sizes; kept by commit, so a commit kept is not loaded again.
- In `pixelgischt`, behind a feature `loader`, so that both harbour (to
  check an entry) and the captain (to play it) use it. The manifest moves
  from helm to `pixelgischt`, so harbour reads it without building Luau.
- New crates, approved by the user on 2026-12-14: `flate2` (gzip,
  `miniz_oxide`, no C) and `tar`.

Built:

- `pixelgischt::manifest`, moved from helm unchanged; helm, the captain
  and their tests use it from there. helm's tests got their own helpers
  for test games (`helm::testing`).
- `pixelgischt::loader` behind the feature `loader` (`flate2`, `tar`,
  `ureq` with rustls). `Reference::parse` reads
  `owner/repo[/path][@ref]`: an owner of letters, digits and `-`;
  repository and path parts of letters, digits, `.`, `_` and `-`, not `.`
  or `..`; a ref of such parts between `/`, none starting with `-`; at
  most 100 bytes each. Without a ref, `HEAD`, the default branch.
- `Loader::load` downloads `{site}/{owner}/{repo}/archive/{ref}.tar.gz`
  (at most 32 MiB, 60 s), reads the commit from the global pax header
  (`comment`), keeps the archive as
  `CACHE/archives/OWNER/REPO/COMMIT.tar.gz` and takes the game into
  `CACHE/games/OWNER/REPO/COMMIT/KEY`, `KEY` its path with `/` as `~` and
  `~` for the root, so that no game's directory holds another's. A
  reference by a commit kept takes no request; another game of a kept
  commit is taken from the kept archive. A branch or tag is downloaded
  again.
- Taken are the manifest, the game's Luau scripts (for `require`) and
  the images the manifest names, regular files only, below the game's
  directory: at most 512 files and 32 MiB, scripts at most 256 KiB and
  images 4 MiB each as the manifest's limits are. Unpacking stops at
  256 MiB. The manifest is checked before anything else is taken, and
  everything it names must come. A game is taken into a directory of its
  own and renamed into place, so a failed or concurrent load leaves no
  half game.
- Errors say why: no such repository or ref, other HTTP status, a failed
  download, too big, unpacking too big, no commit, no game, a manifest
  that does not load, a missing or too big file, too many files.
- Tests against a made-up GitHub (archives built in the test, with the
  pax header): the game and only its files, kept by commit, the root game,
  the default branch, every error, a download cut off, an archive that
  unpacks too big; reading references. Two tests against GitHub itself,
  ignored by default: GitHub's own example repository (its archive's
  commit read and kept, no game) passed; a game of this repository, not
  run yet.

### 10b. Entries in harbour

Status: done

- Entries in harbour, pinned or following; checked by their manifest with
  the loader; hidden or shown; one marked as the installation's
  figurehead. The office pages for them, and the list for the captain.

Built:

- Migration 5: a table `games` (reference as entered, unique; following
  or pinned; the commit loaded last; name and fewest and most players
  from the manifest; hidden; when checked) and a column `figurehead` on
  `installations`, set to none when its entry goes. At most 200 entries.
- `harbour::games`: `check` loads an entry with the loader into a
  directory of its own and removes it afterwards (harbour keeps no games;
  this settles harbour's half of the backlog's cache entry); an entry
  that follows may not name a commit. `listing` gives an installation's
  list as `pixelgischt::games::Games`: the shown entries, each to load by
  its commit when pinned or as entered when following, the figurehead,
  which may be hidden, and a version over both.
- `Settings::github`, where archives come from: `harbour::GITHUB`, or a
  stand-in in tests.
- The office: a page `/admin/games`, linked from the front page, with a
  card per entry (name, reference, short commit, players, pinned or
  following) and buttons to load it anew ("Move on to the newest" when
  pinned, "Check again" when following), hide or show it, and remove it
  after a tick; a form to enter one, pinned or following, that says why
  an entry is refused. The installation's page has a card to pick the
  figurehead among all entries, or none.
- `GET /api/games` for the captain. Every change to the entries or a
  figurehead ends the docks' wait, as a change of the displays does.
- Tests: the entries in the database (made, moved, hidden, removed, a
  bound, the figurehead and its version per installation, gone with its
  entry); a following entry naming a commit, a wrong reference, GitHub
  out of reach; through harbour with a stand-in for GitHub: entering,
  refusing with the reason, admins only, the captain's list, a pinned
  entry moving on only when asked, hiding, the figurehead, removing.
  Looked at at phone width.

### 10c. The captain offers them

Status: done

- The captain fetches the list from harbour and offers only those games
  while it has harbour, loaded with the loader; `--game` and
  `--figurehead` stay for development without it. The TOML file goes
  with its last entries.

Built:

- Each answer to `/api/dock` carries the games' version in the header
  `Games-Version`; the dock sends the one it has as `?games=VERSION`,
  fetches `/api/games` when they differ and hands the games to the
  captain, as it does with the displays. `Listed` gained `id`, harbour's
  number for the entry, which stays when a pinned entry moves on; the
  captain offers each game by it.
- `captain::stowage`: a thread loads what harbour lists with the loader,
  into `--cache DIR` (by default `$XDG_CACHE_HOME/pixelgischt/games`),
  and hands the bridge the games that loaded and the figurehead. A pinned
  entry is loaded once; a following one again each time a lobby opens for
  it, decided with the user on 2026-12-14 so that a download never holds
  up the game loop (ADR 30 amended with their consent): until the new
  commit is loaded, the one before is offered. A game that does not load
  is left out and tried again after 30 s.
- `Quarters::offer`: the games and the figurehead change while the
  captain runs. Games keep their place by id; a lobby, or one waiting in
  the queue, whose game is gone closes, and one whose game offers other
  settings now starts over from their defaults; the game running plays to
  its end, without a rematch when its game is gone. A new figurehead
  starts at once while nothing is played; without one the display keeps
  what it shows. With harbour the captain starts with no games and no
  figurehead.
- Options: `--config` and its TOML file are gone; `--game` and
  `--figurehead` are refused with `--harbour`; `--stats` stays until
  part 8.
- Tests: the dock's games and their version in harbour and in gangway;
  the stowage (loading once, anew for a lobby, left out and tried again,
  forgotten when no longer listed); the quartermaster offering anew; the
  bridge offering harbour's games once loaded and starting a lobby's game
  from the branch loaded anew; the options.
