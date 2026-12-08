#!/usr/bin/env bash
# Plays Pixel Pirates from one keyboard, without phones: opens the game for
# players 1 and 2 and sends the keys as input lines to the captain's
# development port. The captain offers the game as "pirates".
#
#   red  (player 1): a / s / d  rudder port / amidships / starboard,
#                    q / e      fire port / starboard
#   blue (player 2): j / k / l  rudder, u / o fire
#   x quits.
#
# Usage: games/pirates/play.sh [HOST [PORT]]   (default 127.0.0.1 1341)
set -euo pipefail
host=${1:-127.0.0.1}
port=${2:-1341}

exec 3<>"/dev/tcp/$host/$port"
# The captain answers each line; nobody reads it here.
cat <&3 >/dev/null &
trap 'kill $! 2>/dev/null; stty sane' EXIT
stty -echo -icanon min 1

# Player 1 opens and starts the game; player 2 joins it while it runs.
printf 'open 1 pirates\nstart 1\njoin 2\n' >&3

echo "red: a s d, q e   blue: j k l, u o   x: quit"
while IFS= read -rsn1 key; do
	case $key in
	a) echo "1 rudder -1" ;;
	s) echo "1 rudder 0" ;;
	d) echo "1 rudder 1" ;;
	q) echo "1 port 1" ;;
	e) echo "1 starboard 1" ;;
	j) echo "2 rudder -1" ;;
	k) echo "2 rudder 0" ;;
	l) echo "2 rudder 1" ;;
	u) echo "2 port 1" ;;
	o) echo "2 starboard 1" ;;
	x) break ;;
	*) continue ;;
	esac >&3
done
