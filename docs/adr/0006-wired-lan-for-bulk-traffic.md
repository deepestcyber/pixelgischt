# 6. Wired LAN for bulk traffic

Date: 2026-12-04

## Status

Accepted

## Context

pixelgischt needs very high throughput to the display. Wireless bandwidth at
events is limited and shared by everyone; pixel traffic over it would ruin the
network for all other uses. Sailors are run by volunteers on their own
computers, which might be connected either way.

## Decision

All bulk traffic runs over wired LAN only, never over wireless.

- Bulk traffic is the pixel output from sailors to the display and the
  distribution of work from the captain to the sailors.
- Player input is light control traffic. Players' smartphones connect to the
  captain over WLAN.

## Consequences

- A sailor has to run on a computer connected to the LAN by cable.
- Instructions for running a sailor state this requirement prominently.
- The protocol between captain and sailors can assume LAN bandwidth and
  latency; it does not need to save bandwidth for wireless links.
- Player-facing traffic stays small enough for WLAN.
