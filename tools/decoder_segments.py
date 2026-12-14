"""Generated-only segmented grid decoding and checkpoint research (#70).

The checkpoint stores grid hashes, NOT production fingerprints or images.
Only known CFR, zero-origin, closed-GOP controls are admitted. No engine
hooks, private inputs, changed sampling or claims of arbitrary seek parity.
"""
import argparse
from concurrent.futures import ThreadPoolExecutor
import hashlib
import json
import os
from pathlib import Path
import tempfile
import time

from decoder_benchmark import fingerprint, tool_version
from decoder_research import decode, scenes, RGB, SELECT

HZ = 8
SECONDS = 24
MAX_CHECKPOINT_BYTES = 128 * 1024


def canonical(value):
    return json.dumps(value, sort_keys=True, separators=(",", ":"), allow_nan=False).encode()


def digest(value):
    return hashlib.sha256(canonical(value)).hexdigest()


def windows(seconds, segment_seconds):
    if (type(seconds) is not int or type(segment_seconds) is not int
            or not 1 <= seconds <= 120 or not 1 <= segment_seconds <= seconds):
        raise ValueError("invalid bounded generated segment plan")
    return [(lo, min(lo + segment_seconds, seconds))
            for lo in range(0, seconds, segment_seconds)]


def validate(samples, interval):
    """These generated CFR fixtures must have one sample in every bucket."""
    lo, hi = interval
    if len(samples) != (hi - lo) * HZ:
        raise ValueError("missing or duplicate samples in segment")
    for n, (pts, grid) in enumerate(samples, lo * HZ):
        if pts != n / HZ or not isinstance(grid, bytes) or len(grid) != 32:
            raise ValueError("invalid segment timestamp or grid hash")
    return samples


def segment(path, interval):
    samples, _ = decode(path, interval)
    return validate(samples, interval)


def collect(path, intervals, jobs):
    if not 1 <= jobs <= 4:
        raise ValueError("worker count outside research budget")
    start = time.perf_counter()
    with ThreadPoolExecutor(max_workers=jobs) as pool:
        parts = list(pool.map(lambda interval: segment(path, interval), intervals))
    samples = [sample for part in parts for sample in part]
    if intervals:
        validate(samples, (intervals[0][0], intervals[-1][1]))
    return samples, time.perf_counter() - start


def identity(path, ffmpeg, ffprobe):
    return {
        "source_sha256": fingerprint(path),
        "ffmpeg_version": ffmpeg,
        "ffprobe_version": ffprobe,
        "profile": "software-thread1-cfr-zero-origin-closed-gop-lab",
        "select": SELECT,
        "rgb": RGB,
        "hz": HZ,
    }


def checkpoint_path(root, key, interval):
    return root / (digest([key, interval]) + ".json")


def load_checkpoint(root, key, interval):
    """A missing or invalid record is a miss, never an empty segment."""
    file = checkpoint_path(root, key, interval)
    try:
        with file.open("rb") as source:
            raw = source.read(MAX_CHECKPOINT_BYTES + 1)
        if len(raw) > MAX_CHECKPOINT_BYTES:
            return None
        record = json.loads(raw)
        body = record["body"]
        if (record["sha256"] != digest(body) or body["schema_version"] != 1
                or body["identity"] != key or body["interval"] != list(interval)):
            return None
        rows = body["samples"]
        if not isinstance(rows, list) or len(rows) != (interval[1] - interval[0]) * HZ:
            return None
        samples = [(pts, bytes.fromhex(grid)) for pts, grid in rows]
        return validate(samples, interval)
    except (OSError, ValueError, TypeError, KeyError, OverflowError):
        return None


def publish_checkpoint(root, key, interval, samples):
    validate(samples, interval)
    body = {"schema_version": 1, "identity": key, "interval": list(interval),
            "samples": [[pts, grid.hex()] for pts, grid in samples]}
    raw = canonical({"body": body, "sha256": digest(body)})
    if len(raw) > MAX_CHECKPOINT_BYTES:
        raise ValueError("checkpoint exceeds research budget")
    root.mkdir(exist_ok=True, parents=True)
    file = checkpoint_path(root, key, interval)
    temporary = None
    try:
        with tempfile.NamedTemporaryFile(dir=root, prefix=".segment-", delete=False) as out:
            temporary = Path(out.name)
            out.write(raw)
            out.flush()
            os.fsync(out.fileno())
        os.replace(temporary, file)
    finally:
        if temporary is not None:
            temporary.unlink(missing_ok=True)


