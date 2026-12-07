# WebRTC prototype for gangway

Throwaway. It answers one question: can a phone open a page over real HTTPS
on an external server, and then talk to a host on the LAN directly over a
WebRTC DataChannel, with no certificate to accept and no round trip over the
external server?

## Parts

- `server/`: the external server (Python, stdlib only). Serves the phone
  page and passes offers and answers between phones and the dock. Runs behind
  Caddy, which does HTTPS with Let's Encrypt.
- `dock/`: runs on the LAN host (Python, stdlib only). Long-polls the server
  for offers, hands them to `rtc-prototype`, posts the answers back.
- `rtc/`: `rtc-prototype` (Rust, str0m 0.26, sans-IO). Answers the offers,
  binds one UDP socket per phone on the LAN address, answers pings and counts
  stick messages.

Signalling goes over the external server; the data goes directly over the
LAN. The phone page drops its `.local` (mDNS) candidates, because str0m only
takes IP addresses; str0m learns the phone's address as a peer-reflexive
candidate from its connectivity checks instead.

## External server (NixOS behind Caddy)

`flake.nix` offers the server as a package and a NixOS module. In the
server's flake:

```nix
inputs.pg-proto.url = "path:/somewhere/pixelgischt/prototypes/webrtc";
inputs.pg-proto.inputs.nixpkgs.follows = "nixpkgs";

# in the host's modules:
imports = [ inputs.pg-proto.nixosModules.default ];
services.pg-proto = {
  enable = true;
  environmentFile = "/run/secrets/pg-proto.env";  # PROTO_TOKEN=some-secret
  virtualHost = "deck.example.org";                # adds the Caddy vhost
};
```

Options: `enable`, `package`, `port` (default 8787, on 127.0.0.1),
`environmentFile` (a string, so the token stays out of the store),
`virtualHost` (null: no Caddy config, add the `reverse_proxy` yourself).
The service runs as a dynamic user; phone reports go to
`/var/lib/pg-proto/phones.log`.

The prototype is not committed. A `git+...?dir=prototypes/webrtc` input
only works once it is; until then copy this folder to the server and use a
`path:` input.

`nix flake check` boots a VM that runs the module and plays one offer and
answer through it.

## LAN host

```sh
cd rtc && cargo build --release && cd ..
PROTO_TOKEN=some-secret python3 dock/dock.py \
    --server https://deck.example.org --display test \
    --ip 192.168.1.225 --rtc rtc/target/release/rtc-prototype
```

`--ip` is the address phones reach the host at. Prefer the wired interface;
the phones come over WLAN.

## Phone

Open `https://deck.example.org/?d=test` and tap "Connect and test". The page
tests tilt, wake lock and vibration, connects, and pings every 250 ms on both
channels: `ctl` (reliable, ordered) and `input` (unreliable, unordered).
The stick goes out on `input` 60 times a second, moved or not, the way a
game controller would send it; drag on the pad to move it, lift the finger
to centre it. `?rate=N` sets another rate (up to 120), `?rate=0` sends only
on moves, at most every 16 ms. Comparing the two shows whether steady
traffic keeps the phone's radio from dozing.

Every 10 s the page reports a window line per channel: count, median, 90 %,
99 % and max round trip in ms, and lost pings (on `input`, no pong within
2 s; on `ctl` nothing is lost, a lost packet shows as a late pong). Pongs
over 100 ms are reported one by one with the phone's clock time, at most 10
per window and channel. The page also reports when it is hidden or visible
again, because hidden pages pause their timers.

What to look for:

- State `connected`, and the `path:` line: the remote side should be the LAN
  address of the host, not the server's.
- The window lines: are the slow pongs on both channels at the same time
  (the radio slept) or only on `ctl` (a lost packet, sent again)?
- On the host, stderr of `rtc-prototype`: `packets from ...`, ICE state,
  and every 5 s the stick count, lost, out of order and the count of the
  last 5 s.
- On the server, `phones.log` collects every phone's report.

The host must reach the phones through its wired interface. A host with WLAN
and cable in the same subnet may route through WLAN; check with
`ip route get <phone ip> from <--ip>`.

Test at least iOS Safari and Android Chrome.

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
see the routing check under "Phone".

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
