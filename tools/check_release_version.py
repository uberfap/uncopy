#!/usr/bin/env python3
"""Check release version consistency without building or accessing the network."""
import argparse
import datetime
from pathlib import Path
import re
import sys
import tomllib


def read_toml(root, path):
    with (root / path).open("rb") as file:
        return tomllib.load(file)


def check(root, release=False):
    errors = []

    def expect(actual, expected, label):
        if actual != expected:
            errors.append(f"{label}: expected {expected!r}, got {actual!r}")

    workspace = read_toml(root, "Cargo.toml")["workspace"]
    version = workspace["package"]["version"]
    expect(workspace["dependencies"]["uncopy-core"]["version"], "=" + version,
           "workspace dependency pin")
    names = set()
    for member in workspace["members"]:
        package = read_toml(root, f"{member}/Cargo.toml")["package"]
        declared = package["version"]
        effective = version if declared == {"workspace": True} else declared
        expect(effective, version, member)
        names.add(package["name"])

    def lock_versions(path, expected_names):
        packages = read_toml(root, path)["package"]
        for name in sorted(expected_names):
            versions = [p["version"] for p in packages
                        if p["name"] == name and "source" not in p]
            expect(versions, [version], f"{path}: {name}")

    lock_versions("Cargo.lock", names)
    for folder, name, dependencies in (
        ("gui", "uncopy-gui", {"uncopy-review"}),
        ("desktop/src-tauri", "uncopy-desktop", {"uncopy-core", "uncopy-review"}),
    ):
        package = read_toml(root, f"{folder}/Cargo.toml")["package"]
        expect(package["name"], name, folder)
        expect(package["version"], version, folder)
        expect(package.get("publish"), False, f"{folder}: publish")
        lock_versions(f"{folder}/Cargo.lock", dependencies | {name})

    changelog = (root / "CHANGELOG.md").read_text(encoding="utf-8")
    heading = next((line for line in changelog.splitlines()
                    if line.startswith("## ")), "")
    match = re.fullmatch(r"## (\S+) — (Unreleased|\d{4}-\d{2}-\d{2})", heading)
    if not match:
        errors.append("CHANGELOG.md: expected a version and Unreleased or ISO date")
    else:
        expect(match[1], version, "CHANGELOG.md")
        if match[2] == "Unreleased":
            if release:
                errors.append("CHANGELOG.md: date the candidate before publishing")
        else:
            try:
                datetime.date.fromisoformat(match[2])
            except ValueError:
                errors.append("CHANGELOG.md: invalid release date")
    return version, errors


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--root", type=Path,
                        default=Path(__file__).resolve().parents[1])
    parser.add_argument("--release", action="store_true",
                        help="also require a dated changelog entry")
    args = parser.parse_args()
    try:
        version, errors = check(args.root, args.release)
    except (OSError, ValueError, KeyError, TypeError) as error:
        print(f"Version check failed: {error}", file=sys.stderr)
        return 1
    for error in errors:
        print(error, file=sys.stderr)
    if errors:
        return 1
    print(f"Version metadata consistent: {version}")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
