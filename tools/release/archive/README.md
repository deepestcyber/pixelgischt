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
- `shipyard`: starts drydock, the captain and sailors at once, for
  writing games and playing them with phones.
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

With phones, for writing a game: `./shipyard --headless games/pirates`,
or the directory of your own game, starts all three and prints a QR code
for the phones, through a dev route on pg.deepcyber.de. The game's files
are read anew when a lobby opens for it; Ctrl+C stops everything.

An installation with phones runs its captain with `--harbour` and its
sailors with `--harbour` and `--name`, and `--gang` for sailors that
collect their pixels together; harbour's admins enter the installation,
its displays and its games.

## Keeping a sailor running

A sailor once started keeps going by itself: it logs in again when its
captain is restarted or updated, however long that takes, and carries on
when nobody reads its output any more. What it cannot catch in itself,
such as being killed or running out of memory, needs whatever started it
to start it again. On a machine with systemd, as a user service:

    mkdir -p ~/.config/systemd/user
    cat > ~/.config/systemd/user/pixelgischt-sailor.service <<UNIT
    [Unit]
    Description=pixelgischt sailor
    StartLimitIntervalSec=0

    [Service]
    ExecStart=$PWD/sailor --harbour URL --name NAME
    Restart=always
    RestartSec=5

    [Install]
    WantedBy=default.target
    UNIT
    systemctl --user enable --now pixelgischt-sailor
    loginctl enable-linger

with harbour's URL for the installation and the sailor's name; the last
line keeps it running after you log out. Without systemd, a loop does
it, started so that logging out does not end it:

    nohup sh -c 'while :; do ./sailor --harbour URL --name NAME; sleep 5; done' \
        > sailor.log 2>&1 &

On NixOS, the module `services.pixelgischt-sailor` does all of this.
