#!/usr/bin/env bash
# Plays Irrpixel from the keyboard, without a phone: opens the game for
# player 1 and sends the keys as input lines to the captain's development
# port. The captain offers the game as "irrpixel".
#
#   w / a / s / d  walk up / left / down / right, until another key
#   q / e / z / c  walk up left / up right / down left / down right
#   space          stand still
#   t              set a torch down
#   x              quit
#
# Usage: games/irrpixel/play.sh [HOST [PORT]]   (default 127.0.0.1 1341)
set -euo pipefail
host=${1:-127.0.0.1}
port=${2:-1341}

exec 3<>"/dev/tcp/$host/$port"
# The captain answers each line; nobody reads it here.
cat <&3 >/dev/null &
trap 'kill $! 2>/dev/null; stty sane' EXIT
stty -echo -icanon min 1

printf 'open 1 irrpixel\nstart 1\n' >&3

# Walks one way: that button held, the others let go.
walk() {
	for button in up up_right right down_right down down_left left up_left; do
		if [ "$button" = "$1" ]; then
			echo "1 $button 1"
		else
			echo "1 $button 0"
		fi
	done
}

echo "w a s d, q e z c: walk   space: stand   t: torch   x: quit"
while IFS= read -rsn1 key; do
	case $key in
	w) walk up ;;
	a) walk left ;;
	s) walk down ;;
	d) walk right ;;
	q) walk up_left ;;
	e) walk up_right ;;
	z) walk down_left ;;
	c) walk down_right ;;
	' ' | '') walk none ;;
	t) printf '1 torch 1\n1 torch 0\n' ;;
	x) break ;;
	*) continue ;;
	esac >&3
done
