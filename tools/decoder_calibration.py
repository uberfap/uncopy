"""Recommend a measured decoder configuration, never change scan defaults.

Consumes decoder_benchmark.py summary.json. Recommendations are scoped to
the tested media, build and environment, not evidence of universal recall.
"""
import argparse
import json
import math
from pathlib import Path
import re
from statistics import median

from decoder_benchmark import PROFILES, input_threads, planned_combinations, profile_settings

MAX_SUMMARY_BYTES = 64 * 1024 * 1024


def digest(value):
    return isinstance(value, str) and re.fullmatch(r"[a-f0-9]{64}", value) is not None


def integer(value, low, high):
    return type(value) is int and low <= value <= high


def positive(value):
    return (type(value) in (float, int) and math.isfinite(value) and value > 0)


def equal(row, key):
    comparison = row.get(key)
    return (isinstance(comparison, dict) and comparison.get("evidence_equal") is True
            and comparison.get("diagnostic_changes") == {}
            and comparison.get("invariant_counter_changes") == [])


def validate_provenance(data):
    if not isinstance(data, dict) or data.get("schema_version") != 1:
        raise ValueError("unsupported benchmark summary")
    p = data.get("provenance")
    if not isinstance(p, dict):
        raise ValueError("missing benchmark provenance")
    repeats = p.get("repeats")
    if not integer(repeats, 3, 20):
        raise ValueError("calibration requires 3..20 independent repetitions")
    profiles, workers = p.get("profiles"), p.get("workers")
    if (not isinstance(profiles, list) or not profiles
            or any(not isinstance(x, str) or x not in PROFILES for x in profiles)
            or len(set(profiles)) != len(profiles) or "software" not in profiles):
        raise ValueError("ordinary software baseline and unique known profiles required")
    if (not isinstance(workers, list) or not workers
            or any(not integer(x, 1, 32) for x in workers)
            or len(set(workers)) != len(workers)):
        raise ValueError("invalid worker matrix")
    binaries = p.get("executables_sha256")
    if (not isinstance(binaries, dict) or not digest(binaries.get("candidate"))
            or ("reference" in binaries and not digest(binaries["reference"]))):
        raise ValueError("missing executable fingerprints")
    inputs = p.get("inputs")
    if (not isinstance(inputs, list) or len(inputs) < 2 or any(
            not isinstance(i, dict) or not digest(i.get("sha256"))
            or type(i.get("bytes")) is not int or i["bytes"] < 0 for i in inputs)):
        raise ValueError("missing input fingerprints")
    if (p.get("sampling") != "dense" or type(p.get("warm")) is not bool
            or type(p.get("generated_controls")) is not bool
            or not isinstance(data.get("runs"), list)):
        raise ValueError("incomplete benchmark provenance")
    if not all(isinstance(row, dict) for row in data["runs"]):
        raise ValueError("invalid benchmark rows")
    budget = p.get("cpu_thread_budget")
    if budget is not None and not integer(budget, 1, 256):
        raise ValueError("invalid measured CPU thread budget")
    return p


def count(value, expected=None):
    """JSON booleans and non-integral numbers are not scanner counters."""
    return type(value) is int and value >= 0 and (expected is None or value == expected)


