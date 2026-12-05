# 8. Plain-text Pixelflut, possibly one connection per host

Date: 2026-12-05

## Status

Accepted

## Context

Pixelflut servers differ: some offer a binary protocol or other extensions,
some limit how many connections a host may open. pixelgischt plays on displays
it does not control. The game Pixelflut is the plain-text protocol; getting
pixels through it efficiently is what the competition is about.

## Decision

- pixelgischt speaks the plain-text Pixelflut protocol: `PX <x> <y> <rrggbb>`
  and `SIZE`. It does not use or expect a binary protocol.
- Other text extensions (such as alpha or `OFFSET`) are used only once the
  target display is known to offer them.
- A display may allow only one connection per host. Every component that
  writes to a display reaches full speed on a single connection; more
  connections are an option where the display allows them, never a
  requirement.

## Consequences

- Throughput per host is bounded by one plain-text connection. pixelgischt
  grows by adding sailors on more hosts, which is what the crew is for.
- Rendering and output are optimised for one connection: pre-rendered bytes,
  streamed without gaps.
- drydock can limit connections per host, to test this.
