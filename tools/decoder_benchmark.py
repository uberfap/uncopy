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
from statistics import median
import subprocess
import tempfile
import time

from decoder_fixtures import generated_files, localization
from evidence import compare, read_json, report_schema


DEFAULT_PROFILES = ("software", "cuda", "cuda-thumbnail")
SPLIT_PROFILES = {"software-decode1": ("software", 1),
                  "software-decode2": ("software", 2),
                  "software-decode4": ("software", 4),
                  "cuda-decode2": ("cuda", 2),
                  "cuda-decode4": ("cuda", 4)}
MIXED_PROFILES = {
    "mixed-cuda2-software2": (("cuda", 2), ("software", 2)),
    "mixed-cuda2-qsv2": (("cuda", 2), ("qsv", 2)),
    "mixed-cuda2-software2-qsv2": (("cuda", 2), ("software", 2), ("qsv", 2)),
    "mixed-cuda4-software2": (("cuda", 4), ("software", 2)),
}
PROFILES = (*DEFAULT_PROFILES, "software-scale-first", "cuda-scale-first",
            "d3d11va", "qsv", "vaapi", "software-threads2",
            "software-threads4", "software-threads8", "cuda-threads2", "cuda-threads4",
            "cuda-thumbnail-selected", "software-stream", "software-stream-threads2",
            "software-stream-threads4", "cuda-stream", "cuda-thumbnail-selected-stream",
            *SPLIT_PROFILES, *MIXED_PROFILES)


def profile_settings(profile):
    if profile in MIXED_PROFILES:
        return "cuda", False, 1
    if profile in SPLIT_PROFILES:
        return SPLIT_PROFILES[profile][0], False, 1
    base, marker, value = profile.partition("-threads")
    base = base.removesuffix("-stream")
    threads = int(value) if marker else 1
    suffix = "-scale-first"
    return base.removesuffix(suffix), base.endswith(suffix), threads


def reference_profile(profile):
    if profile in MIXED_PROFILES:
        return "software"
    if profile in SPLIT_PROFILES:
        return SPLIT_PROFILES[profile][0]
    base = profile.partition("-threads")[0].removesuffix("-stream")
    return "cuda-thumbnail" if base == "cuda-thumbnail-selected" else base


def configured_decode_jobs(profile, jobs):
    if profile in MIXED_PROFILES:
        return sum(n for _, n in MIXED_PROFILES[profile])
    return SPLIT_PROFILES.get(profile, (None, jobs))[1]


def extra_worker_flags(profile):
    if profile in SPLIT_PROFILES:
        return ["--decode-jobs", str(SPLIT_PROFILES[profile][1])]
    if profile in MIXED_PROFILES:
        lanes = MIXED_PROFILES[profile]
        result = ["--decode-jobs", str(lanes[0][1])]
        for hardware, jobs in lanes[1:]:
            result += [f"--{hardware}-decode-jobs", str(jobs)]
        return result
    return []


def expected_lanes(profile):
    return [{"hardware_requested": hardware, "workers": jobs}
            for hardware, jobs in MIXED_PROFILES.get(profile, ())]


def mixed_assignments(report):
    """Check complete path coverage and source-hash grouping; export counts only."""
    decoder = report.get("decoder", {})
    rows = decoder.get("assignments")
    videos = report.get("videos")
    if not isinstance(rows, list) or not isinstance(videos, list):
        return None
    assignments = {}
    counts = {}
    for row in rows:
        if not isinstance(row, dict):
            return None
        path, hardware = row.get("path"), row.get("hardware_requested")
        if (not isinstance(path, str) or not path or path in assignments
                or not isinstance(hardware, str) or not hardware):
            return None
        assignments[path] = hardware
        counts[hardware] = counts.get(hardware, 0) + 1
    identities = {}
    seen = set()
    for video in videos:
        if not isinstance(video, dict):
            return None
        path, identity = video.get("path"), video.get("source_blake3")
        if (not isinstance(path, str) or path in seen or path not in assignments
                or not isinstance(identity, str) or len(identity) != 64):
            return None
        seen.add(path)
        if identities.setdefault(identity, assignments[path]) != assignments[path]:
            return None
    if seen != set(assignments):
        return None
    encoded = json.dumps(assignments, sort_keys=True, ensure_ascii=True).encode()
    return counts, hashlib.sha256(encoded).hexdigest()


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
        requested_stream_grids=decoder.get("stream_grids", False),
        requested_decode_jobs=metrics.get("decode_jobs"),
        requested_lanes=decoder.get("lanes"),
        grid_spool_bytes=metrics.get("grid_spool_bytes"),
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


