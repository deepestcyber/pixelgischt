# Running harbour

harbour speaks plain HTTP on `--listen` (by default `127.0.0.1:8787`). On
the internet it sits behind a reverse proxy, which does three things for it:

- **HTTPS.** Phones, captains and sailors reach harbour over HTTPS only;
  captains and sailors refuse plain HTTP to any host but their own
  ([plan 0015](development/0015-hardening-completed.md), part 7), as the
  sailors take the captain's pin from harbour.
- **The client's address.** The proxy appends the client's address to
  `X-Forwarded-For`, and harbour's configuration says `forwarded = true`;
  the limits per sender (offers, failed logins) then count the last entry
  of that header. Without `forwarded`, the header is ignored.
- **Whole requests.** The proxy reads each request's body in full before it
  passes the request on. harbour serves at most 256 requests at once, all
  clients together, and a request counts until its body is read; a host
  that sends many bodies slowly would otherwise hold all 256 and leave
  everyone else, the captains' `/api/dock` included, with 503
  ([security review](security/2026-12-15-review.md), finding 5). nginx
  buffers request bodies by default (`proxy_request_buffering on`); Caddy
  does not, and needs `request_buffers`.

A captain's `GET /api/dock` waits up to 25 s for an offer, so the proxy's
read timeout has to be longer than that; nginx's default of 60 s is. The
same holds for a dev route's `GET /api/dev/TOKEN/dock`.

Dev routes ([ADR 42](adr/0042-local-development-through-a-dev-route-on-harbour.md))
let game authors play their games in development from their phones
through harbour, with no account. They are off until an admin allows them
on the office's front page; forbidding them closes those open. While they
are allowed, anyone may open a route, within the limits of the
[protocol](protocol.md): routes per address and in all, offers waiting per
route, and the offers per address that hold for displays too, counted
from `X-Forwarded-For` behind the proxy like those.

## nginx

```nginx
server {
    listen 443 ssl;
    server_name harbour.example.org;
    # ssl_certificate and ssl_certificate_key as for any site

    location / {
        proxy_pass http://127.0.0.1:8787;
        proxy_set_header Host $host;
        proxy_set_header X-Forwarded-For $proxy_add_x_forwarded_for;
        # The default, said out loud: whole bodies before harbour sees them.
        proxy_request_buffering on;
        client_max_body_size 1m;
    }
}
```

## Caddy

harbour's NixOS module writes this host when `virtualHost` is set; Caddy
gets the certificate itself.

```caddy
harbour.example.org {
    # Larger bodies end here, as nginx's client_max_body_size.
    request_body {
        max_size 1MB
    }
    reverse_proxy 127.0.0.1:8787 {
        # Whole bodies before harbour sees them. More than harbour's 64 KiB,
        # so that a body too large reaches it at once and is refused.
        request_buffers 128KiB
    }
}
```

Caddy passes `Host` on and sets `X-Forwarded-For` to the client's
address by default, and waits for harbour's answer as long as it takes.

## Both

`Host` is passed on as the client sent it: a captain's login signature
covers harbour's host ([protocol](protocol.md)), and harbour checks it
against this header.

With harbour's configuration file:

```toml
forwarded = true
database = "/var/lib/pixelgischt-harbour/harbour.sqlite"
```
