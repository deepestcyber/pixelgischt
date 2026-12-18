#!/usr/bin/env python3
"""Builds and checks the release's archives (ADR 38).

    archive.py build TARGET [--out DIR]
        builds the workspace with cargo-zigbuild for TARGET, linked
        statically against musl, and packs
        pixelgischt-VERSION-SYSTEM.tar.gz with its .sha256 into DIR
        (dist/ by default)
    archive.py check ARCHIVE [--emulator COMMAND]
        unpacks ARCHIVE and checks it: the sum, every binary static and
        saying the version, and drydock, captain and a sailor from it
        drawing together; COMMAND runs binaries of another architecture,
        such as qemu-aarch64

Needs cargo with the target installed (rustup target add TARGET), zig and
cargo-zigbuild; `nix develop .#release` has the last two. Exits 1 with the
reason on standard error when something fails.
"""

import argparse
import gzip
import hashlib
import io
import os
import socket
import stat
import struct
import subprocess
import sys
import tarfile
import tempfile
import time
from pathlib import Path

import check

ROOT = check.ROOT

BINARIES = ["captain", "helm", "sailor", "harbour", "drydock", "spyglass", "shipyard"]
# The binaries that answer --version; the helm takes no options.
VERSIONED = ["captain", "sailor", "harbour", "drydock", "spyglass", "shipyard"]

# Rust's target and the system in the archive's name, as Nix says it.
SYSTEMS = {
    "x86_64-unknown-linux-musl": "x86_64-linux",
    "aarch64-unknown-linux-musl": "aarch64-linux",
}

# The time every file in the archive carries, so that it comes out alike.
MTIME = 1


class Failed(Exception):
    pass


def tracked(root: Path, path: str) -> list[str]:
    """The files git keeps under `path`, relative to `root`, sorted."""
    out = subprocess.run(
        ["git", "-C", str(root), "ls-files", "-z", "--", path],
        check=True,
        capture_output=True,
    ).stdout
    return sorted(name for name in out.decode().split("\0") if name)


def pack(
    out: Path, name: str, files: list[tuple[str, Path]]
) -> tuple[Path, Path]:
    """Packs `files`, each by its name in the archive and its source, under
    the directory `name` into `out`/`name`.tar.gz, alike on every run:
    sorted, owned by 0, dated MTIME, executables 0755 and the rest 0644.
    Writes the archive's SHA-256 beside it, as sha256sum does."""
    out.mkdir(parents=True, exist_ok=True)
    archive = out / f"{name}.tar.gz"
    raw = io.BytesIO()
    with tarfile.open(fileobj=raw, mode="w", format=tarfile.GNU_FORMAT) as tar:
        directories = sorted(
            {
                "/".join([name, *Path(inside).parts[:i]])
                for inside, _ in files
                for i in range(len(Path(inside).parts))
            }
        )
        entries = [(d, None) for d in directories] + [
            (f"{name}/{inside}", source) for inside, source in files
        ]
        for path, source in sorted(entries, key=lambda e: e[0]):
            info = tarfile.TarInfo(path)
            info.mtime = MTIME
            info.uid = info.gid = 0
            info.uname = info.gname = ""
            if source is None:
                info.type = tarfile.DIRTYPE
                info.mode = 0o755
                tar.addfile(info)
                continue
            data = source.read_bytes()
            executable = source.stat().st_mode & stat.S_IXUSR
            info.size = len(data)
            info.mode = 0o755 if executable else 0o644
            tar.addfile(info, io.BytesIO(data))
    with open(archive, "wb") as file:
        with gzip.GzipFile(filename="", mode="wb", fileobj=file, mtime=0) as gz:
            gz.write(raw.getvalue())
    digest = hashlib.sha256(archive.read_bytes()).hexdigest()
    sums = out / f"{archive.name}.sha256"
    sums.write_text(f"{digest}  {archive.name}\n")
    return archive, sums


def build(target: str, out: Path) -> Path:
    if target not in SYSTEMS:
        raise Failed(f"unknown target {target}; one of {', '.join(SYSTEMS)}")
    version = check.workspace_version((ROOT / "Cargo.toml").read_text())
    subprocess.run(
        ["cargo", "zigbuild", "--release", "--locked", "--workspace",
         "--target", target],
        cwd=ROOT,
        check=True,
    )
    built = Path(
        os.environ.get("CARGO_TARGET_DIR", ROOT / "target")
    ) / target / "release"
    files = [(binary, built / binary) for binary in BINARIES]
    files += [(path, ROOT / path) for path in tracked(ROOT, "games")]
    files += [
        ("CHANGELOG.md", ROOT / "CHANGELOG.md"),
        ("README.md", ROOT / "tools/release/archive/README.md"),
    ]
    name = f"pixelgischt-{version}-{SYSTEMS[target]}"
    archive, _ = pack(out, name, files)
    return archive


