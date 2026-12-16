"""Tests of check.py: python3 -m unittest discover -s tools/release"""

import contextlib
import io
import tempfile
import unittest
from pathlib import Path

import check

CARGO = '[workspace]\nmembers = ["crates/*"]\n\n[workspace.package]\nversion = "0.2.0"\n'

CHANGELOG = """# Changelog

Intro.

## [Unreleased]

## [0.2.0] - 2026-12-20

### Added

- Something new.

## [0.1.0] - 2026-12-16

- The first.
"""


def failure(f, *args):
    try:
        f(*args)
    except check.Failed as e:
        return str(e)
    raise AssertionError("it did not fail")


class Changelog(unittest.TestCase):
    def test_reads_the_sections_in_order(self):
        found = check.check_changelog(CHANGELOG)
        self.assertEqual([(n, d) for n, d, _ in found], [
            ("Unreleased", None),
            ("0.2.0", "2026-12-20"),
            ("0.1.0", "2026-12-16"),
        ])
        self.assertEqual(found[1][2], "### Added\n\n- Something new.")
        self.assertEqual(found[0][2], "")

    def test_only_unreleased_is_fine(self):
        check.check_changelog("# Changelog\n\n## [Unreleased]\n\n- Soon.\n")

    def test_refuses_what_is_not_well_formed(self):
        for text, reason in [
            ("# Changelog\n", "first section"),
            ("## [0.1.0] - 2026-12-16\n- x\n", "first section"),
            ("## [Unreleased] - 2026-12-16\n", "no date"),
            ("## Unreleased\n", "not understood"),
            ("## [Unreleased]\n## [0.1] - 2026-12-16\n- x\n", "not a version"),
            ("## [Unreleased]\n## [0.1.0]\n- x\n", "needs its date"),
            ("## [Unreleased]\n## [0.1.0] - 2026-12-16\n", "says nothing"),
            (
                "## [Unreleased]\n## [0.1.0] - 2026-12-16\n- a\n## [0.2.0] - 2026-12-20\n- b\n",
                "not older",
            ),
            (
                "## [Unreleased]\n## [0.1.0] - 2026-12-16\n- a\n## [0.1.0] - 2026-12-16\n- b\n",
                "not older",
            ),
        ]:
            with self.subTest(text=text):
                self.assertIn(reason, failure(check.check_changelog, text))


class Release(unittest.TestCase):
    def test_gives_the_tags_section(self):
        notes = check.check_release("v0.2.0", CARGO, CHANGELOG)
        self.assertEqual(notes, "### Added\n\n- Something new.")

    def test_the_tag_must_be_the_version(self):
        self.assertIn(
            "Cargo.toml says 0.2.0", failure(check.check_release, "v0.3.0", CARGO, CHANGELOG)
        )

    def test_the_tag_must_look_like_one(self):
        for tag in ["0.2.0", "v0.2", "v0.2.0-rc1", "v00.2.0", "release"]:
            with self.subTest(tag=tag):
                self.assertIn("not a tag", failure(check.check_release, tag, CARGO, CHANGELOG))

    def test_the_section_must_be_the_newest(self):
        older = CARGO.replace("0.2.0", "0.1.0")
        self.assertIn(
            "right after [Unreleased]", failure(check.check_release, "v0.1.0", older, CHANGELOG)
        )
        unreleased = "## [Unreleased]\n\n- 0.2.0 not yet moved.\n"
        self.assertIn(
            "right after [Unreleased]",
            failure(check.check_release, "v0.2.0", CARGO, unreleased),
        )

    def test_cargo_toml_must_have_a_version(self):
        self.assertIn(
            "no [workspace.package] version",
            failure(check.check_release, "v0.2.0", "[workspace]\n", CHANGELOG),
        )


class Main(unittest.TestCase):
    def run_main(self, files, *argv):
        with tempfile.TemporaryDirectory() as root:
            for name, text in files.items():
                Path(root, name).write_text(text)
            out, err = io.StringIO(), io.StringIO()
            with contextlib.redirect_stdout(out), contextlib.redirect_stderr(err):
                code = check.main([*argv, "--root", root])
            return code, out.getvalue(), err.getvalue()

    def test_prints_the_notes(self):
        files = {"Cargo.toml": CARGO, "CHANGELOG.md": CHANGELOG}
        code, out, err = self.run_main(files, "--notes", "v0.2.0")
        self.assertEqual((code, out, err), (0, "### Added\n\n- Something new.\n", ""))

    def test_says_why_it_fails(self):
        files = {"Cargo.toml": CARGO, "CHANGELOG.md": CHANGELOG}
        code, out, err = self.run_main(files, "v0.9.0")
        self.assertEqual((code, out), (1, ""))
        self.assertIn("the tag says 0.9.0", err)
        code, _, err = self.run_main({}, "v0.2.0")
        self.assertEqual(code, 1)
        self.assertIn("CHANGELOG.md", err)

    def test_without_a_tag_checks_the_changelog_only(self):
        self.assertEqual(self.run_main({"CHANGELOG.md": CHANGELOG})[0], 0)
        self.assertEqual(self.run_main({"CHANGELOG.md": "# Changelog\n"})[0], 1)


class TheRepository(unittest.TestCase):
    def test_its_changelog_is_well_formed(self):
        check.check_changelog((check.ROOT / "CHANGELOG.md").read_text())


if __name__ == "__main__":
    unittest.main()
