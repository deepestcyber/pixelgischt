# 33. harbour's web side on axum, askama and Pico

Date: 2026-12-11

## Status

Accepted

Supersedes, of [plan 0005](../development/0005-gangway-completed.md),
harbour on `tiny_http`. Builds on
[ADR 28](0028-harbour-as-the-administration.md) (harbour as the
administration).

## Context

harbour began as a small server: the phones' web app and the passing of
WebRTC offers and answers. Since ADR 28 it is the installation's
administration, with a database, admins, sessions, the office, the
displays and soon the statistics and the games. It runs on `tiny_http`,
a thread per request, with routing by hand (a `match` on the path), forms,
cookies and limits parsed and counted by hand, and its pages built with
`format!` and escaped by hand. Building the pages took long, and they look
mediocre. harbour stands on the internet, so the HTTP layer has to cope
with slow and hostile clients for years.

The admin works on site, at the event, and does so from a phone.

## Decision

- **axum on tokio** serves harbour. Routing, extractors for forms, JSON
  and the logged-in admin, and middleware for limits and timeouts come
  from axum and the tower ecosystem (`tower-http` for limits, timeouts
  and headers, `axum-extra` for cookies); HTTP itself from hyper. Only harbour
  uses tokio: the captain, gangway (sans-IO) and the sailor stay
  synchronous. The database stays `rusqlite`, called off the async
  threads.
- **askama** renders the pages: HTML templates in files, checked against
  their Rust structs when compiling, escaped by default. One base
  template carries head, styles and navigation for every page.
- **Pico CSS** is the base of the pages' styles, vendored as one file
  and served by harbour, with harbour's own stylesheet on top for
  colours, fonts and details. No build step for the web side, no CSS
  framework that needs Node.
- **Design rules**:
  - Phone first: every page works well on a phone; desktop is supported,
    but the admin is assumed to do everything on the phone.
  - A pixel style: pixel fonts and pixel design elements, clear and
    simple lines.
  - A new design: the pages as they are, the phones' controller
    included, are no basis for it. The design of 40c3 may flow in.
  - Fonts and styles are served by harbour itself; the pages load
    nothing from other hosts.
- **The phones' controller** gets the new design too, but keeps its own
  layout: it is a full-screen control, not a document, and takes harbour's
  fonts and colours, not Pico's layout.
- **Pages and URLs may change** with the move: nothing has been
  released, so the office, the public pages and their URLs follow what
  fits best, the API between harbour and captain too.

## Consequences

- Forms, cookies, limits and escaping are no longer code of harbour's
  own; the handwritten request limit and body limit become middleware.
- harbour gains a large dependency tree (tokio, hyper, tower) and builds
  longer; the other binaries do not.
- harbour's tests that speak HTTP keep working across the move; tests of
  handlers may call the router without a socket.
- A change to a page needs a build, as before; templates are not
  reloaded at run time.
