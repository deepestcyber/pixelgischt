# harbour's web side

Status: planned

harbour moves to axum, askama and Pico and gets a new design, phone first,
in a pixel style
([ADR 33](../adr/0033-harbours-web-side-on-axum-askama-and-pico.md)).
Background: [ADR 28](../adr/0028-harbour-as-the-administration.md)
(harbour as the administration), [plan 0008](0008-harbour-administration-active.md)
(what harbour does so far), the [protocol](../protocol.md).

Nothing has been released: pages, URLs and the API may change where
something else fits better. Parts 8 and 10 of plan 0008 follow this plan,
on the new stack.

Status values: `open`, `in progress`, `done`.

| # | Part | Status |
| --- | --- | --- |
| 1 | axum: harbour served by axum, behaviour unchanged | open |
| 2 | Templates: askama, Pico, one base for every page | open |
| 3 | Design: pixel fonts, colours, elements; 40c3 | open |
| 4 | The office, new, on the phone | open |
| 5 | The public pages, new | open |
| 6 | The phones' controller, new | open |

## 1. axum

Status: open

Goal: harbour runs on axum and tokio; everything it does today still
works, its tests pass as they are.

- Routes, the captain's session and the admin's session as extractors,
  forms and JSON through axum.
- The dock's long poll waits on a tokio primitive instead of a thread.
- The limit of requests at once and of the body as middleware; the
  limit of offers per address stays harbour's own.
- `rusqlite` called off the async threads.
- `tiny_http` leaves harbour (the sailor's tests use it still).
- The VM test of the NixOS module passes after the move as before (it
  passed on 2026-12-11).

## 2. Templates

Status: open

Goal: every page comes from an askama template on one base, with Pico and
harbour's stylesheet, served by harbour.

- `templates/base.html`: head, viewport, styles, navigation.
- Pico vendored with its version in the name; `harbour.css` on top.
- The office's and the public pages' HTML moves into templates; the hand
  escaping goes. The URL scheme is looked at once: kept or changed, as
  fits.

## 3. Design

Status: open

Goal: harbour's look: pixel fonts, pixel design elements with clear and
simple lines, colours; phone first.

- Ask the user about the design of 40c3 before taking anything from it.
- Fonts served by harbour, under a licence that allows it (such as OFL).
- The look shown on a few pages at phone width before it goes everywhere.

## 4. The office

Status: open

Goal: an admin does everything on the phone: log in, installations and
keys, displays, admins, the own password.

- Forms and lists made for a phone's width and touch; desktop works too.
- Shows the sailors' URL of an installation (left open by plan 0008,
  part 9).

## 5. The public pages

Status: open

Goal: the list of displays, the display's page and the statistics in the
new design, phone first.

## 6. The phones' controller

Status: open

Goal: the controller in the new design: harbour's fonts and colours, its
own full-screen layout.
