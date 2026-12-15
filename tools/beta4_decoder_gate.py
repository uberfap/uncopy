"""Focused beta.4 mixed-library software and resumability validation.

Fresh independent fingerprint caches, exact payload/evidence parity, observed
wall times. Raw native reports remain local; summary omits media paths/digests.
"""
import argparse
from collections import Counter
import json
import math
import os
from pathlib import Path
import platform
from statistics import median
import subprocess
import sys
import tempfile
import threading
import time

from checkpoint_benchmark import PROBE_FIELDS, eligible_metadata, validate_checkpoint
from decoder_benchmark import fingerprint, payloads, summarize, tool_version
from decoder_fixtures import generated_files, localization
from evidence import compare, read_json, report_schema

EXTENSIONS = {".mp4", ".m4v", ".mov", ".mkv", ".avi", ".webm"}


def probe(path):
    result = subprocess.run(
        ["ffprobe", "-v", "error", "-protocol_whitelist", "file",
         "-select_streams", "V:0", "-show_entries", PROBE_FIELDS, "-of", "json", str(path)],
        capture_output=True, timeout=15, check=True)
    if result.stderr:
        raise ValueError("probe diagnostics")
    data = json.loads(result.stdout)
    if len(data["streams"]) != 1:
        raise ValueError("missing selected video")
    duration = float(data["format"]["duration"])
    codec = data["streams"][0]["codec_name"]
    if not math.isfinite(duration) or duration <= 0 or not isinstance(codec, str):
        raise ValueError("invalid duration or codec")
    return data, duration, codec


def select_inputs(root, count, minimum, maximum, checkpoint_min, seconds,
                  max_probes, inspect=probe, identify=fingerprint, progress=True,
                  excluded=()):
    """Deterministic bounded screen; admission at actual decode remains authoritative."""
    groups = {True: [], False: []}
    seen = set()
    attempted = 0
    excluded = {path.resolve(strict=True) for path in excluded}
    if any(not path.is_relative_to(root) or not path.is_file() for path in excluded):
        raise ValueError("excluded files must be regular files inside the library")
    skipped = set()
    target = count // 2
    for path in sorted(root.rglob("*"), key=lambda p: (str(p).casefold(), str(p))):
        if path.suffix.lower() not in EXTENSIONS or path.is_symlink() or not path.is_file():
            continue
        try:
            path = path.resolve(strict=True)
            if not path.is_relative_to(root):
                continue
            if path in excluded:
                skipped.add(path)
                continue
            if attempted >= max_probes:
                break
            attempted += 1
            if progress and attempted % 20 == 0:
                print(f"Probed {attempted} media candidates", file=sys.stderr, flush=True)
            data, duration, codec = inspect(path)
            if not minimum <= duration <= maximum:
                continue
            eligible = eligible_metadata(data, checkpoint_min, maximum, seconds)
            if len(groups[eligible]) >= count - 1:
                continue
            digest = identify(path)
            if digest in seen:
                continue
            seen.add(digest)
            groups[eligible].append((path, duration, codec))
            if len(groups[True]) >= target and len(groups[False]) >= count - target:
                break
        except (OSError, ValueError, KeyError, TypeError, subprocess.SubprocessError):
            continue
    if not all(groups.values()) or sum(map(len, groups.values())) < count:
        raise ValueError("insufficient distinct mixed inputs within probe/duration bounds")
    n = min(len(groups[True]), max(target, count - len(groups[False])))
    chosen = groups[True][:n] + groups[False][:count - n]
    return [p for p, _, _ in chosen], {
        "probes": attempted, "prefilter_admitted": n,
        "explicit_exclusions": len(excluded), "excluded_encountered": len(skipped),
        "duration_seconds": sum(d for _, d, _ in chosen),
        "codecs": dict(Counter(c for _, _, c in chosen)),
    }


def plan(candidate, reference=None):
    rows = [("reference-default", reference)] if reference else []
    return rows + [(name, candidate) for name in
                   ("candidate-default", "candidate-budget", "candidate-resume")]


def command_for(name, exe, files, directory, phase, settings):
    command = [str(exe), "find-excerpts", "--sampling", "dense",
               "--jobs", str(settings["jobs"]), "--no-progress", "--summary",
               "--cache-dir", str(directory / "cache"),
               "--json-report", str(directory / (phase + ".json"))]
    if name in ("candidate-budget", "candidate-resume"):
        command += ["--decode-cpu-budget", settings["cpu_budget"]]
    if name == "candidate-resume":
        command += ["--checkpoint-seconds", str(settings["seconds"]),
                    "--checkpoint-batch-windows", str(settings["batch"]),
                    "--checkpoint-auto-min-seconds", str(settings["checkpoint_min"]),
                    "--checkpoint-continuous"]
    return command + list(map(str, files))


