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

## Installations

Admins keep the installations in the office. Each has a captain's key,
which an admin enters with a name to tell the captains apart, and its
displays; a display may be hidden from the front page, and its page and
join code still work. One installation may be the default
([ADR 46](adr/0046-pg-deepcyber-de-by-default-and-a-default-installation-for-sailors.md)):
`GET /api/crew` names its captain, so a sailor given harbour's address
alone, or nothing on `pg.deepcyber.de`, follows it; without a default it
answers 404. Removing an installation takes its displays, its key and
all its statistics with it and logs its captain out; the office asks for
its name to be typed.

## Join codes

While nothing is played, each display shows its join code, the QR code
that leads a phone to its page `/d/NAME`
([ADR 45](adr/0045-the-figurehead-shows-each-displays-join-code.md)). An
admin sets, on the installation's page in the office, the template of
an outside generator and the seconds each display shows its code before
the next one's turn (0 for no turns). The template is an `https` address
with `{url}` (the display's page), `{display}` (its name) and `{width}`
(the width in pixels, a third of the display's shorter side), the first
two percent-encoded. With [WYLTKM](https://github.com/deepestcyber/wyltkm):

```
https://qr.deepcyber.de/render.png?content={url}&text={display}&width={width}&border=1
```

`border=1` gives the code its quiet zone, the light margin a scanner
needs; without it, the code on the dark display does not scan. The
office shows each display's code as the template gives it. The captain
fetches the images, not harbour: the generator has to be reachable from
the captain's network, and a captain that cannot reach it shows its last
image, or a plain code of its own. The look of the codes depends on that
generator.

## Statistics

harbour keeps the installations' statistics in its database, with no end
([ADR 43](adr/0043-statistics-over-time-in-harbour-gangs-and-voyages.md)):
a row per display, sailor name and gang for each minute it reports, the
scene per display and minute, every sounding and every game played. That
stays small: 20 sailors in three gangs for an hour on drydock made 1 140
minutes and a database under 200 KB (plan
[0024](development/0024-statistics-completed.md), part 7); four days of them
make some 115 200 minutes, a few MB. `sqlite3 harbour.sqlite ".backup
FILE"` copies it while harbour runs.

`/stats`, `/api/stats/history` and `/api/stats/minutes.csv` are public,
without a login: anyone sees the sailors' names and gangs there. Admins
strike a name or a gang from the highscore on the installation's page in
the office; its numbers stay. All times there are UTC.
