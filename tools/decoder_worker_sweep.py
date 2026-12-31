#!/usr/bin/env python3
"""Run and select an evidence-gated local software worker/thread sweep (#66).

Use a small representative set, the previous stable Windows validation summary,
or generated controls. Only advisory flags are returned; no defaults change.
The benchmark reports and caches stay local and may contain private paths.
"""
import argparse
from collections import Counter
import json
from pathlib import Path
import subprocess
import sys
import tempfile

from decoder_benchmark import (PROFILES, fingerprint, media_tool_identities,
                               planned_combinations, payloads, summarize)
from decoder_calibration import MAX_SUMMARY_BYTES, digest, integer, recommend
from evidence import compare, report_schema
from stable_decoder_validation import load_inputs


SOFTWARE_PROFILES = tuple(p for p in PROFILES if p.startswith("software")
                          and p != "software-scale-first")
DEFAULT_PROFILES = ("software", "software-threads2", "software-threads4")


def load_summary(path):
    with path.open("rb") as source:
        raw = source.read(MAX_SUMMARY_BYTES + 1)
    if len(raw) > MAX_SUMMARY_BYTES:
        raise ValueError("benchmark summary exceeds 64 MiB limit")
    return json.loads(raw)


def input_identities(files):
    return Counter((fingerprint(path), path.stat().st_size) for path in files)


def recorded_inputs(data):
    rows = data["provenance"]["inputs"]
    if (not isinstance(rows, list) or len(rows) < 2 or any(
            not isinstance(row, dict) or not digest(row.get("sha256"))
            or not integer(row.get("bytes"), 1, 2**64 - 1) for row in rows)):
        raise ValueError("invalid input provenance")
    return Counter((row["sha256"], row["bytes"]) for row in rows)


def resolve_inputs(files, previous_summary, generated):
    if sum((bool(files), previous_summary is not None, generated)) != 1:
        raise ValueError("choose exactly one of files, --previous-summary, or --generated")
    if generated:
        return [], None
    if previous_summary is not None:
        # The existing helper checks the eight-video stable validation cohort,
        # refuses an escaping report path, and rehashes every original source.
        expected = recorded_inputs(load_summary(previous_summary))
        files, _ = load_inputs(previous_summary)
    else:
        files = [path.resolve(strict=True) for path in files]
        expected = None
    if (len(files) < 2 or len(set(files)) != len(files)
            or not all(path.is_file() for path in files)):
        raise ValueError("provide at least two distinct regular files, not a library directory")
    observed = input_identities(files)
    if expected is not None and observed != expected:
        raise ValueError("source bytes differ from the earlier benchmark")
    return files, observed


def matrix(profiles, jobs, baseline_jobs, cpu_budget):
    if (not 1 <= cpu_budget <= 256 or not 1 <= baseline_jobs <= min(32, cpu_budget)
            or not profiles or len(set(profiles)) != len(profiles)
            or "software" not in profiles or any(p not in SOFTWARE_PROFILES for p in profiles)):
        raise ValueError("invalid CPU budget, baseline or software profiles")
    if jobs is None:
        jobs = sorted({j for j in (2, 4, 6, baseline_jobs) if j <= cpu_budget})
    if (not jobs or len(set(jobs)) != len(jobs) or baseline_jobs not in jobs
            or any(not 1 <= j <= min(cpu_budget, 32) for j in jobs)):
        raise ValueError("worker matrix must be unique, include baseline, and fit CPU budget")
    # The first measured evidence reference is the exact requested baseline.
    jobs = [baseline_jobs, *(j for j in jobs if j != baseline_jobs)]
    profiles = ["software", *(p for p in profiles if p != "software")]
    if len(planned_combinations(profiles, jobs, cpu_budget)) < 2:
        raise ValueError("need at least two measured configurations within budget")
    return profiles, jobs


def validate_sweep(data, *, candidate, tool_ids, expected_inputs, profiles, jobs,
                   cpu_budget, repeat, generated):
    p = data["provenance"]
    if (p.get("executables_sha256") != {"candidate": candidate}
            or p.get("media_tool_identities") != tool_ids
            or p.get("profiles") != profiles or p.get("workers") != jobs
            or p.get("cpu_thread_budget") != cpu_budget or p.get("repeats") != repeat
            or p.get("generated_controls") is not generated
            or p.get("require_exact_payloads") is not True or p.get("warm") is not True
            or p.get("counterbalance") is not True
            or (expected_inputs is not None and recorded_inputs(data) != expected_inputs)):
        raise ValueError("benchmark provenance does not match the requested sweep")
    combinations = planned_combinations(profiles, jobs, cpu_budget)
    expected = [(trial, profile, worker, phase)
                for trial in range(1, repeat + 1)
                for profile, worker in (list(reversed(combinations)) if trial % 2 == 0 else combinations)
                for phase in ("cold", "warm")]
    actual = [(row.get("trial"), row.get("comparison_profile"), row.get("jobs"), row.get("phase"))
              for row in data["runs"]]
    if actual != expected:
        raise ValueError("missing, extra or incorrectly ordered sweep pass")