def run(exe, files, directory, profile, jobs, phase, resources=False):
    destination = directory / (phase + ".json")
    log = directory / (phase + ".log")
    hardware, scale_first, threads = profile_settings(profile)
    command = [
        str(exe), "find-excerpts", "--sampling", "dense",
        "--hwaccel", hardware, "--jobs", str(jobs), "--summary",
        *(["--stream-grids"] if "-stream" in profile else []),
        *(["--scale-first"] if scale_first else []),
        *(["--decoder-threads", str(threads)] if threads != 1 else []),
        *extra_worker_flags(profile),
        "--cache-dir", str(directory / "cache"),
        "--json-report", str(destination), *map(str, files),
    ]
    print(f"{profile}, {jobs} workers, {phase}: {log}", flush=True)
    resource_summary = None
    with log.open("xb") as output:
        if resources:
            from decoder_telemetry import monitored_run
            exit_code, elapsed, resource_summary = monitored_run(command, output)
        else:
            start = time.monotonic()
            result = subprocess.run(command, stdout=output, stderr=subprocess.STDOUT, check=False)
            exit_code, elapsed = result.returncode, time.monotonic() - start
    row = {
        "profile": profile, "jobs": jobs, "phase": phase,
        "wall_seconds": elapsed, "exit_code": exit_code,
        "report": str(destination.relative_to(directory.parent)),
        "log": str(log.relative_to(directory.parent)),
    }
    if resource_summary is not None:
        row["resources"] = resource_summary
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
    requested = "mixed" if row["profile"] in MIXED_PROFILES else hardware
    if (row.get("software_fallbacks") or row.get("requested_profile") != requested
            or row.get("requested_scale_first") is not scale_first
            or row.get("requested_stream_grids", False) != ("-stream" in row["profile"])
            or row.get("requested_decoder_threads", 1) != threads):
        problems.append("unexpected decoder profile or fallback")
    if row["exit_code"]:
        problems.append("command failed")
    if report is None:
        problems.append("no report")
        return False
    profile, jobs = row["profile"], row["jobs"]
    if extra_worker_flags(profile):
        if row.get("requested_decode_jobs") != configured_decode_jobs(profile, jobs):
            problems.append("unexpected decode worker ceiling")
    if profile in MIXED_PROFILES:
        assignments = mixed_assignments(report)
        expected = expected_lanes(profile)
        if (row.get("requested_lanes") != expected or assignments is None
                or set(assignments[0]) != {lane["hardware_requested"] for lane in expected}):
            problems.append("mixed lane metadata incomplete or not all lanes exercised")
        else:
            row["assigned_profiles"], row["assignment_sha256"] = assignments
    if row["issues"] or row["partial_videos"]:
        problems.append("incomplete decode")
    if row["analyzed"] != len(files) or row["metrics"]["discovered_files"] != len(files):
        problems.append("file count mismatch")
    if row["phase"] == "warm":
        if row.get("grid_spool_bytes") not in (0, None):
            problems.append("warm pass spooled grids")
        row["zero_decode"] = all(row["metrics"][key] == 0 for key in ("decoder_processes", "decoded_samples"))
        if not row["zero_decode"]:
            problems.append("warm pass decoded media")
        if any(row.get(key) not in (None, 0) for key in
               ("decoder_worker_seconds", "fingerprint_worker_seconds")):
            problems.append("warm pass recorded decoder worker time")
    return not problems


def aggregates(rows, repeats):
    """Only publish ratios for a complete group of valid paired runs."""
    groups = {}
    for row in rows:
        key = (row["comparison_profile"], row["jobs"], row["phase"])
        groups.setdefault(key, {}).setdefault(row["build_role"], []).append(row)
    result = []
    for (profile, jobs, phase), roles in groups.items():
        group = dict(profile=profile, jobs=jobs, phase=phase)
        result.append(group)
        for role, runs in roles.items():
            valid = [r for r in runs if not r["problems"]]
            stats = group[role] = dict(completed=len(runs), valid=len(valid))
            if len(valid) != repeats:
                continue
            for metric in ("wall_seconds", "decode_seconds", "sampled_fps", "grid_spool_bytes"):
                values = [r.get(metric) for r in valid]
                if None not in values:
                    stats[metric] = dict(median=median(values), minimum=min(values), maximum=max(values))
        candidates = roles.get("candidate", [])
        if len(candidates) == repeats:
            for label in ("wall", "decode"):
                if label == "decode" and phase == "warm":
                    continue
                if all(not r["problems"] and f"reference_{label}_speedup" in r for r in candidates):
                    # Ratio of total elapsed times, never mean per-file speedup.
                    metric = label + "_seconds"
                    group[label + "_speedup"] = (sum(r[metric] for r in roles["reference"])
                                                 / sum(r[metric] for r in candidates))
    return result