def expected_budget(budget):
    threads = 1 if budget < 4 else 2 if budget < 8 else 4
    return min(4, budget // threads), threads


def validate(name, phase, report, row, count, settings, generated):
    problems = []
    decoder, metrics = report["decoder"], report["metrics"]
    workers, threads = metrics.get("decode_jobs"), decoder.get("decoder_threads")
    # Retain counts, not raw diagnostic strings or private media paths.
    row.update(analyzed_files=len(report["videos"]),
               discovered_files=metrics["discovered_files"],
               issue_count=len(report["issues"]),
               partial_count=len(report["partial_videos"]),
               timeline_recovered_count=len(report.get("timeline_recovered", [])))
    if (row["exit_code"] or report["issues"] or report["partial_videos"]
            or len(report["videos"]) != count or metrics["discovered_files"] != count
            or decoder.get("hardware_requested") != "software"
            or decoder.get("software_fallbacks") or decoder.get("scale_first")
            or decoder.get("stream_grids") or metrics.get("jobs") != settings["jobs"]):
        problems.append("incomplete or unexpected decoder evidence")
    if name in ("candidate-budget", "candidate-resume"):
        budget = settings["cpu_budget"]
        allowed = {expected_budget(n) for n in range(1, 257)} if budget == "auto" else {
            expected_budget(int(budget))}
        if (workers, threads) not in allowed:
            problems.append("unexpected resolved CPU budget")
    elif (workers, threads) != (settings["jobs"], 1):
        problems.append("unexpected ordinary decoder budget")
    row["decode_jobs"] = workers
    if name == "candidate-resume":
        sequential = decoder.get("checkpoint_sequential")
        if (decoder.get("checkpoint_seconds") != settings["seconds"]
                or decoder.get("checkpoint_batch_windows") != settings["batch"]
                or decoder.get("checkpoint_auto_min_seconds") != settings["checkpoint_min"]
                or decoder.get("checkpoint_continuous") is not True
                or not isinstance(sequential, list)):
            problems.append("unexpected checkpoint admission settings")
        else:
            paths = [entry["path"] for entry in sequential]
            if (not 0 < len(set(paths)) == len(paths) < count
                    or any(entry["reason"] not in ("below_minimum_duration", "unsupported_timeline")
                           for entry in sequential)):
                problems.append("mixed admission not exercised")
            row["sequential_reasons"] = dict(Counter(entry["reason"] for entry in sequential))
        row["checkpoint"] = report.get("checkpoint")
        problems.extend(validate_checkpoint(row["checkpoint"], settings["batch"], phase))
        # Sequentially admitted media can legitimately retry once after
        # filter reinitialization. A completed cold scan otherwise needs one
        # launch per distinct source, including each continuous checkpoint source.
        if phase == "cold":
            expected_launches = count + len(report["timeline_recovered"])
            if metrics["decoder_processes"] != expected_launches:
                problems.append("unexpected mixed decode session count")
    elif "checkpoint" in report or "checkpoint_seconds" in decoder:
        problems.append("ordinary scan used checkpoints")
    if phase == "warm" and any(metrics[k] for k in
                               ("decoder_processes", "decoded_samples", "grid_spool_bytes")):
        problems.append("warm scan performed decoding")
    if generated:
        row["localization"] = localization(report)
        if row["localization"]["missed"] or row["localization"]["static_negative_records"]:
            problems.append("generated positive or negative control failed")
    for key in ("wall_seconds", "decode_seconds"):
        if (not isinstance(row.get(key), (int, float))
                or not math.isfinite(row[key]) or row[key] < 0):
            problems.append("invalid timing")
    return problems


def measure(name, exe, files, directory, phase, settings):
    command = command_for(name, exe, files, directory, phase, settings)
    stop = threading.Event()
    started = time.monotonic()
    def heartbeat():
        while not stop.wait(10):
            print(f"  scan running: {time.monotonic() - started:.0f}s", file=sys.stderr, flush=True)
    watcher = threading.Thread(target=heartbeat, daemon=True)
    watcher.start()
    try:
        with (directory / (phase + ".log")).open("xb") as log:
            if settings["resources"]:
                from decoder_telemetry import monitored_run
                code, elapsed, resources = monitored_run(command, log)
            else:
                code = subprocess.run(command, stdout=log, stderr=subprocess.STDOUT).returncode
                elapsed, resources = time.monotonic() - started, None
    finally:
        stop.set()
        watcher.join()
    row = dict(exit_code=code, wall_seconds=elapsed, resources=resources)
    destination = directory / (phase + ".json")
    if not destination.is_file():
        return row, None, []
    report = report_schema(read_json(destination))
    row.update(summarize(report))
    row.update(decoder_processes=report["metrics"]["decoder_processes"],
               decoded_samples=report["metrics"]["decoded_samples"],
               matches=len(report["matches"]))
    return row, report, payloads(directory / "cache")


def run_gate(root, files, matrix, settings, selection, generated, runner=measure):
    paths = list(dict.fromkeys([*files, *(exe for _, exe in matrix)]))
    identities = {p: fingerprint(p) for p in paths}
    if len({identities[p] for p in files}) != len(files):
        raise ValueError("duplicate media payload in selected inputs")
    result = dict(schema_version=1, status="running", valid=False, generated=generated,
                  platform=platform.platform(), ffmpeg=tool_version("ffmpeg"),
                  ffprobe=tool_version("ffprobe"), settings=settings, selection=selection,
                  input_count=len(files), input_bytes=sum(p.stat().st_size for p in files),
                  executables={name: identities[exe] for name, exe in matrix},
                  planned_passes=2 * len(matrix) * settings["repeat"], rows=[])
    if not result["ffmpeg"] or not result["ffprobe"]:
        raise ValueError("FFmpeg and ffprobe required")
    def save():
        tmp = root / "summary.tmp"
        tmp.write_text(json.dumps(result, indent=2, allow_nan=False) + "\n", encoding="utf-8")
        os.replace(tmp, root / "summary.json")
    save()
    baseline = None
    budget = None
    admissions = None
    try:
        for trial in range(1, settings["repeat"] + 1):
            order = matrix if trial % 2 else list(reversed(matrix))
            for name, exe in order:
                directory = root / f"trial-{trial}-{name}"
                directory.mkdir()
                for phase in ("cold", "warm"):
                    print(f"[{len(result['rows'])+1}/{result['planned_passes']}] "
                          f"{name} {phase}", file=sys.stderr, flush=True)
                    row, report, fingerprints = runner(name, exe, files, directory, phase, settings)
                    if any(fingerprint(p) != digest for p, digest in identities.items()):
                        raise ValueError("input or executable changed")
                    row.update(profile=name, trial=trial, phase=phase)
                    problems = row["problems"] = []
                    if report is None:
                        problems.append("native report missing")
                    else:
                        problems.extend(validate(name, phase, report, row, len(files), settings, generated))
                    row["payload_count"] = len(fingerprints)
                    if len(fingerprints) != len(files):
                        problems.append("incomplete fingerprint payload set")
                    if report is not None and not problems:
                        if baseline is None:
                            baseline = (report, fingerprints)
                        parity = compare(baseline[0], report)
                        row.update(evidence_equal=parity["evidence_equal"],
                                   payload_equal=baseline[1] == fingerprints,
                                   diagnostics_equal=not parity["diagnostic_changes"],
                                   counters_equal=not parity["invariant_counter_changes"])
                        if not all(row[k] for k in ("evidence_equal", "payload_equal",
                                                     "diagnostics_equal", "counters_equal")):
                            problems.append("exact cross-profile parity failed")
                        if name in ("candidate-budget", "candidate-resume"):
                            resolved = row["decode_jobs"], row["requested_decoder_threads"]
                            budget = resolved if budget is None else budget
                            if resolved != budget:
                                problems.append("resolved CPU budget changed")
                        if name == "candidate-resume":
                            resolved = report["decoder"]["checkpoint_sequential"]
                            admissions = resolved if admissions is None else admissions
                            if resolved != admissions:
                                problems.append("checkpoint admission changed")
                    result["rows"].append(row)
                    if problems:
                        result["status"] = "failed"
                        save()
                        return result
                    save()
        result["valid"] = len(result["rows"]) == result["planned_passes"]
        result["status"] = "complete" if result["valid"] else "failed"
        if result["valid"]:
            aggregate = []
            for name, _ in matrix:
                cold = [r for r in result["rows"] if r["profile"] == name and r["phase"] == "cold"]
                warm = [r for r in result["rows"] if r["profile"] == name and r["phase"] == "warm"]
                rss = [(r.get("resources") or {}).get("host", {}).get("summed_rss_bytes", {}).get("max")
                       for r in cold]
                aggregate.append(dict(profile=name, median_wall_seconds=median(r["wall_seconds"] for r in cold),
                                      median_decode_seconds=median(r["decode_seconds"] for r in cold),
                                      median_warm_seconds=median(r["wall_seconds"] for r in warm),
                                      median_peak_observed_rss_bytes=median(rss) if all(x is not None for x in rss) else None))
            result["aggregates"] = aggregate
    except KeyboardInterrupt:
        result["status"] = "interrupted"
    except (OSError, ValueError, KeyError, TypeError, RuntimeError) as error:
        # Keep potentially private paths and native diagnostics out of summary.
        result.update(status="failed", valid=False, failure_type=type(error).__name__)
    save()
    return result


def main(argv=None):
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--uncopy", type=Path, required=True)
    parser.add_argument("--reference", type=Path)
    parser.add_argument("--output-dir", type=Path, required=True)
    source = parser.add_mutually_exclusive_group(required=True)
    source.add_argument("--library", type=Path)
    source.add_argument("--generated", action="store_true")
    parser.add_argument("--exclude-file", action="append", type=Path, default=[],
                        help="explicit local file to omit from a new library selection; repeatable")
    parser.add_argument("--count", type=int, default=8, choices=range(4, 17))
    parser.add_argument("--min-duration", type=int, default=30)
    parser.add_argument("--max-duration", type=int, default=300)
    parser.add_argument("--max-probes", type=int, default=500, choices=range(1, 10001))
    parser.add_argument("--seconds", type=int, choices=range(5, 121))
    parser.add_argument("--checkpoint-min", type=int, choices=range(1, 21601))
    parser.add_argument("--jobs", type=int, default=4, choices=range(1, 33))
    parser.add_argument("--cpu-budget", default="auto")
    parser.add_argument("--batch", type=int, default=4, choices=range(1, 9))
    parser.add_argument("--repeat", type=int, default=1, choices=range(1, 11))
    parser.add_argument("--resources", action="store_true")
    args = parser.parse_args(argv)
    if args.generated and args.exclude_file:
        parser.error("--exclude-file requires --library")
    if args.cpu_budget != "auto" and (not args.cpu_budget.isascii()
            or not args.cpu_budget.isdecimal() or not 1 <= int(args.cpu_budget) <= 256):
        parser.error("CPU budget must be auto or 1..256")
    seconds = args.seconds or (5 if args.generated else 60)
    minimum = args.checkpoint_min or (10 if args.generated else 65)
    if not 0 < args.min_duration <= args.max_duration or not seconds < minimum:
        parser.error("invalid duration or checkpoint settings")
    try:
        exe = args.uncopy.resolve(strict=True)
        reference = args.reference.resolve(strict=True) if args.reference else None
        if not exe.is_file() or (reference and not reference.is_file()):
            raise ValueError("executables must be regular files")
        if reference == exe:
            raise ValueError("reference and candidate must be distinct paths")
        args.output_dir.mkdir(parents=True, exist_ok=True)
        root = Path(tempfile.mkdtemp(prefix="beta4-gate-", dir=args.output_dir.resolve()))
        if args.generated:
            files, selection = generated_files(root / "generated"), {"generated": True}
        else:
            library = args.library.resolve(strict=True)
            if not library.is_dir():
                raise ValueError("library must be a directory")
            files, selection = select_inputs(library, args.count, args.min_duration,
                                             args.max_duration, minimum, seconds, args.max_probes,
                                             excluded=args.exclude_file)
        settings = dict(jobs=args.jobs, cpu_budget=args.cpu_budget, seconds=seconds,
                        checkpoint_min=minimum, batch=args.batch, repeat=args.repeat,
                        resources=args.resources)
        result = run_gate(root, files, plan(exe, reference), settings, selection, args.generated)
    except (OSError, ValueError, subprocess.SubprocessError) as error:
        parser.exit(2, f"Benchmark refused: {error}\n")
    print(f"Results: {root / 'summary.json'}")
    return 0 if result["valid"] else (130 if result["status"] == "interrupted" else 1)


if __name__ == "__main__":
    raise SystemExit(main())
