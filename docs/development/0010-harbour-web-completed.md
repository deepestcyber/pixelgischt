# harbour's web side

Status: completed

harbour moves to axum, askama and Pico and gets a new design, phone first,
in a pixel style
([ADR 33](../adr/0033-harbours-web-side-on-axum-askama-and-pico.md)).
Background: [ADR 28](../adr/0028-harbour-as-the-administration.md)
(harbour as the administration), [plan 0008](0008-harbour-administration-completed.md)
(what harbour does so far), the [protocol](../protocol.md).

Nothing has been released: pages, URLs and the API may change where
something else fits better. Parts 8 and 10 of plan 0008 follow this plan,
on the new stack.

Status values: `open`, `in progress`, `done`.

| # | Part | Status |
| --- | --- | --- |
| 1 | axum: harbour served by axum, behaviour unchanged | done |
| 2 | Templates: askama, Pico, one base for every page | done |
| 3 | Design: pixel fonts, colours, elements; 40c3 | done |
| 4 | The office, new, on the phone | done |
| 5 | The public pages, new | done |
| 6 | The phones' controller, new | done |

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

Status: done

Goal: every page comes from an askama template on one base, with Pico and
harbour's stylesheet, served by harbour.

- `templates/base.html`: head, viewport, styles, navigation.
- Pico vendored with its version in the name; `harbour.css` on top.
- The office's and the public pages' HTML moves into templates; the hand
  escaping goes. The URL scheme is looked at once: kept or changed, as
  fits.

Built: askama templates in `crates/harbour/templates/`: `layout.html`
(head, viewport, styles), the index and the statistics on it, and the
office's pages on `office/base.html` (title and message), with the
display's fields in one include for the new display and the change.
`base.html` would not do as the root's name: askama looks for an
`extends` next to the template first, so `office/base.html` extended
itself. The templates take view structs: the statistics' numbers and
spans are made in Rust (`harbour::pages`), so the template only shows
them. askama escapes as `&#60;` where the hand escaping wrote `&lt;`.

Pico 2.1.1 (`pico.min.css`, MIT, its licence next to it) and
`harbour.css` are in `crates/harbour/web/`, compiled in and served at
`/static/`, both with `Cache-Control: immutable`: Pico has its version in
its name, `harbour.css` a hash of its text in the query (FNV-1a, made when
compiling). Pico follows the system's light or dark; the look is part 3.
Wide tables scroll sideways on a phone (`overflow-auto`).

The office takes typed forms (`axum::Form`) and queries (`Query`), one
route for each form, in place of one catch-all; fields left out are
empty, as before. harbour's own form parser and its escaping are gone.
A form posted without `Content-Type: application/x-www-form-urlencoded`
now gets 415; browsers and curl send it.

The URL scheme: the public URLs stay (`/d/NAME` is on the QR codes, short
on purpose; `/stats`); the office's URLs change with its pages in part 4,
when it is clear which pages a phone wants. The VM test passed.

## 3. Design

Status: done

Goal: harbour's look: pixel fonts, pixel design elements with clear and
simple lines, colours; phone first.

- Ask the user about the design of 40c3 before taking anything from it.
- Fonts served by harbour, under a licence that allows it (such as OFL).
- The look shown on a few pages at phone width before it goes everywhere.

Built, and looked at by the user in a browser on 2026-12-11: the look of
40C3's style guide
(<https://events.ccc.de/congress/2026/infos/styleguide/>, version 1.4;
its design concept and assets are CC0). Dark: background `#031202`, text
`#DFEED5`, primary `#75B54B`, the eleven other colours as variables
(`--pg-*`) for later use. Headings, the boxed section titles and the
infoboxes' titles in Jersey 10 (OFL), the text in Hack (MIT, Bitstream
Vera); both are served by harbour from `web/fonts/` with their licences,
Hack only in regular and bold. Square corners, lines of 2 px, no shadows,
no transitions. A bar on top of every page: the name, and in the office
the button to log out. Section titles in a box (dark on green), the forms
for something new in infoboxes (`details`): a green line around, the title
in a green bar once open. Messages pink with a bar on the left. All of it
in `harbour.css` over Pico's variables, `data-theme="dark"` always; the
style guide's light interfaces are not used. No logo of 40C3. Looked at in
headless Chromium at 390 px: login, overview, a display, a message, the
index.

## 4. The office

Status: done

Goal: an admin does everything on the phone: log in, installations and
keys, displays, admins, the own password.

- Forms and lists made for a phone's width and touch; desktop works too.
- Shows the sailors' URL of an installation (left open by plan 0008,
  part 9).

Built, and looked at by the user in a browser on 2026-12-11: one page per
thing, lists as cards instead of tables, which do not fit a phone.

- `GET /admin`: the installations as cards (key registered or not, how
  many displays), a form for a new one, the way to the admins and to the
  own password.
- `GET /admin/installations/NAME`: the captain's key, and a form to
  register it (open while there is none); what sailors follow the captain
  with, `sailor --harbour ORIGIN/api/crew/NAME`, the origin as the browser
  reached harbour (HTTPS behind the proxy), and where the captain said it
  takes them; the displays as cards and a form for a new one.
- `GET /admin/displays/NAME`: the form to change it, and to remove it
  behind a box to tick.
- `GET /admin/admins`, `GET /admin/password`: their own pages.
- Forms post to what they change (`POST /admin/installations/NAME/key`,
  `/admin/installations/NAME/displays`, `/admin/displays/NAME`,
  `/admin/displays/NAME/remove`, `/admin/admins/NAME/remove`) and send the
  browser on to the page of the installation or list. A form that fails
  comes back open, with the message and what was entered.
- An unknown installation or display is a 404 page.
- `/admin/me` and `/admin/ticket` for the phones' page stay as they were.

## 5. The public pages

Status: done

Goal: the list of displays, the display's page and the statistics in the
new design, phone first.

Built, and looked at by the user in a browser on 2026-12-11; the display's
page is the controller, part 6.

- `/`: a line on what pixelgischt is, then each display as a card: its
  title, its description as plain text with its line breaks, a button to
  play. No address of a display on the public page.
- `/stats`: a card with display and game, then a card per sailor aboard
  and per sailor of all time, the numbers as pairs (name left, value
  right) instead of tables, which do not fit a phone. It still renews
  every 10 s.

## 6. The phones' controller

Status: done

Goal: the controller in the new design: harbour's fonts and colours, its
own full-screen layout.

Built, and looked at by the user on 2026-12-12: the controller keeps its own page and its own
styles, without Pico, which would fight the controls the game places. The
styles take harbour's fonts from `/static/fonts/` and the colours of part
3: controls on the dark green with a line of the primary green inside a
dark gap, labels in Jersey 10, a held button lit in the primary colour,
outputs dark with a dimmer line, a bar's fill half see-through so its
label stays readable; square corners everywhere. The screen between games
(games on offer, lobby, settings, the name) has the boxed headings and
square buttons of the office, quiet buttons as outlines. The script is
unchanged. Looked at with sample state in headless Chromium: the lobby at
390 px, a layout in landscape at 844 × 390, the request to turn the phone.