def checkpoint(root, rows, provenance):
    # Keep the last complete pass even if the next process is interrupted.
    temporary = root / "summary.tmp"
    with temporary.open("w", encoding="utf-8") as output:
        json.dump({"schema_version": 1, "provenance": provenance, "runs": rows,
                   "aggregates": aggregates(rows, provenance["repeats"])},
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
    parser.add_argument("--resources", action="store_true",
                        help="sample optional process-tree and NVIDIA device-wide counters")
    parser.add_argument("--repeat", type=int, default=1, help="independent runs per combination (1..20)")
    parser.add_argument("--counterbalance", action="store_true",
                        help="reverse candidate combination order on even trials after software baseline")
    parser.add_argument("--generated", action="store_true", help="generate four controls instead of using files")
    parser.add_argument("files", nargs="*", type=Path)
    args = parser.parse_args(argv)
    if not 1 <= args.repeat <= 20:
        parser.error("repeat must be 1..20")
    if args.generated and args.files:
        parser.error("--generated cannot be combined with files")
    if any(not 1 <= jobs <= 32 for jobs in args.jobs):
        parser.error("jobs must be 1..32")
    if len(set(args.jobs)) != len(args.jobs) or len(set(args.profiles)) != len(args.profiles):
        parser.error("duplicate jobs or profiles")
    if any(p in MIXED_PROFILES for p in args.profiles) and "software" not in args.profiles:
        parser.error("mixed profiles require an ordinary software baseline")
    exe = args.uncopy.resolve(strict=True)
    reference = args.reference.resolve(strict=True) if args.reference else None
    if reference == exe:
        parser.error("reference and candidate must be distinct executables")
    files = [p.resolve(strict=True) for p in args.files]
    if not args.generated and (len(files) < 2 or len(set(files)) != len(files)
                               or not all(p.is_file() for p in files)):
        parser.error("provide at least two distinct regular files, not a whole library directory")
    args.output_dir.mkdir(parents=True, exist_ok=True)
    root = Path(tempfile.mkdtemp(prefix="decoder-", dir=args.output_dir.resolve()))
    if args.generated:
        files = generated_files(root / "generated")
    # Hash outside the timed interval. These are fresh fingerprint caches,
    # not a claim that the operating system file cache is cold.
    binaries = {"candidate": exe}
    if reference is not None:
        binaries["reference"] = reference
    expected = {role: fingerprint(binary) for role, binary in binaries.items()}
    inputs = [fingerprint(p) for p in files]
    provenance = {
        "executables_sha256": expected,
        "repeats": args.repeat,
        "counterbalance": args.counterbalance,
        "generated_controls": args.generated,
        "profiles": args.profiles,
        "workers": args.jobs,
        "sampling": "dense",
        "warm": args.warm,
        "resource_monitoring": args.resources,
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
        extra = {"resources": True} if args.resources else {}
        row, report = run(binary, files, directory, profile, jobs, phase, **extra)
        row.update(build_role=role, executable_sha256=expected[role], trial=trial)
        if args.generated and report is not None:
            row["localization"] = localization(report)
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
        name = f"{profile}-j{jobs}-r{trial}"
        directory = root / (name if role == "candidate" else "reference-" + name)
        directory.mkdir()
        # Beta.2 has no thread-count option. Compare threaded candidates
        # against the same base decoder with its one-thread reference.
        run_profile = profile
        if role == "reference":
            run_profile = reference_profile(profile)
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
                if cold["problems"]:
                    warm["problems"].append("cold pass failed evidence checks")
                if profile in MIXED_PROFILES and role == "candidate":
                    if cold.get("assignment_sha256") != warm.get("assignment_sha256"):
                        warm["problems"].append("mixed lane assignments changed on warm pass")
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
    combinations = [(profile, jobs) for profile in sorted(args.profiles, key=lambda p: p != "software")
                    for jobs in args.jobs]
    for trial in range(1, args.repeat + 1):
        # The first valid software pass must establish the evidence baseline.
        # Alternate subsequent matrix order without changing paired-build order.
        order = (reversed(combinations) if args.counterbalance and trial % 2 == 0
                 and baseline is not None else combinations)
        for profile, jobs in order:
            reference_runs = passes("reference", profile, jobs, {}) if reference else {}
            passes("candidate", profile, jobs, reference_runs)
    for row in rows:
        if row["problems"]:
            print(row["profile"], row["jobs"], row["phase"], " / ".join(row["problems"]))
    print(f"Results: {root / 'summary.json'}")
    return int(failed)


if __name__ == "__main__":
    raise SystemExit(main())
