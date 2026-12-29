"""Compare decoder profiles and optional reference builds on chosen files.

Run after other scans finish. Every profile/worker combination uses a fresh
cache; the optional warm pass reuses only its own cache. Reports are retained
locally, including paths. Exact evidence differences are recorded, not hidden.
"""
import argparse
import hashlib
import json
import math
import os
import platform
import shutil
from pathlib import Path
from statistics import median
import subprocess
import tempfile
import time

from decoder_fixtures import generated_files, localization
from evidence import compare, read_json, report_schema


DEFAULT_PROFILES = ("software", "cuda", "cuda-thumbnail")
PROFILES = (*DEFAULT_PROFILES, "software-scale-first", "cuda-scale-first",
            "d3d11va", "qsv", "vaapi", "software-threads2",
            "software-threads4", "software-threads8", "cuda-threads2", "cuda-threads4",
            "cuda-thumbnail-selected", "cuda-planar", "cuda-planar-stream",
            "software-stream", "software-stream-threads2",
            "software-stream-threads4", "cuda-stream", "cuda-thumbnail-selected-stream",
            "cuda-planar-mixed-stream", "cuda-planar-mixed-qsv-stream")


def mixed_settings(profile, jobs):
    if profile not in ("cuda-planar-mixed-stream", "cuda-planar-mixed-qsv-stream"):
        return []
    qsv = int(profile == "cuda-planar-mixed-qsv-stream")
    software = jobs - 1 - qsv
    if software < 1:
        raise ValueError("mixed profiles require at least one worker per lane")
    lanes = [dict(hardware_requested="cuda-planar", workers=1, decoder_threads=1),
             dict(hardware_requested="software", workers=software, decoder_threads=4)]
    if qsv:
        lanes.append(dict(hardware_requested="qsv", workers=1, decoder_threads=1))
    return lanes


def profile_settings(profile):
    if profile in ("cuda-planar-mixed-stream", "cuda-planar-mixed-qsv-stream"):
        return "mixed", False, 1
    base, marker, value = profile.partition("-threads")
    base = base.removesuffix("-stream")
    threads = int(value) if marker else 1
    suffix = "-scale-first"
    return base.removesuffix(suffix), base.endswith(suffix), threads


def input_threads(profile, jobs):
    """Requested FFmpeg input threads, not a total CPU resource cap."""
    lanes = mixed_settings(profile, jobs)
    if lanes:
        return sum(lane["workers"] * lane["decoder_threads"] for lane in lanes)
    return jobs * profile_settings(profile)[2]


def planned_combinations(profiles, workers, budget=None):
    """Keep the initial ordinary software reference first, then prune the matrix."""
    return [(profile, jobs) for profile in sorted(profiles, key=lambda p: p != "software")
            for jobs in workers if budget is None or input_threads(profile, jobs) <= budget]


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


def media_tool_identities():
    """Identify the same PATH-resolved tools used by the child scanner."""
    result = {}
    for name in ("ffmpeg", "ffprobe"):
        executable = shutil.which(name)
        if executable is None:
            raise ValueError(f"{name} not found on PATH")
        path = Path(executable).resolve(strict=True)
        version = tool_version(str(path))
        if version is None:
            raise ValueError(f"could not identify {name} version")
        result[name] = {"path": str(path), "sha256": fingerprint(path), "version": version}
    return result


def payloads(cache):
    """Compare exact fingerprint payloads, excluding profile key and checksum."""
    values = []
    for path in sorted(cache.glob("*.ucfp")):
        size = path.stat().st_size
        if size <= 72:
            raise ValueError("truncated fingerprint")
        digest = hashlib.sha256()
        with path.open("rb") as file:
            if file.read(8) != b"UNCPFP01":
                raise ValueError("unexpected fingerprint format")
            file.seek(40)
            remaining = size - 72
            while remaining:
                data = file.read(min(remaining, 1024 * 1024))
                if not data:
                    raise ValueError("truncated fingerprint payload")
                digest.update(data)
                remaining -= len(data)
        values.append(digest.hexdigest())
    if not values:
        raise ValueError("no completed fingerprint payloads")
    return sorted(values)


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


