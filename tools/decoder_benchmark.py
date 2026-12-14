"""Compare decoder profiles and optional reference builds on chosen files.

Run after other scans finish. Every profile/worker combination uses a fresh
cache; the optional warm pass reuses only its own cache. Reports are retained
locally, including paths. Exact evidence differences are recorded, not hidden.
"""
import argparse
import hashlib
import json
import os
import platform
from pathlib import Path
import subprocess
import tempfile
import time

from evidence import compare, read_json, report_schema


DEFAULT_PROFILES = ("software", "cuda", "cuda-thumbnail")
PROFILES = (*DEFAULT_PROFILES, "software-scale-first", "cuda-scale-first",
            "d3d11va", "qsv", "vaapi", "software-threads2",
            "software-threads4", "software-threads8", "cuda-threads2", "cuda-threads4",
            "cuda-thumbnail-selected")


def profile_settings(profile):
    base, marker, value = profile.partition("-threads")
    threads = int(value) if marker else 1
    suffix = "-scale-first"
    return base.removesuffix(suffix), base.endswith(suffix), threads


def tool_version(name):
    try:
        result = subprocess.run([name, "-version"], capture_output=True, text=True,
                                errors="replace", timeout=10, check=False)
        return result.stdout.splitlines()[0] if result.returncode == 0 and result.stdout else None
    except (OSError, subprocess.TimeoutExpired):
        return None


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
        requested_scale_first=decoder.get("scale_first"),
        requested_decoder_threads=decoder.get("decoder_threads", 1),
        decoder_worker_seconds=metrics.get("decoder_worker_seconds"),
        fingerprint_worker_seconds=metrics.get("fingerprint_worker_seconds"),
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
    hardware, scale_first, threads = profile_settings(profile)
    command = [
        str(exe), "find-excerpts", "--sampling", "dense",
        "--hwaccel", hardware, "--jobs", str(jobs), "--summary",
        *(["--scale-first"] if scale_first else []),
        *(["--decoder-threads", str(threads)] if threads != 1 else []),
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
    hardware, scale_first, threads = profile_settings(row["profile"])
    if (row.get("software_fallbacks") or row.get("requested_profile") != hardware
            or row.get("requested_scale_first") is not scale_first
            or row.get("requested_decoder_threads", 1) != threads):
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
        if any(row.get(key) not in (None, 0) for key in
               ("decoder_worker_seconds", "fingerprint_worker_seconds")):
            problems.append("warm pass recorded decoder worker time")
    return not problems


def checkpoint(root, rows, provenance):
    # Keep the last complete pass even if the next process is interrupted.
    temporary = root / "summary.tmp"
    with temporary.open("w", encoding="utf-8") as output:
        json.dump({"schema_version": 1, "provenance": provenance, "runs": rows},
                  output, indent=2, allow_nan=False)
        output.write("\n")
    os.replace(temporary, root / "summary.json")


def main(argv=None):
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--uncopy", required=True, type=Path)
    parser.add_argument("--output-dir", required=True, type=Path)
    parser.add_argument("--reference", type=Path, help="published reference executable")
    parser.add_argument("--jobs", nargs="+", type=int, default=[4])
    parser.add_argument("--profiles", nargs="+", choices=PROFILES, default=list(DEFAULT_PROFILES))
    parser.add_argument("--warm", action="store_true")
    parser.add_argument("files", nargs="+", type=Path)
    args = parser.parse_args(argv)
    if any(not 1 <= jobs <= 32 for jobs in args.jobs):
        parser.error("jobs must be 1..32")
    if len(set(args.jobs)) != len(args.jobs) or len(set(args.profiles)) != len(args.profiles):
        parser.error("duplicate jobs or profiles")
    exe = args.uncopy.resolve(strict=True)
    reference = args.reference.resolve(strict=True) if args.reference else None
    if reference == exe:
        parser.error("reference and candidate must be distinct executables")
    files = [p.resolve(strict=True) for p in args.files]
    if len(files) < 2 or len(set(files)) != len(files) or not all(p.is_file() for p in files):
        parser.error("provide at least two distinct regular files, not a whole library directory")
    args.output_dir.mkdir(parents=True, exist_ok=True)
    root = Path(tempfile.mkdtemp(prefix="decoder-", dir=args.output_dir.resolve()))
    # Hash outside the timed interval. These are fresh fingerprint caches,
    # not a claim that the operating system file cache is cold.
    binaries = {"candidate": exe}
    if reference is not None:
        binaries["reference"] = reference
    expected = {role: fingerprint(binary) for role, binary in binaries.items()}
    inputs = [fingerprint(p) for p in files]
    provenance = {
        "executables_sha256": expected,
        "inputs": [{"sha256": digest, "bytes": p.stat().st_size}
                   for p, digest in zip(files, inputs)],
        "platform": platform.platform(),
        "logical_cpus": os.cpu_count(),
        "ffmpeg_version": tool_version("ffmpeg"),
        "ffprobe_version": tool_version("ffprobe"),
        "cache_definition": "fresh fingerprint cache; OS file cache not controlled",
    }

    def measured(directory, role, profile, jobs, phase):
        binary = binaries[role]

        def unchanged():
            return (fingerprint(binary) == expected[role]
                    and [fingerprint(p) for p in files] == inputs)

        if not unchanged():
            parser.error("executable or input changed before benchmark pass")
        row, report = run(binary, files, directory, profile, jobs, phase)
        row.update(build_role=role, executable_sha256=expected[role])
        if not unchanged():
            parser.error("executable or input changed during benchmark pass")
        return row, report

    rows = []
    baseline = None
    failed = False

    def compare_reference(row, report, reference_runs):
        if reference is None:
            return
        previous = reference_runs.get(row["phase"])
        if previous is None or previous[0]["problems"]:
            row["problems"].append("reference pass unavailable")
            return
        ref_row, ref_report = previous
        comparison = compare(ref_report, report)
        row["reference_comparison"] = comparison
        if not comparison["evidence_equal"]:
            row["problems"].append("different evidence from reference build")
        if not row["problems"]:
            for key, label in (("wall_seconds", "wall"), ("decode_seconds", "decode")):
                before, after = ref_row.get(key), row.get(key)
                if before is not None and before > 0 and after is not None and after > 0:
                    row[f"reference_{label}_speedup"] = before / after

    def record(row):
        nonlocal failed
        failed |= bool(row["problems"])
        rows.append(row)
        checkpoint(root, rows, provenance)

    def passes(role, profile, jobs, reference_runs):
        nonlocal baseline
        name = f"{profile}-j{jobs}"
        directory = root / (name if role == "candidate" else "reference-" + name)
        directory.mkdir()
        # Beta.2 has no thread-count option. Compare threaded candidates
        # against the same base decoder with its one-thread reference.
        run_profile = profile
        if role == "reference":
            run_profile = profile.partition("-threads")[0]
            if run_profile == "cuda-thumbnail-selected":
                run_profile = "cuda-thumbnail"
        cold, report = measured(directory, role, run_profile, jobs, "cold")
        cold["comparison_profile"] = profile
        usable = check_run(cold, report, files)
        if usable and role == "candidate":
            if profile == "software" and baseline is None:
                baseline = report
            if baseline is not None:
                cold["software_comparison"] = compare(baseline, report)
                if not cold["software_comparison"]["evidence_equal"]:
                    cold["problems"].append("different evidence from software")
            elif "software" in args.profiles:
                cold["problems"].append("software reference unavailable")
            compare_reference(cold, report, reference_runs)
        record(cold)
        results = {"cold": (cold, report)}
        if args.warm and usable:
            warm, second = measured(directory, role, run_profile, jobs, "warm")
            warm["comparison_profile"] = profile
            if check_run(warm, second, files):
                warm["cold_comparison"] = compare(report, second)
                if not warm["cold_comparison"]["evidence_equal"]:
                    warm["problems"].append("different evidence from cold pass")
                if role == "candidate":
                    compare_reference(warm, second, reference_runs)
            record(warm)
            results["warm"] = (warm, second)
        return results

    # The candidate software reference is established first. Each requested
    # published-build pass uses its own fresh cache; no cross-build reuse.
    for profile in sorted(args.profiles, key=lambda p: p != "software"):
        for jobs in args.jobs:
            reference_runs = passes("reference", profile, jobs, {}) if reference else {}
            passes("candidate", profile, jobs, reference_runs)
    for row in rows:
        if row["problems"]:
            print(row["profile"], row["jobs"], row["phase"], " / ".join(row["problems"]))
    print(f"Results: {root / 'summary.json'}")
    return int(failed)


if __name__ == "__main__":
    raise SystemExit(main())