def check_row(row, profile, jobs, phase, role, p):
    expected_profile = profile
    if role == "reference":
        expected_profile = profile.partition("-threads")[0].removesuffix("-stream")
        if expected_profile == "cuda-thumbnail-selected":
            expected_profile = "cuda-thumbnail"
        elif expected_profile == "cuda-planar":
            expected_profile = "cuda"
    hardware, scale_first, threads = profile_settings(expected_profile)
    metrics = row.get("metrics")
    if (row.get("problems") != [] or not count(row.get("exit_code"), 0)
            or not count(row.get("partial_videos"), 0) or not count(row.get("issues"), 0)
            or not count(row.get("software_fallbacks"), 0)
            or not count(row.get("analyzed"), len(p["inputs"]))
            or not isinstance(metrics, dict)
            or not count(metrics.get("discovered_files"), len(p["inputs"]))
            or not count(metrics.get("jobs"), jobs)
            or not count(metrics.get("decode_jobs", jobs), jobs)
            or row.get("executable_sha256") != p["executables_sha256"][role]
            or row.get("profile") != expected_profile
            or row.get("requested_profile") != hardware
            or row.get("requested_scale_first") is not scale_first
            or not count(row.get("requested_decoder_threads", 1), threads)
            or row.get("requested_stream_grids", False) is not ("-stream" in expected_profile)
            or not count(row.get("jobs"), jobs) or not positive(row.get("wall_seconds"))):
        return False
    if p["generated_controls"]:
        localization = row.get("localization")
        if (not isinstance(localization, dict)
                or localization.get("located") != ["padded", "turn"]
                or localization.get("missed") != []
                or not count(localization.get("static_negative_records"), 0)):
            return False
    if phase == "cold":
        if (not positive(row.get("decode_seconds"))
                or not count(metrics.get("decoded_samples")) or metrics["decoded_samples"] == 0
                or not count(metrics.get("decoder_processes")) or metrics["decoder_processes"] == 0):
            return False
        if role == "candidate" and not equal(row, "software_comparison"):
            return False
    else:
        if (row.get("zero_decode") is not True or not count(metrics.get("decoder_processes"), 0)
                or not count(metrics.get("decoded_samples"), 0) or not equal(row, "cold_comparison")):
            return False
        # Older reference summaries may omit spool and per-worker timings.
        # When present, they must substantiate the claimed zero-decode pass.
        for value in (row.get("grid_spool_bytes"), metrics.get("grid_spool_bytes")):
            if value is not None and not count(value, 0):
                return False
        for key in ("decoder_worker_seconds", "fingerprint_worker_seconds"):
            for value in (row.get(key), metrics.get(key)):
                if value is not None and (type(value) not in (int, float) or value != 0):
                    return False
    if role == "candidate" and "reference" in p["executables_sha256"]:
        if not equal(row, "reference_comparison"):
            return False
    return True


def flags(profile, jobs):
    hardware, scale_first, threads = profile_settings(profile)
    result = ["--jobs", str(jobs), "--hwaccel", hardware,
              "--decoder-threads", str(threads)]
    if "-stream" in profile:
        result.append("--stream-grids")
    if scale_first:
        result.append("--scale-first")
    return result


