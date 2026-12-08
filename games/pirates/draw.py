"""Draws the images of Pixel Pirates: python3 draw.py (writes the PNGs next to it).

Every image with several frames is a strip, frames side by side, as the manifest
expects. Directions count clockwise from east, as on the display, where y points down.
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


def frame(size, paint):
    """A frame of `size`, with paint(u, v) giving the colour at each pixel centre,
    u and v measured from the frame's centre."""
    c = size / 2
    return [[paint(x + 0.5 - c, y + 0.5 - c) for x in range(size)] for y in range(size)]


def turned(size, count, paint):
    """`count` frames of `size`, paint(u, v) in the image's own frame of reference:
    u ahead, v to starboard."""
    frames = []
    for k in range(count):
        a = 2 * math.pi * k / count
        cos, sin = math.cos(a), math.sin(a)
        frames.append(frame(size, lambda dx, dy: paint(dx * cos + dy * sin, -dx * sin + dy * cos)))
    return frames


HULL = (150, 95, 45, 255)
DECK = (200, 150, 90, 255)
MAST = (60, 40, 20, 255)
WHITE = (240, 240, 240, 255)


def ship(sail):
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

    return turned(24, 32, paint)


def ball():
    return [frame(4, lambda u, v: (210, 210, 210, 255) if u * u + v * v <= 2.1 else CLEAR)]


def ring(size, count, colours, filled=False):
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

        frames.append(frame(size, paint))
    return frames


def splash():
    return ring(12, 6, [(230, 250, 255, 255), (120, 200, 255, 255), (60, 120, 200, 255)])


def blast(size, count):
    return ring(size, count, [(255, 255, 200, 255), (255, 210, 40, 255), (255, 120, 20, 255), (200, 40, 20, 255), (110, 100, 100, 255)], filled=True)


def bar():
    frames = []
    for hp in range(11):
        row = [((60, 220, 60, 255) if x < round(16 * hp / 10) else (200, 30, 30, 255)) for x in range(16)]
        frames.append([row, row])
    return frames


def wind():
    def paint(u, v):
        if -6 <= u <= 6 and abs(v) <= 0.8:
            return (150, 220, 255, 255)
        if 2 <= u <= 6.5 and abs(v) <= (6.5 - u) * 0.9:
            return (150, 220, 255, 255)
        return CLEAR

    return turned(15, 16, paint)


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

for colour, sail in SAILS.items():
    write(f"ship_{colour}.png", ship(sail))
write("ball.png", ball())
write("splash.png", splash())
write("blast.png", blast(16, 6))
write("sink.png", blast(32, 8))
write("bar.png", bar())
write("wind.png", wind())
write("chart.png", chart(16, 9))
