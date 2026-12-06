# 13. Games in Luau, in a sandboxed game host

Date: 2026-12-06

## Status

Accepted

## Context

pixelgischt is to run at Chaos events, and people there are to write their
own games for it. Their code is not trusted: a game, by mistake or on
purpose, must not be able to crash the captain, stall the crew, or reach
anything beyond the game.

The options:

- A Rust interface in the captain: Rust only, and a game runs in the
  captain's process.
- Each game a process of its own, in any language, locked in by the
  operating system (containers, seccomp): much to operate, and hard to
  deliver.
- An embedded script language. Luau, a Lua dialect made for running
  untrusted scripts, can be interrupted and given a memory limit. JavaScript
  through QuickJS can too. Python has no sandbox fit for embedding.
- WebAssembly: a strong sandbox and any compiled language, but authors need
  a toolchain and a build.

At an event, writing a script, pushing it and playing it should be all it
takes, with no toolchain.

## Decision

- Games are written in Luau.
- A game runs in a **game host**, a process of its own next to the captain,
  one game at a time. The captain starts it, talks to it, and ends it.
- The script sees only the game interface: no files, no network, no
  operating system. It may load further Luau files of its own game.
- Limits, each ending the game when exceeded: computing time per tick, the
  host's memory, and the number of sprites and images and the bytes of
  orders per tick.
- The interface is a world of sprites with state. The captain sets the
  pace: each tick it hands the game the time and the players' input; the
  game changes sprites (image, frame, layer, position, velocity, animation,
  expiry) and the captain turns the changes into orders for the crew. The
  game never sees sailors.
- One game runs on a display at a time.
- WebAssembly may follow as a second runtime behind the same interface.

## Consequences

- A game that fails, loops or grows ends alone: the captain notices, ends
  the game host, clears the game's sprites as it does for a lost captain,
  and starts a new host.
- Authors need nothing but an editor. The pioneer games are written in
  Luau as well, so they meet the interface as authors do.
- The game host embeds Luau, a C++ library, through a crate yet to be
  chosen and asked for (`mlua` with its `luau` feature is the candidate).
  The workspace's own code stays safe Rust.
- Hit detection needs positions between ticks: the game interface offers
  where a sprite is at a time, computed as the sailors do.
- What the interface offers in detail is specified with the game host.