def replay_artifacts(data, directory, files):
    """Revalidate the local artifacts; a summary's parity flags are not proof."""
    directory = directory.resolve(strict=True)
    expected_paths = {str(p) for p in files} if files else None
    baseline = cold = None
    for row in data["runs"]:
        run_dir = f'{row["comparison_profile"]}-j{row["jobs"]}-r{row["trial"]}'
        relative = Path(run_dir) / (row["phase"] + ".json")
        if Path(row["report"]) != relative:
            raise ValueError("wrong report path for measured pass")
        path = directory / relative
        if path.resolve(strict=True) != path:
            raise ValueError("unexpected report path alias")
        report = report_schema(load_summary(path))
        observed_paths = [v["path"] for v in report["videos"]]
        if len(set(observed_paths)) != len(observed_paths):
            raise ValueError("duplicate report source")
        if expected_paths is None:
            generated = directory / "generated"
            sources = [Path(p).resolve(strict=True) for p in observed_paths]
            if (any(not p.is_relative_to(generated) or not p.is_file() for p in sources)
                    or input_identities(sources) != recorded_inputs(data)):
                raise ValueError("generated source provenance mismatch")
            expected_paths = set(observed_paths)
        if set(observed_paths) != expected_paths:
            raise ValueError("report source set differs from measured inputs")
        actual = dict(analyzed=len(report["videos"]), issues=len(report["issues"]),
                      partial_videos=len(report["partial_videos"]),
                      matches=len(report["matches"]), metrics=report["metrics"], **summarize(report))
        # Compare actual scanner observations, not the wall time measured by
        # the parent process, which is not a scanner-report field.
        if any(row.get(key) != actual[key] for key in actual):
            raise ValueError("report observations disagree with summary")
        cache = directory / run_dir / "cache"
        if cache.resolve(strict=True) != cache or any(
                p.is_symlink() for p in cache.glob("*.ucfp")):
            raise ValueError("unexpected cache path alias")
        if payloads(cache) != row["fingerprint_payload_sha256"]:
            raise ValueError("retained fingerprint payload differs from summary")
        if row["phase"] == "cold":
            if baseline is None:
                baseline = report
            reference, cold = baseline, report
        else:
            reference = cold
        parity = compare(reference, report)
        if (not parity["evidence_equal"] or parity["diagnostic_changes"]
                or parity["invariant_counter_changes"]):
            raise ValueError("retained report evidence differs from comparison reference")


