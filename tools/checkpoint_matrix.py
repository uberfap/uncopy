"""Focused, cross-thread checkpoint matrix with shared inputs and exact parity.

Four profiles by default, optionally two more from a reference executable.
Fresh fingerprint caches, not controlled OS caches. Reports remain local.
"""
import argparse
import json
import math
import os
from pathlib import Path
import platform
from statistics import median
import sys
import tempfile
import time

from checkpoint_benchmark import (generated, measured, media_tool_hashes, select_inputs,
                                  validate_complete_payloads)
from decoder_benchmark import fingerprint, tool_version
from evidence import compare


def profiles(candidate, threads, batch, reference=None):
    if not 2 <= threads <= 8 or not 1 <= batch <= 8:
        raise ValueError("invalid decoder thread or batch setting")
    rows = []
    if reference is not None:
        rows.extend([
            ("reference-ordinary-t1", reference, 1, None, False),
            ("reference-continuous-t1", reference, 1, batch, True),
        ])
    rows.extend([
        ("ordinary-t1", candidate, 1, None, False),
        ("continuous-t1", candidate, 1, batch, True),
        (f"ordinary-t{threads}", candidate, threads, None, False),
        (f"continuous-t{threads}", candidate, threads, batch, True),
    ])
    return rows


def pass_order(matrix, trial):
    # The first ordinary cold pass provides the baseline. Counterbalance
    # all remaining candidates every other trial.
    return matrix if trial % 2 else matrix[:1] + list(reversed(matrix[1:]))


def verify_row(row, report, expected, phase, baseline, positive, expected_payloads):
    name, _, threads, batch, continuous = expected
    problems = row.setdefault("problems", [])
    if (row.get("exit_code") != 0 or report is None or row.get("batch") != batch
            or row.get("continuous") is not continuous or row.get("phase") != phase
            or row.get("requested_decoder_threads") != threads):
        problems.append("missing or unexpected scan result")
    for field in ("wall_seconds", "decode_seconds", "grid_spool_bytes"):
        value = row.get(field)
        if type(value) not in (int, float) or not math.isfinite(value) or value < 0:
            problems.append(f"invalid {field}")
    validate_complete_payloads(row, expected_payloads)
    if phase == "warm" and (row.get("decoder_processes") != 0 or row.get("decoded_samples") != 0):
        problems.append("warm pass decoded media")
    if positive and not row.get("matches"):
        problems.append("generated positive control did not match")
    if problems:
        return
    if baseline is not None:
        baseline_row, baseline_report = baseline
        parity = compare(baseline_report, report)
        row["evidence_equal"] = parity["evidence_equal"]
        row["payload_equal"] = (row["fingerprint_payload_sha256"]
                                == baseline_row["fingerprint_payload_sha256"])
        row["diagnostics_equal"] = not parity["diagnostic_changes"]
        row["counters_equal"] = not parity["invariant_counter_changes"]
        if not all(row[key] for key in ("evidence_equal", "payload_equal",
                                        "diagnostics_equal", "counters_equal")):
            problems.append(f"exact cross-profile parity failed: {name}")


