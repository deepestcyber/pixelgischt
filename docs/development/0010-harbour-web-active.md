# harbour's web side

Status: active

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
| 1 | axum: harbour served by axum, behaviour unchanged | done |
| 2 | Templates: askama, Pico, one base for every page | open |
| 3 | Design: pixel fonts, colours, elements; 40c3 | open |
| 4 | The office, new, on the phone | open |
| 5 | The public pages, new | open |
| 6 | The phones' controller, new | open |

## 1. axum

Status: done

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

Built: `harbour::http` holds the server: `serve` takes a bound
`std::net::TcpListener` and runs tokio on threads of its own, so `main` and
the tests stay synchronous; `router` gives the routes with their
middleware. The routes are axum's, one per path; the office's under
`/admin` with a catch-all for its forms. Extractors: `Captain` (the
captain's session, 403 otherwise), `Client` (the address, or the last of
`X-Forwarded-For` behind the proxy), the office's `Session` (the admin, if
any, and the cookie). Bodies are read whatever their content type, as
before, at most `MAX_BODY`; forms are still parsed by harbour's own
`parse_form`, as typed forms come with the templates. Database calls and
password hashing run in `spawn_blocking`. The long polls (offer, dock)
wait on a `tokio::sync::Notify` in place of the condition variable; the
state stays behind a `std::sync::Mutex`, never held across an await, and
is called `Logbook` now, as `State` is axum's. Middleware: the limit of
requests at once (`from_fn`, 503 as before), `Cache-Control: no-store` on
every answer (tower-http), and a timeout. `axum-extra` was not needed.

Beyond the plan:

- A request may take `Timing::request` in all, by default 60 s, its body
  and its wait included; past that it gets 408. Before, a slow client
  held its thread as long as it liked.
- A phone that goes while it waits takes its offer along: the captain no
  longer gets offers whose phone is gone. Before, the offer stayed queued
  until the phone's wait ran out.
- A wrong method gets 404 as before; a few odd requests answer
  differently (`POST /admin/display` 404 instead of the login page).
- The VM test passed after the move. That run reported "failed to
  initialize kvm: Permission denied" from QEMU and took a little longer:
  the Nix build user may lack access to `/dev/kvm`.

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
