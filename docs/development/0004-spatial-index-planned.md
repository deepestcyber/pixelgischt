# Spatial index in the sailor

Status: planned

A sailor's work per frame grows with the square of the sprites it draws:
plan 0003, part 9 measured 15.6 ms a frame for 1 000 small moving sprites
and 1.8 s for 10 000, where a frame at 60 a second has 16.7 ms. Pixel
Pirates with many cannonballs, and games with more, need sailors that draw
thousands of sprites. This plan gives the battery an index of where its
sprites are, so that the work grows with the sprites and their size only.

Background: layers by leaving out covered pixels
([ADR 12](../adr/0012-layers-by-leaving-out-covered-pixels.md)), the
battery of [plan 0002](0002-sailor-completed.md) (parts 5 and 6) and
[plan 0003](0003-captain-completed.md) (part 4, where the scans were noted,
and part 9, where they were measured). The measurement is
`crates/sailor/tests/load.rs`.

Status values: `open`, `in progress`, `done`.

| # | Part | Status |
| --- | --- | --- |
| 1 | Where the time goes, by operation | open |
| 2 | The index: a grid of cells, each knowing the sprites that touch it | open |
| 3 | Neighbours from the index: shading and rendering | open |
| 4 | The wake from the index | open |
| 5 | Measurements against plan 0003, part 9 | open |

## 1. Where the time goes

Status: open

Goal: know which of the scans costs what before changing them.

- Three scans over all slots are known: a slot that moves or changes marks
  the slots it covers or covered (`shade`); rendering a slot leaves out
  what slots above it cover (`visible`); every pixel of the wake is tested
  against every sprite (`publish`).
- Split the measurement by these, for small and large sprites and for
  sprites that stand still among moving ones.

## 2. The index

Status: open

Goal: find the slots near an area without looking at all of them.

- A grid over the display (and the margin sprites may reach into), each
  cell listing the slots whose area touches it. A slot is entered in every
  cell it touches, and moved between cells as it moves.
- The cell size is to be chosen by measurement: small cells mean few
  candidates but many entries for large sprites.
- Sprites reaching beyond the display keep working as now.

## 3. Neighbours from the index

Status: open

Goal: shading and rendering ask the index for the slots that overlap, not
every slot.

- The same result as now, which the battery's tests check; the order of
  ranks stays as in ADR 12.

## 4. The wake from the index

Status: open

Goal: a wake pixel is tested only against the slots in its cell.

## 5. Measurements

Status: open

Goal: the table of plan 0003, part 9 again, with the index.

- Target: 10 000 small moving sprites in well under a frame at 60 a
  second; large sprites no slower than now.

## Open questions

- Whether the captain's crew needs an index as well: handing out sprites
  scans the sailors, not the sprites, and is cheap so far.
