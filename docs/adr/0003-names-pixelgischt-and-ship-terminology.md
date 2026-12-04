# 3. Name pixelgischt and ship terminology

Date: 2026-12-04

## Status

Accepted

## Context

Code, repository, binaries and docs need one fixed name for the software, and
fixed names for its components, so that a concept is not called three
different things in three places.

## Decision

The software is named **pixelgischt**, written in lower case. Its components
are named in ship terminology:

- **captain**: the central process. It runs the game, takes player input and
  directs the crew.
- **sailor**: a process that takes sprites from the captain and writes them to
  the display.
- **crew**: all sailors registered with a captain.

New components get names from the same theme. Crate and binary names follow
the component names (`pixelgischt`, `captain`, `sailor`).

## Consequences

- Code, docs and conversation use the same words for the same things.
- Choosing a name for a new component means finding one that fits the theme.
