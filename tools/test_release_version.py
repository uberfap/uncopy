"""Regression tests for the release metadata gate."""
from pathlib import Path
import tempfile
import unittest

from check_release_version import check


class ReleaseVersionTest(unittest.TestCase):
    def setUp(self):
        self.temp = tempfile.TemporaryDirectory()
        self.addCleanup(self.temp.cleanup)
        self.root = Path(self.temp.name)
        self.version = "0.6.0-alpha.5"
        v = self.version
        self.write("Cargo.toml", f"""
[workspace]
members = ["crates/uncopy-core", "crates/uncopy-cli", "crates/uncopy-review"]
[workspace.package]
version = "{v}"
[workspace.dependencies]
uncopy-core = {{ version = "={v}", path = "crates/uncopy-core" }}
""")
        for folder, name in (("uncopy-core", "uncopy-core"),
                             ("uncopy-cli", "uncopy"),
                             ("uncopy-review", "uncopy-review")):
            self.write(f"crates/{folder}/Cargo.toml",
                       f'[package]\nname = "{name}"\nversion.workspace = true\n')
        self.lock("Cargo.lock", ["uncopy", "uncopy-core", "uncopy-review"])
        for folder, name, deps in (
            ("gui", "uncopy-gui", ["uncopy-review"]),
            ("desktop/src-tauri", "uncopy-desktop", ["uncopy-core", "uncopy-review"]),
        ):
            self.write(f"{folder}/Cargo.toml",
                       f'[package]\nname = "{name}"\nversion = "{v}"\npublish = false\n')
            self.lock(f"{folder}/Cargo.lock", [name, *deps])
        self.changelog("Unreleased")

    def write(self, name, content):
        path = self.root / name
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_text(content, encoding="utf-8")

    def lock(self, name, packages):
        self.write(name, "\n".join(
            f'[[package]]\nname = "{p}"\nversion = "{self.version}"\n'
            for p in packages))

    def changelog(self, date):
        self.write("CHANGELOG.md", f"# Changelog\n\n## {self.version} — {date}\n\n- Changes.\n")

    def test_candidate_metadata(self):
        self.assertEqual(check(self.root), (self.version, []))

    def test_release_requires_date(self):
        self.assertTrue(check(self.root, release=True)[1])
        self.changelog("2026-12-13")
        self.assertEqual(check(self.root, release=True), (self.version, []))

    def test_invalid_calendar_date(self):
        self.changelog("2026-02-30")
        self.assertTrue(check(self.root)[1])

    def test_stale_gui_lock(self):
        path = self.root / "gui/Cargo.lock"
        path.write_text(path.read_text().replace(self.version, "0.6.0-alpha.4"),
                        encoding="utf-8")
        self.assertTrue(any("gui/Cargo.lock" in e for e in check(self.root)[1]))

    def test_stale_core_dependency_pin(self):
        path = self.root / "Cargo.toml"
        path.write_text(path.read_text().replace("=" + self.version, "=0.6.0-alpha.4"),
                        encoding="utf-8")
        self.assertTrue(any("dependency pin" in e for e in check(self.root)[1]))

    def test_stale_changelog(self):
        self.write("CHANGELOG.md", "## 0.6.0-alpha.4 — Unreleased\n")
        self.assertTrue(any("CHANGELOG.md" in e for e in check(self.root)[1]))


if __name__ == "__main__":
    unittest.main()
