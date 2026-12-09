# harbour administration

Status: active

harbour becomes the installation's administration
([ADR 28](../adr/0028-harbour-as-the-administration.md)): a database,
admins with accounts, installations and their tokens made there, admins as
the operators. Sailors find their captain through it and talk to it over
TLS ([ADR 29](../adr/0029-sailors-find-the-captain-through-harbour.md)),
and the games on offer are kept there
([ADR 30](../adr/0030-games-on-offer-kept-in-harbour.md)). Background:
[ADR 18](../adr/0018-controllers-over-webrtc-through-harbour-and-gangway.md)
(harbour and gangway), [ADR 24](../adr/0024-player-names-and-the-operators-token.md)
(the operator's token, which goes),
[ADR 14](../adr/0014-games-loaded-from-github-by-anyone.md) (games from
GitHub), the [protocol](../protocol.md).

harbour runs on a server already: every part keeps a running harbour and
its gangway working through the update, without steps by hand beyond what
the part says.

Status values: `open`, `in progress`, `done`.

| # | Part | Status |
| --- | --- | --- |
| 1 | Database: SQLite, schema and its migrations | done |
| 2 | Installations: tokens from the database, display names unique | done |
| 3 | Admins: accounts, login, sessions, the admin pages | done |
| 4 | Admins as operators: tickets in place of the operator's token | open |
| 5 | Sailors find the captain: address, certificate, TLS | open |
| 6 | Games on offer: the GitHub loader, entries in harbour | open |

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
  its VM test checks the file is there. The VM test needs KVM, which the
  development machine lacks: it was not run for this plan yet.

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
  on its state directory. Not yet tried in a VM (no KVM here).
- `Secure` means a browser keeps the cookie only over HTTPS, or on
  localhost: the office is not usable over plain HTTP in the LAN.
- In dev builds, `argon2` and `blake2` are optimised, else each hash takes
  seconds in tests.

## 4. Admins as operators

Status: open

Goal: a logged-in admin ends or changes the game from the phone; the
operator's token goes.

- The page asks harbour, with the admin's session, for a short-lived
  operator ticket for its installation, and sends it over the data channel
  in place of the token.
- gangway has harbour check the ticket before the captain acts on it.
- The captain's operator's token, `#operator=` in the URL and
  `CAPTAIN_OPERATOR_TOKEN` go.

## 5. Sailors find the captain

Status: open

Goal: a sailor is given harbour's URL, finds its captain and talks to it
over TLS.

- The captain makes and keeps its certificate; its address for sailors
  from `--announce` or from its route to harbour; it tells gangway both.
- gangway tells harbour; harbour answers `/api/crew/INSTALLATION`.
- `sailor --harbour URL`: asks, connects over TLS checking the
  fingerprint, asks again when the connection goes. `--captain` stays.
- gangway's address for phones from the same place, in place of `--ip`.

## 6. Games on offer

Status: open

Goal: admins enter games from GitHub in harbour; the captain offers them.

- The loader of ADR 14 in the captain: archive by reference, limits, kept
  by commit.
- Entries in harbour, pinned or following; checked by their manifest;
  hidden or shown.
- The captain fetches the list through gangway and offers it next to its
  own directories.
