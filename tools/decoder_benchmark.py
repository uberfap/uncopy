"""Compare software and CUDA thumbnail decoding on explicitly chosen files.

Run after other scans finish. Every profile/worker combination uses a fresh
cache; the optional warm pass reuses only its own cache. Reports are retained
locally, including paths. Exact evidence differences are recorded, not hidden.
"""
import argparse
import hashlib
import json
import os
from pathlib import Path
import subprocess
import tempfile
import time

from evidence import compare, read_json, report_schema


PROFILES = ("software", "cuda", "cuda-thumbnail")


def fingerprint(path):
    digest = hashlib.sha256()
    with path.open("rb") as source:
        for chunk in iter(lambda: source.read(1024 * 1024), b""):
            digest.update(chunk)
    return digest.hexdigest()


def summarize(report):
    metrics = report["metrics"]
    seconds = next((stage["seconds"] for stage in metrics.get("stages", [])
                    if stage["stage"] == "Load/decode fingerprints"), None)
    decoder = report.get("decoder", {})
    return dict(
        uncopy_version=report["uncopy_version"],
        requested_profile=decoder.get("hardware_requested"),
        software_fallbacks=len(decoder.get("software_fallbacks", [])),
        surface_errors=sum("No decoder surfaces left" in issue.get("error", "")
                           for issue in report["issues"]),
        decode_seconds=seconds,
        sampled_fps=metrics["decoded_samples"] / seconds if seconds and metrics["decoded_samples"] else None,
        suppressed_lookups=report["suppressed_lookups"],
        retained_samples=metrics.get("fingerprint_samples"),
    )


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
        report = report_schema(read_json(destination))
        row.update(
            analyzed=len(report["videos"]),
            matches=len(report["matches"]),
            issues=len(report["issues"]),
            partial_videos=len(report.get("partial_videos", [])),
            metrics=report["metrics"],
            **summarize(report),
        )
        return row, report
    return row, None


def check_run(row, report, files):
    problems = row["problems"] = []
    if row.get("software_fallbacks") or row.get("requested_profile") not in (None, row["profile"]):
        problems.append("unexpected decoder profile or fallback")
    if row["exit_code"]:
        problems.append("command failed")
    if report is None:
        problems.append("no report")
        return False
    if row["issues"] or row["partial_videos"]:
        problems.append("incomplete decode")
    if row["analyzed"] != len(files) or row["metrics"]["discovered_files"] != len(files):
        problems.append("file count mismatch")
    if row["phase"] == "warm":
        row["zero_decode"] = all(row["metrics"][key] == 0 for key in ("decoder_processes", "decoded_samples"))
        if not row["zero_decode"]:
            problems.append("warm pass decoded media")
    return not problems


def checkpoint(root, rows):
    # Keep the last complete pass even if the next process is interrupted.
    temporary = root / "summary.tmp"
    with temporary.open("w", encoding="utf-8") as output:
        json.dump({"schema_version": 1, "runs": rows}, output, indent=2, allow_nan=False)
        output.write("\n")
    os.replace(temporary, root / "summary.json")


def main(argv=None):
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--uncopy", required=True, type=Path)
    parser.add_argument("--output-dir", required=True, type=Path)
    parser.add_argument("--jobs", nargs="+", type=int, default=[4])
    parser.add_argument("--profiles", nargs="+", choices=PROFILES, default=list(PROFILES))
    parser.add_argument("--warm", action="store_true")
    parser.add_argument("files", nargs="+", type=Path)
    args = parser.parse_args(argv)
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
    # Hash outside the timed interval. These are fresh fingerprint caches,
    # not a claim that the operating system file cache is cold.
    expected = [fingerprint(p) for p in [exe, *files]]

    def measured(directory, profile, jobs, phase):
        if [fingerprint(p) for p in [exe, *files]] != expected:
            parser.error("executable or input changed before benchmark pass")
        row, report = run(exe, files, directory, profile, jobs, phase)
        row["executable_sha256"] = expected[0]
        if [fingerprint(p) for p in [exe, *files]] != expected:
            parser.error("executable or input changed during benchmark pass")
        return row, report

    rows = []
    baseline = None
    failed = False
    # Establish the software reference before any requested GPU run,
    # even when the caller supplied --profiles cuda software.
    for profile in sorted(args.profiles, key=lambda p: p != "software"):
        for jobs in args.jobs:
            directory = root / f"{profile}-j{jobs}"
            directory.mkdir()
            cold, report = measured(directory, profile, jobs, "cold")
            usable = check_run(cold, report, files)
            if usable:
                if profile == "software" and baseline is None:
                    baseline = report
                if baseline is not None:
                    cold["software_comparison"] = compare(baseline, report)
                    if not cold["software_comparison"]["evidence_equal"]:
                        cold["problems"].append("different evidence from software")
                elif "software" in args.profiles:
                    cold["problems"].append("software reference unavailable")
            failed |= bool(cold["problems"])
            rows.append(cold)
            checkpoint(root, rows)
            if args.warm and usable:
                warm, second = measured(directory, profile, jobs, "warm")
                if check_run(warm, second, files):
                    warm["cold_comparison"] = compare(report, second)
                    if not warm["cold_comparison"]["evidence_equal"]:
                        warm["problems"].append("different evidence from cold pass")
                failed |= bool(warm["problems"])
                rows.append(warm)
                checkpoint(root, rows)
    for row in rows:
        if row["problems"]:
            print(row["profile"], row["jobs"], row["phase"], " / ".join(row["problems"]))
    print(f"Results: {root / 'summary.json'}")
    return int(failed)


if __name__ == "__main__":
    raise SystemExit(main())
