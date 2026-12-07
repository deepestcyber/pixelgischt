# 18. Controllers over WebRTC, through harbour and gangway

Date: 2026-12-07

## Status

Accepted

Supersedes [ADR 15](0015-declarative-controllers.md): its
declarative controllers stay, its transport (HTTP and WebSocket to a web app
in the LAN) goes.

## Context

Players play on their smartphones, in the browser, without installing
anything ([concept](../concept.md#players-and-controllers)). Tilt sensors and
the wake lock need a secure context (HTTPS). HTTPS in the LAN needs a
certificate for a name that points into the LAN: work for the operator at
every event, and resolvers that drop such names. A self-signed certificate
asks every player to accept it, which nobody should have to.

A page loaded over HTTPS from the internet may not talk plain HTTP or
WebSocket to the LAN. It may open a WebRTC DataChannel, which is encrypted
with keys both sides exchange over the page's own server, and which finds a
direct path in the LAN by itself. The prototype in `prototypes/webrtc/`
showed this from an iPhone in the WLAN to a host on the wired LAN, with
str0m answering on the host: connected in about 300 ms, round trips of
4–6 ms, no detour over the server (results in its README).

## Decision

- **harbour** is a server on the internet, reachable over HTTPS with a
  public certificate. It serves the web app (controllers and statistics),
  passes the WebRTC offers and answers between phones and gangways, and
  takes the statistics of the displays. Game traffic never goes through it.
  It serves any number of displays; each display has a name in the URL and
  a token its gangway logs in with.
- **gangway** is a process next to the captain, in the LAN. It keeps an
  outgoing connection to harbour, answers the phones' offers with str0m,
  holds their DataChannels, and talks to the captain over TCP with postcard
  frames, like the sailors. A crash or overload in gangway does not stop the
  game. It replaces the captain's development input port.
- Phones connect to gangway as soon as the page is open. Everything a
  player does, choosing and joining a game included, goes over that
  connection: two DataChannels, one reliable and ordered for control and
  state, one unreliable and unordered for input
  ([ADR 19](0019-controller-input-as-state-at-a-fixed-rate.md)).
- Kept from ADR 15: a game describes its controller in its manifest from a
  fixed set of controls, with layout, labels and colours. The web app draws
  it; no code of the game's author runs on the phones. The game can send
  state to a player's controller: values for its controls (a bar, a
  direction, a cooldown, text), controls shown, hidden, enabled or disabled.
  Controllers of the author's own making, in a sandboxed iframe, may follow
  in an ADR of their own.
- Page and gangway check each other's version when they connect; a phone
  with an old page is asked to reload.
- Without internet there is no game: phones and gangway need harbour to
  find each other. There is no relay (TURN): if no direct path is found, the
  phone cannot play.

## Consequences

- Players scan a QR code and play on a real HTTPS page; nothing to accept,
  nothing to set up at the event. Tilt and wake lock work.
- Only phones in the display's network can play or start games; someone
  with just the URL can watch the state but not act.
- One more server to run, on the internet. It is small and carries no game
  traffic; a NixOS module comes with it.
- WebRTC needs a crate (str0m) in gangway, pinned exactly while it is before
  1.0. Its DTLS currently pulls in C code (aws-lc-rs) even with the
  `rust-crypto` feature.
- Event networks that isolate WLAN clients from the wired LAN, or block UDP
  between them, break play. Operators have to check this on site.
- iOS offers no vibration to web pages: feedback is shown, not felt.
