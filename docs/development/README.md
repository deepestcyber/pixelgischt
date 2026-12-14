# Development plans

This directory tracks planned and ongoing work: phases, build packages and
similar units. Each unit has one file with its parts and their progress.

## Naming

`NNNN-short-name-state.md`

- `NNNN`: zero-padded, strictly increasing number, never reused. It gives the
  order of the units.
- `short-name`: kebab-case, e.g. `dev-display`.
- `state`:
  - `planned`: written down, work has not started.
  - `active`: work is ongoing.
  - `completed`: done.

  On each change of state the file is renamed; number and name stay the same.
  The `active` files show at a glance what is being worked on right now.

Example: `0001-dev-display-planned.md` becomes `0001-dev-display-active.md`,
then `0001-dev-display-completed.md`.

## Content

- A first line `Status: planned`, `active` or `completed`, matching the file
  name.
- A short introduction with links to the relevant docs and ADRs.
- An overview table of the parts (e.g. slices) with their status: `open`,
  `in progress` or `done`.
- One section per part with status, goal and, once done, what was built and
  notes worth keeping.

Update the file as part of the work: a part is not done until its status and
notes are updated.

Decisions with lasting effect go into [ADRs](../adr/), not here.

## Backlog

[backlog.md](backlog.md) notes things to do that are not planned yet, so
that they are not lost. When one is taken up, it moves into a plan.
