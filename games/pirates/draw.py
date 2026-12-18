"""Draws the images of Pixel Pirates: python3 draw.py (writes the PNGs next to it).

Every image with several frames is a strip, frames side by side, as the manifest
expects. Directions count clockwise from east, as on the display, where y points down.

Every image on the display comes at the scales 1, 2 and 4, as NAME_1.png, NAME_2.png
and NAME_4.png: the same picture, twice or four times the size and drawn at that
resolution, not with its pixels doubled. Sizes are given at scale 1; the players choose the scale in the lobby.
"""

import math
import os
import struct
import zlib

HERE = os.path.dirname(os.path.abspath(__file__))
CLEAR = (0, 0, 0, 0)


def write(name, frames):
    """Writes `frames`, each a list of rows of RGBA tuples, as one strip."""
    height, width = len(frames[0]), len(frames[0][0])
    raw = b"".join(
        b"\0" + b"".join(bytes(frame[y][x]) for frame in frames for x in range(width))
        for y in range(height)
    )

    def chunk(kind, data):
        return struct.pack(">I", len(data)) + kind + data + struct.pack(">I", zlib.crc32(kind + data))

    head = struct.pack(">IIBBBBB", width * len(frames), height, 8, 6, 0, 0, 0)
    png = b"\x89PNG\r\n\x1a\n" + chunk(b"IHDR", head) + chunk(b"IDAT", zlib.compress(raw, 9)) + chunk(b"IEND", b"")
    with open(os.path.join(HERE, name), "wb") as f:
        f.write(png)


def frame(size, paint, scale=1):
    """A frame of `size` at `scale`, size * scale pixels square, with paint(u, v)
    giving the colour at each pixel centre, u and v measured from the frame's centre
    in pixels at scale 1."""
    c = size / 2
    n = size * scale
    return [[paint((x + 0.5) / scale - c, (y + 0.5) / scale - c) for x in range(n)] for y in range(n)]


def turned(size, count, paint, scale=1):
    """`count` frames of `size` at `scale`, paint(u, v) in the image's own frame of
    reference: u ahead, v to starboard."""
    frames = []
    for k in range(count):
        a = 2 * math.pi * k / count
        cos, sin = math.cos(a), math.sin(a)
        frames.append(frame(size, lambda dx, dy: paint(dx * cos + dy * sin, -dx * sin + dy * cos), scale))
    return frames


HULL = (150, 95, 45, 255)
DECK = (200, 150, 90, 255)
MAST = (60, 40, 20, 255)
WHITE = (240, 240, 240, 255)


def ship(sail, scale):
    def paint(u, v):
        # Sails across the hull, the mainsail wider.
        if 0 <= u < 2.5 and abs(v) <= 7:
            return WHITE if abs(v) > 5.5 else sail
        if 5.5 <= u < 7.5 and abs(v) <= 5:
            return WHITE if abs(v) > 3.5 else sail
        # The hull: square stern, pointed bow.
        if -9 <= u <= 11:
            half = 4 if u <= 2 else 4 * (11 - u) / 9
            if abs(v) <= half:
                if abs(u - 1.25) < 0.8 and abs(v) < 0.8 or abs(u - 6.5) < 0.8 and abs(v) < 0.8:
                    return MAST
                return DECK if abs(v) <= half - 1.5 and -7.5 <= u <= 9 else HULL
        return CLEAR

    return turned(24, 32, paint, scale)


def ball(scale):
    return [frame(4, lambda u, v: (210, 210, 210, 255) if u * u + v * v <= 2.1 else CLEAR, scale)]


