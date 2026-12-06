# 9. Binary protocol between captain and sailors, with postcard

Date: 2026-12-06

## Status

Accepted

## Context

Captain and sailors talk over TCP on a wired LAN
([ADR 6](0006-wired-lan-for-bulk-traffic.md)). Two kinds of traffic share the
connection:

- Many small messages per tick: sprites created, moved, removed, the end of
  a batch. With velocities instead of positions per tick, even Pixel Pirates
  with a few hundred cannonballs needs a few dozen messages per tick.
- Few large ones: images, sent once. The largest would be an image the size
  of the display, 1920 × 1080 pixels: 8.3 MB as RGBA bytes.

A text protocol would be readable by hand only as long as no pixel data is
mixed in; with images in it, watching a connection needs a tool anyway. Two
connections, text for orders and binary for images, would need the order
between them kept in step (an image has to arrive before the sprite that
shows it). Both ends are written in Rust, in this workspace; other languages
come in through the captain's game interface, not between captain and
sailors.

A hand-written binary format needs an encoder and a decoder per message,
kept in step by hand. postcard, a serde format, encodes Rust types compactly
(integers as varints) with a specified, stable wire format (postcard 1.0).

## Decision

- Messages are Rust enums in `pixelgischt`, encoded with serde and postcard:
  `Order` from captain to sailor, `Report` from sailor to captain.
- Framing: each message is a frame of a 4-byte little-endian length followed
  by that many bytes of postcard. A frame is at most 64 MiB, enough for an
  image the size of a large display.
- Image pixels travel as bytes inside the `Order` that carries the image.
- The sailor's first message carries the protocol version; the captain
  refuses versions it does not speak.
- The variants' order is the wire format: new variants and fields are added
  at the end, never reordered, and a change that breaks older peers raises
  the protocol version.
- A frame that does not decode, a frame over the limit, or a reference to an
  unknown image or sprite ends the connection with a logged error; the
  sailor logs in again. Captain and sailor are built together, so malformed
  input is a bug, not something to tolerate.
- A tool, `spyglass`, decodes a connection's frames and prints them, for
  watching what captain and sailors say.
- The messages themselves are specified in [protocol.md](../protocol.md).

## Consequences

- Adding a message is adding a variant; encoder and decoder follow from the
  type.
- New dependencies: `serde` (with derive) and `postcard`.
- The protocol is not readable without the tool, and not usable from other
  languages without reimplementing postcard's encoding of our types.
- A connection lost mid-frame shows as a short read and is handled like any
  lost connection.
