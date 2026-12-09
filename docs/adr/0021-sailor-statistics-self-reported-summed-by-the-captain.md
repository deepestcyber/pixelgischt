# 21. Sailor statistics, self-reported and summed by the captain

Date: 2026-12-07

## Status

Accepted

Superseded in part by
[ADR 32](0032-the-installations-settings-kept-in-harbour.md):
harbour keeps the totals in its database, and the captain keeps no file.

## Context

Sailors are run by people who lend their hosts' connections to a display.
They want to see what their sailor did: how many pixels it sent, live and
over the whole event. Nothing reads from the display
([ADR 5](0005-no-back-channel-from-the-display.md)), so only the sailor
knows what it wrote. The captain is the one place that sees all its
sailors and lives as long as the installation does.

## Decision

- A sailor has a **name**, chosen by its operator and given at start; it
  goes to the captain in `Hello`. Names are short and plain: a length limit
  and a fixed set of characters.
- The sailor counts the pixels (`PX` commands) and bytes it writes to the
  display, and reports both to the captain every few seconds, as totals
  since it logged in.
- The captain keeps, per name, the totals over all sessions, first and last
  seen, and stores them in a file from its configuration: written every few
  seconds and on shutdown, through a temporary file and a rename. A
  restarted captain carries on with the stored totals.
- The captain sends live values (per sailor: connected since, pixels and
  bytes per second, sprites held) and the totals to harbour through gangway.
  harbour shows them on one public page for the installation, together
  with the game being played and the display it is played on.
- The numbers are what the sailors say. Nobody checks them; a sailor using
  another's name adds to that name's totals.

## Consequences

- Operators see their sailor's share without access to the captain.
- `Hello` gains a field and the sailor a new report; the protocol stays at
  version 1, as nothing has been released.
- The captain writes a file for the first time; losing it loses the totals,
  nothing else.
- Names are public on the internet: the limits keep them short, but not
  polite. Moderation, if needed, comes later.