def ring(size, count, colours, scale, filled=False):
    """An animation spreading from the centre and thinning out."""
    frames = []
    for k in range(count):
        outer = 1.5 + (size / 2 - 1.5) * (k + 1) / count
        inner = 0 if filled and k < count / 2 else outer - 1.6
        colour = colours[min(len(colours) - 1, k * len(colours) // count)]

        def paint(u, v, k=k, outer=outer, inner=inner, colour=colour):
            r = math.hypot(u, v)
            if not inner <= r <= outer:
                return CLEAR
            # Later frames keep fewer pixels: the splash falls apart.
            keep = int(u * 7 + v * 13 + 100) % (1 + k // 2) == 0
            return colour if keep else CLEAR

        frames.append(frame(size, paint, scale))
    return frames


def shield(scale):
    """A ring round a ship that cannot be hurt, blinking: shown, then gone."""
    gold, white = (255, 215, 60, 255), (255, 255, 255, 255)

    def paint(u, v):
        r = math.hypot(u, v)
        if not 13.5 <= r <= 15.5:
            return CLEAR
        # Dashed, light and gold by turns.
        part = int((math.atan2(v, u) + math.pi) / (2 * math.pi) * 16)
        return white if part % 2 else gold

    return [frame(32, paint, scale), frame(32, lambda u, v: CLEAR, scale)]


def crate(scale):
    """10 x 10 at scale 1, a frame for each power-up, in the order of main.luau:
    repair (a green cross), speed (a blue arrow), fire power (an orange ball)
    and invulnerable (a gold ring), on a wooden crate."""
    wood, edge = (170, 115, 55, 255), (90, 55, 25, 255)
    green, blue, orange, gold = (60, 220, 60, 255), (80, 150, 255, 255), (255, 130, 20, 255), (255, 215, 60, 255)
    marks = [
        lambda u, v: green if abs(u) <= 3 and abs(v) <= 1 or abs(v) <= 3 and abs(u) <= 1 else None,
        lambda u, v: blue if -1 <= u <= 3.5 and abs(v) <= (3.5 - u) * 0.7 or -3.5 <= u < -1 and abs(v) <= 1 else None,
        lambda u, v: orange if u * u + v * v <= 7.5 else None,
        lambda u, v: gold if 1.5 <= math.hypot(u, v) <= 3.3 else None,
    ]

    def paint(mark):
        def at(u, v):
            if abs(u) > 5 or abs(v) > 5:
                return CLEAR
            if abs(u) > 4 or abs(v) > 4:
                return edge
            return mark(u, v) or wood

        return at

    return [frame(10, paint(mark), scale) for mark in marks]


def splash(scale):
    return ring(12, 6, [(230, 250, 255, 255), (120, 200, 255, 255), (60, 120, 200, 255)], scale)


def blast(size, count, scale):
    return ring(size, count, [(255, 255, 200, 255), (255, 210, 40, 255), (255, 120, 20, 255), (200, 40, 20, 255), (110, 100, 100, 255)], scale, filled=True)


def bar(scale):
    """16 x 2 pixels at scale 1: green as much as the hull holds, red the rest."""
    width = 16 * scale
    frames = []
    for hp in range(11):
        row = [((60, 220, 60, 255) if x < round(width * hp / 10) else (200, 30, 30, 255)) for x in range(width)]
        frames.append([row] * (2 * scale))
    return frames


def wind(scale):
    """A wind rose with its long point where the wind blows: every point split
    lengthwise into a light and a dark half, the whole edged in black, so it
    shows on any colour."""
    light, dark, edge = (255, 255, 255, 255), (220, 40, 20, 255), (0, 0, 0, 255)

    def point(along, across, length, width):
        """Inside the point along `along` from the centre, `length` long and
        `width` wide at its root? Which half: -1, 1, or 0 outside."""
        if not 0 <= along <= length:
            return 0
        if abs(across) > width * (1 - along / length):
            return 0
        return -1 if across < 0 else 1

    def half(u, v):
        # Ahead the long point, behind a shorter one, the short ones across.
        for along, across, length, width in (
            (u, v, 10.5, 3.8),
            (-u, -v, 4.5, 2.6),
            (v, -u, 4, 1.6),
            (-v, u, 4, 1.6),
        ):
            side = point(along, across, length, width)
            if side:
                return side
        return 0

    def paint(u, v):
        side = half(u, v)
        if side:
            return light if side < 0 else dark
        if any(half(u + du, v + dv) for du, dv in ((0.9, 0), (-0.9, 0), (0, 0.9), (0, -0.9), (0.65, 0.65), (-0.65, 0.65), (0.65, -0.65), (-0.65, -0.65))):
            return edge
        return CLEAR

    return turned(23, 16, paint, scale)


def chart(columns, rows):
    """A tiny map of the display for the phones: one frame for each of
    `columns` x `rows` cells, row by row, the cell shown as a 2x2 dot within a
    border."""
    width, height = 2 * columns + 2, 2 * rows + 2
    border, sea, dot = (120, 120, 140, 255), (20, 40, 70, 255), (255, 255, 255, 255)
    frames = []
    for row in range(rows):
        for column in range(columns):
            def pixel(x, y):
                if x in (0, width - 1) or y in (0, height - 1):
                    return border
                if (x - 1) // 2 == column and (y - 1) // 2 == row:
                    return dot
                return sea
            frames.append([[pixel(x, y) for x in range(width)] for y in range(height)])
    return frames


# One colour of sail for each of the 8 ships; main.luau has them too.
SAILS = {
    "red": (220, 40, 40, 255),
    "blue": (50, 100, 240, 255),
    "green": (40, 190, 60, 255),
    "yellow": (240, 210, 30, 255),
    "orange": (245, 130, 20, 255),
    "purple": (150, 60, 210, 255),
    "cyan": (30, 200, 220, 255),
    "pink": (245, 110, 190, 255),
}

for scale in (1, 2, 4):
    for colour, sail in SAILS.items():
        write(f"ship_{colour}_{scale}.png", ship(sail, scale))
    write(f"ball_{scale}.png", ball(scale))
    write(f"splash_{scale}.png", splash(scale))
    write(f"blast_{scale}.png", blast(16, 6, scale))
    write(f"sink_{scale}.png", blast(32, 8, scale))
    write(f"bar_{scale}.png", bar(scale))
    write(f"crate_{scale}.png", crate(scale))
    write(f"shield_{scale}.png", shield(scale))
    write(f"wind_{scale}.png", wind(scale))
write("chart.png", chart(16, 9))


def icon():
    """The game's icon for the phones and harbour (ADR 35), 32 pixels square: a
    red ship heading north-east on the sea, a ball flying from its side."""
    n = 32
    sea = (20, 50, 110, 255)
    crest = (70, 120, 200, 255)
    pixels = [[crest if (x * 3 + y * 5) % 23 == 0 or (x * 7 + y * 2) % 29 == 0 else sea for x in range(n)] for y in range(n)]
    hull = ship(SAILS["red"], 1)[28]
    for y in range(24):
        for x in range(24):
            if hull[y][x][3]:
                pixels[y + 6][x + 2] = hull[y][x]
    for x, y in [(25, 22), (26, 22), (25, 23), (26, 23)]:
        pixels[y][x] = (30, 30, 30, 255)
    for x, y in [(28, 25), (29, 26), (27, 27), (30, 24)]:
        pixels[y][x] = WHITE
    return pixels


write("icon.png", [icon()])
