# Hardening

Status: completed

The [security review of 2026-12-15](../security/2026-12-15-review.md)
found no injection, sandbox escape or way around authentication, but
several ways to stop a game from outside: from the internet, from a
phone, from the LAN and from a display. This plan closes them, the worst
first. Background: harbour and gangway
([ADR 18](../adr/0018-controllers-over-webrtc-through-harbour-and-gangway.md),
[ADR 31](../adr/0031-gangway-in-the-captain-known-to-harbour-by-its-key.md)),
sailors finding the captain
([ADR 29](../adr/0029-sailors-find-the-captain-through-harbour.md)), the
[protocol](../protocol.md).

Each part starts with a test that fails on the attack, as for any bug.

Status values: `open`, `in progress`, `done`.

| # | Part | Finding | Status |
| --- | --- | --- | --- |
| 1 | Phones that never come aboard | 1, high | done |
| 2 | One ticket per connection | 2, medium | done |
| 3 | Sailors' connections bounded | 3, medium | done |
| 4 | Lines from the display bounded | 4, medium | done |
| 5 | Slow requests at harbour | 5, low | done |
| 6 | What a phone makes others do | 6, 7, low | done |
| 7 | Scratch directory and plain HTTP | 8, low | done |
| 8 | Many phones behind one address | found in part 1 | done |
| 9 | Docs | | done |

## 1. Phones that never come aboard

Status: done

Goal: nobody fills gangway's 64 places for phones with phones that never
play.

- A phone has a deadline, some 15 s from its answer, to open its
  channels and say a valid hello; otherwise gangway lets it go and frees
  its place. ICE that never fails no longer holds a place.
- gangway holds at most a few phones per remote address (a /64 for
  IPv6), more than a family on one NAT needs, far fewer than 64.
- harbour counts offers per /64, as `office::sender` already does for
  logins, not per address.
- Tests: an offer without candidates is let go after the deadline and its
  place is free again; a phone that connects and never says hello the
  same; a phone that says hello in time stays; the limit per address;
  harbour's limit for addresses of one /64.

Built: `gangway::phone::BOARDING`, 10 s from the answer; a phone not
welcomed as a player by then ends with `PhoneError::NotAboard` and frees
its place, also one whose offer had no candidates, one that never said
hello and one that was refused. Tests for those three and for a player
who stays past it. A real phone in the LAN is aboard within a second or
two.

Not built, on purpose: the limit per address in gangway and the count per
/64 in harbour. The phones of an event come to harbour from few
addresses: behind the event's NAT all from one IPv4 address, and over
IPv6 all from the /64 of its WLAN. A limit per address or per /64 counts
the whole event as one sender, and gangway does not even know the address
of an offer without candidates. With the deadline, holding all 64 places
takes 64 offers every 10 s, more than 6 a second; at harbour's 10 offers a
minute per address that needs some 40 addresses at once.

## 2. One ticket per connection

Status: done

Goal: one phone cannot push the others' tickets out.

- Only the first hello of a connection takes a ticket; a later one with
  another ticket is refused or ignored, the connection kept as it is.
- When gangway has too many tickets, the one used longest ago goes, not
  the oldest.
- Tests: a second hello with another ticket takes no player; many
  connections each with a ticket still keep a ticket that was used
  recently.

Built: the hello takes a ticket only for a connection that has none; a
later hello with the same ticket is welcomed again, as before, one with
another is refused (`this connection has a ticket already`). A hello of
an out-of-date page takes no ticket either, as it used to. `Tickets`
keeps when each token was last taken and forgets the one taken longest
ago. Tests: a second hello with other tickets takes no player, an old
page takes none, a ticket taken lately outlasts older ones.

## 3. Sailors' connections bounded

Status: done

Goal: a machine in the LAN cannot fill the captain's memory or threads.

- What a sailor sends has a frame limit of its own, a few KiB, as all
  its reports are small; `MAX_FRAME` stays for what the captain sends.
- The captain takes a bounded number of connections at once, in all and
  per address, and a connection must say its hello within a deadline.
- Tests: a frame over the limit ends the connection before its bytes are
  taken; connections over the limit are closed at once; a slow hello is
  let go; sailors as before still log in.

Built: `protocol::MAX_REPORT`, 4 KiB, and `read_frame_within`; the
captain reads everything a sailor sends with it, and refuses a larger
frame on its header, before taking its bytes. The muster moved from the
captain's `main` into `captain::muster`, with `Limits`. Connections not
yet welcomed: at most 64 at once (`MAX_WAITING`), 16 from one address
(`MAX_WAITING_FROM`); one over them is closed at once. Each has 10 s
(`HAIL`) from being taken to being welcomed, handshake included; a watch
closes it then, which also ends a frame that trickles in. Once welcomed,
a sailor no longer counts against its address, so a machine may run as
many sailors as it likes; the crew takes at most 512 (`MAX_SAILORS`), and
a sailor over them is refused with a reason. `sailor::serve` asks the
muster whether a sailor may join before it joins the crew. Tests for
each, and that a welcomed sailor stays; each fails with its limit taken
out. The statistics and the telemetry already send the first 100 sailors
only.

## 4. Lines from the display bounded

Status: done

Goal: a display cannot fill the captain's memory with a line that never
ends.

- The answers to `SIZE` and to reads are read with a limit on the line
  (some 64 bytes for `SIZE`, some 32 for `PX x y rrggbb`), and the
  sounding's deadline counts while a line is read, not only between
  lines.