def aggregate(rows, matrix, repeats):
    """Report timing only for complete, successful matrices."""
    expected = {(trial, name, phase) for trial in range(1, repeats + 1)
                for name, *_ in matrix for phase in ("cold", "warm")}
    keys = [(r["trial"], r["profile"], r["phase"]) for r in rows]
    if len(keys) != len(expected) or set(keys) != expected or any(r["problems"] for r in rows):
        return None
    ordinary = {}
    results = []
    for name, _, threads, batch, continuous in matrix:
        cold = [r for r in rows if r["profile"] == name and r["phase"] == "cold"]
        warm = [r for r in rows if r["profile"] == name and r["phase"] == "warm"]
        item = dict(profile=name, decoder_threads=threads, batch=batch, continuous=continuous,
                    median_wall_seconds=median(r["wall_seconds"] for r in cold),
                    median_decode_seconds=median(r["decode_seconds"] for r in cold),
                    median_warm_seconds=median(r["wall_seconds"] for r in warm),
                    median_grid_spool_bytes=median(r["grid_spool_bytes"] for r in cold),
                    median_decoder_processes=median(r["decoder_processes"] for r in cold),
                    median_decoded_samples=median(r["decoded_samples"] for r in cold))
        if batch is None:
            ordinary[name] = item["median_wall_seconds"]
        else:
            if all("replay_bytes" in r["checkpoint"] for r in cold):
                item["median_replay_bytes"] = median(
                    r["checkpoint"]["replay_bytes"] for r in cold)
            item["median_source_bytes_hashed"] = median(
                r["checkpoint"]["source_bytes_hashed"] for r in cold)
            item["median_verification_batches"] = median(
                r["checkpoint"]["verification_batches"] for r in cold)
        results.append(item)
    reference = ordinary[matrix[0][0]]
    for item in results:
        wall = item["median_wall_seconds"]
        item["observed_speedup_vs_reference_ordinary"] = reference / wall if wall > 0 else None
        if item["continuous"]:
            base = ordinary[item["profile"].replace("continuous", "ordinary")]
            item["observed_overhead_vs_same_thread_ordinary"] = wall / base if base > 0 else None
    return results


def run_matrix(root, files, matrix, seconds, jobs, repeats, positive, progress=True, measure=measured):
    executables = list(dict.fromkeys(exe for _, exe, *_ in matrix))
    paths = [*executables, *files]
    identity = {p: (fingerprint(p), p.stat().st_size) for p in paths}
    expected_payloads = len({identity[p][0] for p in files})

    versions = {name: tool_version(name) for name in ("ffmpeg", "ffprobe")}
    tool_hashes = media_tool_hashes()
    if (not all(versions.values()) or set(tool_hashes) != set(versions)
            or not all(tool_hashes.values())):
        raise ValueError("FFmpeg and ffprobe must be available")

    def verify_identity():
        for path, (digest, size) in identity.items():
            if path.stat().st_size != size or fingerprint(path) != digest:
                raise ValueError("executable or input changed during benchmark")
        if media_tool_hashes() != tool_hashes:
            raise ValueError("FFmpeg or ffprobe binary changed during benchmark")
    result = dict(schema_version=1, kind="integrated-checkpoint-matrix", valid=False,
                  status="running", platform=platform.platform(), **versions,
                  tool_sha256=tool_hashes, seconds=seconds, jobs=jobs, repeats=repeats, generated=positive,
                  inputs=[dict(sha256=identity[p][0], bytes=identity[p][1]) for p in files],
                  profiles=[dict(name=name, executable_sha256=identity[exe][0],
                                 decoder_threads=threads, batch=batch, continuous=continuous)
                            for name, exe, threads, batch, continuous in matrix],
                  planned_passes=2 * len(matrix) * repeats, rows=[])

    def save():
        tmp = root / "summary.tmp"
        tmp.write_text(json.dumps(result, indent=2, allow_nan=False) + "\n", encoding="utf-8")
        os.replace(tmp, root / "summary.json")

    save()
    baseline = None
    suite_start = time.monotonic()
    try:
        for trial in range(1, repeats + 1):
            for profile in pass_order(matrix, trial):
                name, exe, threads, batch, continuous = profile
                directory = root / f"trial-{trial}-{name}"
                directory.mkdir()
                for phase in ("cold", "warm"):
                    started = time.monotonic()
                    if progress:
                        print(f"[{len(result['rows']) + 1}/{result['planned_passes']}] "
                              f"Trial {trial} {name} {phase}", file=sys.stderr, flush=True)
                    verify_identity()
                    row, report = measure(exe, files, directory, seconds, batch, jobs, phase,
                                          continuous, progress, threads)
                    verify_identity()
                    row.update(trial=trial, profile=name)
                    verify_row(row, report, profile, phase, baseline, positive, expected_payloads)
                    if baseline is None and not row["problems"]:
                        baseline = (row, report)
                    row["pass_seconds"] = time.monotonic() - started
                    result["rows"].append(row)
                    if row["problems"]:
                        result["status"] = "failed"
                        save()
                        return result
                    save()
                    if progress:
                        print(f"  OK: {row['wall_seconds']:.2f}s; "
                              f"suite elapsed {time.monotonic() - suite_start:.0f}s",
                              file=sys.stderr, flush=True)
        aggregates = aggregate(result["rows"], matrix, repeats)
        result["valid"] = aggregates is not None
        result["status"] = "complete" if result["valid"] else "failed"
        if result["valid"]:
            result["aggregates"] = aggregates
            result["note"] = ("Observed timings only. OS caches, competing workloads and "
                              "thermal state are not controlled. All profiles use the same inputs.")
    except KeyboardInterrupt:
        result["status"] = "interrupted"
    except (OSError, KeyError, TypeError, ValueError) as error:
        result["status"] = "failed"
        result["error"] = str(error)
    save()
    return result


