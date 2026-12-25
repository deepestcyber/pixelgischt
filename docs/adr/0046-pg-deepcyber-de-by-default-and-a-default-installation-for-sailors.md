# 46. pg.deepcyber.de by default, and a default installation for sailors

Date: 2026-12-21

## Status

Accepted

Amends [ADR 29](0029-sailors-find-the-captain-through-harbour.md)
(sailors find the captain through harbour) in how a sailor names its
installation, and
[ADR 31](0031-gangway-in-the-captain-known-to-harbour-by-its-key.md)
(the captain known to harbour by its key) in what a captain does by
default. Planned in plan
[0027](../development/0027-tidying-harbour-and-defaults-completed.md),
parts 6 to 8.

## Context

Joining takes configuration today. A sailor needs the whole URL of its
installation's crew, `--harbour https://pg.deepcyber.de/api/crew/hall`.
A captain needs `--harbour https://pg.deepcyber.de`. Most people who
join run a sailor for the one harbour we run, at `https://pg.deepcyber.de`,
and for the installation playing there now. They have to look up and
type a URL that is the same for nearly all of them.

The two are not alike:

- A **sailor** names its installation in the URL, and anyone may follow
  any installation's captain. Following the wrong one costs nothing but
  pixels on the wrong display.
- A **captain** is known by its key, which an admin enters for exactly
  one installation (ADR 31); harbour turns away a captain whose key no
  installation holds. The key, not a name, says which installation it
  runs. Letting a captain with an unknown key run some installation by
  default would let anyone with a laptop take that installation over.

A captain without `--harbour` today runs with no phones, players playing
through the input port only, and the games of `--game` and
`--figurehead` (`games/tracer`, `games/pirates`, `games/irrpixel` by
default). Tests and local play rely on that.

## Decision

- **The default harbour** of captain and sailor is
  `https://pg.deepcyber.de`. It is a constant in the code, also the
  default of the NixOS module's options.
- **harbour has a default installation**, chosen by its admins on the
  office's front page from those set up, or none. It is kept in
  harbour's database. Removing that installation leaves none.
- **`GET /api/crew`**, with no name, answers as `GET /api/crew/NAME` for
  the default installation, or `404` with a reason when there is none.
  `POST /api/crew` is the captain's (its crew's address), with a bearer
  token; the two differ in method and in who calls them, which axum
  routes apart.
- **A sailor** with neither `--harbour` nor `--captain` nor `--display`
  or `--sprite` follows the default installation of the default harbour.
  `--harbour URL` with a path follows that path, as now; with none, or
  `/`, it follows that harbour's default installation (`URL/api/crew`).
  When harbour has no default, the sailor says so, with harbour's reason,
  and tries again as it does when the captain is away (ADR 39).
- **A captain** docks at the default harbour unless told otherwise: it
  runs without harbour with `--no-harbour`, or when given `--game` or
  `--figurehead`, which are only for running without harbour. `--dev`
  is unchanged. There is **no default installation for captains**: the
  key decides, as before. A captain turned away because no installation
  holds its key says to have an admin enter its key, and prints the key,
  as `captain key` does.
- **shipyard** is unchanged: it runs the captain in dev mode.
- **Tests** that start a captain or sailor run them without harbour or
  with a local one, never against the default: each test names
  `--no-harbour`, `--game` or a harbour of its own.

## Consequences

- A volunteer joins with `sailor --name NAME`, nothing else, as long as
  the admins have chosen the installation playing now as the default.
  At an event with two installations, the one not chosen needs the full
  URL, as now.
- Moving the event to another installation is one choice in the office;
  the sailors follow on their next login, without being started anew.
- A captain started with no options tries the internet. Running it
  offline needs `--no-harbour`, which scripts and the docs have to say.
- The default harbour's address is in the binaries. A harbour run by
  someone else is named with `--harbour`, as now.
- harbour's admins hold one more setting whose change moves every
  sailor without a path to another installation.
