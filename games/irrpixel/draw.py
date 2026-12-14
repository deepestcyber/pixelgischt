"""Draws the images of Irrpixel: python3 draw.py (writes the PNGs next to it).

Every image with several frames is a strip, frames side by side, as the manifest
expects.
"""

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


def frame(width, height, paint):
    return [[paint(x, y) for x in range(width)] for y in range(height)]


TILE = 8
SCALES = [1, 2, 3, 4]


def floor(x, y):
    # Dark earth, a little uneven.
    shade = ((x * 7 + y * 13) % 5) * 4
    return (60 + shade, 46 + shade, 32 + shade, 255)


def wall(x, y):
    # Stone blocks in rows, mortar between them.
    row = y // 4
    if y % 4 == 3 or (x + 4 * (row % 2)) % TILE == 7:
        return (80, 80, 90, 255)
    return (150, 150, 165, 255)


def exit_(x, y):
    # A bright green door, lighter at its heart.
    if 2 <= x <= 5 and 2 <= y <= 5:
        return (170, 255, 170, 255)
    return (40, 200, 80, 255)


PLAYER = [
    ".YYY.",
    "YYYYY",
    "YDYDY",
    "YYYYY",
    ".Y.Y.",
]

FLAMES = [
    [".r.", "ryr", ".o."],
    ["r..", "oyr", ".o."],
    ["..r", "ryo", ".o."],
]

COLOURS = {
    "Y": (255, 210, 60, 255),
    "D": (90, 50, 10, 255),
    "r": (230, 60, 20, 255),
    "o": (255, 140, 20, 255),
    "y": (255, 240, 120, 255),
    ".": CLEAR,
}

FONT = {
    "0": ["111", "101", "101", "101", "111"],
    "1": ["010", "110", "010", "010", "111"],
    "2": ["111", "001", "111", "100", "111"],
    "3": ["111", "001", "111", "001", "111"],
    "4": ["101", "101", "111", "001", "001"],
    "5": ["111", "100", "111", "001", "111"],
    "6": ["111", "100", "111", "101", "111"],
    "7": ["111", "001", "001", "001", "001"],
    "8": ["111", "101", "111", "101", "111"],
    "9": ["111", "101", "111", "001", "111"],
    ":": ["000", "010", "000", "010", "000"],
}
SCALE = 3


def glyph(rows):
    """A character of the font, SCALE times, on black with a border of a pixel
    left and right and two above and below."""

    def paint(x, y):
        u, v = (x - 1) // SCALE, (y - 2) // SCALE
        if 0 <= u < 3 and 0 <= v < 5 and x >= 1 and y >= 2 and rows[v][u] == "1":
            return (240, 240, 240, 255)
        return (0, 0, 0, 255)

    return frame(3 * SCALE + 2, 5 * SCALE + 4, paint)


def picture(rows):
    return [[COLOURS[c] for c in row] for row in rows]


def scaled(frame, k):
    """`frame` k times as large, each pixel a block."""
    return [[pixel for pixel in row for _ in range(k)] for row in frame for _ in range(k)]


# The maze's pictures at each scale the game may choose, so that the maze
# keeps about the same number of rooms on a large display as on a small one.
for k in SCALES:
    tiles = [frame(TILE, TILE, floor), frame(TILE, TILE, wall), frame(TILE, TILE, exit_)]
    write(f"tiles_{k}.png", [scaled(f, k) for f in tiles])
    write(f"player_{k}.png", [scaled(picture(PLAYER), k)])
    write(f"torch_{k}.png", [scaled(picture(f), k) for f in FLAMES])
    write(f"digits_{k}.png", [scaled(glyph(FONT[c]), k) for c in "0123456789:"])


def icon():
    """The game's icon for the phones and harbour (ADR 35), 32 pixels square: a
    corner of the maze lit round the player and a torch, the green door at the
    edge, all else in the dark."""
    plan = ["WWEW", "W..W", "W.WW", "W..W"]
    paint = {"W": wall, ".": floor, "E": exit_}
    pixels = [[paint[plan[y // TILE][x // TILE]](x % TILE, y % TILE) for x in range(4 * TILE)] for y in range(4 * TILE)]
    lights = [(12, 20, 15), (19, 28, 10)]  # x, y, reach
    for y in range(4 * TILE):
        for x in range(4 * TILE):
            lit = max(max(0.0, 1 - ((x - lx) ** 2 + (y - ly) ** 2) ** 0.5 / reach) for lx, ly, reach in lights)
            if plan[y // TILE][x // TILE] == "E":
                lit = max(lit, 0.8)
            r, g, b, a = pixels[y][x]
            k = min(1.0, lit * 1.6)
            pixels[y][x] = (round(r * k), round(g * k), round(b * k), a)
    for sprite, (left, top) in [(picture(PLAYER), (10, 18)), (picture(FLAMES[0]), (18, 26))]:
        for v, row in enumerate(sprite):
            for u, colour in enumerate(row):
                if colour[3]:
                    pixels[top + v][left + u] = colour
    return pixels


write("icon.png", [icon()])
