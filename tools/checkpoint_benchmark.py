"""Measure checkpoint overhead with exact visual evidence and cache payload parity.

Fresh fingerprint caches, not controlled OS caches. Generated controls or a small
explicit list of supported files only. Local reports may contain private paths.
No throughput recommendation is made if a pass is incomplete or changes evidence.
"""
import argparse
import hashlib
import json
import os
from pathlib import Path
import platform
import random
from statistics import median
import subprocess
import tempfile
import time
import threading
import sys

from decoder_benchmark import fingerprint, tool_version, summarize
from decoder_fixtures import encode
from evidence import compare, read_json, report_schema


def generated(root):
    root.mkdir()
    raw = root / "scenes.rgb"
    rng = random.Random(8125)
    with raw.open("xb") as file:
        for _ in range(96):
            colors = [bytes(rng.randrange(16, 240) for _ in range(3)) for _ in range(24)]
            frame = b"".join(colors[(y // 16) * 6 + x // 16]
                             for y in range(64) for x in range(96))
            file.write(frame * 3)
    source = encode(root / "source.mp4", "-f", "rawvideo", "-pixel_format", "rgb24",
                    "-video_size", "96x64", "-framerate", 24, "-i", raw,
                    "-vf", "scale=640:360", "-c:v", "libx264", "-pix_fmt", "yuv420p",
                    "-threads", 2, "-g", 48, "-bf", 3, "-sc_threshold", 0)
    padded = encode(root / "padded.mp4", "-i", source, "-vf", "pad=640:480:0:60:black",
                    "-c:v", "libx264", "-pix_fmt", "yuv420p", "-threads", 2,
                    "-g", 192, "-bf", 3, "-sc_threshold", 0)
    return [source, padded]


# Mirror the Rust header-admission contract. Metadata is only a prefilter:
# decoded integer timestamps and overlap still determine real eligibility.
CFR_RATES = {"24/1": (24, 1), "25/1": (25, 1), "30/1": (30, 1),
             "50/1": (50, 1), "60/1": (60, 1),
             "24000/1001": (24000, 1001), "30000/1001": (30000, 1001),
             "60000/1001": (60000, 1001)}
PROBE_FIELDS = ("stream=codec_name,avg_frame_rate,r_frame_rate,start_time,duration,"
                "duration_ts,nb_frames,time_base:stream_side_data=side_data_type:"
                "format=format_name,start_time,duration")


def eligible_metadata(data, minimum, maximum, seconds):
    def unsigned(value):
        text = str(value)
        if not text.isascii() or not text.isdecimal():
            raise ValueError("invalid integer metadata")
        return int(text)

    try:
        if len(data["streams"]) != 1:
            return False
        stream = data["streams"][0]
        fmt = data["format"]
        if set(stream) != {"codec_name", "avg_frame_rate", "r_frame_rate", "start_time",
                           "duration", "duration_ts", "nb_frames", "time_base"}:
            return False
        if set(fmt) != {"format_name", "start_time", "duration"}:
            return False
        duration = float(fmt["duration"])
        if (stream["codec_name"] != "h264" or not minimum <= duration <= maximum
                or duration <= seconds
                or stream["r_frame_rate"] != stream["avg_frame_rate"]
                or float(stream["start_time"]) != 0
                or float(fmt["start_time"]) != 0
                or fmt["format_name"] != "mov,mp4,m4a,3gp,3g2,mj2"):
            return False
        numerator, denominator = CFR_RATES[stream["r_frame_rate"]]
        base = stream["time_base"]
        if not base.startswith("1/"):
            return False
        base = unsigned(base[2:])
        if not 0 < base <= 2**32 - 1:
            return False
        ticks, remainder = divmod(base * denominator, numerator)
        frames = unsigned(stream["nb_frames"])
        duration_ticks = frames * ticks
        if (remainder or not 0 < ticks <= base // 8 or frames == 0
                or duration_ticks > 21600 * base
                or unsigned(stream["duration_ts"]) != duration_ticks):
            return False
        exact = duration_ticks / base
        return (abs(float(stream["duration"]) - exact) <= 0.000001
                and abs(duration - exact) <= 0.002)
    except (ValueError, KeyError, TypeError, AttributeError, IndexError, OverflowError):
        return False


def select_inputs(root, count, minimum, maximum, seconds, progress=False):
    """Deterministic exact-header prefilter; the decoder remains authoritative."""
    eligible = []
    seen = set()
    attempted = 0
    start = time.monotonic()
    last_update = start
    for path in sorted(root.rglob("*.mp4"), key=lambda p: (str(p).casefold(), str(p))):
        if not path.is_file() or path.is_symlink():
            continue
        resolved = path.resolve()
        if resolved in seen:
            continue
        seen.add(resolved)
        attempted += 1
        if progress and time.monotonic() - last_update >= 10:
            print(f"  Probed {attempted - 1} inputs; selected {len(eligible)}/{count}; "
                  f"{time.monotonic() - start:.0f}s elapsed", file=sys.stderr, flush=True)
            last_update = time.monotonic()
        try:
            probe = subprocess.run(
                ["ffprobe", "-v", "error", "-protocol_whitelist", "file",
                 "-select_streams", "V:0", "-show_entries", PROBE_FIELDS,
                 "-of", "json", str(resolved)],
                capture_output=True, text=True, timeout=15, check=True)
            if probe.stderr or not eligible_metadata(json.loads(probe.stdout), minimum, maximum, seconds):
                continue
        except (OSError, ValueError, subprocess.SubprocessError):
            continue
        eligible.append(resolved)
        if len(eligible) == count:
            return eligible
    raise ValueError(f"Only {len(eligible)} eligible MP4s found after {attempted} probes; need {count}")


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


def nonnegative(value):
    return type(value) is int and value >= 0


def validate_checkpoint(checkpoint, batch, phase):
    if not isinstance(checkpoint, dict):
        return ["missing checkpoint metrics"]
    fields = ("hits", "decodes", "writes", "bytes_written", "unpacked_bytes",
              "verification_batches", "source_hashes", "source_bytes_hashed")
    if any(not nonnegative(checkpoint.get(key)) for key in fields):
        return ["invalid checkpoint counters"]
    hits, decodes, writes, stored, raw, batches, hashes, hashed = (
        checkpoint[key] for key in fields)
    # Older reference executables have no border replay counter.
    replay = checkpoint.get("replay_bytes", 0)
    if not nonnegative(replay) or replay > stored:
        return ["invalid checkpoint replay bytes"]
    if phase == "warm":
        if any((hits, decodes, writes, stored, raw, batches, replay)):
            return ["warm pass performed checkpoint work"]
    elif (hits != 0 or decodes == 0 or decodes != writes
          or not 0 < stored <= raw or not (decodes + batch - 1) // batch <= batches <= decodes
          or hashes < batches or hashed == 0):
        return ["incomplete or inconsistent cold checkpoint work"]
    return []


def measured(exe, files, directory, seconds, batch, jobs, phase, continuous=False,
             progress=False, decoder_threads=1):
    destination = directory / (phase + ".json")
    cache = directory / "cache"
    args = [str(exe), "find-excerpts", "--sampling", "dense", "--jobs", str(jobs),
            "--no-progress", "--summary", "--decoder-threads", str(decoder_threads),
            "--cache-dir", str(cache),
            "--json-report", str(destination)]
    if batch is not None:
        args += ["--checkpoint-seconds", str(seconds), "--checkpoint-batch-windows", str(batch)]
        if continuous:
            args.append("--checkpoint-continuous")
    start = time.monotonic()
    stop = threading.Event()

    def heartbeat():
        while not stop.wait(10):
            print(f"  Scan still running: {time.monotonic() - start:.0f}s elapsed",
                  file=sys.stderr, flush=True)

    worker = threading.Thread(target=heartbeat, daemon=True)
    if progress:
        worker.start()
    try:
        with (directory / (phase + ".log")).open("xb") as log:
            result = subprocess.run(args + list(map(str, files)), stdout=log,
                                    stderr=subprocess.STDOUT, check=False)
    finally:
        stop.set()
        if progress:
            worker.join()
    row = dict(batch=batch, continuous=continuous, phase=phase, wall_seconds=time.monotonic() - start,
               exit_code=result.returncode, problems=[])
    if result.returncode or not destination.is_file():
        row["problems"].append("scan failed or report missing")
        return row, None
    report = report_schema(read_json(destination))
    metrics = report["metrics"]
    decoder = report["decoder"]
    row.update(summarize(report))
    row.update(checkpoint=report.get("checkpoint"), matches=len(report["matches"]),
               decoder_processes=metrics["decoder_processes"],
               decoded_samples=metrics["decoded_samples"])
    if (report["issues"] or report["partial_videos"] or len(report["videos"]) != len(files)
            or metrics["discovered_files"] != len(files)
            or decoder.get("hardware_requested") != "software"
            or decoder.get("software_fallbacks")
            or row.get("requested_decoder_threads") != decoder_threads):
        row["problems"].append("incomplete or unexpected decoder evidence")
    if batch is not None:
        if (decoder.get("checkpoint_seconds") != seconds
                or decoder.get("checkpoint_batch_windows") != batch
                or decoder.get("checkpoint_continuous", False) is not continuous):
            row["problems"].append("unexpected checkpoint settings")
        row["problems"].extend(validate_checkpoint(row["checkpoint"], batch, phase))
        if continuous and phase == "cold" and not row["problems"]:
            if not 0 < metrics["decoder_processes"] <= len(files):
                row["problems"].append("continuous profile launched extra decoder sessions")
    elif "checkpoint" in report or "checkpoint_seconds" in decoder:
        row["problems"].append("reference used checkpoint mode")
    if phase == "warm" and (metrics["decoder_processes"] or metrics["decoded_samples"]
                            or metrics.get("grid_spool_bytes")):
        row["problems"].append("warm pass decoded media")
    try:
        row["fingerprint_payload_sha256"] = payloads(cache)
    except (OSError, ValueError) as error:
        row["problems"].append(str(error))
    return row, report


def compare_pass(row, report, baseline_row, baseline):
    if baseline is None or baseline_row["problems"] or report is None:
        row["problems"].append("valid reference unavailable")
        return
    row["evidence_equal"] = compare(baseline, report)["evidence_equal"]
    row["payload_equal"] = (row.get("fingerprint_payload_sha256")
                            == baseline_row.get("fingerprint_payload_sha256"))
    if not row["evidence_equal"] or not row["payload_equal"]:
        row["problems"].append("changed evidence or fingerprint payload")


def candidate_profiles(batch=None, continuous=False, preset=None, profiles=None):
    """Validate the entire matrix before touching input or output files."""
    if preset and profiles is not None:
        raise ValueError("choose either preset or explicit profiles")
    if (preset or profiles is not None) and (batch is not None or continuous):
        raise ValueError("preset/profiles cannot be combined with --batch or --continuous")
    if preset:
        return {
            "quick": [(4, True)],
            "standard": [(4, False), (4, True)],
            "exhaustive": [(1, False), (4, False), (1, True), (4, True)],
        }[preset]
    if profiles is not None:
        candidates = []
        for profile in profiles:
            mode, sep, value = profile.partition(":")
            if not sep or mode not in ("segmented", "continuous") or value not in tuple(map(str, range(1, 9))):
                raise ValueError("profiles must be segmented:N or continuous:N with N in 1..8")
            candidates.append((int(value), mode == "continuous"))
        if not candidates or len(set(candidates)) != len(candidates):
            raise ValueError("empty or duplicate profiles")
        return candidates
    batch = [1, 4] if batch is None else batch
    if (not batch or 1 not in batch or len(set(batch)) != len(batch)
            or any(not 1 <= b <= 8 for b in batch)):
        raise ValueError("unique batch sizes 1..8 including 1 required")
    candidates = [(b, False) for b in batch]
    if continuous:
        candidates += [(b, True) for b in batch]
    return candidates


def estimate_remaining(rows, candidates, repeats):
    """Estimate using complete pass costs, including hashing and validation.

    Prefer same-profile/phase observations; fall back to phase medians.
    Unknown phases are not extrapolated from cold or warm counterparts.
    """
    remaining = 0.0
    for batch, continuous in [(None, False), *candidates]:
        for phase in ("cold", "warm"):
            matching = [r for r in rows if (r["batch"], r["continuous"], r["phase"])
                        == (batch, continuous, phase)]
            count = repeats - len(matching)
            if count <= 0:
                continue
            observed = [r["pass_seconds"] for r in matching
                        if not r["problems"] and "pass_seconds" in r]
            if not observed:
                observed = [r["pass_seconds"] for r in rows if r["phase"] == phase
                            and not r["problems"] and "pass_seconds" in r]
            if not observed:
                return None
            remaining += count * median(observed)
    return remaining


def main(argv=None):
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--uncopy", type=Path, required=True)
    parser.add_argument("--output-dir", type=Path, required=True)
    parser.add_argument("--generated", action="store_true")
    parser.add_argument("--library", type=Path, help="automatically select eligible H264 MP4 files")
    parser.add_argument("--count", type=int, default=2, choices=range(2, 9))
    parser.add_argument("--min-duration", type=int, default=65)
    parser.add_argument("--max-duration", type=int, default=180)
    parser.add_argument("--continuous", action="store_true",
                        help="also measure continuous checkpoint transport for each batch size")
    parser.add_argument("--seconds", type=int, default=60, choices=range(5, 121))
    parser.add_argument("--batch", type=int, nargs="+", help="legacy batch sizes (default: 1 4)")
    parser.add_argument("--jobs", type=int, default=2, choices=range(1, 33))
    parser.add_argument("--decoder-threads", type=int, default=1, choices=range(1, 9),
                        help="input decoder threads for every profile; requires a threaded checkpoint build above 1")
    parser.add_argument("--repeat", type=int, choices=range(1, 11))
    parser.add_argument("--preset", choices=("quick", "standard", "exhaustive"),
                        help="quick: continuous B4; standard: segmented and continuous B4; exhaustive: both B1/B4")
    parser.add_argument("--profiles", nargs="+",
                        help="explicit candidates, e.g. continuous:4 segmented:1 (ordinary is always included)")
    parser.add_argument("--progress", action="store_true", help="print pass progress and elapsed heartbeat to stderr")
    parser.add_argument("files", nargs="*", type=Path)
    args = parser.parse_args(argv)
    if args.repeat is None:
        args.repeat = 1 if args.preset in ("quick", "standard") else 2
    try:
        candidates = candidate_profiles(args.batch, args.continuous, args.preset, args.profiles)
    except ValueError as error:
        parser.error(str(error))
    if sum((args.generated, bool(args.files), args.library is not None)) != 1:
        parser.error("choose generated, library, or explicit files")
    if not 0 < args.min_duration <= args.max_duration:
        parser.error("invalid duration bounds")
    exe = args.uncopy.resolve(strict=True)
    files = [p.resolve(strict=True) for p in args.files]
    if args.library is not None:
        library = args.library.resolve(strict=True)
        if not library.is_dir():
            parser.error("library must be a directory")
        if args.progress:
            print("Selecting eligible inputs...", file=sys.stderr, flush=True)
        try:
            files = select_inputs(library, args.count, args.min_duration,
                                  args.max_duration, args.seconds, args.progress)
        except ValueError as error:
            parser.error(str(error))
        if args.progress:
            print(f"Selected {len(files)} inputs", file=sys.stderr, flush=True)
    if not args.generated and (len(files) < 2 or len(set(files)) != len(files)
                               or not all(p.is_file() for p in files)):
        parser.error("provide at least two distinct regular files")
    args.output_dir.mkdir(parents=True, exist_ok=True)
    root = Path(tempfile.mkdtemp(prefix="checkpoint-", dir=args.output_dir.resolve()))
    if args.generated:
        files = generated(root / "generated")
    identity = [fingerprint(p) for p in (exe, *files)]
    result = dict(schema_version=1, executable_sha256=identity[0],
                  inputs=[dict(sha256=digest, bytes=p.stat().st_size)
                          for digest, p in zip(identity[1:], files)],
                  platform=platform.platform(), ffmpeg=tool_version("ffmpeg"),
                  ffprobe=tool_version("ffprobe"), seconds=args.seconds, jobs=args.jobs,
                  repeats=args.repeat, generated=args.generated, decoder_threads=args.decoder_threads,
                  rows=[], valid=False)
    def save():
        temporary = root / "summary.tmp"
        temporary.write_text(json.dumps(result, indent=2, allow_nan=False) + "\n",
                             encoding="utf-8")
        os.replace(temporary, root / "summary.json")

    total = args.repeat * (1 + len(candidates)) * 2
    suite_start = time.monotonic()
    result["planned_passes"] = total
    result["planned_profiles"] = [dict(batch=b, continuous=c) for b, c in [(None, False), *candidates]]
    result["status"] = "running"
    save()
    for trial in range(1, args.repeat + 1):
        # Independent caches for every profile and trial. Reverse candidate
        # order every other trial; each trial establishes its own reference.
        profiles = [(None, False)] + (candidates if trial % 2 else list(reversed(candidates)))
        baseline_row, baseline = None, None
        for batch, continuous in profiles:
            directory = root / f"trial-{trial}-batch-{batch}-continuous-{int(continuous)}"
            directory.mkdir()
            cold_row, cold = None, None
            for phase in ("cold", "warm"):
                pass_start = time.monotonic()
                if args.progress:
                    mode = "ordinary" if batch is None else f"{'continuous' if continuous else 'segmented'}:{batch}"
                    print(f"[{len(result['rows']) + 1}/{total}] Trial {trial} {mode} {phase}",
                          file=sys.stderr, flush=True)
                if identity != [fingerprint(p) for p in (exe, *files)]:
                    raise ValueError("executable or input changed before benchmark pass")
                row, report = measured(exe, files, directory, args.seconds,
                                       batch, args.jobs, phase, continuous, args.progress,
                                       args.decoder_threads)
                row["trial"] = trial
                if identity != [fingerprint(p) for p in (exe, *files)]:
                    raise ValueError("executable or input changed during benchmark pass")
                if batch is None and phase == "cold":
                    baseline_row, baseline = row, report
                    if args.generated and not row.get("matches"):
                        row["problems"].append("generated positive control did not match")
                else:
                    compare_pass(row, report, baseline_row, baseline)
                if phase == "cold":
                    cold_row, cold = row, report
                else:
                    compare_pass(row, report, cold_row, cold)
                row["pass_seconds"] = time.monotonic() - pass_start
                result["rows"].append(row)
                result["estimated_remaining_seconds"] = estimate_remaining(result["rows"], candidates, args.repeat)
                save()
                if args.progress:
                    print(f"  {'FAIL' if row['problems'] else 'OK'}: {row['wall_seconds']:.2f}s; "
                          f"suite elapsed {time.monotonic() - suite_start:.0f}s; "
                          f"{len(result['rows'])}/{total} complete", file=sys.stderr, flush=True)
                    eta = result["estimated_remaining_seconds"]
                    if eta is not None and len(result["rows"]) < total:
                        print(f"  Rough remaining time: {eta / 60:.1f} min (observed pass costs)",
                              file=sys.stderr, flush=True)
    result["valid"] = len(result["rows"]) == total and all(not row["problems"] for row in result["rows"])
    result["status"] = "complete"
    if result["valid"]:
        result["aggregates"] = []
        for batch, continuous in [(None, False), *candidates]:
            rows = [r for r in result["rows"] if r["batch"] == batch
                    and r["continuous"] == continuous and r["phase"] == "cold"]
            item = dict(batch=batch, continuous=continuous,
                        median_wall_seconds=median(r["wall_seconds"] for r in rows),
                        median_decode_seconds=median(r["decode_seconds"] for r in rows),
                        median_decoder_processes=median(r["decoder_processes"] for r in rows),
                        median_decoded_samples=median(r["decoded_samples"] for r in rows))
            if batch is not None:
                metrics = [r["checkpoint"] for r in rows]
                item.update(storage_fraction=sum(m["bytes_written"] for m in metrics)
                            / sum(m["unpacked_bytes"] for m in metrics),
                            median_source_hashes=median(m["source_hashes"] for m in metrics),
                            median_verification_batches=median(m["verification_batches"] for m in metrics))
            result["aggregates"].append(item)
    save()
    print(json.dumps(result, indent=2, allow_nan=False))
    return int(not result["valid"])


if __name__ == "__main__":
    raise SystemExit(main())
