"""Release smoke test for visual and PCM boundary probes on the planted A/N edit."""
import argparse
import json
from pathlib import Path
import subprocess
import tempfile

from validate_pair_report import validate


def run(cli, *args):
    return subprocess.check_output([str(cli), *map(str, args)], timeout=120)


def visual(cli, left, right, path, probe=False):
    flags = ["--probe-visual-edges"] if probe else []
    run(cli, "analyze-pair", left, right, "--visual", *flags, "--json-report", path)
    report = json.loads(path.read_bytes())
    validate(report)
    return report


def observed_replacement(coverage):
    return sum(
        max(0.0, min(span["end_seconds"], 9) - max(span["start_seconds"], 7))
        for span in coverage["spans"]
        if span["status"] == "observed"
    )


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--uncopy", type=Path, required=True)
    parser.add_argument("--media", type=Path, required=True)
    args = parser.parse_args()
    cli = args.uncopy.resolve(strict=True)
    a, n = (args.media / f"{stem}.mov" for stem in ("A", "N"))
    with tempfile.TemporaryDirectory() as temp:
        d = Path(temp)
        for label, left, right, replaced in [("an", a, n, "right"), ("na", n, a, "left")]:
            baseline = visual(cli, left, right, d / f"{label}-baseline.json")
            refined = visual(cli, left, right, d / f"{label}-refined.json", probe=True)
            assert baseline["coverage"] == refined["coverage"]
            assert baseline["visual"]["evidence"]["matches"] == refined["visual"]["evidence"]["matches"]
            edges = refined["visual"]["native_edge_probes"]
            assert edges["applied_end_caps"] and any(
                p["evidence"].get("first_different_seconds") == 7.0 for p in edges["probes"]
            )
            assert observed_replacement(refined["visual"]["probe_capped_coverage"][replaced]) == 0
            pcm = json.loads(run(cli, "probe-pcm-edge", left, right, "--at", "7.04"))
            assert pcm["sample_rate"] == 48000
            assert pcm["result"] == {
                "status": "sample_difference_observed", "first_different_sample": 336001,
            }
    print("Both file orders passed visual and decoded PCM boundary checks")


if __name__ == "__main__":
    main()