def resume(path, root, key, intervals):
    """Research-only serial resume; no partial or cross-source reuse."""
    if fingerprint(path) != key["source_sha256"]:
        raise ValueError("source changed before resume")
    samples = []
    reused = decoded = 0
    start = time.perf_counter()
    for interval in intervals:
        part = load_checkpoint(root, key, interval)
        if part is None:
            part = segment(path, interval)
            if fingerprint(path) != key["source_sha256"]:
                raise ValueError("source changed during decode")
            publish_checkpoint(root, key, interval, part)
            decoded += 1
        else:
            reused += 1
        samples.extend(part)
    if fingerprint(path) != key["source_sha256"]:
        raise ValueError("source changed during resume")
    if intervals:
        validate(samples, (intervals[0][0], intervals[-1][1]))
    return samples, reused, decoded, time.perf_counter() - start


def experiment(root, gop, size, ffmpeg, ffprobe):
    source = scenes(root / "source.mp4", 314, SECONDS, gop, size)
    key = identity(source, ffmpeg, ffprobe)
    reference, reference_seconds = decode(source)
    validate(reference, (0, SECONDS))
    plan_start = time.perf_counter()
    intervals = windows(SECONDS, 6)
    plan_seconds = time.perf_counter() - plan_start
    matrix = []
    for jobs in (1, 2, 4):
        samples, seconds = collect(source, intervals, jobs)
        matrix.append({"workers": jobs, "segments": len(intervals),
                       "seconds": seconds, "with_plan_seconds": seconds + plan_seconds,
                       "exact": samples == reference, "samples": len(samples)})
    # Simulate interruption after the first two complete windows were published.
    cache = root / "checkpoints"
    first, reused, decoded, initial_seconds = resume(source, cache, key, intervals[:2])
    if reused or decoded != 2 or first != reference[:len(first)]:
        raise ValueError("initial checkpoint controls failed")
    # Damage one existing checkpoint, preserving the other completed window.
    checkpoint_path(cache, key, intervals[1]).write_bytes(b"corrupt")
    recovered, reused, decoded, resumed_seconds = resume(source, cache, key, intervals)
    exact = recovered == reference
    all_cached, warm_reused, warm_decoded, warm_seconds = resume(source, cache, key, intervals)
    changed_key = {**key, "profile": "different"}
    isolated = all(load_checkpoint(cache, changed_key, interval) is None for interval in intervals)
    unchanged = fingerprint(source) == key["source_sha256"]
    valid = (all(row["exact"] for row in matrix) and exact
             and reused == 1 and decoded == 3 and all_cached == reference
             and warm_reused == 4 and warm_decoded == 0 and isolated and unchanged)
    return {"size": size, "gop_frames": gop, "valid": valid,
            "reference_seconds": reference_seconds, "reference_samples": len(reference),
            "plan_seconds": plan_seconds, "parallel": matrix,
            "resume": {"initial_seconds": initial_seconds, "resumed_seconds": resumed_seconds,
                       "reused": reused, "decoded": decoded, "exact": exact,
                       "warm_seconds": warm_seconds, "warm_reused": warm_reused,
                       "warm_decoded": warm_decoded, "identity_isolated": isolated}}


def main(argv=None):
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--output", type=Path, required=True)
    parser.add_argument("--repeat", type=int, default=1, choices=range(1, 4))
    args = parser.parse_args(argv)
    if args.output.exists():
        parser.error("refusing to overwrite output")
    ffmpeg, ffprobe = tool_version("ffmpeg"), tool_version("ffprobe")
    if ffmpeg is None or ffprobe is None:
        parser.error("FFmpeg and ffprobe required")
    runs = []
    for trial in range(1, args.repeat + 1):
        for size in ("640:360", "1280:720"):
            for gop in (48, 192):
                with tempfile.TemporaryDirectory(prefix="uncopy-segment-") as work:
                    row = experiment(Path(work), gop, size, ffmpeg, ffprobe)
                runs.append(dict(trial=trial, **row))
    result = {"schema_version": 1, "generated_only": True, "research_only": True,
              "ffmpeg": ffmpeg, "ffprobe": ffprobe, "all_valid": all(r["valid"] for r in runs),
              "runs": runs}
    with args.output.open("x", encoding="utf-8") as out:
        json.dump(result, out, indent=2, allow_nan=False)
        out.write("\n")
    print(json.dumps(result, indent=2, allow_nan=False))
    return int(not result["all_valid"])


if __name__ == "__main__":
    raise SystemExit(main())
