# Backlog

Things to do that are not planned yet: noted so that they are not lost.
Each entry is short, with where it came from. When one is taken up, it
moves into a plan and leaves this list.

## What the games say of themselves, in one message

From plan [0020](0020-game-versions-and-changelogs-completed.md), part 2
(2026-12-18). gangway sends the descriptions, authors and instructions
of all games on offer to each phone in one text message. harbour allows
200 entries; with long instructions that is some 460 KiB, more than
browsers may take in one data channel message (often 256 KiB), and near
the 2 MiB a phone may fall behind before gangway lets it go.

- Split the message, or send the instructions only for the game opened,
  as the changelogs are sent.
- A test with 200 games at their bounds.

## The last release's sailor against the current captain

From plan [0017](0017-sailors-stay-completed.md), part 7 (2026-12-17),
waiting for the first release. The bytes of protocol version 1 are fixed
in a test; an old sailor binary is not tried yet.

- A flake check fetches the sailor from the last release's archive,
  pinned by its hash, and runs it in a VM with the current harbour,
  captain and drydock, like the crew test.
- `docs/release.md`: after each release, the pin moves to it.