- Tests: a display that sends without a newline gives a size error, and
  a sounding error, in bounded time and memory; drydock as before.

Built: `display::read_line` keeps at most 64 bytes of a line
(`MAX_LINE`), for `SIZE` and reads alike, and reads and drops the rest;
before each read it sets the timeout to what is left until a deadline,
and stops once it passed. Asking for the size waits at most
`SIZE_TIMEOUT` in all, a sounding at most its own timeout, however the
bytes trickle in. A long line before the answer to `SIZE`, as a greeting
may be, is skipped; a cut answer to `SIZE` is malformed, a cut answer to
a read garbled. Tests: a long greeting, a long answer, and a display
sending without a newline, fast and slow, for the size and for a
sounding; the latter hung before.

## 5. Slow requests at harbour

Status: done

Goal: one host cannot hold harbour's 256 requests with slow bodies.

- To be decided in the part: bodies read with a short deadline before a
  request counts, or requests counted per client as well; or, if that
  costs too much, the deployment docs say that harbour sits behind a
  proxy that buffers bodies.
- Tests: slow bodies from one client leave room for others, as the
  decision has it.

Decided: the docs, no code. harbour runs behind a reverse proxy for
HTTPS anyway, and nginx reads bodies whole by default. Built:
[harbour.md](../harbour.md), how harbour runs on the internet: HTTPS,
`X-Forwarded-For` with `forwarded = true`, bodies buffered, the read
timeout longer than the dock's 25 s, an nginx example; linked from
AGENTS.md, protocol.md and harbour's configuration. No tests: nothing in
harbour changed.

## 6. What a phone makes others do

Status: done

Goal: a phone cannot make the captain load from GitHub or call harbour
at the rate of its messages.

- A game that follows a branch is loaded again at most once a minute when
  its lobby opens; when the load fails, the last good version stays on
  offer.
- `End(ticket)` goes to harbour only for a ticket of the right form, and
  a phone has only a few tries.
- Tests: opening and leaving again and again loads the game once a
  minute at most; a failed load keeps the game on offer; a ticket of the
  wrong form calls nobody; the tries per phone end.

Built: `stowage::Pace` with `retry` and `refresh`; a lobby loads a game
that follows its branch anew only when it was loaded more than
`REFRESH`, a minute, ago. A game to load anew stays on offer as it was
until the new one loaded; when loading fails, it stays, and is tried
again after `RETRY`. This also mends what the stowage's own docs said
and it did not: it dropped the game before loading it anew. gangway takes
an operator ticket to harbour only when it is 64 lower-case hex digits,
as harbour makes them, and at most `MAX_ENDS`, 5, times a connection.
Tests for each; the bridge's test of lobbies loading anew runs with a
refresh of zero.

## 7. Scratch directory and plain HTTP

Status: done

Goal: the two hardening points of the review.

- harbour checks a game in a directory of its own with a random name and
  mode 0700, made so that it cannot already exist.
- The harbour URL of the sailor and of the captain is `https://`, except
  for loopback, which tests and development use.
- Tests: the scratch directory's mode and name; an `http://` URL to
  another host is refused, one to loopback taken.

Built: harbour makes the directory for each load at once, named
`harbour-game-` and 128 random bits in hex, with mode 0700, and takes
none that exists. `login::check_harbour_url` takes HTTPS, and plain HTTP
only to a loopback address or `localhost`; the captain's and the
sailor's `--harbour` check with it, and so does gangway's `Dock`. Tests
for each. harbour without a reverse proxy still shows `http://` URLs in
the office, which sailors then refuse unless on the same host; behind
the proxy, as in use, they are `https://`.

## 8. Many phones behind one address

Status: done

Goal: the phones of an event can all join at once, though harbour sees
them come from one address.

harbour takes at most 10 offers a minute from an address. Behind an
event's NAT every phone has the same IPv4 address, so when 30 people scan
the QR code together, all after the tenth get 429; over IPv6 the same
would follow from counting per /64. The limit was meant against one host
sending many offers, not against many phones of one place.

- To be decided in the part: a limit per address high enough for a full
  installation (64 phones and their reloads); a limit per display instead
  of per address, as gangway holds at most 64 anyway; or one that grows
  with the offers that led to a phone coming aboard, which harbour would
  have to learn from gangway.
- Tests: as many offers from one address as an installation takes
  phones, within a minute, are passed on; a host sending far more is
  still stopped.

Built: the first, a limit per address high enough. harbour takes 128
offers a minute from an address, an installation's 64 phones twice over.
Part 1 made it safe to: a phone that never comes aboard holds its place
in gangway for 10 s only, so one address keeps at most some 20 places
taken. protocol.md says the new number. Test: 128 offers from one
address within a minute pass; the tests that a host over the limit is
turned away stay as they were.

## 9. Docs

Status: done

- [protocol.md](../protocol.md): the new limits and deadlines (phones,
  sailors, display lines, operator tickets).
- The review gets a line for each finding saying in which part it was
  closed.

Built: protocol.md has the limits and deadlines: a sailor's frames, the
muster's connections and its 10 s, the crew's 512, a phone's 10 s to come
aboard, one ticket per connection, the form and tries of an operator
ticket, and the lines read from the display, in a section of their own.
The review says for each finding in which part, and commit, it was
closed.