def interpreter(path: Path) -> bool:
    """Whether the ELF file at `path` asks for a dynamic loader: a program
    header PT_INTERP. A static binary, PIE or not, has none."""
    data = path.read_bytes()
    if data[:4] != b"\x7fELF" or data[4] != 2 or data[5] != 1:
        raise Failed(f"{path.name} is not a 64-bit little-endian ELF file")
    phoff, = struct.unpack_from("<Q", data, 0x20)
    phentsize, phnum = struct.unpack_from("<HH", data, 0x36)
    for i in range(phnum):
        kind, = struct.unpack_from("<I", data, phoff + i * phentsize)
        if kind == 3:  # PT_INTERP
            return True
    return False


def free_port() -> int:
    with socket.socket() as s:
        s.bind(("127.0.0.1", 0))
        return s.getsockname()[1]


def drawn(control: int) -> int:
    """The pixels drydock counted, from STATS on its control port."""
    with socket.create_connection(("127.0.0.1", control), timeout=5) as s:
        s.sendall(b"STATS\n")
        line = s.makefile().readline()
    for field in line.split():
        if field.startswith("pixels="):
            return int(field.split("=", 1)[1])
    return 0


def check_archive(archive: Path, emulator: list[str], within: float) -> None:
    sums = archive.with_name(archive.name + ".sha256")
    want = sums.read_text().split()[0]
    if hashlib.sha256(archive.read_bytes()).hexdigest() != want:
        raise Failed(f"{archive.name} does not match {sums.name}")
    version = check.workspace_version((ROOT / "Cargo.toml").read_text())
    with tempfile.TemporaryDirectory() as unpacked:
        with tarfile.open(archive) as tar:
            tar.extractall(unpacked, filter="data")
        (inside,) = Path(unpacked).iterdir()
        for binary in BINARIES:
            if interpreter(inside / binary):
                raise Failed(f"{binary} is not static")
        for binary in VERSIONED:
            said = subprocess.run(
                [*emulator, str(inside / binary), "--version"],
                check=True, capture_output=True, text=True,
            ).stdout.strip()
            if said != f"{binary} {version}":
                raise Failed(f"{binary} says {said!r}, not {version}")
        draw(inside, emulator, within)


def draw(inside: Path, emulator: list[str], within: float) -> None:
    """Runs drydock, captain and a sailor from `inside` until the sailor has
    drawn, at most `within` seconds."""
    display, control, sailors, input_ = (free_port() for _ in range(4))
    home = inside / "home"
    home.mkdir()
    helm = inside / "helm"
    if emulator:
        # The captain starts the helm itself, through the emulator too.
        wrapper = inside / "helm-emulated"
        wrapper.write_text(f'#!/bin/sh\nexec {" ".join(emulator)} {helm} "$@"\n')
        wrapper.chmod(0o755)
        helm = wrapper
    env = {**os.environ, "HOME": str(home)}
    commands = [
        ["drydock", "--headless", "--listen", f"127.0.0.1:{display}",
         "--control", f"127.0.0.1:{control}"],
        ["captain", "--helm", str(helm), "--display",
         f"hall=127.0.0.1:{display}", "--listen", f"127.0.0.1:{sailors}",
         "--input", f"127.0.0.1:{input_}"],
        ["sailor", "--captain", f"127.0.0.1:{sailors}", "--plain"],
    ]
    running = []
    try:
        for binary, *args in commands:
            running.append(subprocess.Popen(
                [*emulator, str(inside / binary), *args],
                cwd=inside, env=env,
            ))
            time.sleep(2 if emulator else 1)
        deadline = time.monotonic() + within
        while time.monotonic() < deadline:
            time.sleep(1)
            try:
                pixels = drawn(control)
            except OSError:
                continue
            print(f"archive: drawn {pixels}", flush=True)
            if pixels > 10_000:
                return
        raise Failed("the sailor drew nothing")
    finally:
        for process in running:
            process.terminate()
        for process in running:
            process.wait()


def main(argv: list[str]) -> int:
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    commands = parser.add_subparsers(dest="command", required=True)
    building = commands.add_parser("build", help="build and pack")
    building.add_argument("target", choices=sorted(SYSTEMS))
    building.add_argument("--out", type=Path, default=ROOT / "dist")
    checking = commands.add_parser("check", help="check an archive")
    checking.add_argument("archive", type=Path)
    checking.add_argument("--emulator", default="", help="such as qemu-aarch64")
    checking.add_argument("--within", type=float, default=60, help="seconds")
    args = parser.parse_args(argv)
    try:
        if args.command == "build":
            print(build(args.target, args.out))
        else:
            check_archive(args.archive, args.emulator.split(), args.within)
    except (Failed, OSError, subprocess.CalledProcessError, check.Failed) as e:
        print(f"archive: {e}", file=sys.stderr)
        return 1
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