def run_sweep(exe, output, files, expected_inputs, *, profiles, jobs, baseline_jobs,
              cpu_budget, repeat, minimum_gain, generated=False, resources=False):
    exe = exe.resolve(strict=True)
    candidate = fingerprint(exe)
    tool_ids = media_tool_identities()
    output.mkdir(parents=True, exist_ok=True)
    root = Path(tempfile.mkdtemp(prefix="worker-sweep-", dir=output.resolve()))
    script = Path(__file__).with_name("decoder_benchmark.py").resolve()
    command = [sys.executable, str(script), "--uncopy", str(exe),
               "--output-dir", str(root), "--profiles", *profiles,
               "--jobs", *map(str, jobs), "--repeat", str(repeat),
               "--cpu-thread-budget", str(cpu_budget), "--pin-media-tools",
               "--warm", "--counterbalance", "--require-exact-payloads"]
    if resources:
        command.append("--resources")
    if generated:
        command.append("--generated")
    else:
        command += ["--", *map(str, files)]
    print(f"Measuring {len(planned_combinations(profiles, jobs, cpu_budget))} configurations; "
          f"{repeat} cold/warm repetitions each. Reports stay in {root}", flush=True)
    try:
        exit_code = subprocess.run(command, check=False).returncode
        failure = None
    except (OSError, KeyboardInterrupt) as error:
        exit_code = 130 if isinstance(error, KeyboardInterrupt) else 1
        failure = "benchmark interrupted" if exit_code == 130 else str(error)
    summaries = list(root.glob("decoder-*/summary.json"))
    result = {"schema_version": 1, "status": "invalid_sweep", "recommendation": None}
    try:
        if failure is not None:
            raise ValueError(failure)
        if exit_code != 0:
            raise ValueError(f"benchmark returned exit code {exit_code}; inspect local pass diagnostics")
        if len(summaries) != 1:
            raise ValueError("expected exactly one benchmark summary")
        data = load_summary(summaries[0])
        validate_sweep(data, candidate=candidate, tool_ids=tool_ids, expected_inputs=expected_inputs,
                       profiles=profiles, jobs=jobs, cpu_budget=cpu_budget, repeat=repeat,
                       generated=generated)
        replay_artifacts(data, summaries[0].parent, files)
        if fingerprint(exe) != candidate or media_tool_identities() != tool_ids:
            raise ValueError("candidate executable or media tools changed during sweep")
        if expected_inputs is not None and input_identities(files) != expected_inputs:
            raise ValueError("source bytes changed during sweep")
        result = recommend(data, cpu_budget, baseline_jobs, minimum_gain)
        # Unlike the standalone selector, this acquisition tool promises a
        # complete valid matrix. Do not select among a partially rejected
        # sweep even if a damaged or stale subprocess summary claims success.
        measured = set(planned_combinations(profiles, jobs, cpu_budget))
        if result["status"] != "invalid_baseline" and any(
                not comparison["eligible"] for comparison in result["comparisons"]
                if (comparison["profile"], comparison["jobs"]) in measured):
            result.update(status="invalid_sweep", recommendation=None,
                          reason="one or more measured configurations failed the independent evidence gate")
        result["input_identities"] = data["provenance"]["inputs"]
        result["benchmark_platform"] = data["provenance"].get("platform")
    except (OSError, ValueError, KeyError, TypeError) as error:
        result = {"schema_version": 1, "status": "invalid_sweep", "recommendation": None,
                  "reason": str(error)}
    result["benchmark_exit_code"] = exit_code
    if len(summaries) == 1:
        result["benchmark_summary"] = str(summaries[0].relative_to(root))
    destination = root / "recommendation.json"
    with destination.open("x", encoding="utf-8") as file:
        json.dump(result, file, indent=2, allow_nan=False)
        file.write("\n")
    print(f"{result['status']}: {destination}")
    if result["recommendation"] is not None:
        print("Advisory flags: " + " ".join(result["recommendation"]["flags"]))
    elif "reason" in result:
        print(result["reason"])
    return int(result["status"] in ("invalid_sweep", "invalid_baseline"))


def main(argv=None):
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--uncopy", type=Path, required=True)
    parser.add_argument("--output-dir", type=Path, required=True)
    parser.add_argument("--cpu-budget", type=int, required=True)
    parser.add_argument("--baseline-jobs", type=int, default=3)
    parser.add_argument("--jobs", nargs="+", type=int)
    parser.add_argument("--profiles", nargs="+", choices=SOFTWARE_PROFILES,
                        default=list(DEFAULT_PROFILES))
    parser.add_argument("--repeat", type=int, default=3)
    parser.add_argument("--minimum-gain", type=float, default=0.1)
    parser.add_argument("--resources", action="store_true", help="optional resource diagnostics")
    parser.add_argument("--generated", action="store_true")
    parser.add_argument("--previous-summary", type=Path,
                        help="earlier successful eight-source stable mixed validation summary")
    parser.add_argument("files", nargs="*", type=Path)
    args = parser.parse_args(argv)
    try:
        if not 3 <= args.repeat <= 20 or not 0 <= args.minimum_gain < 1:
            raise ValueError("repeat must be 3..20; minimum gain must be in [0, 1)")
        profiles, jobs = matrix(args.profiles, args.jobs, args.baseline_jobs, args.cpu_budget)
        files, expected = resolve_inputs(args.files, args.previous_summary, args.generated)
        return run_sweep(args.uncopy, args.output_dir, files, expected, profiles=profiles,
                         jobs=jobs, baseline_jobs=args.baseline_jobs, cpu_budget=args.cpu_budget,
                         repeat=args.repeat, minimum_gain=args.minimum_gain,
                         generated=args.generated, resources=args.resources)
    except (OSError, ValueError, KeyError, TypeError) as error:
        parser.error(str(error))


if __name__ == "__main__":
    raise SystemExit(main())