def recommend(data, cpu_budget, baseline_jobs=4, minimum_gain=0.1):
    p = validate_provenance(data)
    if not integer(cpu_budget, 1, 256) or not integer(baseline_jobs, 1, 32):
        raise ValueError("invalid CPU budget or baseline workers")
    if baseline_jobs > cpu_budget:
        raise ValueError("baseline exceeds CPU budget")
    if not 0 <= minimum_gain < 1:
        raise ValueError("minimum gain must be in [0, 1)")
    measured_budget = p.get("cpu_thread_budget")
    planned = set(planned_combinations(p["profiles"], p["workers"], measured_budget))
    if ("software", baseline_jobs) not in planned:
        raise ValueError("requested baseline absent from measured matrix")
    phases = ["cold", "warm"] if p["warm"] else ["cold"]
    roles = ["candidate", "reference"] if "reference" in p["executables_sha256"] else ["candidate"]
    groups = {}
    for row in data["runs"]:
        profile = row.get("comparison_profile")
        jobs, phase, role, trial = (row.get(k) for k in ("jobs", "phase", "build_role", "trial"))
        if (not isinstance(profile, str) or type(jobs) is not int
                or (profile, jobs) not in planned or phase not in phases
                or role not in roles or not integer(trial, 1, p["repeats"])):
            raise ValueError("unexpected row outside the declared matrix")
        key = (profile, jobs, phase, role, trial)
        if key in groups:
            raise ValueError("duplicate benchmark row")
        groups[key] = row

    # Compare digests directly. A negative fixture can keep the same empty
    # match list even when the underlying thumbnails differ. A single cache
    # entry is expected for each distinct input content hash.
    control = groups.get(("software", baseline_jobs, "cold", "candidate", 1), {})
    payloads = control.get("fingerprint_payload_sha256")
    valid_control = (isinstance(payloads, list)
                     and len(payloads) == len({item["sha256"] for item in p["inputs"]})
                     and all(digest(value) for value in payloads))
    comparisons = []
    for profile in p["profiles"]:
        for jobs in p["workers"]:
            hardware, scale_first, _ = profile_settings(profile)
            requested_threads = input_threads(profile, jobs)
            item = {"profile": profile, "jobs": jobs,
                    "requested_input_threads": requested_threads, "eligible": False}
            comparisons.append(item)
            if (profile, jobs) not in planned:
                item["reason"] = "not measured: requested input decoder threads exceed benchmark budget"
                continue
            rows = []
            valid = True
            for phase in phases:
                for role in roles:
                    for trial in range(1, p["repeats"] + 1):
                        row = groups.get((profile, jobs, phase, role, trial))
                        if (not valid_control or row is None
                                or row.get("fingerprint_payload_sha256") != payloads
                                or not check_row(row, profile, jobs, phase, role, p)):
                            valid = False
                        elif role == "candidate" and phase == "cold":
                            rows.append(row)
            if not valid:
                item["reason"] = "missing, failed or evidence-divergent pass"
                continue
            times = [r["wall_seconds"] for r in rows]
            item.update(median_wall_seconds=median(times), min_wall_seconds=min(times),
                        max_wall_seconds=max(times),
                        median_decode_seconds=median(r["decode_seconds"] for r in rows))
            if hardware != "software":
                item["reason"] = "hardware execution unverified; diagnostic only"
            elif scale_first:
                item["reason"] = "alternative pixel conversion; diagnostic only"
            elif requested_threads > cpu_budget:
                item["reason"] = "requested input decoder threads exceed budget"
            else:
                item["eligible"] = True
    baseline = next(c for c in comparisons if c["profile"] == "software" and c["jobs"] == baseline_jobs)
    result = {
        "schema_version": 1,
        "scope": "tested input set, executable and environment only",
        "generated_controls": p["generated_controls"],
        "candidate_sha256": p["executables_sha256"]["candidate"],
        "repeats": p["repeats"],
        "cpu_budget": cpu_budget,
        "measured_cpu_thread_budget": measured_budget,
        "media_tool_identities": p.get("media_tool_identities"),
        "minimum_gain": minimum_gain,
        "baseline_jobs": baseline_jobs,
        "resource_monitoring": p.get("resource_monitoring", False),
        "counterbalance": p.get("counterbalance", False),
        "comparisons": comparisons,
        "recommendation": None,
        "limitations": [
            "Evidence equality is relative to the tested software reference, not ground truth.",
            "Fingerprint payload parity is a multiset comparison, not a per-source mapping.",
            "Requested FFmpeg input threads exclude filter, output, hashing and other threads.",
            "No hardware backend attribution or automatic settings change.",
            "Timing ranges are not confidence intervals and do not control thermal or OS-cache effects.",
        ],
    }
    if not baseline["eligible"]:
        result["status"] = "invalid_baseline"
        return result
    for item in comparisons:
        if item["eligible"]:
            item["median_speedup"] = baseline["median_wall_seconds"] / item["median_wall_seconds"]
            item["conservative_gain"] = 1 - item["max_wall_seconds"] / baseline["min_wall_seconds"]
    # Require even the slowest candidate to beat the fastest baseline by the
    # requested margin. A noisy or small gain does not justify a new profile.
    candidates = [i for i in comparisons if i["eligible"] and i is not baseline
                  and i["conservative_gain"] > 0 and i["conservative_gain"] >= minimum_gain]
    if not candidates:
        result["status"] = "retain_baseline"
        result["recommendation"] = {"profile": "software", "jobs": baseline_jobs,
                                    "flags": flags("software", baseline_jobs)}
        return result
    chosen = min(candidates, key=lambda i: (i["median_wall_seconds"], i["requested_input_threads"],
                                            i["jobs"], i["profile"]))
    result["status"] = "measured_improvement"
    result["recommendation"] = {"profile": chosen["profile"], "jobs": chosen["jobs"],
                                "flags": flags(chosen["profile"], chosen["jobs"]),
                                "median_speedup": chosen["median_speedup"],
                                "conservative_gain": chosen["conservative_gain"]}
    return result


def main(argv=None):
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("summary", type=Path)
    parser.add_argument("--cpu-budget", required=True, type=int)
    parser.add_argument("--baseline-jobs", type=int, default=4)
    parser.add_argument("--minimum-gain", type=float, default=0.1)
    parser.add_argument("--output", type=Path)
    args = parser.parse_args(argv)
    try:
        with args.summary.open("rb") as source:
            raw = source.read(MAX_SUMMARY_BYTES + 1)
        if len(raw) > MAX_SUMMARY_BYTES:
            raise ValueError("benchmark summary exceeds 64 MiB limit")
        result = recommend(json.loads(raw), args.cpu_budget, args.baseline_jobs, args.minimum_gain)
        encoded = json.dumps(result, indent=2, allow_nan=False)
        if args.output:
            with args.output.open("x", encoding="utf-8") as output:
                output.write(encoded + "\n")
        else:
            print(encoded)
    except (OSError, ValueError, TypeError) as error:
        parser.error(str(error))
    return int(result["status"] == "invalid_baseline")


if __name__ == "__main__":
    raise SystemExit(main())
