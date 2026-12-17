#!/usr/bin/env python3
"""Run the frozen release decoder gates on the owner's existing local inputs."""
import argparse
from collections import Counter
import json
from pathlib import Path
import re
import subprocess
import sys
import tempfile

from decoder_benchmark import fingerprint


def load_inputs(summary_path):
    summary_path = summary_path.resolve(strict=True)
    summary = json.loads(summary_path.read_text(encoding="utf-8"))
    rows = [row for row in summary["runs"]
            if row["profile"] == "cuda-planar-mixed-stream"
            and row["jobs"] == 3 and row["phase"] == "cold"
            and row["trial"] == 1 and row.get("build_role", "candidate") == "candidate"]
    if len(rows) != 1 or rows[0]["problems"]:
        raise ValueError("expected one successful earlier mixed cold trial")
    report_path = (summary_path.parent / rows[0]["report"]).resolve(strict=True)
    if not report_path.is_relative_to(summary_path.parent):
        raise ValueError("report path escapes the earlier benchmark directory")
    report = json.loads(report_path.read_text(encoding="utf-8"))
    raw_paths = [video["path"] for video in report["videos"]]
    restricted = report["decoder"]["software_only"]
    excluded = {item["path"] for item in restricted
                if item["reason"] == "unsupported_planar_metadata"}
    if (len(raw_paths) != 8 or len(set(raw_paths)) != 8
            or len(restricted) != 1 or len(excluded) != 1
            or not excluded <= set(raw_paths)):
        raise ValueError("expected eight sources and one software-only source")

    def local_path(raw):
        # Strip the Windows extended-length prefix for ordinary drive paths.
        if re.match(r"^\\\\\?\\[A-Za-z]:", raw):
            raw = raw[4:]
        return Path(raw).resolve(strict=True)

    videos = [local_path(raw) for raw in raw_paths]
    eligible = [path for raw, path in zip(raw_paths, videos) if raw not in excluded]
    if len(set(videos)) != 8 or not all(path.is_file() for path in videos):
        raise ValueError("expected eight distinct regular source files")
    expected = Counter((item["sha256"], item["bytes"])
                       for item in summary["provenance"]["inputs"])
    observed = Counter((fingerprint(path), path.stat().st_size) for path in videos)
    if expected != observed:
        raise ValueError("source bytes differ from the earlier benchmark")
    return videos, eligible


def run_validation(exe, output, videos, eligible):
    exe = exe.resolve(strict=True)
    digest = fingerprint(exe)
    output.mkdir(parents=True, exist_ok=True)
    root = Path(tempfile.mkdtemp(prefix="stable-", dir=output.resolve()))
    benchmark = Path(__file__).with_name("decoder_benchmark.py").resolve()
    common = [sys.executable, str(benchmark), "--uncopy", str(exe),
              "--require-exact-payloads", "--allow-cuda-recovery-diagnostic",
              "--jobs", "3", "--warm", "--resources"]
    cases = [
        ("mixed", ["software", "software-stream-threads4",
                   "cuda-planar-mixed-stream", "cuda-planar-mixed-qsv-stream"],
         3, videos),
        ("cuda", ["software", "cuda-planar-stream"], 2, eligible),
    ]
    failed = False
    for name, profiles, repeat, files in cases:
        if fingerprint(exe) != digest:
            raise ValueError("candidate executable changed between matrices")
        command = [*common, "--output-dir", str(root / name),
                   "--profiles", *profiles, "--repeat", str(repeat),
                   "--counterbalance", "--", *map(str, files)]
        # Keep both results even if the first matrix finds a failure.
        result = subprocess.run(command, check=False)
        failed |= result.returncode != 0
    if fingerprint(exe) != digest:
        raise ValueError("candidate executable changed during validation")
    print("Local result summaries:")
    for summary in sorted(root.glob("*/decoder-*/summary.json")):
        print(summary)
    return int(failed)


def main(argv=None):
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--previous-summary", required=True, type=Path)
    parser.add_argument("--uncopy", required=True, type=Path)
    parser.add_argument("--output-dir", required=True, type=Path)
    args = parser.parse_args(argv)
    try:
        videos, eligible = load_inputs(args.previous_summary)
        return run_validation(args.uncopy, args.output_dir, videos, eligible)
    except (OSError, ValueError, KeyError, TypeError) as error:
        print(f"Validation failed: {error}", file=sys.stderr)
        return 1


if __name__ == "__main__":
    raise SystemExit(main())