def main(argv=None):
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--uncopy", type=Path, required=True)
    parser.add_argument("--reference", type=Path, help="optional older checkpoint-enabled executable")
    parser.add_argument("--output-dir", type=Path, required=True)
    parser.add_argument("--generated", action="store_true")
    parser.add_argument("--library", type=Path)
    parser.add_argument("--count", type=int, default=2, choices=range(2, 9))
    parser.add_argument("--min-duration", type=int, default=65)
    parser.add_argument("--max-duration", type=int, default=180)
    parser.add_argument("--seconds", type=int, choices=range(5, 121))
    parser.add_argument("--batch", type=int, default=4, choices=range(1, 9))
    parser.add_argument("--jobs", type=int, default=2, choices=range(1, 33))
    parser.add_argument("--threads", type=int, default=4, choices=range(2, 9))
    parser.add_argument("--repeat", type=int, default=1, choices=range(1, 11))
    parser.add_argument("--quiet", action="store_true")
    parser.add_argument("files", nargs="*", type=Path)
    args = parser.parse_args(argv)
    if sum((args.generated, bool(args.files), args.library is not None)) != 1:
        parser.error("choose generated, library, or explicit files")
    if not 0 < args.min_duration <= args.max_duration:
        parser.error("invalid duration bounds")
    seconds = args.seconds if args.seconds is not None else (5 if args.generated else 60)
    if args.generated and seconds >= 12:
        parser.error("generated controls require checkpoint windows shorter than 12 seconds")
    try:
        exe = args.uncopy.resolve(strict=True)
        reference = args.reference.resolve(strict=True) if args.reference else None
        if not exe.is_file() or (reference is not None and not reference.is_file()):
            raise ValueError("executables must be regular files")
        files = [p.resolve(strict=True) for p in args.files]
        if args.library is not None:
            library = args.library.resolve(strict=True)
            if not library.is_dir():
                raise ValueError("library must be a directory")
            if not args.quiet:
                print("Selecting eligible inputs...", file=sys.stderr, flush=True)
            files = select_inputs(library, args.count, args.min_duration, args.max_duration,
                                  seconds, not args.quiet)
        if not args.generated and (len(files) < 2 or len(set(files)) != len(files)
                                   or not all(p.is_file() for p in files)):
            raise ValueError("provide at least two distinct regular files")
        args.output_dir.mkdir(parents=True, exist_ok=True)
        root = Path(tempfile.mkdtemp(prefix="matrix-", dir=args.output_dir.resolve()))
        if args.generated:
            files = generated(root / "generated")
        result = run_matrix(root, files, profiles(exe, args.threads, args.batch, reference),
                            seconds, args.jobs, args.repeat, args.generated, not args.quiet)
    except (OSError, ValueError) as error:
        parser.exit(2, f"Benchmark refused: {error}\n")
    print(json.dumps(result, indent=2, allow_nan=False))
    return 0 if result["valid"] else (130 if result["status"] == "interrupted" else 1)


if __name__ == "__main__":
    raise SystemExit(main())
