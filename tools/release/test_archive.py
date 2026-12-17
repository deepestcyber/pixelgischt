"""Tests of archive.py: python3 -m unittest discover -s tools/release

Building and checking a real archive takes cargo-zigbuild and minutes;
CI's release does both, `archive.py build` and `archive.py check`.
"""

import hashlib
import struct
import tarfile
import tempfile
import time
import unittest
from pathlib import Path

import archive


def elf(program_headers: list[int]) -> bytes:
    """A 64-bit little-endian ELF header with program headers of these
    types, and nothing else."""
    header = bytearray(64)
    header[:6] = b"\x7fELF\x02\x01"
    struct.pack_into("<Q", header, 0x20, 64)  # e_phoff
    struct.pack_into("<HH", header, 0x36, 56, len(program_headers))
    table = b"".join(
        struct.pack("<I", kind) + bytes(52) for kind in program_headers
    )
    return bytes(header) + table


class Pack(unittest.TestCase):
    def setUp(self):
        self.dir = Path(tempfile.mkdtemp())
        source = self.dir / "src"
        (source / "games/tracer").mkdir(parents=True)
        (source / "captain").write_bytes(b"binary")
        (source / "captain").chmod(0o700)
        (source / "games/tracer/main.luau").write_text("return {}")
        (source / "games/tracer/main.luau").chmod(0o664)
        self.files = [
            ("captain", source / "captain"),
            ("games/tracer/main.luau", source / "games/tracer/main.luau"),
        ]

    def test_packs_under_its_name_with_fixed_owners_times_and_modes(self):
        packed, _ = archive.pack(self.dir / "out", "pg-1.0.0-x", self.files)
        self.assertEqual(packed.name, "pg-1.0.0-x.tar.gz")
        with tarfile.open(packed) as tar:
            members = tar.getmembers()
            self.assertEqual([m.name for m in members], [
                "pg-1.0.0-x",
                "pg-1.0.0-x/captain",
                "pg-1.0.0-x/games",
                "pg-1.0.0-x/games/tracer",
                "pg-1.0.0-x/games/tracer/main.luau",
            ])
            modes = {m.name: m.mode for m in members}
            self.assertEqual(modes["pg-1.0.0-x/captain"], 0o755)
            self.assertEqual(modes["pg-1.0.0-x/games/tracer/main.luau"], 0o644)
            self.assertEqual(modes["pg-1.0.0-x/games"], 0o755)
            self.assertTrue(all(m.uid == 0 and m.gid == 0 for m in members))
            self.assertTrue(all(m.mtime == archive.MTIME for m in members))
            captain = tar.extractfile("pg-1.0.0-x/captain")
            self.assertEqual(captain.read(), b"binary")

    def test_comes_out_alike_on_every_run(self):
        first, _ = archive.pack(self.dir / "a", "pg", self.files)
        time.sleep(1.1)
        for _, source in self.files:
            source.touch()
        second, _ = archive.pack(self.dir / "b", "pg", self.files)
        self.assertEqual(first.read_bytes(), second.read_bytes())

    def test_writes_the_sum_as_sha256sum_does(self):
        packed, sums = archive.pack(self.dir / "out", "pg", self.files)
        digest = hashlib.sha256(packed.read_bytes()).hexdigest()
        self.assertEqual(sums.name, "pg.tar.gz.sha256")
        self.assertEqual(sums.read_text(), f"{digest}  pg.tar.gz\n")


class Interpreter(unittest.TestCase):
    def file(self, data: bytes) -> Path:
        path = Path(tempfile.mkdtemp()) / "binary"
        path.write_bytes(data)
        return path

    def test_a_static_binary_asks_for_no_loader(self):
        self.assertFalse(archive.interpreter(self.file(elf([1, 1, 2]))))

    def test_a_dynamic_binary_asks_for_one(self):
        self.assertTrue(archive.interpreter(self.file(elf([6, 3, 1]))))

    def test_what_is_not_elf_is_refused(self):
        with self.assertRaises(archive.Failed):
            archive.interpreter(self.file(b"#!/bin/sh\n"))


class Repository(unittest.TestCase):
    @unittest.skipUnless((archive.ROOT / ".git").exists(), "not in git")
    def test_the_games_are_tracked(self):
        games = archive.tracked(archive.ROOT, "games")
        self.assertIn("games/tracer/pixelgischt.toml", games)
        self.assertEqual(games, sorted(games))

    def test_every_target_has_a_system(self):
        self.assertEqual(
            sorted(archive.SYSTEMS.values()), ["aarch64-linux", "x86_64-linux"]
        )


if __name__ == "__main__":
    unittest.main()
