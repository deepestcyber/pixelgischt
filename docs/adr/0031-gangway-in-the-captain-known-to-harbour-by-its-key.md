# 31. gangway in the captain, known to harbour by its key

Date: 2026-12-09

## Status

Accepted

Supersedes, of [ADR 18](0018-controllers-over-webrtc-through-harbour-and-gangway.md),
gangway as a process of its own and its TCP connection to the captain; of
[ADR 28](0028-harbour-as-the-administration.md), the installation's token
for the processes in the LAN; of
[ADR 29](0029-sailors-find-the-captain-through-harbour.md), the fingerprint
of the captain's certificate, which becomes the fingerprint of its key.
Their other decisions stand.

## Context

gangway is a process next to the captain and talks to it over plain TCP
(port 1342), without a login. Whoever reaches that port can send the
captain any request, `End` included, and so get past the operator ticket
of ADR 28, which gangway checks. The sailors' connection (1339) is plain
as well, and anyone in the network can pose as the captain to them.

ADR 18 kept gangway apart so that a crash or an overload in it does not
stop the game, and because str0m is young. Neither needs a process of its
own: str0m and its DTLS (dimpl) are Rust, and the C below them (aws-lc-rs)
only does cryptography and parses nothing from a phone. The phones are in
the event's network, found through the display's QR code, and what they
send is JSON parsed with serde. The real danger from a phone is load:
memory, CPU, a panic. Each can be bounded inside the captain. A process of
its own costs a port, a login on it, its own identity towards harbour, one
more thing to start, and a serialised hop for every input.

Every part of an installation logs in to harbour with one token today, a
shared secret copied onto each computer that runs a part. harbour has a
public certificate and is the anchor of trust for the phones' WebRTC
already; it can anchor the captain too, if it knows something only the
captain holds.

TLS needs a certificate on the captain; the question is how a sailor
tells the right one. Three ways do not fit:

- Pinning the fingerprint of the whole certificate (ADR 29) is as safe,
  but the certificate then has to be kept and may never change, and
  harbour has to hold it next to whatever the captain logs in with.
- harbour as a certificate authority for the captains would hold a
  secret whose theft lets anyone pose as any captain, and needs expiry,
  renewal and revocation. A certificate checked the usual way names the
  captain's address, which changes at every event. And a sailor asks
  harbour at every connection anyway, so an authority tells it nothing
  new.
- A public certificate authority needs a DNS name per captain pointing
  into the LAN, which resolvers drop (ADR 18).

Pinning the public key keeps one mark of the captain, the same for its
login and for its TLS, lets the certificate and the address change
freely, and leaves no secret in harbour. A stolen key is replaced by an
admin, as a certificate would be revoked.

## Decision

- **gangway runs in the captain.** The `gangway` crate stays a library;
  the captain starts its threads (the dock towards harbour, one per phone)
  and exchanges hails, boards and the state for the phones with them over
  channels in the process. The `gangway` binary, port 1342 and the TCP
  side in the captain go.
- **The phones are bounded** inside the captain:
  - at most 64 phones at once; further offers are not answered;
  - a limit on the size of each message and on the rate of messages per
    phone; a phone over it is dropped;
  - bounded channels between the phones' threads and the game loop, so a
    slow game loop drops input instead of piling it up;
  - a panic ends only the thread of that phone: panics unwind (no
    `panic = "abort"`), and no lock is held across a call into str0m;
  - the game loop keeps its tick whatever the phones do.
- **The captain has a key pair**, Ed25519, made at its first start and
  kept as PKCS#8 in one file; it is the captain's only state. The path is
  given with `--key PATH` or `key` in the configuration, like the
  statistics file, and is `$XDG_STATE_HOME/pixelgischt/captain.key`
  otherwise (`~/.local/state/pixelgischt/captain.key` without that
  variable); a NixOS module would put it in the unit's state directory.
  The captain makes the file with mode 0600 in a directory with mode
  0700, writing it under another name first and renaming it, and refuses
  to start when others may read it. `captain key` prints the public key.
  The private key never leaves the captain's computer, except when it is
  moved to the captain's next computer.
- **An admin registers the captain's public key** with its installation
  in harbour's web interface, in place of making a token; a new key
  replaces the old one and ends the old one's sessions. harbour stores
  public keys only.
- **The captain logs in with a signed challenge.** It asks harbour for a
  challenge (32 random bytes, valid 60 seconds, good once), signs it
  together with a fixed context string and harbour's origin, and sends the
  signature with its public key. harbour checks it against the registered
  key and answers with a session for that installation, a bearer token
  that lives in harbour's memory; when harbour forgets it or it ends, the
  captain logs in again. Every call to harbour that took the token takes
  the session.
- **The captain's TLS certificate** is self-signed with that key (rcgen)
  and made anew at each start; it is not kept, and nobody registers it.
  **Sailors pin the key**, not the certificate and not a certificate
  authority: harbour gives, at `/api/crew/INSTALLATION`,
  the captain's address and the SHA-256 of its registered public key
  (SubjectPublicKeyInfo); a sailor takes the captain's certificate only if
  its key has that hash. The captain tells harbour only its address; the
  key harbour knows. With `--captain`, a sailor is given the hash on the
  command line, or connects without TLS when that is chosen explicitly.
- **Sailors need no login**: anyone may add a computer to the crew
  ([concept](../concept.md)). The TLS protects the sailors, which can no
  longer be sent to a false captain.
- **aws-lc-rs is the cryptography everywhere**: rustls (captain, sailor,
  ureq), str0m's DTLS and rcgen use it as provider, and the captain and
  harbour use it directly to sign and to verify. No second provider.
- **The input port for development stays plain** and is meant for this
  host only; the captain warns when it listens on anything but loopback.

## Consequences

- No port and no login between gangway and captain left to attack; the
  operator ticket of ADR 28 is redeemed by the captain itself, and nothing
  in the LAN can send it requests past the ticket.
- No shared secret to copy: each captain holds its own key, and harbour's
  database holds nothing that lets anyone dock. A stolen key file lets
  its thief act as the captain until an admin registers a new key.
- One process less to start, in the NixOS module and at the event, and no
  serialised hop for the input.
- A phone can no longer crash the game, but the bounds have to be right:
  a fault the bounds miss (memory, a busy loop, an abort in C) takes the
  game down with it. The bounds need tests of their own.
- gangway can no longer be restarted alone: an update of gangway, or of
  the web app whose version it checks, restarts the captain and ends the
  game running.
- The captain needs the internet at start to log in, as gangway did; the
  connections already made stand when it goes.
- Changing a captain's computer means registering its new key, or moving
  the key file with it.
- The protocol between harbour and the installation changes: a challenge
  and a login in place of the token, the key's hash in place of the
  certificate's fingerprint, and harbour's database gets the public key
  in place of the token's hash ([protocol](../protocol.md)).
- Dependencies: aws-lc-rs directly, agreed for this; rustls, rcgen and
  sha2 as agreed for ADR 29. aws-lc-rs was in the build already, through
  str0m.
