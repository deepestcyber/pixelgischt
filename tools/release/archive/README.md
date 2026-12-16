# pixelgischt

Games on a contested Pixelflut display, where the other clients' pixels
are the fog the game is played in. Source, docs and the changelog's
history: <https://github.com/deepestcyber/pixelgischt>.

These binaries are linked statically and run on any Linux of this
archive's architecture. Each says what it takes with `--help`.

- `captain`: runs the game and directs the sailors. `helm` runs the game
  for it and must stay in the same directory.
- `sailor`: draws on the display for the captain; bring as many as the
  display takes.
- `harbour`: the server on the internet that phones and installations
  find each other through.
- `drydock`: a simulated, contested display for trying things out; here
  only with `--headless`, as its window needs X11 libraries a static
  binary cannot load.
- `spyglass`: shows what sailors and captain say to each other.
- `games/`: the games that come with it.

## Trying it on one machine

In this directory, in three terminals:

    ./drydock --headless
    ./captain --display hall=127.0.0.1:1337
    ./sailor --captain 127.0.0.1:1339 --plain

The captain plays Tracer while nothing else is played. drydock writes
screenshots on demand: send `SCREENSHOT` to port 1338, for example with
`echo SCREENSHOT | nc 127.0.0.1 1338`, and open the PNG whose path comes
back. Input for the game comes as lines on port 1341; see
`./captain --help`.

An installation with phones runs its captain with `--harbour` and its
sailors with `--harbour` and `--name`; harbour's admins enter the
installation, its displays and its games.
