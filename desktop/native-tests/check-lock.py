#!/usr/bin/env python3
"""Check that the no-GUI harness shares the exact desktop dependency identities."""
from pathlib import Path
import tomllib

HERE = Path(__file__).resolve().parent
def read(path):
    return tomllib.loads(path.read_text(encoding="utf-8"))

desktop = read(HERE.parent / "src-tauri" / "Cargo.lock")
harness = read(HERE / "Cargo.lock")
def identity(package):
    return tuple(package.get(key) for key in ("name", "version", "source", "checksum"))
expected = {identity(package) for package in desktop["package"]}
actual = [package for package in harness["package"] if package["name"] != "uncopy-native-tests"]
missing = [identity(package) for package in actual if identity(package) not in expected]
assert not missing, f"Native harness dependency drift: {missing}"
assert read(HERE / "Cargo.toml")["package"]["version"] == read(HERE.parent / "src-tauri" / "Cargo.toml")["package"]["version"], "Harness must use the same engine version as desktop."
print(f"Verified {len(actual)} exact shared dependency identities and the desktop version.")
