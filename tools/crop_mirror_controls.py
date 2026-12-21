"""Direct horizontal reflection + off-grid crop regression and unrelated control."""
import argparse
import json
from pathlib import Path
import subprocess

from adversarial_media import generate


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--uncopy", type=Path, required=True)
    parser.add_argument("--output", type=Path, required=True)
    args = parser.parse_args()
    root = args.output.resolve()
    root.mkdir()
    (root / "media").mkdir()
    # C = crop A (240x140 at x=60, y=10), M = mirror A, Q is unrelated.
    # Do not supply A: matching must verify C directly against M.
    generate(root, "CMQ")
    report = root / "crop-mirror.json"
    subprocess.run(
        [str(args.uncopy.resolve()), "find-excerpts", "--no-progress",
         "--sampling", "dense", "--crop-search", "--json-report",
         str(report), str(root / "media")],
        check=True, timeout=120,
    )
    result = json.loads(report.read_bytes())
    assert result["issues"] == [], result["issues"]
    assert result["matches"], "missing direct crop/mirror evidence"
    for record in result["matches"]:
        assert {Path(record[side]).stem for side in ("left", "right")} == {"C", "M"}, record
        assert record["transform"] == "ReflectHorizontal", record
        assert abs(record["offset_seconds"]) <= 0.125, record
        assert all(record[side + "_interval"]["coverage"] >= 0.9
                   for side in ("left", "right")), record
    print("Crop/mirror matched directly over the planted interval; no unrelated matches")


if __name__ == "__main__":
    main()
