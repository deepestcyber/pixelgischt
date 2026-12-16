#!/usr/bin/env python3
"""Checks a release against the workspace's version and the changelog.

    check.py                 the changelog is well formed
    check.py vX.Y.Z          the tag is the workspace's version, and the
                             changelog has a section for it
    check.py --notes vX.Y.Z  as above, then prints that section's text,
                             for the release's description

Run from anywhere; it reads Cargo.toml and CHANGELOG.md at the root, or
under --root. Exits 1 with the reason on standard error when a check
fails. ADR 38 says what a release is.
"""

import argparse
import re
import sys
import tomllib
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]

TAG = re.compile(r"v(0|[1-9]\d*)\.(0|[1-9]\d*)\.(0|[1-9]\d*)")
# "## [Unreleased]" or "## [1.2.3] - 2026-12-16"
HEADING = re.compile(r"## \[([^\]]+)\](?: - (\d{4}-\d{2}-\d{2}))?\s*")
VERSION = re.compile(r"(0|[1-9]\d*)\.(0|[1-9]\d*)\.(0|[1-9]\d*)")


class Failed(Exception):
    pass


def workspace_version(cargo_toml: str) -> str:
    try:
        return tomllib.loads(cargo_toml)["workspace"]["package"]["version"]
    except (tomllib.TOMLDecodeError, KeyError) as e:
        raise Failed(f"Cargo.toml: no [workspace.package] version ({e})")


def sections(changelog: str) -> list[tuple[str, str | None, str]]:
    """The changelog's sections, in order: name, date, text."""
    found = []
    for line in changelog.splitlines():
        if line.startswith("## "):
            heading = HEADING.fullmatch(line)
            if not heading:
                raise Failed(f"CHANGELOG.md: a heading not understood: {line!r}")
            found.append((heading[1], heading[2], []))
        elif found:
            found[-1][2].append(line)
    return [(name, date, "\n".join(text).strip()) for name, date, text in found]


def check_changelog(changelog: str) -> list[tuple[str, str | None, str]]:
    """The sections, once they are well formed: `Unreleased` first and
    undated, then versions with dates, newest first, each once."""
    found = sections(changelog)
    if not found or found[0][0] != "Unreleased":
        raise Failed("CHANGELOG.md: the first section must be [Unreleased]")
    if found[0][1] is not None:
        raise Failed("CHANGELOG.md: [Unreleased] has no date")
    previous = None
    for name, date, text in found[1:]:
        if not VERSION.fullmatch(name):
            raise Failed(f"CHANGELOG.md: [{name}] is not a version X.Y.Z")
        if date is None:
            raise Failed(f"CHANGELOG.md: [{name}] needs its date, YYYY-MM-DD")
        if not text:
            raise Failed(f"CHANGELOG.md: [{name}] says nothing")
        key = tuple(int(n) for n in name.split("."))
        if previous is not None and key >= previous:
            raise Failed(f"CHANGELOG.md: [{name}] is not older than the one above")
        previous = key
    return found


def check_release(tag: str, cargo_toml: str, changelog: str) -> str:
    """The text of the tag's section, once tag, version and changelog agree."""
    if not TAG.fullmatch(tag):
        raise Failed(f"{tag!r} is not a tag vX.Y.Z")
    version = tag[1:]
    if (workspace := workspace_version(cargo_toml)) != version:
        raise Failed(f"the tag says {version}, Cargo.toml says {workspace}")
    found = check_changelog(changelog)
    if len(found) < 2 or found[1][0] != version:
        raise Failed(f"CHANGELOG.md: [{version}] must come right after [Unreleased]")
    return found[1][2]


def main(argv: list[str]) -> int:
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument("tag", nargs="?", help="the release's tag, vX.Y.Z")
    parser.add_argument("--notes", action="store_true", help="print the section")
    parser.add_argument("--root", type=Path, default=ROOT, help="the workspace")
    args = parser.parse_args(argv)
    if args.notes and not args.tag:
        parser.error("--notes needs the tag")
    try:
        changelog = (args.root / "CHANGELOG.md").read_text()
        if args.tag:
            cargo_toml = (args.root / "Cargo.toml").read_text()
            notes = check_release(args.tag, cargo_toml, changelog)
            if args.notes:
                print(notes)
        else:
            check_changelog(changelog)
    except (Failed, OSError) as e:
        print(f"release check: {e}", file=sys.stderr)
        return 1
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
