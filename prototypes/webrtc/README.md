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
tests tilt, wake lock and vibration, connects, pings every 250 ms and shows
the round trip time. Drag on the pad to send stick positions on the
unreliable channel.

What to look for:

- State `connected`, and the `path:` line: the remote side should be the LAN
  address of the host, not the server's.
- RTT median and 90 % over WLAN.
- On the host, stderr of `rtc-prototype`: `packets from ...`, ICE state,
  stick rate, lost and out of order.
- On the server, `phones.log` collects every phone's report.

Test at least iOS Safari and Android Chrome.

## Local result

Headless Chromium on the same host, against 192.168.1.225: answer after
285 ms, connected after 290 ms, ICE completed 10 ms after the answer, path
"local prflx -> remote host 192.168.1.225", RTT median 1.1 ms.

## Open points

- str0m's DTLS (dimpl) still pulls in aws-lc-rs, which is C code, even with
  only the `rust-crypto` feature.