def run(exe, files, directory, profile, jobs, phase, resources=False, lane_weights=None):
    destination = directory / (phase + ".json")
    log = directory / (phase + ".log")
    hardware, scale_first, threads = profile_settings(profile)
    lanes = mixed_settings(profile, jobs)
    lane_args = []
    if lanes:
        hardware = "cuda-planar"
        lane_args = ["--decode-jobs", "1",
                     "--software-decode-jobs", str(lanes[1]["workers"]),
                     "--software-decode-threads", "4"]
        if len(lanes) == 3:
            lane_args += ["--qsv-decode-jobs", "1"]
        if lane_weights is not None:
            lane_args += ["--decode-lane-weights", ",".join(map(str, lane_weights))]
    command = [
        str(exe), "find-excerpts", "--sampling", "dense",
        "--hwaccel", hardware, "--jobs", str(jobs), "--summary", *lane_args,
        *(["--stream-grids"] if "-stream" in profile else []),
        *(["--scale-first"] if scale_first else []),
        *(["--decoder-threads", str(threads)] if threads != 1 else []),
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
        # Outside the timed subprocess. Calibration compares every cold,
        # warm and reference payload against one software control.
        try:
            row["fingerprint_payload_sha256"] = payloads(directory / "cache")
        except (OSError, ValueError) as error:
            row["payload_error"] = str(error)
        return row, report
    return row, None


def check_run(row, report, files):
    problems = row["problems"] = []
    hardware, scale_first, threads = profile_settings(row["profile"])
    if (row.get("software_fallbacks") or row.get("requested_profile") != hardware
            or row.get("requested_scale_first") is not scale_first
            or row.get("requested_stream_grids", False) != ("-stream" in row["profile"])
            or row.get("requested_decoder_threads", 1) != threads):
        problems.append("unexpected decoder profile or fallback")
    if row["exit_code"]:
        problems.append("command failed")
    if report is None:
        problems.append("no report")
        return False
    if "payload_error" in row:
        problems.append("could not read completed fingerprint payloads")
    lanes = mixed_settings(row["profile"], row["jobs"])
    if lanes:
        decoder = report.get("decoder", {})
        assignments = decoder.get("assignments", [])
        expected = {(lane["hardware_requested"], lane["decoder_threads"]) for lane in lanes}
        observed = {(item.get("hardware_requested"), item.get("decoder_threads"))
                    for item in assignments}
        paths = {item.get("path") for item in assignments}
        if (decoder.get("lanes") != lanes
                or row["metrics"].get("decode_jobs") != row["jobs"]
                or len(assignments) != len(files) or len(paths) != len(files)
                or paths != {item["path"] for item in report["videos"]}
                or (observed != expected if row.get("requested_lane_weights") is None
                    else not observed <= expected)):
            problems.append("incomplete or unexpected mixed lane assignments")
        if decoder.get("lane_weights") != row.get("requested_lane_weights"):
            problems.append("unexpected mixed lane weights")
        row["lane_counts"] = {
            lane["hardware_requested"]: sum(item.get("hardware_requested") == lane["hardware_requested"]
                                            for item in assignments)
            for lane in lanes
        }
        lane_work = decoder.get("lane_work", [])
        row["lane_work"] = lane_work
        rates = row["lane_source_seconds_per_worker_second"] = {}
        if [item.get("hardware_requested") for item in lane_work] != [
                lane["hardware_requested"] for lane in lanes]:
            problems.append("missing or unexpected mixed lane work observations")
        else:
            for item in lane_work:
                hardware = item["hardware_requested"]
                counts = [item.get(key) for key in ("fresh_attempts", "completed_sources", "cache_hits")]
                seconds = [item.get(key) for key in ("completed_source_seconds", "completed_worker_seconds")]
                if (any(type(n) is not int or n < 0 for n in counts)
                        or any(type(n) not in (int, float) or not math.isfinite(n) or n < 0 for n in seconds)):
                    problems.append("invalid mixed lane work observation")
                    continue
                attempts, completed, hits = counts
                source_seconds, worker_seconds = seconds
                if (attempts != completed or completed + hits != row["lane_counts"][hardware]
                        or (completed == 0 and (source_seconds != 0 or worker_seconds != 0))
                        or (completed > 0 and (source_seconds <= 0 or worker_seconds <= 0))
                        or (row["phase"] == "warm" and attempts != 0)):
                    problems.append("inconsistent mixed lane work observation")
                    continue
                if completed:
                    rates[hardware] = source_seconds / worker_seconds
        restricted = decoder.get("software_only", [])
        probes = decoder.get("admission_probes")
        software_paths = {item.get("path") for item in assignments
                          if item.get("hardware_requested") == "software"}
        restricted_paths = {item.get("path") for item in restricted}
        minimum_probes = 1 if row["phase"] == "cold" else 0
        if (type(probes) is not int or not minimum_probes <= probes <= len(files)
                or len(restricted_paths) != len(restricted)
                or not restricted_paths <= software_paths
                or any(item.get("reason") != "unsupported_planar_metadata"
                       for item in restricted)):
            problems.append("invalid mixed admission evidence")
        row["admission_probes"] = probes
        row["software_only_count"] = len(restricted)
        row["admission_seconds"] = next(
            (stage["seconds"] for stage in row["metrics"].get("stages", [])
             if stage["stage"] == "Plan decode lanes"), None)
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


def cuda_recovery_only(baseline, report, row, comparison, baseline_payloads):
    """Recognize explicitly requested diagnostic-only recovery differences.

    Keep the raw comparison intact. This is a research gate for the corrected
    CUDA planar retry, not permission to ignore missing or changed evidence.
    Payload comparison is a multiset comparison, not per-source proof.
    """
    if (set(comparison["evidence_changes"]) != {"timeline_recovered"}
            or comparison["diagnostic_changes"] or comparison["invariant_counter_changes"]
            or not baseline_payloads
            or row.get("fingerprint_payload_sha256") != baseline_payloads):
        return False
    before, after = baseline["timeline_recovered"], report["timeline_recovered"]
    if len(set(before)) != len(before) or len(set(after)) != len(after):
        return False
    added = set(after) - set(before)
    if not added or not set(before) <= set(after):
        return False
    if row["profile"] in ("cuda-planar", "cuda-planar-stream"):
        eligible = {video["path"] for video in report["videos"]}
    elif "-mixed-" in row["profile"]:
        eligible = {item["path"] for item in report["decoder"]["assignments"]
                    if item["hardware_requested"] == "cuda-planar"}
    else:
        return False
    return added <= eligible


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
            if phase == "cold" and all("lane_source_seconds_per_worker_second" in r for r in valid):
                rates = {}
                for row in valid:
                    for lane, rate in row["lane_source_seconds_per_worker_second"].items():
                        rates.setdefault(lane, []).append(rate)
                stats["lane_source_seconds_per_worker_second"] = {
                    lane: dict(median=median(values), minimum=min(values), maximum=max(values),
                               observations=len(values))
                    for lane, values in rates.items()
                }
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
    parser.add_argument("--cpu-thread-budget", type=int,
                        help="skip combinations exceeding requested input decoder thread budget (1..256)")
    parser.add_argument("--pin-media-tools", action="store_true",
                        help="require identical FFmpeg and ffprobe binaries and version at each pass boundary")
    parser.add_argument("--mixed-lane-weights",
                        help="relative per-worker CUDA, software, QSV speeds (1..1000 each)")
    parser.add_argument("--allow-cuda-recovery-diagnostic", action="store_true",
                        help="allow only additional CUDA planar recovery flags with exact payload parity")
    parser.add_argument("--require-exact-payloads", action="store_true",
                        help="require exact candidate software payload, diagnostic and counter parity")
    parser.add_argument("--resources", action="store_true",
                        help="sample optional process-tree and NVIDIA device-wide counters")
    parser.add_argument("--repeat", type=int, default=1, help="independent runs per combination (1..20)")
    parser.add_argument("--counterbalance", action="store_true",
                        help="reverse candidate combination order on even trials after software baseline")
    parser.add_argument("--generated", action="store_true", help="generate four controls instead of using files")
    parser.add_argument("--planar-fixtures", action="store_true",
                        help="use H264 instead of MPEG4 for the generated padded VFR control")
    parser.add_argument("files", nargs="*", type=Path)
    args = parser.parse_args(argv)
    if not 1 <= args.repeat <= 20:
        parser.error("repeat must be 1..20")
    if args.generated and args.files:
        parser.error("--generated cannot be combined with files")
    if args.planar_fixtures and not args.generated:
        parser.error("--planar-fixtures requires --generated")
    if args.generated and not args.planar_fixtures and any(p.startswith("cuda-planar") for p in args.profiles):
        parser.error("CUDA planar requires --planar-fixtures with --generated")
    if any(not 1 <= jobs <= 32 for jobs in args.jobs):
        parser.error("jobs must be 1..32")
    if args.allow_cuda_recovery_diagnostic and not args.require_exact_payloads:
        parser.error("--allow-cuda-recovery-diagnostic requires --require-exact-payloads")
    if args.require_exact_payloads and "software" not in args.profiles:
        parser.error("--require-exact-payloads requires the current-build software reference")
    mixed = any("-mixed-" in profile for profile in args.profiles)
    lane_weights = None
    if args.mixed_lane_weights is not None:
        try:
            lane_weights = [int(value) for value in args.mixed_lane_weights.split(",")]
        except ValueError:
            parser.error("mixed lane weights must be three integers in 1..1000")
        if len(lane_weights) != 3 or not all(1 <= weight <= 1000 for weight in lane_weights):
            parser.error("mixed lane weights must be three integers in 1..1000")
        if not mixed:
            parser.error("mixed lane weights require a mixed profile")
    if mixed:
        if "software" not in args.profiles:
            parser.error("mixed profiles require the software reference")
        if args.reference:
            parser.error("mixed profiles use the current build software baseline, not legacy executables")
        try:
            for profile in args.profiles:
                for jobs in args.jobs:
                    mixed_settings(profile, jobs)
        except ValueError as error:
            parser.error(str(error))
    if len(set(args.jobs)) != len(args.jobs) or len(set(args.profiles)) != len(args.profiles):
        parser.error("duplicate jobs or profiles")
    if args.cpu_thread_budget is not None and not 1 <= args.cpu_thread_budget <= 256:
        parser.error("CPU thread budget must be 1..256")
    combinations = planned_combinations(args.profiles, args.jobs, args.cpu_thread_budget)
    if not combinations:
        parser.error("no combination fits the CPU thread budget")
    if "software" in args.profiles and not any(p == "software" for p, _ in combinations):
        parser.error("no ordinary software reference fits the CPU thread budget")
    try:
        media_tools = media_tool_identities() if args.pin_media_tools else None
    except (OSError, ValueError) as error:
        parser.error(str(error))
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
        files = generated_files(root / "generated", planar=args.planar_fixtures)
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
        "planar_fixtures": args.planar_fixtures,
        "require_exact_payloads": args.require_exact_payloads,
        "allow_cuda_recovery_diagnostic": args.allow_cuda_recovery_diagnostic,
        "profiles": args.profiles,
        "mixed_lane_weights": lane_weights,
        "workers": args.jobs,
        "cpu_thread_budget": args.cpu_thread_budget,
        "media_tool_identities": media_tools,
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
                    and [fingerprint(p) for p in files] == inputs
                    and (media_tools is None or media_tool_identities() == media_tools))

        if not unchanged():
            parser.error("executable, media tools or input changed before benchmark pass")
        extra = {"resources": True} if args.resources else {}
        if lane_weights is not None and mixed_settings(profile, jobs):
            extra["lane_weights"] = lane_weights
        row, report = run(binary, files, directory, profile, jobs, phase, **extra)
        if "lane_weights" in extra:
            row["requested_lane_weights"] = lane_weights
        row.update(build_role=role, executable_sha256=expected[role], trial=trial)
        if args.generated and report is not None:
            row["localization"] = localization(report)
        if not unchanged():
            parser.error("executable, media tools or input changed during benchmark pass")
        return row, report

    rows = []
    baseline = None
    baseline_payloads = None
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
        nonlocal baseline, baseline_payloads
        name = f"{profile}-j{jobs}-r{trial}"
        directory = root / (name if role == "candidate" else "reference-" + name)
        directory.mkdir()
        # Beta.2 has no thread-count option. Compare threaded candidates
        # against the same base decoder with its one-thread reference.
        run_profile = profile
        if role == "reference":
            run_profile = profile.partition("-threads")[0].removesuffix("-stream")
            if run_profile == "cuda-thumbnail-selected":
                run_profile = "cuda-thumbnail"
            elif run_profile == "cuda-planar":
                run_profile = "cuda"
        cold, report = measured(directory, role, run_profile, jobs, "cold")
        cold["comparison_profile"] = profile
        usable = check_run(cold, report, files)
        if usable and role == "candidate":
            if profile == "software" and baseline is None:
                baseline = report
                baseline_payloads = cold.get("fingerprint_payload_sha256")
            if baseline is not None:
                cold["software_comparison"] = compare(baseline, report)
                comparison = cold["software_comparison"]
                cold["cuda_recovery_diagnostic_only"] = (
                    args.allow_cuda_recovery_diagnostic
                    and cuda_recovery_only(baseline, report, cold, comparison, baseline_payloads))
                if not comparison["evidence_equal"] and not cold["cuda_recovery_diagnostic_only"]:
                    cold["problems"].append("different evidence from software")
            elif "software" in args.profiles:
                cold["problems"].append("software reference unavailable")
            if args.require_exact_payloads or mixed_settings(profile, jobs):
                parity = cold.get("software_comparison", {})
                if (not baseline_payloads
                        or len(baseline_payloads) != len(set(inputs))
                        or cold.get("fingerprint_payload_sha256") != baseline_payloads
                        or (not parity.get("evidence_equal")
                            and not cold.get("cuda_recovery_diagnostic_only"))
                        or parity.get("diagnostic_changes")
                        or parity.get("invariant_counter_changes")):
                    cold["problems"].append("exact software payload, diagnostic or counter parity failed")
            compare_reference(cold, report, reference_runs)
        record(cold)
        results = {"cold": (cold, report)}
        if args.warm and usable:
            warm, second = measured(directory, role, run_profile, jobs, "warm")
            warm["comparison_profile"] = profile
            if check_run(warm, second, files):
                if cold["problems"]:
                    warm["problems"].append("cold pass failed evidence checks")
                warm["cold_comparison"] = compare(report, second)
                if not warm["cold_comparison"]["evidence_equal"]:
                    warm["problems"].append("different evidence from cold pass")
                if (role == "candidate"
                        and (args.require_exact_payloads or mixed_settings(profile, jobs))):
                    parity = warm["cold_comparison"]
                    if (not cold.get("fingerprint_payload_sha256")
                            or cold["fingerprint_payload_sha256"] != warm.get("fingerprint_payload_sha256")
                            or parity.get("diagnostic_changes") or parity.get("invariant_counter_changes")):
                        warm["problems"].append("exact warm payload, diagnostic or counter parity failed")
                if mixed_settings(profile, jobs):
                    if (report["decoder"].get("assignments") != second["decoder"].get("assignments")
                            or report["decoder"].get("software_only") != second["decoder"].get("software_only")):
                        warm["problems"].append("mixed warm assignment parity failed")
                    if role == "candidate" and warm["admission_probes"] != 0:
                        warm["problems"].append("mixed warm pass repeated admission probes")
                if role == "candidate":
                    compare_reference(warm, second, reference_runs)
            record(warm)
            results["warm"] = (warm, second)
        return results

    # The candidate software reference is established first. Each requested
    # published-build pass uses its own fresh cache; no cross-build reuse.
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
