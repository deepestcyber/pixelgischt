# 28. harbour as the administration

Date: 2026-12-09

## Status

Accepted

Superseded in part by
[ADR 31](0031-gangway-in-the-captain-known-to-harbour-by-its-key.md):
the processes in the LAN log in with the captain's key in place of the
installation's token.

## Context

An installation is set up in files today: harbour's configuration holds
the one token gangway docks with
([ADR 18](0018-controllers-over-webrtc-through-harbour-and-gangway.md)),
the captain's configuration the displays and the games on offer, and the
captain's environment the operator's token, which the operator puts into
the page's URL ([ADR 24](0024-player-names-and-the-operators-token.md)).
Changing any of it means changing files on the server or on the captain's
computer, and passing tokens around by hand.

harbour is the one part with a fixed address on the internet, and every
installation is in touch with it while it plays. It is the natural place
to manage installations, games and the people allowed to run them.

## Decision

- **harbour keeps its state in SQLite**, one file next to harbour, the path
  in its configuration. There are few writers and little to write; no
  database server to run. harbour migrates the schema itself at start.
- **Admins have accounts**: a name and a password, stored as an Argon2id
  hash. The first admin is made on the command line
  (`harbour admin add NAME`); admins make further admins in the web
  interface. A login gives a session cookie (`HttpOnly`, `Secure`,
  `SameSite=Strict`), which ends after some days or on logout. Failed
  logins are limited per name and per address.
- **Installations are made in harbour.** An admin creates an installation
  and gets its token, shown once and stored as a hash; the processes of
  the installation in the LAN log in to harbour with it, in place of the
  token in harbour's configuration. An admin can make a new token, which
  ends the old one.
- **One installation for now, several later.** The schema, the tokens and
  the API carry the installation from the start, but harbour serves one
  until several are needed. The displays keep their short path,
  `/d/NAME`: display names are unique across all installations of a
  harbour, and harbour refuses a name another installation has.
- **Admins are the operators.** The operator's token in the URL goes. An
  admin logged in to harbour on the phone may end or change the game
  running, and the lobby: the page gets a short-lived operator ticket from
  harbour for that installation and sends it over the data channel, as it
  sends the token today; gangway has harbour check it before the captain
  acts on it. Every admin may operate every installation; roles per
  installation can come when there are several.
- The games on offer are kept in harbour too
  ([ADR 30](0030-games-on-offer-kept-in-harbour.md)), and sailors find their
  captain through it
  ([ADR 29](0029-sailors-find-the-captain-through-harbour.md)).

## Consequences

- Setting up an installation is done in a browser: no tokens in files on
  the server, no secret in a URL on a phone.
- harbour grows from a relay into a small web application: accounts,
  sessions, forms, a database and its backups. Its NixOS module gets a
  state directory for the database.
- harbour becomes something to protect: an attacker with an admin's
  password can end games and change the games on offer. The passwords,
  the sessions and the login limits matter.
- New dependencies, each to be agreed before it is added: an SQLite crate
  (such as rusqlite with its bundled SQLite), an Argon2 crate, and
  whatever the web interface needs.
- Supersedes the token in harbour's configuration from ADR 18, and the
  operator's token from ADR 24; their other decisions stand.
