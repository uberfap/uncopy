"""Compare software and CUDA thumbnail decoding on explicitly chosen files.

Run after other scans finish. Every profile/worker combination uses a fresh
cache; the optional warm pass reuses only its own cache. Reports are retained
locally, including paths. Exact evidence differences are recorded, not hidden.
"""
import argparse
import json
from pathlib import Path
import subprocess
import tempfile
import time

from evidence import compare, read_json


PROFILES = ("software", "cuda", "cuda-thumbnail")


def run(exe, files, directory, profile, jobs, phase):
    destination = directory / (phase + ".json")
    log = directory / (phase + ".log")
    command = [
        str(exe), "find-excerpts", "--sampling", "dense",
        "--hwaccel", profile, "--jobs", str(jobs), "--summary",
        "--cache-dir", str(directory / "cache"),
        "--json-report", str(destination), *map(str, files),
    ]
    print(f"{profile}, {jobs} workers, {phase}: {log}", flush=True)
    start = time.monotonic()
    with log.open("xb") as output:
        result = subprocess.run(command, stdout=output, stderr=subprocess.STDOUT, check=False)
    row = {
        "profile": profile, "jobs": jobs, "phase": phase,
        "wall_seconds": time.monotonic() - start, "exit_code": result.returncode,
        "report": str(destination.relative_to(directory.parent)),
        "log": str(log.relative_to(directory.parent)),
    }
    if destination.is_file():
        report = read_json(destination)
        row.update(
            matches=len(report["matches"]),
            issues=len(report["issues"]),
            partial_videos=len(report.get("partial_videos", [])),
            metrics=report["metrics"],
        )
        return row, report
    return row, None


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--uncopy", required=True, type=Path)
    parser.add_argument("--output-dir", required=True, type=Path)
    parser.add_argument("--jobs", nargs="+", type=int, default=[4])
    parser.add_argument("--profiles", nargs="+", choices=PROFILES, default=list(PROFILES))
    parser.add_argument("--warm", action="store_true")
    parser.add_argument("files", nargs="+", type=Path)
    args = parser.parse_args()
    if any(not 1 <= jobs <= 32 for jobs in args.jobs):
        parser.error("jobs must be 1..32")
    if len(set(args.jobs)) != len(args.jobs) or len(set(args.profiles)) != len(args.profiles):
        parser.error("duplicate jobs or profiles")
    exe = args.uncopy.resolve(strict=True)
    files = [p.resolve(strict=True) for p in args.files]
    if len(files) < 2 or len(set(files)) != len(files) or not all(p.is_file() for p in files):
        parser.error("provide at least two distinct regular files, not a whole library directory")
    args.output_dir.mkdir(parents=True, exist_ok=True)
    root = Path(tempfile.mkdtemp(prefix="decoder-", dir=args.output_dir.resolve()))
    rows = []
    baseline = None
    failed = False
    for profile in args.profiles:
        for jobs in args.jobs:
            directory = root / f"{profile}-j{jobs}"
            directory.mkdir()
            cold, report = run(exe, files, directory, profile, jobs, "cold")
            if report is not None and not cold["exit_code"] and not cold["issues"] and not cold["partial_videos"]:
                if profile == "software" and baseline is None:
                    baseline = report
                if baseline is not None:
                    cold["software_comparison"] = compare(baseline, report)
            else:
                failed = True
            rows.append(cold)
            if args.warm and report is not None and not cold["exit_code"]:
                warm, second = run(exe, files, directory, profile, jobs, "warm")
                if second is not None:
                    warm["cold_comparison"] = compare(report, second)
                    failed |= bool(warm["issues"] or warm["partial_videos"] or not warm["cold_comparison"]["evidence_equal"])
                failed |= bool(warm["exit_code"] or second is None)
                rows.append(warm)
            # Preserve the completed rows even if a later combination fails.
            with (root / "summary.json").open("w", encoding="utf-8") as output:
                json.dump({"schema_version": 1, "runs": rows}, output, indent=2)
                output.write("\n")
    print(f"Results: {root / 'summary.json'}")
    return int(failed)


if __name__ == "__main__":
    raise SystemExit(main())
