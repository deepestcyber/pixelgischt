# WebRTC prototype for gangway

A throwaway prototype answered one question before gangway was built
([plan 0005](../development/0005-gangway-completed.md)): can a phone open a
page over real HTTPS on an external server, and then talk to a host on the
LAN directly over a WebRTC DataChannel, with no certificate to accept and no
round trip over the external server? It led to
[ADR 18](../adr/0018-controllers-over-webrtc-through-harbour-and-gangway.md)
and [ADR 19](../adr/0019-controller-input-as-state-at-a-fixed-rate.md).

Its code lived in `prototypes/webrtc/` until plan 0027 removed it; the
commit before that removal has it (`git log -- prototypes/webrtc`): an external server (Python, stdlib only, behind Caddy) that
served the phone page and passed offers and answers; a dock on the LAN host
that long-polled the server for offers; and `rtc-prototype` (Rust, str0m
0.26, sans-IO), which answered the offers, bound one UDP socket per phone on
the LAN address, answered pings and counted stick messages. Signalling went
over the external server, the data directly over the LAN. The phone page
dropped its `.local` (mDNS) candidates, because str0m only takes IP
addresses; str0m learned the phone's address as a peer-reflexive candidate
from its connectivity checks instead.

## Results

All tests on 2026-12-07, against a host on the LAN with the server on an
external NixOS host behind Caddy. Each phone run is a single run with one
phone in one WLAN; the numbers point the same way, but they are not a
statistic.

### Local

Headless Chromium on the same host, against 192.168.1.225: answer after
285 ms, connected after 290 ms, ICE completed 10 ms after the answer, path
"local prflx -> remote host 192.168.1.225", RTT median 1.1 ms.

### iPhone, Safari (iOS 18.7)

Features: secure context, tilt (after the permission prompt) and the wake
lock work. The Vibration API is not offered: no haptics from a web page on
iOS.

Connection: answer about 240–280 ms after the tap, connected 30–200 ms
later. The path is direct on the LAN (phone 192.168.1.233 to the host's
wired address); only signalling goes over the external server. Safari
hides the addresses in `getStats`, the host log shows them.

**First run, host routed through its own WLAN.** The host had WLAN and
cable in the same subnet, and the route to the phones went through WLAN,
even for packets from the wired address. Two radio hops: median rising from
6 to 31 ms, spikes up to 11.8 s, one ICE disconnect. Not representative;
the host must reach the phones over its cable, not its own WLAN.

**Pings and stick on moves only, wired host, about 7 min.** Median 4–5 ms
per window, 90 % 6–13 ms, nothing lost. 24 pongs over 100 ms (max 307 ms),
in clusters (9 in 11 s). Each slow pong came on both channels at once with
the same number, so the whole radio path stood still; it was not a lost
packet sent again. Windows with much dragging had no slow pongs.

**Fixed stick rate against moves only**, two runs a few minutes apart,
without dragging:

|                      | stick at 60 Hz (~4.7 min) | moves only (~5.6 min) |
| -------------------- | ------------------------- | --------------------- |
| median per window    | 4–5 ms                    | 5–7 ms                |
| pings over 100 ms    | 4 (0.85/min)              | 22 (3.9/min)          |
| max                  | 187 ms                    | 462 ms                |
| pings lost on input  | 0                         | 5                     |
| stick lost           | 3 of 14 039, 4 reordered  | (none sent)           |

Steady traffic keeps the phone's radio awake: fewer and shorter stalls,
fewer lost packets, a lower median. Where a ping on `input` was lost, the
same ping on `ctl` took 366–462 ms: SCTP sent it again, which costs about
250–350 ms on top.

Safari ran `setInterval(send, 1000 / 60)` at exactly 50 per second, not 60.

### What follows for gangway

- The phone sends its input state at a fixed rate, all the time, not only
  on change. It keeps the radio awake and gives the captain a fresh state.
  Battery cost not measured.
- Input goes on an unreliable, unordered channel. A lost packet costs
  250–350 ms on the reliable one; on the unreliable one the next message
  replaces it 20 ms later.
- The captain drops messages older than the newest it has seen (sequence
  number) and holds the last value through gaps.
- The reliable channel carries what is not urgent: joining, game state,
  text.
- Games must cope with rare stalls of 100–200 ms, even at a fixed rate.
- The rate cannot rely on `setInterval`; a game page should send on
  `requestAnimationFrame` or carry sequence number and time stamp.

## Open points

- Android Chrome.
- Several phones at once.
- Captain to phone at a fixed rate; only the ping echo at 4 Hz was tested.
- str0m's DTLS (dimpl) still pulls in aws-lc-rs, which is C code, even with
  only the `rust-crypto` feature.
