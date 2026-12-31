"""Measure checkpoint overhead with exact visual evidence and cache payload parity.

Fresh fingerprint caches, not controlled OS caches. Generated controls or a small
explicit list of supported files only. Local reports may contain private paths.
No throughput recommendation is made if a pass is incomplete or changes evidence.
"""
import argparse
import json
import math
import os
from pathlib import Path
import shutil
import platform
import random
import re
from statistics import median
import subprocess
import tempfile
import time
import threading
import sys

from decoder_benchmark import fingerprint, payloads, tool_version, summarize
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
        if not resolved.is_relative_to(root) or resolved in seen:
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
    validate_pass(row, report, cache, len(files), seconds, decoder_threads)
    return row, report


def validate_pass(row, report, cache, file_count, seconds, decoder_threads):
    batch, continuous, phase = row["batch"], row["continuous"], row["phase"]
    metrics = report["metrics"]
    decoder = report["decoder"]
    row.update(summarize(report))
    row.update(checkpoint=report.get("checkpoint"), matches=len(report["matches"]),
               decoder_processes=metrics["decoder_processes"],
               decoded_samples=metrics["decoded_samples"])
    if (report["issues"] or report["partial_videos"] or len(report["videos"]) != file_count
            or metrics["discovered_files"] != file_count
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
            if not 0 < metrics["decoder_processes"] <= file_count:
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


def validate_complete_payloads(row, expected_count):
    """Require one completed payload per distinct source content identity.

    Identical copies share a content-addressed cache entry. Merely having
    a nonempty payload multiset in both passes is not complete evidence.
    """
    values = row.get("fingerprint_payload_sha256")
    if (not isinstance(values, list) or len(values) != expected_count
            or any(not isinstance(value, str) or len(value) != 64
                   or any(c not in "0123456789abcdef" for c in value) for value in values)):
        row["problems"].append("incomplete or invalid fingerprint payload set")
    if row["phase"] == "cold":
        if (not nonnegative(row.get("decoder_processes"))
                or row["decoder_processes"] == 0
                or not nonnegative(row.get("decoded_samples"))
                or row["decoded_samples"] == 0):
            row["problems"].append("cold pass did not establish fresh decoding")


def compare_pass(row, report, baseline_row, baseline):
    if baseline is None or baseline_row["problems"] or report is None:
        row["problems"].append("valid reference unavailable")
        return
    parity = compare(baseline, report)
    row["evidence_equal"] = parity["evidence_equal"]
    row["payload_equal"] = (row.get("fingerprint_payload_sha256")
                            == baseline_row.get("fingerprint_payload_sha256"))
    row["diagnostics_equal"] = not parity["diagnostic_changes"]
    row["counters_equal"] = not parity["invariant_counter_changes"]
    if not all(row[key] for key in ("evidence_equal", "payload_equal",
                                   "diagnostics_equal", "counters_equal")):
        row["problems"].append("changed evidence, diagnostic, matching counter or fingerprint payload")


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


def save_json(path, value):
    temporary = path.with_suffix(".tmp")
    temporary.write_text(json.dumps(value, indent=2, allow_nan=False) + "\n",
                         encoding="utf-8")
    os.replace(temporary, path)


def completed_profile_artifacts(directory):
    # In addition to rechecking payload parity, pin the complete cache files
    # (including the header, key and checksum omitted from payload comparison).
    paths = [directory / name for name in ("cold.json", "warm.json")]
    paths.extend(sorted((directory / "cache").glob("*.ucfp")))
    if any(not path.is_file() or path.resolve(strict=True) != path for path in paths):
        raise ValueError("benchmark reports and cache files must be regular files inside the profile")
    return {path.relative_to(directory).as_posix(): fingerprint(path) for path in paths}


def copy_verified_profile(source, destination, entry, trial, batch, continuous,
                          file_count, seconds, decoder_threads):
    if (entry["trial"], entry["batch"], entry["continuous"]) != (trial, batch, continuous):
        raise ValueError("resume manifest does not match the ordered profile plan")
    rows = entry["rows"]
    if len(rows) != 2 or any(
        row["problems"] or row["exit_code"] or
        (row["trial"], row["batch"], row["continuous"], row["phase"])
        != (trial, batch, continuous, phase)
        for row, phase in zip(rows, ("cold", "warm"))
    ):
        raise ValueError("resume manifest contains an incomplete or failed profile")
    if completed_profile_artifacts(source) != entry["artifacts"]:
        raise ValueError("saved reports or cache files changed since profile completion")
    (destination / "cache").mkdir()
    # Enumerate independently of the manifest so its keys are never paths
    # used by this process. Verify the copied snapshots before using them.
    for path in [source / "cold.json", source / "warm.json",
                 *sorted((source / "cache").glob("*.ucfp"))]:
        shutil.copyfile(path, destination / path.relative_to(source))
    if completed_profile_artifacts(destination) != entry["artifacts"]:
        raise ValueError("saved reports or cache files changed during resume")
    evidence = []
    for row, phase in zip(rows, ("cold", "warm")):
        report = report_schema(read_json(destination / (phase + ".json")))
        wall_seconds, pass_seconds = row["wall_seconds"], row["pass_seconds"]
        if not all(nonnegative_seconds(value) for value in (wall_seconds, pass_seconds)) or pass_seconds < wall_seconds:
            raise ValueError("saved profile has invalid timings")
        scan_seconds = report["metrics"].get("elapsed_seconds")
        if scan_seconds is not None and (not nonnegative_seconds(scan_seconds)
                                         or scan_seconds > wall_seconds + 0.001):
            raise ValueError("saved wall time is less than the scanner's elapsed time")
        restored = dict(batch=batch, continuous=continuous, phase=phase, trial=trial,
                        wall_seconds=row["wall_seconds"], pass_seconds=row["pass_seconds"],
                        exit_code=0, problems=[])
        validate_pass(restored, report, destination / "cache", file_count, seconds, decoder_threads)
        if restored["problems"] or any(row.get(k) != v for k, v in restored.items()):
            raise ValueError("saved report or fingerprint payloads no longer satisfy benchmark validation")
        evidence.append((restored, report))
    return evidence


def benchmark_plan(args, candidates):
    if args.generated:
        source = ["generated"]
    elif args.library is not None:
        source = ["library", str(args.library.resolve(strict=True)), args.count,
                  args.min_duration, args.max_duration]
    else:
        source = ["explicit", *[str(p.resolve(strict=True)) for p in args.files]]
    return dict(source=source, profiles=[dict(batch=b, continuous=c) for b, c in [(None, False), *candidates]],
                repeats=args.repeat, jobs=args.jobs, seconds=args.seconds, decoder_threads=args.decoder_threads)


def nonnegative_seconds(value):
    return type(value) in (int, float) and math.isfinite(value) and value >= 0


def resume_inputs(prior_root, previous, source, output_dir):
    files = [Path(p).resolve(strict=True) for p in previous["files"]]
    if source[0] == "explicit":
        if list(map(str, files)) != source[1:]:
            raise ValueError("saved inputs do not match the explicit input list")
    elif source[0] == "library":
        if len(files) != source[2] or any(not p.is_relative_to(Path(source[1])) for p in files):
            raise ValueError("saved inputs are outside the selected library or have the wrong count")
    else:
        origin = previous["generated_from"]
        if (not isinstance(origin, str) or not origin.startswith("checkpoint-")
                or Path(origin).name != origin or prior_root.parent != output_dir):
            raise ValueError("generated inputs must remain under the original benchmark output directory")
        expected = prior_root.parent / origin / "generated"
        if files != [expected / name for name in ("source.mp4", "padded.mp4")]:
            raise ValueError("saved inputs are outside the original generated directory")
    return files


def media_tool_hashes():
    hashes = {}
    for name in ("ffmpeg", "ffprobe"):
        path = shutil.which(name)
        hashes[name] = fingerprint(Path(path)) if path is not None else None
    return hashes


def validate_tool_identity(versions, hashes):
    names = {"ffmpeg", "ffprobe"}
    if (not isinstance(hashes, dict) or set(hashes) != names
            or any(not isinstance(digest, str) or re.fullmatch(r"[0-9a-f]{64}", digest) is None
                   for digest in hashes.values())
            or any(not isinstance(versions.get(name), str) or not versions[name].strip()
                   for name in names)):
        raise ValueError("could not establish FFmpeg and ffprobe identities")


def require_tool_identity(expected, when):
    if media_tool_hashes() != expected:
        raise ValueError(f"FFmpeg or ffprobe binary changed {when} benchmark pass")


def require_run_identity(exe, files, identity, when):
    if identity != [fingerprint(p) for p in (exe, *files)]:
        raise ValueError(f"executable or input changed {when} benchmark pass")


def main(argv=None):
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--uncopy", type=Path, required=True)
    parser.add_argument("--output-dir", type=Path, required=True)
    parser.add_argument("--resume", type=Path, metavar="RUN_DIR",
                        help="reuse verified cold/warm profile pairs from a prior run with the same options")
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
    plan = benchmark_plan(args, candidates)
    tools = dict(platform=platform.platform(), ffmpeg=tool_version("ffmpeg"),
                 ffprobe=tool_version("ffprobe"))
    try:
        tool_hashes = media_tool_hashes()
        validate_tool_identity(tools, tool_hashes)
    except (OSError, ValueError) as error:
        parser.error(str(error))
    prior_root = None
    prior_profiles = []
    if args.resume is not None:
        try:
            prior_root = args.resume.resolve(strict=True)
            prior = read_json(prior_root / "resume.json")
            if (prior["schema_version"] != 1 or prior["plan"] != plan or prior["tools"] != tools
                    or prior["tool_sha256"] != tool_hashes):
                raise ValueError("resume requires the same benchmark plan, platform and FFmpeg tools")
            files = resume_inputs(prior_root, prior, plan["source"], args.output_dir.resolve())
            identity = [fingerprint(p) for p in (exe, *files)]
            if identity != prior["identity"]:
                raise ValueError("saved executable or input content changed")
            prior_profiles = prior["completed_profiles"]
            if not isinstance(prior_profiles, list) or len(prior_profiles) > args.repeat * (1 + len(candidates)):
                raise ValueError("invalid number of completed profiles")
        except (OSError, ValueError, TypeError, KeyError) as error:
            parser.error(f"cannot resume benchmark: {error}")
    else:
        files = [Path(p) for p in plan["source"][1:]] if args.files else []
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
    if (not args.generated or prior_root is not None) and (
            len(files) < 2 or len(set(files)) != len(files) or not all(p.is_file() for p in files)):
        parser.error("provide at least two distinct regular files")
    args.output_dir.mkdir(parents=True, exist_ok=True)
    root = Path(tempfile.mkdtemp(prefix="checkpoint-", dir=args.output_dir.resolve()))
    if args.generated:
        if prior_root is None:
            files = generated(root / "generated")
        elif args.progress:
            # Raw evidence identifies sources by their original paths.
            print("Reusing original generated inputs", file=sys.stderr, flush=True)
    if prior_root is None:
        identity = [fingerprint(p) for p in (exe, *files)]
    result = dict(schema_version=1, executable_sha256=identity[0],
                  inputs=[dict(sha256=digest, bytes=p.stat().st_size)
                          for digest, p in zip(identity[1:], files)],
                  **tools, tool_sha256=tool_hashes, seconds=args.seconds, jobs=args.jobs,
                  repeats=args.repeat, generated=args.generated, decoder_threads=args.decoder_threads,
                  rows=[], valid=False)
    journal = dict(schema_version=1, plan=plan, tools=tools, files=list(map(str, files)),
                   identity=identity, tool_sha256=tool_hashes, completed_profiles=[])
    if args.generated:
        journal["generated_from"] = root.name if prior_root is None else prior["generated_from"]

    def save():
        save_json(root / "summary.json", result)

    total = args.repeat * (1 + len(candidates)) * 2
    suite_start = time.monotonic()
    result["planned_passes"] = total
    result["planned_profiles"] = plan["profiles"]
    result["status"] = "running"
    if prior_root is not None:
        result["resumed_passes"] = 0
    save_json(root / "resume.json", journal)
    save()
    if args.progress:
        print(f"Benchmark run directory: {root}", file=sys.stderr, flush=True)
    profile_i = 0
    global_baseline_row, global_baseline = None, None
    expected_payloads = len(set(identity[1:]))
    for trial in range(1, args.repeat + 1):
        # Independent caches for every profile and trial. Reverse candidate
        # order every other trial; each trial also has a local timing reference.
        profiles = [(None, False)] + (candidates if trial % 2 else list(reversed(candidates)))
        baseline_row, baseline = None, None
        for batch, continuous in profiles:
            directory = root / f"trial-{trial}-batch-{batch}-continuous-{int(continuous)}"
            directory.mkdir()
            cold_row, cold = None, None
            reuse = profile_i < len(prior_profiles)
            restored = None
            if reuse:
                try:
                    restored = copy_verified_profile(prior_root / directory.name, directory,
                                                     prior_profiles[profile_i], trial, batch, continuous,
                                                     len(files), args.seconds, args.decoder_threads)
                except (OSError, ValueError, TypeError, KeyError) as error:
                    parser.error(f"cannot resume benchmark: {error}")
            pair_rows = []
            for index, phase in enumerate(("cold", "warm")):
                pass_start = time.monotonic()
                if args.progress:
                    mode = "ordinary" if batch is None else f"{'continuous' if continuous else 'segmented'}:{batch}"
                    action = "Reusing" if reuse else "Running"
                    print(f"[{len(result['rows']) + 1}/{total}] {action} trial {trial} {mode} {phase}",
                          file=sys.stderr, flush=True)
                require_run_identity(exe, files, identity, "before")
                require_tool_identity(tool_hashes, "before")
                if reuse:
                    row, report = restored[index]
                else:
                    row, report = measured(exe, files, directory, args.seconds,
                                           batch, args.jobs, phase, continuous, args.progress,
                                           args.decoder_threads)
                    row["trial"] = trial
                require_run_identity(exe, files, identity, "during")
                require_tool_identity(tool_hashes, "during")
                validate_complete_payloads(row, expected_payloads)
                # The first successful ordinary cold pass is the evidence
                # reference for the entire sweep, not just one trial.
                if global_baseline is None and batch is None and phase == "cold":
                    global_baseline_row, global_baseline = row, report
                elif global_baseline is not None:
                    compare_pass(row, report, global_baseline_row, global_baseline)
                    for field in ("evidence_equal", "payload_equal", "diagnostics_equal", "counters_equal"):
                        row["global_" + field] = row.get(field, False)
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
                if reuse:
                    if row["problems"]:
                        parser.error("cannot resume benchmark: saved profile no longer passes parity gates")
                    result["resumed_passes"] += 1
                else:
                    row["pass_seconds"] = time.monotonic() - pass_start
                pair_rows.append(row)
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
            # Only a contiguous prefix of valid cold/warm pairs may be reused.
            # If interrupted mid-pair, the next run uses a completely new cache.
            if profile_i == len(journal["completed_profiles"]) and all(not row["problems"] for row in pair_rows):
                if tool_hashes != media_tool_hashes():
                    raise ValueError("FFmpeg or ffprobe binary changed during benchmark")
                journal["completed_profiles"].append(
                    dict(trial=trial, batch=batch, continuous=continuous, rows=pair_rows,
                         artifacts=completed_profile_artifacts(directory)))
                save_json(root / "resume.json", journal)
            profile_i += 1
    require_run_identity(exe, files, identity, "after")
    require_tool_identity(tool_hashes, "after")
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
